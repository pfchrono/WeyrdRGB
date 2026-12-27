//! The sound of the Chat and Media programs split off without virtual cables (experimental, off by default).
//! Every program has a pipeline of its own: one that fails lets go of its program, which plays directly again,
//! and leaves the others alone.
//!
//! The program is turned down to a whisper (its volume in Windows × WHISPER), Windows gives a copy of what it
//! plays (process loopback), and the copy is amplified back, equalized and played: as a raw stream past the
//! equalizer module while that one applies the curve of Game, otherwise as any other sound. The volume stays the audio engine's business (Engine::apply): the user's level, ChatMix and ducking
//! scale the whisper, and so the copy, as they would scale the program.
//!
//! The copy is only let through while the program really whispers: a part of it at full volume would come out
//! 60 dB too loud.

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Media::Audio::{AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient, ISimpleAudioVolume, WAVEFORMATEX, Endpoints::IAudioMeterInformation},
    System::Threading::{CreateEventW, WaitForSingleObject},
};

use super::{PipeIn, Pipeline, lock, wasapi};
use crate::{
    audio::{self, procmeter::{self, Peaks}},
    dsp::{SampleFmt, StreamFifo, map_channels, scratch},
    logf, server,
};

/// The program's volume while it is split, a part of its usual one (−60 dB). Windows' copy gets quieter by
/// as much, still about 130 dB above its noise.
pub const WHISPER: f32 = 0.001;
/// A copy louder than this after amplifying (full scale is 1) is no whisper.
const TOO_LOUD: f32 = 4.0;
const RATE: usize = 48000;
const CH: usize = 2;
/// The program is heard this long before it is turned down: it does play, and how loud.
const HEAR: usize = RATE * 3 / 10;
/// A chat program: longer than the sound of a message, which the gap at the start would cut.
const HEAR_CHAT: usize = RATE;
/// From the engine's word that the program is turned down until its copy surely is: the copy comes ~50 ms late.
const SETTLE: Duration = Duration::from_millis(150);
/// Silence after a part that was too loud.
/// (longer than the copy is late: what was captured before the program whispered again is past)
const HOLD: usize = RATE * 3 / 20;
const FADE: usize = RATE / 100;
/// Sound compared with the one before turning down.
const CHECK: usize = RATE * 3;
/// Failures after the program was turned down before it is left alone, and how long one counts.
const GIVE_UP: u32 = 3;
const FAIL_COUNTS: Duration = Duration::from_secs(600);
/// A thread without a sign of life this long is stuck: the program gets its volume back without it.
const STUCK_MS: u64 = 2000;
/// The program sounds and its copy does not for this long: Windows gives none any more.
const NO_COPY: Duration = Duration::from_millis(1500);

/// A program to split.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub pid: u32,
    pub exe: String,
    /// the output it plays to
    pub dev: String,
    /// "chat" | "media"
    pub cat: &'static str,
}

static WANT: Mutex<Vec<Target>> = Mutex::new(Vec::new());
/// Programs of the groups that cannot be split, and why.
static REFUSED: Mutex<Vec<(Target, String)>> = Mutex::new(Vec::new());
/// The programs to be turned down now: a number of the attempt << 32 | pid, and the last sign of life of its
/// thread (now_ms).
static LIVE: Mutex<Vec<(u64, Arc<AtomicU64>)>> = Mutex::new(Vec::new());
static ATTEMPT: AtomicU64 = AtomicU64::new(0);
/// The level of each captured program as it is heard, by pid: a whispering one cannot be measured otherwise.
static LEVELS: LazyLock<Mutex<HashMap<u32, Arc<Peaks>>>> = LazyLock::new(Default::default);

/// Milliseconds since the first call.
pub(super) fn now_ms() -> u64 {
    static T0: LazyLock<Instant> = LazyLock::new(Instant::now);
    T0.elapsed().as_millis() as u64 + 1
}

/// The volume and the level meter of one session of a program.
pub type SessCtl = (ISimpleAudioVolume, Option<IAudioMeterInformation>);

/// The program's sessions. The interfaces are free-threaded, used from MTA threads only.
#[derive(Clone)]
struct Vols(Arc<Vec<SessCtl>>);
unsafe impl Send for Vols {}

