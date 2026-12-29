//! "Remove PC sound from microphone": while the microphone is in use, what the output in use plays is copied onto
//! the timeline the canceller compares the microphone with (aec.rs). For the module in the audio engine that is
//! the file far.bin, for processing through a cable the app's own memory.

use std::{
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use windows::Win32::{
    Media::Audio::{AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2},
    System::Com::CLSCTX_ALL,
};
use windows::core::Interface;

use super::{lock, wasapi};
use crate::{
    aec::{Far, Feed},
    apomod,
    audio::{self, com},
    config::{self, Config},
    logf, server, util,
};

const OFF: u32 = 0;
/// nobody uses the microphone now
const WAIT: u32 = 1;
const LIVE: u32 = 2;
/// Windows gives no copy of the sound, or the module's file cannot be made
const FAILED: u32 = 3;

static STATE: AtomicU32 = AtomicU32::new(OFF);
/// a program records and the module in the audio engine does not get that
static PAST: AtomicBool = AtomicBool::new(false);
/// for the processing through a cable
static CABLE: LazyLock<Box<Far>> = LazyLock::new(Far::boxed);
static RUN: Mutex<Option<Run>> = Mutex::new(None);

struct Run {
    cable: bool,
    stop: Arc<AtomicBool>,
    far: Option<&'static Far>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub state: &'static str,
}

pub fn status() -> Status {
    if PAST.load(Ordering::Relaxed) && STATE.load(Ordering::Relaxed) == LIVE {
        return Status { state: "past" };
    }
    Status { state: ["off", "wait", "live", "failed"][STATE.load(Ordering::Relaxed).min(FAILED) as usize] }
}

fn set_state(s: u32) {
    if STATE.swap(s, Ordering::Relaxed) != s {
        server::notify_subs();
    }
}

pub(super) fn cable_far() -> &'static Far {
    &CABLE
}

/// cable: microphone processing through a cable runs.
pub(super) fn sync(c: &Config, cable: bool) {
    let want = c.audio && c.mic_fx.echo && (cable || c.mic_in_windows());
    let mut run = lock(&RUN);
    if run.as_ref().is_some_and(|r| !want || r.cable != cable) {
        end(&mut run);
    }
    if !want {
        return set_state(OFF);
    }
    if run.is_none() {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        set_state(WAIT);
        match std::thread::Builder::new().name("pc-sound".into()).spawn(move || work(cable, &s)) {
            Ok(_) => *run = Some(Run { cable, stop, far: None }),
            Err(e) => logf!("PC sound for the microphone: thread: {e}"),
        }
    }
}

fn end(run: &mut Option<Run>) {
    if let Some(r) = run.take() {
        PAST.store(false, Ordering::Relaxed);
        r.stop.store(true, Ordering::Relaxed);
        if let Some(f) = r.far {
            f.clear();
        }
    }
}

/// (on the way out) Nothing of what was played stays in the file.
pub fn shutdown() {
    end(&mut lock(&RUN));
}

/// The programs that record from the microphone right now.
#[derive(Default)]
struct Used {
    id: String,
    generation: u64,
    mgr: Option<IAudioSessionManager2>,
}

impl Used {
    fn now(&mut self, en: &mut com::Enum) -> Vec<u32> {
        let (id, now) = (apomod::mic_id(), audio::dev_generation());
        if id != self.id || now != self.generation || self.mgr.is_none() {
            let mgr = en.get().cloned().and_then(|en| com::get_device(&en, &id)).and_then(|d| unsafe { d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }.ok());
            (self.id, self.generation, self.mgr) = (id, now, mgr);
        }
        let Some(m) = &self.mgr else { return Vec::new() };
        // SAFETY: COM calls on objects this thread made
        unsafe {
            let Ok(list) = m.GetSessionEnumerator() else {
                self.mgr = None;
                return Vec::new();
            };
            let active = (0..list.GetCount().unwrap_or(0)).filter_map(|i| list.GetSession(i).ok()).filter(|s| s.GetState().is_ok_and(|s| s == AudioSessionStateActive));
            active.map(|s| s.cast::<IAudioSessionControl2>().and_then(|s| s.GetProcessId()).unwrap_or(0)).collect()
        }
    }
}

