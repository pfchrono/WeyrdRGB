//! An app's sound in the microphone: Windows' copy of what one program plays (process loopback, Windows 10 2004
//! and later) goes into a ring (appmix), from which the microphone processing mixes it into the voice: the pipeline
//! through a virtual cable, or the module in the audio engine. After OpenChatMix by Swiftlyx.
//!
//! Switched on by hand each time: it is off after a start, so nobody is surprised by what the others hear.

use std::{
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use windows::Win32::{
    Media::Audio::{AudioSessionStateActive, AudioSessionStateExpired, ISimpleAudioVolume},
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
};

use super::{lock, split};
use crate::{
    apomod, appinfo,
    appmix::Ring,
    audio::{self, com},
    config::{self, Config},
    logf, server, util,
};

const OFF: u32 = 0;
/// the app plays nothing now, or does not run
const WAIT: u32 = 1;
const LIVE: u32 = 2;
/// Windows gives no copy of its sound
const FAILED: u32 = 3;
/// neither the module on the microphone nor processing through a cable
const NO_WAY: u32 = 4;

static ON: AtomicBool = AtomicBool::new(false);
static STATE: AtomicU32 = AtomicU32::new(OFF);
/// for the processing through a cable
static CABLE: LazyLock<Box<Ring>> = LazyLock::new(Ring::boxed);
static RUN: Mutex<Option<Run>> = Mutex::new(None);

struct Run {
    exe: String,
    stop: Arc<AtomicBool>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub on: bool,
    pub state: &'static str,
}

pub fn status() -> Status {
    let state = match STATE.load(Ordering::Relaxed) {
        WAIT => "wait",
        LIVE => "live",
        FAILED => "failed",
        NO_WAY => "noway",
        _ => "off",
    };
    Status { on: ON.load(Ordering::Relaxed), state }
}

fn set_state(s: u32) {
    if STATE.swap(s, Ordering::Relaxed) != s {
        server::notify_subs();
    }
}

pub(crate) fn cable_ring() -> &'static Ring {
    &CABLE
}

pub fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
    std::thread::spawn(|| sync(&config::get(), None));
    server::notify_subs();
}

/// (hotkey) On or off; None — no app is chosen.
pub fn toggle() -> Option<bool> {
    if config::with(|c| c.mic_app.exe.is_empty()) {
        return None;
    }
    let on = !ON.load(Ordering::Relaxed);
    set_on(on);
    Some(on)
}

/// (on the way out) Nothing of the app's sound stays in the file.
pub fn shutdown() {
    ON.store(false, Ordering::Relaxed);
    let mut run = lock(&RUN);
    if let Some(r) = run.take() {
        r.stop.store(true, Ordering::Relaxed);
        rings().for_each(Ring::clear);
    }
}

/// cable: microphone processing through a cable is in effect; None — as last time.
pub(super) fn sync(c: &Config, cable: Option<bool>) {
    static IN_CABLE: AtomicBool = AtomicBool::new(false);
    let mut run = lock(&RUN);
    if let Some(x) = cable {
        IN_CABLE.store(x, Ordering::Relaxed);
    }
    if !c.audio || c.mic_app.exe.is_empty() {
        // an app chosen later must not be heard before the switch is used again
        ON.store(false, Ordering::Relaxed);
    }
    let on = ON.load(Ordering::Relaxed);
    let in_cable = IN_CABLE.load(Ordering::Relaxed);
    let key = match (on, in_cable) {
        (false, _) => 0,
        (true, true) => 1,
        // without the file there is no way to the module
        (true, false) => Some(apomod::mic_key()).filter(|k| *k != 0 && module_ring(true).is_some()).unwrap_or(0),
    };
    if run.as_ref().is_some_and(|r| key == 0 || r.exe != c.mic_app.exe) {
        if let Some(r) = run.take() {
            r.stop.store(true, Ordering::Relaxed);
        }
        rings().for_each(Ring::clear);
    }
    CABLE.key.store(if in_cable { key } else { 0 }, Ordering::Release);
    if let Some(r) = module_ring(false) {
        r.key.store(if in_cable { 0 } else { key }, Ordering::Release);
    }
    if key == 0 {
        return set_state(if on { NO_WAY } else { OFF });
    }
    for r in rings() {
        r.duck.store(c.mic_app.duck as u32, Ordering::Relaxed);
    }
    if run.is_none() {
        let (exe, stop) = (c.mic_app.exe.clone(), Arc::new(AtomicBool::new(false)));
        let (e, s) = (exe.clone(), stop.clone());
        set_state(WAIT);
        match std::thread::Builder::new().name("app-mic".into()).spawn(move || work(&e, &s)) {
            Ok(_) => *run = Some(Run { exe, stop }),
            Err(e) => logf!("app in the microphone: thread: {e}"),
        }
    }
}