impl Vols {
    /// Every session still whispers. A louder one is heard in the copy only ~50 ms later, so a look before each
    /// packet closes the gate in time, whoever raised it.
    fn quiet(&self) -> bool {
        self.0.iter().all(|(v, _)| unsafe { v.GetMasterVolume() }.is_ok_and(|v| v <= WHISPER * 1.01))
    }

    /// The program makes sound that its copy must have too (the meter shows it before the volume).
    fn sounding(&self) -> bool {
        self.0.iter().any(|(v, m)| unsafe {
            m.as_ref().and_then(|m| m.GetPeakValue().ok()).is_some_and(|p| p > 0.01) && v.GetMasterVolume().is_ok_and(|v| v > WHISPER * 0.01) && v.GetMute().is_ok_and(|m| !m.as_bool())
        })
    }
}

/// The attempts whose programs the engine has turned down, since when, and their sessions.
static HUSHED: LazyLock<Mutex<HashMap<u64, (Instant, Vols)>>> = LazyLock::new(Default::default);
/// Failures after turning down, by pid: how many, the last error and when.
static FAILS: LazyLock<Mutex<HashMap<u32, (u32, String, Instant)>>> = LazyLock::new(Default::default);

/// (audio engine) The programs to split, and those that cannot be.
pub fn set_targets(t: Vec<Target>, refused: Vec<(Target, String)>) {
    let changed = {
        let mut r = lock(&REFUSED);
        let ch = *r != refused;
        *r = refused;
        ch
    };
    if changed {
        server::notify_subs();
    }
    let mut w = lock(&WANT);
    if *w != t {
        *w = t;
        drop(w);
        super::wake();
    }
}

pub fn targets() -> Vec<Target> {
    lock(&WANT).clone()
}

pub fn refused() -> Vec<(Target, String)> {
    lock(&REFUSED).clone()
}

/// (audio engine) The attempts and the pids of the programs to keep turned down. One whose thread is stuck is
/// not among them.
pub fn live() -> Vec<(u64, u32)> {
    let now = now_ms();
    lock(&LIVE).iter().filter(|(_, beat)| now.saturating_sub(beat.load(Ordering::Relaxed)) < STUCK_MS).map(|(a, _)| (*a, *a as u32)).collect()
}

pub fn any_live() -> bool {
    !lock(&LIVE).is_empty()
}

/// The copy of the program is what is heard.
pub fn is_open(pid: u32) -> bool {
    lock(&HUSHED).keys().any(|a| *a as u32 == pid)
}

/// The level of a captured program since the last read (slots as in procmeter), dB; None — it is not captured.
pub fn take_level(pid: u32, slot: usize) -> Option<f64> {
    lock(&LEVELS).get(&pid).map(|l| l.take(slot))
}

pub fn has_level(pid: u32) -> bool {
    lock(&LEVELS).contains_key(&pid)
}

/// (audio engine) Every session of the attempt's program is turned down.
pub fn hushed(attempt: u64, vols: Vec<SessCtl>) {
    // the attempt may have ended meanwhile
    if !lock(&LIVE).iter().any(|(a, _)| *a == attempt) {
        return;
    }
    let mut h = lock(&HUSHED);
    let since = h.get(&attempt).map(|(t, _)| *t);
    h.insert(attempt, (since.unwrap_or_else(Instant::now), Vols(Arc::new(vols))));
    drop(h);
    if since.is_none() {
        server::notify_subs();
    }
}

/// (audio engine) Before the program is made louder again: the copy stops first.
pub fn revoke(attempt: u64) {
    lock(&HUSHED).remove(&attempt);
}

pub fn revoke_all() {
    lock(&HUSHED).clear();
}

/// How long the program has whispered; None — it does not, or not surely.
fn hushed_for(attempt: u64) -> Option<(Duration, Vols)> {
    let (since, vols) = lock(&HUSHED).get(&attempt).cloned()?;
    vols.quiet().then(|| (since.elapsed(), vols))
}

/// The error after which this program is left alone.
pub fn gave_up(pid: u32) -> Option<String> {
    lock(&FAILS).get(&pid).filter(|(n, ..)| *n >= GIVE_UP).map(|(_, e, _)| e.clone())
}

/// Switched off: the next time every program gets its chances again.
pub fn forget_fails() {
    lock(&FAILS).clear();
}

fn count_fail(pid: u32, err: &str) {
    let mut f = lock(&FAILS);
    if f.len() > 64 {
        f.clear(); // processes long gone
    }
    let n = f.get(&pid).filter(|(_, _, at)| at.elapsed() < FAIL_COUNTS).map_or(0, |(n, ..)| *n);
    f.insert(pid, (n + 1, err.into(), Instant::now()));
}