/// Whether what other programs record gets to the module: one that records raw or in exclusive mode may pass it by.
/// The level meter of our own window goes through it too, so only a time without that tells.
#[derive(Default)]
struct Heard {
    /// others record and our meter does not, since
    since: Option<Instant>,
    /// the module's last sign of life in that time
    alive: Option<Instant>,
    told: Option<bool>,
}

impl Heard {
    /// live — the module processed this microphone lately. Some — known now, and not before: true — it gets the sound.
    fn look(&mut self, others: bool, own: bool, live: bool, now: Instant) -> Option<bool> {
        if !others {
            *self = Heard::default();
            return None;
        }
        // the module's sign of life is up to 7 s old, also the one our own meter left behind
        if own {
            (self.since, self.alive) = (None, None);
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if live {
            self.alive = Some(now);
        }
        let from = if live { since } else { self.alive.unwrap_or(since) };
        if now.duration_since(from) < Duration::from_secs(10) || self.told == Some(live) {
            return None;
        }
        self.told = Some(live);
        Some(live)
    }
}

/// The output the PC's sound comes from: the one the cables play to when they are in use, else the one in use.
fn output() -> String {
    let routed = config::with(|c| if super::want_route(c) { c.route.out.clone() } else { String::new() });
    if routed.is_empty() { audio::out_state().id } else { routed }
}

/// The state from the thread; one told to stop says nothing any more.
fn tell(stop: &AtomicBool, s: u32) {
    let _run = lock(&RUN);
    if !stop.load(Ordering::Relaxed) {
        set_state(s);
    }
}

fn past_is(stop: &AtomicBool, past: bool) {
    let _run = lock(&RUN);
    if !stop.load(Ordering::Relaxed) && PAST.swap(past, Ordering::Relaxed) != past {
        server::notify_subs();
    }
}

fn work(cable: bool, stop: &AtomicBool) {
    let _thread = wasapi::audio_thread();
    let (mut en, mut used, mut in_use) = (com::Enum::default(), Used::default(), cable);
    let mut heard = Heard::default();
    let (mut looked, mut asked): (Option<Instant>, Option<Instant>) = (None, None);
    let (mut tap, mut feed, mut from): (Option<wasapi::Client>, Option<Feed>, String) = (None, None, String::new());
    let (mut retry, mut logged): (Option<Instant>, bool) = (None, false);
    let mut tmp = Vec::new();
    let mut far = cable.then(cable_far);
    let past = |t: &Option<Instant>, ms: u64| t.is_none_or(|t| t.elapsed() >= Duration::from_millis(ms));
    let mut fail = |what: String| {
        if !std::mem::replace(&mut logged, true) {
            logf!("PC sound for the microphone: {what}");
        }
        tell(stop, FAILED);
        Some(Instant::now() + Duration::from_secs(5))
    };
    while !stop.load(Ordering::Relaxed) {
        if !cable && past(&looked, 250) {
            looked = Some(Instant::now());
            let before = used.id.clone();
            let pids = used.now(&mut en);
            if used.id != before {
                heard = Heard::default();
            }
            in_use = !pids.is_empty();
            let me = std::process::id();
            let others: Vec<u32> = pids.iter().copied().filter(|p| *p != me).collect();
            let live = !others.is_empty() && apomod::live_on(&used.id);
            if let Some(gets) = heard.look(!others.is_empty(), others.len() < pids.len(), live, Instant::now()) {
                let names: Vec<String> = others.iter().map(|p| util::base_name(&util::exe_path_of(*p)).to_string()).collect();
                logf!("microphone: what {} records {}", names.join(", "), if gets { "goes through the module" } else { "passes the module by" });
            }
            past_is(stop, heard.told == Some(false));
        }
        if !in_use {
            if tap.take().is_some() {
                feed = None;
                // what was played does not stay in the file
                let _run = lock(&RUN);
                if let Some(f) = far.filter(|_| !stop.load(Ordering::Relaxed)) {
                    f.clear();
                }
            }
            tell(stop, WAIT);
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        if past(&asked, 1000) {
            asked = Some(Instant::now());
            let out = output();
            if out != from {
                (from, tap, feed, retry) = (out, None, None, None);
            }
        }
        if tap.is_none() {
            if retry.is_some_and(|t| Instant::now() < t) {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if far.is_none() {
                match apomod::map_far() {
                    Ok(f) => far = Some(f),
                    Err(e) => {
                        retry = fail(e);
                        continue;
                    }
                }
            }
            let mut run = lock(&RUN);
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if let Some(r) = run.as_mut() {
                r.far = far;
            }
            drop(run);
            let open = en.get().cloned().ok_or_else(|| "no device list".to_string()).and_then(|en| {
                let c = wasapi::open(&en, &from, false, true)?;
                c.start(0)?;
                Ok(c)
            });
            match open {
                Ok(c) => {
                    feed = Some(Feed::new(c.fmt.rate));
                    tap = Some(c);
                    tell(stop, LIVE);
                }
                Err(e) => {
                    retry = fail(e);
                    continue;
                }
            }
        }
        let (Some(t), Some(feed), Some(far)) = (&tap, &mut feed, far) else { continue };
        let ch = t.fmt.channels.max(1);
        let r = t.capture_stamped(&mut tmp, |buf, _, at| {
            // the lock keeps a thread that was told to stop from writing into a timeline just cleared
            let _run = lock(&RUN);
            if !stop.load(Ordering::Relaxed) {
                feed.push(far, buf.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32), at);
            }
        });
        if let Err(e) = r {
            (tap, retry) = (None, Some(Instant::now() + Duration::from_millis(500)));
            logf!("PC sound for the microphone: {}", wasapi::hr_err("capture", &e));
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_past_the_module_is_noticed() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut h = Heard::default();
        // our own meter keeps the module busy: nothing can be told, and its last sign of life has to grow old
        assert_eq!(h.look(true, true, true, at(0)), None);
        assert_eq!(h.look(true, true, true, at(60)), None);
        assert_eq!(h.look(true, false, true, at(61)), None);
        assert_eq!(h.look(true, false, true, at(68)), None);
        assert_eq!(h.look(true, false, false, at(77)), None);
        assert_eq!(h.look(true, false, false, at(78)), Some(false));
        // told once, and it stays while the window is open
        assert_eq!(h.look(true, false, false, at(79)), None);
        assert_eq!(h.look(true, true, true, at(80)), None);
        assert_eq!(h.told, Some(false));
        // nobody records any more; the next one gets through
        assert_eq!(h.look(false, true, true, at(81)), None);
        assert_eq!(h.told, None);
        assert_eq!(h.look(true, false, true, at(82)), None);
        assert_eq!(h.look(true, false, true, at(92)), Some(true));
        // one late sign of life is no verdict yet
        assert_eq!(h.look(true, false, false, at(94)), None);
    }

    /// The copy of what the default output plays comes before it is heard. Plays nothing, opens no microphone.
    #[test]
    #[ignore]
    fn real_copy_is_in_time() {
        let _thread = wasapi::audio_thread();
        let mut en = com::Enum::default();
        let en = en.get().cloned().unwrap();
        let id = com::default_id(&en, windows::Win32::Media::Audio::eRender);
        let c = wasapi::open(&en, &id, false, true).unwrap();
        c.start(0).unwrap();
        let (far, mut feed, mut tmp) = (Far::boxed(), Feed::new(c.fmt.rate), Vec::new());
        let (mut ahead, start) = (Vec::new(), Instant::now());
        while start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(4));
            let ch = c.fmt.channels;
            c.capture_stamped(&mut tmp, |b, _, at| feed.push(&far, b.chunks_exact(ch).map(|f| f[0]), at)).unwrap();
            if start.elapsed() > Duration::from_secs(1) {
                ahead.push((far.end() as f64 - crate::aec::now()) / 48.0);
            }
        }
        ahead.sort_by(f64::total_cmp);
        println!("{} Hz; written ahead of now: least {:.1} ms, 1 % {:.1}, middle {:.1}", c.fmt.rate, ahead[0], ahead[ahead.len() / 100], ahead[ahead.len() / 2]);
        assert!(ahead[ahead.len() / 100] > -5.0, "nothing plays, or too late");
    }
}