/// app.bin, mapped once and kept; make — it may be created.
fn module_ring(make: bool) -> Option<&'static Ring> {
    static MAPPED: Mutex<Option<&'static Ring>> = Mutex::new(None);
    let mut m = lock(&MAPPED);
    if m.is_none() && make {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        match apomod::map_app_ring() {
            Ok(r) => {
                r.clear(); // what a run that crashed left there
                *m = Some(r);
            }
            Err(e) if !LOGGED.swap(true, Ordering::Relaxed) => logf!("app in the microphone: {e}"),
            Err(_) => {}
        }
    }
    *m
}

fn rings() -> impl Iterator<Item = &'static Ring> {
    [Some(cable_ring()), module_ring(false)].into_iter().flatten()
}

/// The program chosen: the process whose sound is captured with its children's, and its volumes.
struct Source {
    root: u32,
    vols: Vec<ISimpleAudioVolume>,
}

/// Which process of the app to capture: (its root, it plays now) per session; the current one stays while it
/// plays or nothing else does.
fn pick(all: &[(u32, bool)], cur: Option<u32>) -> Option<u32> {
    let has = |root: u32, playing: bool| all.iter().any(|(r, p)| *r == root && (*p || !playing));
    let playing = all.iter().find(|(_, p)| *p).map(|(r, _)| *r);
    match cur {
        Some(c) if has(c, true) || (playing.is_none() && has(c, false)) => Some(c),
        _ => playing.or_else(|| all.first().map(|(r, _)| *r)),
    }
}

/// The topmost of the processes of the same file above this one: a browser's sound comes from one of its children.
fn root_of(pid: u32, parents: &[(u32, u32)]) -> u32 {
    let name = |p: u32| util::base_name(&util::exe_path_of(p)).to_lowercase();
    let own = name(pid);
    let mut at = pid;
    for _ in 0..8 {
        match parents.iter().find(|(p, _)| *p == at).map(|(_, up)| *up) {
            Some(up) if up != 0 && up != at && name(up) == own => at = up,
            _ => break,
        }
    }
    at
}

fn find(exe: &str, en: &mut com::Enum, mgrs: &mut com::SessMgrs, cur: Option<u32>) -> Option<Source> {
    let all = com::sessions(&en.get().cloned()?, mgrs, audio::dev_generation())?;
    let mine: Vec<_> = all.into_iter().filter(|s| s.pid != 0 && s.pid != *audio::SELF_PID && !s.sys && s.state != AudioSessionStateExpired && appinfo::app_of(&util::exe_path_of(s.pid)) == exe).collect();
    if mine.is_empty() {
        return None;
    }
    let parents = appinfo::parents();
    let roots: Vec<(u32, bool)> = mine.iter().map(|s| (root_of(s.pid, &parents), s.state == AudioSessionStateActive)).collect();
    let root = pick(&roots, cur)?;
    // a session that rests says nothing about the sound that is heard
    let any = roots.contains(&(root, true));
    let vols = mine.into_iter().zip(&roots).filter(|(_, r)| r.0 == root && (r.1 || !any)).map(|(s, _)| s.sav).collect();
    Some(Source { root, vols })
}

/// Makes up for the app's own volume (the user's, ChatMix, the whisper of a split program): the others hear it as
/// loud as set here. The copy comes later than the volume changes, so louder only after a moment.
struct MakeUp {
    by: f32,
    since: Option<Instant>,
}

impl MakeUp {
    const LATE: Duration = Duration::from_millis(150);

    fn next(&mut self, vol: f32, now: Instant) -> f32 {
        let want = if vol > 1e-5 { (1.0 / vol).min(20_000.0) } else { 1.0 };
        if want <= self.by {
            (self.by, self.since) = (want, None);
        } else if now.duration_since(*self.since.get_or_insert(now)) >= Self::LATE {
            (self.by, self.since) = (want, None);
        }
        self.by
    }
}

/// The user silenced the microphone: then the app is silent for the others too, wherever the mute sits (one in the
/// hardware comes before this sound is mixed in).
fn muted() -> bool {
    let m = audio::mic_state();
    !m.ok || m.mute || m.cont.and_then(|c| crate::headset::mic_muted_at(&c)) == Some(true)
}