/// While it lives (and its thread shows signs of life), the engine keeps the program turned down.
struct Hush(u64, Arc<AtomicU64>);

impl Hush {
    fn new(pid: u32) -> Hush {
        let a = (ATTEMPT.fetch_add(1, Ordering::Relaxed) + 1) << 32 | pid as u64;
        let beat = Arc::new(AtomicU64::new(now_ms()));
        lock(&LIVE).push((a, beat.clone()));
        audio::reapply();
        Hush(a, beat)
    }
}

impl Drop for Hush {
    fn drop(&mut self) {
        lock(&LIVE).retain(|(a, _)| *a != self.0);
        revoke(self.0);
        audio::reapply(); // the user's level at once
        server::notify_subs();
    }
}

/// Shows the program's level while it is captured.
struct Shown(u32, Arc<Peaks>);

impl Shown {
    fn new(pid: u32) -> Shown {
        let l = Arc::new(Peaks::default());
        lock(&LEVELS).insert(pid, l.clone());
        Shown(pid, l)
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        let mut l = lock(&LEVELS);
        // not a newer pipeline's
        if l.get(&self.0).is_some_and(|x| Arc::ptr_eq(x, &self.1)) {
            l.remove(&self.0);
        }
    }
}

/// Notices a copy that fell silent while its program plays on.
#[derive(Default)]
struct Silence(Option<Instant>);

impl Silence {
    fn too_long(&mut self, sounding: bool, heard: bool, now: Instant) -> bool {
        if !sounding || heard {
            self.0 = None;
            return false;
        }
        now.duration_since(*self.0.get_or_insert(now)) >= NO_COPY
    }
}

#[derive(Debug, PartialEq)]
enum Act {
    None,
    /// turn the program down now
    Hush,
    /// a part of the program is at full volume: the engine should look again
    Recheck,
    Fail(&'static str),
}

enum Phase {
    /// the program plays as usual, frames heard
    Listen(usize),
    /// being turned down, frames since
    Hushing(usize),
    Open,
}

/// Decides, packet by packet, what of the copy is let through.
struct Gate {
    phase: Phase,
    /// sound to be heard before the program is turned down, frames
    hear: usize,
    /// the loudest packet before turning down and after it (amplified back), rms; sound compared so far
    before: f32,
    after: f32,
    checked: usize,
    /// the loudest peak of the program so far. The copy gets above it only step by step: quiet sound that does
    /// not whisper (a stream the program opened a moment ago) would come out at full scale at once
    top: f32,
    /// frames of silence left, frames of the fade-in done, frames too loud in a row (with the silences between)
    hold: usize,
    fade: usize,
    strange: usize,
}

impl Gate {
    fn new(hear: usize) -> Gate {
        Gate { hear, phase: Phase::Listen(0), before: 0.0, after: 0.0, checked: 0, top: 0.0, hold: 0, fade: 0, strange: 0 }
    }

    /// buf — a packet of the copy, replaced by what is to be played.
    fn pass(&mut self, buf: &mut [f32], hushed: Option<Duration>) -> Act {
        let n = buf.len() / CH;
        // f32::max would skip NaN
        let peak = buf.iter().fold(0f32, |m, v| if v.is_finite() { m.max(v.abs()) } else { f32::INFINITY });
        let rms = (buf.iter().map(|v| v * v).sum::<f32>() / buf.len().max(1) as f32).sqrt();
        match &mut self.phase {
            Phase::Listen(heard) => {
                buf.fill(0.0);
                if peak > 0.001 {
                    *heard += n;
                    self.before = self.before.max(rms);
                    self.top = self.top.max(peak);
                    if *heard >= self.hear {
                        self.phase = Phase::Hushing(0);
                        return Act::Hush;
                    }
                }
                Act::None
            }
            Phase::Hushing(since) => {
                buf.fill(0.0);
                *since += n;
                if hushed.is_some_and(|t| t >= SETTLE) {
                    self.phase = Phase::Open;
                } else if *since > RATE * 2 {
                    return Act::Fail("the program could not be turned down");
                }
                Act::None
            }
            Phase::Open => self.open(buf, n, if hushed.is_some() { peak } else { f32::INFINITY }, rms),
        }
    }

    /// peak: infinite — no surely whispering program.
    fn open(&mut self, buf: &mut [f32], n: usize, peak: f32, rms: f32) -> Act {
        if peak > TOO_LOUD * WHISPER {
            buf.fill(0.0);
            self.strange += n;
            let first = self.hold == 0;
            (self.hold, self.fade) = (HOLD, 0);
            return if self.strange > RATE * 2 {
                Act::Fail("a part of the program stays at full volume")
            } else if first {
                Act::Recheck
            } else {
                Act::None
            };
        }
        if self.hold > 0 {
            buf.fill(0.0);
            self.strange += n;
            self.hold = self.hold.saturating_sub(n);
            return Act::None;
        }
        self.strange = 0;
        let loud = peak / WHISPER;
        self.top = self.top.max(loud.min(self.top * 1.1));
        let cap = if loud > self.top { self.top / loud } else { 1.0 };
        for f in buf.chunks_mut(CH) {
            let g = if self.fade < FADE {
                self.fade += 1;
                self.fade as f32 / FADE as f32
            } else {
                1.0
            };
            f.iter_mut().for_each(|v| *v *= g * cap / WHISPER);
        }
        // the copy must be as loud as the program was: how Windows scales it is not documented
        if self.checked < CHECK && rms > 1e-9 {
            self.checked += n;
            self.after = self.after.max(rms / WHISPER);
            if self.checked >= CHECK && self.after < self.before * 0.018 {
                return Act::Fail("Windows gives a much quieter copy than expected");
            }
        }
        Act::None
    }
}

/// Windows' copy of what one program plays.
pub(super) struct Tap {
    client: IAudioClient,
    cc: IAudioCaptureClient,
    event: HANDLE,
}

impl Tap {
    pub(super) fn open(pid: u32) -> Result<Tap, String> {
        let client = procmeter::activate(pid).map_err(|hr| format!("capture of the program: 0x{:08x}", hr.0 as u32))?;
        // 32-bit float: the whisper keeps its full precision
        let block = (CH * 4) as u16;
        let wf = WAVEFORMATEX { wFormatTag: 3, nChannels: CH as u16, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * block as u32, nBlockAlign: block, wBitsPerSample: 32, cbSize: 0 };
        let e = |what: &'static str| move |e: windows::core::Error| wasapi::hr_err(what, &e);
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 200_000, 0, &wf, None).map_err(e("capture Initialize"))?;
            let cc = client.GetService().map_err(e("capture GetService"))?;
            let event = CreateEventW(None, false, false, None).map_err(e("CreateEvent"))?;
            let t = Tap { client, cc, event };
            t.client.SetEventHandle(event).map_err(e("capture SetEventHandle"))?;
            t.client.Start().map_err(e("capture Start"))?;
            Ok(t)
        }
    }

    /// Waits for sound (up to 20 ms) and hands out the packets that are ready; returns the gaps before them.
    pub(super) fn read(&self, tmp: &mut Vec<f32>, mut f: impl FnMut(&mut [f32])) -> windows::core::Result<u32> {
        let mut gaps = 0;
        unsafe {
            WaitForSingleObject(self.event, 20);
            while self.cc.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                self.cc.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                gaps += flags & wasapi::BUF_GAP;
                let n = frames as usize * CH;
                let buf = scratch(tmp, n);
                if data.is_null() || flags & wasapi::BUF_SILENT != 0 {
                    buf.fill(0.0);
                } else {
                    buf.copy_from_slice(std::slice::from_raw_parts(data as *const f32, n));
                }
                self.cc.ReleaseBuffer(frames)?;
                if n > 0 {
                    f(buf);
                }
            }
        }
        Ok(gaps)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.event);
        }
    }
}