fn work(exe: &str, stop: &AtomicBool) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let _prio = super::wasapi::audio_thread();
    let (mut en, mut mgrs) = (com::Enum::default(), com::SessMgrs::default());
    let (mut src, mut tap): (Option<Source>, Option<split::Tap>) = (None, None);
    let (mut looked, mut retry): (Option<Instant>, Option<Instant>) = (None, None);
    let (mut tmp, mut up, mut logged) = (Vec::new(), MakeUp { by: 1.0, since: None }, false);
    while !stop.load(Ordering::Relaxed) {
        let level = if muted() { 0.0 } else { config::with(|c| c.mic_app.level) as f32 / 100.0 };
        if looked.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            looked = Some(Instant::now());
            let cur = src.as_ref().map(|s| s.root);
            src = find(exe, &mut en, &mut mgrs, cur);
            if src.as_ref().map(|s| s.root) != cur {
                (tap, retry) = (None, None);
            }
        }
        // the lock keeps a thread that was told to stop from writing into rings just cleared
        let run = lock(&RUN);
        if stop.load(Ordering::Relaxed) {
            break;
        }
        rings().for_each(|r| r.level.store(level.to_bits(), Ordering::Relaxed));
        drop(run);
        let Some(s) = &src else {
            tap = None;
            set_state(WAIT);
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        if tap.is_none() && retry.is_none_or(|t| Instant::now() >= t) {
            match split::Tap::open(s.root) {
                Ok(t) => {
                    (tap, logged) = (Some(t), false);
                    logf!("app in the microphone: {exe} is captured");
                }
                Err(e) => {
                    retry = Some(Instant::now() + Duration::from_secs(10));
                    if !std::mem::replace(&mut logged, true) {
                        logf!("app in the microphone: {exe}: {e}");
                    }
                }
            }
        }
        let Some(t) = &tap else {
            set_state(FAILED);
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let vol = s.vols.iter().filter_map(|v| unsafe { v.GetMasterVolume() }.ok()).fold(0f32, f32::max);
        let by = up.next(vol, Instant::now());
        let r = t.read(&mut tmp, |buf| {
            let top = buf.iter().fold(0f32, |m, v| m.max(v.abs()));
            // a whisper amplified that is none: a part of the program is at full volume
            let by = if by > 100.0 && top * by > 4.0 { 0.0 } else { by };
            let _run = lock(&RUN);
            if !stop.load(Ordering::Relaxed) {
                rings().for_each(|r| r.push(buf.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5 * by)));
            }
        });
        match r {
            Ok(_) => set_state(LIVE),
            Err(e) => {
                logf!("app in the microphone: {}", super::wasapi::hr_err("capture", &e));
                (tap, retry) = (None, Some(Instant::now() + Duration::from_secs(2)));
            }
        }
    }
}

/// Captures a program without the app around it; the result stops that.
#[cfg(test)]
pub(crate) fn start_test(exe: &str) -> impl FnOnce() {
    let stop = Arc::new(AtomicBool::new(false));
    let (e, s) = (exe.to_string(), stop.clone());
    let t = std::thread::spawn(move || work(&e, &s));
    move || {
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_process_that_plays_is_captured() {
        assert_eq!(pick(&[], Some(1)), None);
        assert_eq!(pick(&[(1, false), (2, true)], None), Some(2));
        assert_eq!(pick(&[(1, false), (2, false)], None), Some(1));
        assert_eq!(pick(&[(1, true), (2, true)], Some(2)), Some(2), "it stays");
        assert_eq!(pick(&[(1, false), (2, false)], Some(2)), Some(2));
        assert_eq!(pick(&[(1, true), (2, false)], Some(2)), Some(1));
        assert_eq!(pick(&[(1, false)], Some(2)), Some(1), "it quit");
    }

    /// Louder only once the quieter copy has surely come; quieter at once.
    #[test]
    fn the_volume_is_made_up_for() {
        let (t0, mut m) = (Instant::now(), MakeUp { by: 1.0, since: None });
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(m.next(1.0, at(0)), 1.0);
        assert_eq!(m.next(0.5, at(10)), 1.0);
        assert_eq!(m.next(0.5, at(100)), 1.0);
        assert_eq!(m.next(0.5, at(170)), 2.0);
        assert_eq!(m.next(1.0, at(180)), 1.0);
        assert_eq!(m.next(0.0, at(190)), 1.0, "silent: nothing to raise");
        m.next(0.0005, at(200));
        assert!((m.next(0.0005, at(400)) - 2000.0).abs() < 1.0);
    }
}