/// The input thread of a "split" pipeline (inp.id — the program's name).
pub(super) fn run_input(p: &Pipeline, inp: &Arc<PipeIn>, of: SampleFmt) {
    let tap = match Tap::open(inp.pid) {
        Ok(t) => t,
        Err(e) => return p.fail(&e),
    };
    let f = Arc::new(StreamFifo::new(of.channels, RATE as u32, of.rate, 10.0));
    inp.in_rate.store(RATE as u32, Ordering::Relaxed);
    inp.set_fifo(f.clone());
    let level = Shown::new(inp.pid);
    let (mut tmp, mut mapped, mut gate) = (Vec::new(), Vec::new(), Gate::new(if inp.chat { HEAR_CHAT } else { HEAR }));
    let mut hush: Option<Hush> = None;
    let (mut silence, mut heard, mut looked) = (Silence::default(), false, Instant::now());
    while !p.stopped() {
        let mut act = Act::None;
        if let Some(h) = &hush {
            h.1.store(now_ms(), Ordering::Relaxed);
        }
        let whispers = hush.as_ref().and_then(|h| hushed_for(h.0));
        let hushed = whispers.as_ref().map(|(t, _)| *t);
        // nothing is turned down before the output runs
        let ready = p.running.load(Ordering::Relaxed);
        let r = tap.read(&mut tmp, |buf| {
            let peak = |b: &[f32]| b.iter().fold(0f32, |m, v| m.max(v.abs()));
            let was = peak(buf);
            heard |= was > 0.0;
            if !ready {
                return level.1.put(was);
            }
            let a = gate.pass(buf, hushed);
            if a != Act::None {
                act = a;
            }
            if !matches!(gate.phase, Phase::Open) {
                if hushed.is_none() {
                    level.1.put(was);
                }
                return; // the buffer stays empty until the copy is heard: no delay gathers in it
            }
            level.1.put(peak(buf));
            let frames = buf.len() / CH;
            let mo = scratch(&mut mapped, frames * of.channels);
            map_channels(mo, buf, frames, CH, of.channels);
            f.push(mo);
        });
        match r {
            Ok(g) if g > 0 && p.started.elapsed() > super::WARMUP => {
                p.gaps.fetch_add(g, Ordering::Relaxed);
            }
            Ok(_) => {}
            Err(e) => {
                let e = wasapi::hr_err("capture of the program", &e);
                if hush.is_some() {
                    count_fail(inp.pid, &e);
                }
                return p.fail(&e);
            }
        }
        if looked.elapsed() >= Duration::from_millis(200) {
            looked = Instant::now();
            let sounding = matches!(gate.phase, Phase::Open) && whispers.is_some_and(|(_, v)| v.sounding());
            if silence.too_long(sounding, std::mem::take(&mut heard), looked) {
                act = Act::Fail("Windows gives no copy of the program any more");
            }
            let beat = p.beat.load(Ordering::Relaxed);
            if beat != 0 && now_ms().saturating_sub(beat) > STUCK_MS {
                return p.fail("the output is stuck");
            }
        }
        match act {
            Act::None => {}
            Act::Hush => {
                logf!("split: {} plays, turning it down and its copy on", inp.id);
                hush = Some(Hush::new(inp.pid));
            }
            Act::Recheck => audio::reapply(),
            Act::Fail(e) => {
                count_fail(inp.pid, e);
                return p.fail(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = 480;

    fn tone(level: f32) -> Vec<f32> {
        (0..N * CH).map(|i| level * (std::f32::consts::TAU * 1000.0 * (i / CH) as f32 / RATE as f32).sin()).collect()
    }

    fn peak(b: &[f32]) -> f32 {
        b.iter().fold(0f32, |m, v| m.max(v.abs()))
    }

    /// A gate past the start, the program at `before` until it was turned down.
    fn opened(before: f32) -> Gate {
        let mut g = Gate::new(HEAR);
        while g.pass(&mut tone(before), None) != Act::Hush {}
        g.pass(&mut tone(before), Some(SETTLE));
        g
    }

    #[test]
    fn nothing_is_heard_until_the_program_whispers() {
        let mut g = Gate::new(HEAR);
        for _ in 0..1000 {
            assert_eq!(g.pass(&mut vec![0.0; N * CH], None), Act::None, "a silent program is left alone");
        }
        let mut packets = 0;
        loop {
            let mut b = tone(0.5);
            let a = g.pass(&mut b, None);
            packets += 1;
            assert_eq!(peak(&b), 0.0);
            if a == Act::Hush {
                break;
            }
        }
        assert_eq!(packets, HEAR / N);
        let mut b = tone(0.5);
        assert_eq!((g.pass(&mut b, Some(Duration::from_millis(50))), peak(&b)), (Act::None, 0.0));
        g.pass(&mut b, Some(SETTLE));
        // faded in, then as loud as it was
        let mut b = tone(0.5 * WHISPER);
        g.pass(&mut b, Some(SETTLE));
        assert!(b[2].abs() < 0.01);
        let mut b = tone(0.5 * WHISPER);
        g.pass(&mut b, Some(SETTLE));
        assert!((peak(&b) - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_part_at_full_volume_is_never_amplified() {
        let mut g = opened(0.5);
        g.pass(&mut tone(0.5 * WHISPER), Some(SETTLE));
        let mut b = tone(0.3);
        assert_eq!((g.pass(&mut b, Some(SETTLE)), peak(&b)), (Act::Recheck, 0.0));
        // silence for a while, then the copy is back
        for _ in 0..HOLD / N {
            let mut b = tone(0.5 * WHISPER);
            assert_eq!((g.pass(&mut b, Some(SETTLE)), peak(&b)), (Act::None, 0.0));
        }
        g.pass(&mut tone(0.5 * WHISPER), Some(SETTLE));
        let mut b = tone(0.5 * WHISPER);
        g.pass(&mut b, Some(SETTLE));
        assert!(peak(&b) > 0.49);
        // quiet sound of a program that does not whisper any more: silence too
        let mut b = tone(0.5 * WHISPER);
        assert_eq!((g.pass(&mut b, None), peak(&b)), (Act::Recheck, 0.0));
        // it stays loud: given up
        let fail = (0..RATE * 3 / N).map(|_| g.pass(&mut tone(0.3), Some(SETTLE))).find(|a| matches!(a, Act::Fail(_)));
        assert!(fail.is_some());
        let mut b = vec![f32::NAN; N * CH];
        opened(0.5).pass(&mut b, Some(SETTLE));
        assert!(b.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn the_copy_gets_louder_than_the_program_was_only_step_by_step() {
        let mut g = opened(0.1);
        g.pass(&mut tone(0.1 * WHISPER), Some(SETTLE));
        let mut heard = |level: f32| {
            let mut b = tone(level * WHISPER);
            assert_eq!(g.pass(&mut b, Some(SETTLE)), Act::None);
            peak(&b)
        };
        assert!((heard(0.105) - 0.105).abs() < 0.001, "a little louder: as it is");
        assert!(heard(1.0) < 0.12, "ten times louder at once is not trusted");
        assert!((0..30).map(|_| heard(1.0)).last().unwrap() > 0.99, "music that got loud is, within 0.3 s");
    }

    #[test]
    fn a_copy_scaled_another_way_is_noticed() {
        let run = |level: f32| {
            let mut g = opened(0.5);
            (0..CHECK / N + 2).map(|_| g.pass(&mut tone(level), Some(SETTLE))).any(|a| matches!(a, Act::Fail(_)))
        };
        assert!(!run(0.5 * WHISPER));
        assert!(!run(0.05 * WHISPER), "a quieter part of the music");
        assert!(run(0.5 * WHISPER * WHISPER), "scaled twice");
    }

    #[test]
    fn a_program_never_turned_down_fails() {
        let mut g = Gate::new(HEAR);
        while g.pass(&mut tone(0.5), None) != Act::Hush {}
        assert!((0..RATE * 3 / N).map(|_| g.pass(&mut tone(0.5), None)).any(|a| matches!(a, Act::Fail(_))));
    }

    #[test]
    fn a_copy_that_fell_silent_is_noticed() {
        let (mut s, t0) = (Silence::default(), Instant::now());
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert!(!s.too_long(true, false, at(0)));
        assert!(!s.too_long(true, false, at(1400)));
        assert!(s.too_long(true, false, at(1500)));
        assert!(!s.too_long(true, true, at(1600)), "heard again");
        assert!(!s.too_long(true, false, at(3000)));
        assert!(!s.too_long(false, false, at(4600)), "the program is silent itself");
    }

    #[test]
    fn a_stuck_thread_does_not_keep_its_program_down() {
        let h = Hush::new(4_000_000_001);
        let mine = |v: Vec<(u64, u32)>| v.into_iter().any(|(a, pid)| a == h.0 && pid == 4_000_000_001);
        assert!(mine(live()));
        std::thread::sleep(Duration::from_millis(STUCK_MS + 100));
        assert!(!mine(live()));
        h.1.store(now_ms(), Ordering::Relaxed);
        assert!(mine(live()));
    }

    #[test]
    fn left_alone_after_failures() {
        forget_fails();
        for i in 1..=GIVE_UP {
            assert!(gave_up(7).is_none());
            count_fail(7, &format!("e{i}"));
        }
        assert_eq!(gave_up(7).as_deref(), Some("e3"));
        assert!(gave_up(8).is_none());
        forget_fails();
        assert!(gave_up(7).is_none());
    }
}
