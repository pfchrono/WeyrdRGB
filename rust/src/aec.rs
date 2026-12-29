//! Takes what the PC plays out of the microphone: the timeline the PC's sound travels through and the echo
//! canceller (sonora, a Rust port of WebRTC's AEC3; BSD-3-Clause). Used by the app (processing through a virtual
//! cable) and by the module in the audio engine, which maps the timeline from a file (apo/src/shared.rs FAR).
//!
//! Speakers and microphone have clocks of their own. Both are tied to a third one, QueryPerformanceCounter: frame
//! n of the timeline is what was played at n / 48000 s of that clock. So the echo stays at the same distance for
//! hours, and after a pause it is where it was.

use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{AdaptiveDigital, EchoCanceller, GainController2},
};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const RATE: u32 = 48000;
const LEN: usize = 32768;
const MAGIC: u32 = 0x5241_4657; // "WFAR"
const VERSION: u32 = 1;
/// 10 ms of the timeline.
const FAR_HOP: usize = 480;
/// The microphone's newest frame is compared with what was played this many frames ago. Windows hands the
/// PC's sound out about 9 ms before it is played, so this leaves the app some 14 ms to pass it on.
const LAG: f64 = 240.0;

/// Now on the timeline.
#[allow(dead_code)] // the app also reads the time stamps
pub fn now() -> f64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut c, mut f) = (0, 0);
    // SAFETY: two numbers are written; neither call fails since Windows XP
    unsafe {
        let _ = QueryPerformanceFrequency(&mut f);
        let _ = QueryPerformanceCounter(&mut c);
    }
    let f = f.max(1);
    (c / f) as f64 * RATE as f64 + (c % f) as f64 * RATE as f64 / f as f64
}

/// What the PC plays, mono. One writer (the app), any readers. Every bit pattern is valid.
#[repr(C)]
pub struct Far {
    magic: AtomicU32,
    version: AtomicU32,
    /// the first frame not written yet
    end: AtomicU64,
    data: [AtomicU32; LEN],
}

#[allow(dead_code)] // each side uses its part
impl Far {
    /// The start of a new file of size_of::<Far>() bytes; the rest is zero.
    pub fn head() -> [u8; 8] {
        let mut b = [0; 8];
        b[..4].copy_from_slice(&MAGIC.to_le_bytes());
        b[4..].copy_from_slice(&VERSION.to_le_bytes());
        b
    }

    pub fn ours(&self) -> bool {
        self.magic.load(Ordering::Acquire) == MAGIC && self.version.load(Ordering::Acquire) == VERSION
    }

    pub fn boxed() -> Box<Far> {
        // SAFETY: all-zero bytes are a valid Far (atomics only)
        unsafe { Box::<Far>::new_zeroed().assume_init() }
    }

    /// Nothing of what was played stays behind.
    pub fn clear(&self) {
        self.end.store(0, Ordering::Release);
        self.data.iter().for_each(|d| d.store(0, Ordering::Relaxed));
    }

    #[cfg(test)]
    pub fn end(&self) -> u64 {
        self.end.load(Ordering::Acquire)
    }

    fn put(&self, i: u64, v: f32) {
        self.data[i as usize % LEN].store(v.to_bits(), Ordering::Relaxed);
    }

    /// The frame; silence where nothing was written or it is gone already.
    fn at(&self, i: u64, end: u64) -> f32 {
        if i >= end || end - i > LEN as u64 - RATE as u64 / 10 {
            return 0.0;
        }
        let v = f32::from_bits(self.data[i as usize % LEN].load(Ordering::Relaxed));
        if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
    }
}

/// Follows a clock from time stamps that jitter: quickly at first, then slower and slower.
struct Clock {
    /// where the next frame is on the timeline
    at: f64,
    /// frames of the timeline per frame of the clock
    step: f64,
    nominal: f64,
    seen: u32,
    /// stamps in a row that did not fit
    off: u32,
    floor: f64,
}

impl Clock {
    /// Real clocks are off by some hundred ppm at most.
    const MOST: f64 = 0.002;

    fn new(nominal: f64, floor: f64) -> Clock {
        Clock { at: 0.0, step: nominal, nominal, seen: 0, off: 0, floor }
    }

    /// A stamp for `at`, `n` frames after the last one; true — a jump: the frames before it do not connect.
    fn stamp(&mut self, want: f64, n: usize) -> bool {
        let err = want - self.at;
        // a gap shows at once in stamps that are exact; a thread that is late now and then is no gap
        let far = err.abs() > if self.floor > 0.01 { 240.0 } else { 960.0 };
        self.off = if far { self.off + 1 } else { 0 };
        if self.seen == 0 || self.off > if self.floor > 0.01 { 0 } else { 20 } {
            (self.at, self.seen, self.off) = (want, 1, 0);
            return true;
        }
        let k = (1.0 / (self.seen as f64 + 1.0)).max(self.floor);
        self.seen = self.seen.saturating_add(1);
        let err = err.clamp(-240.0, 240.0);
        self.at += err * k;
        if self.seen > 20 && n > 0 {
            let most = self.nominal * Self::MOST;
            self.step = (self.step + err * k * k / 4.0 / n as f64).clamp(self.nominal - most, self.nominal + most);
        }
        false
    }
}

/// Writes packets of a loopback capture onto the timeline.
#[allow(dead_code)] // used by the app
pub struct Feed {
    clock: Clock,
    /// the next frame to write
    next: u64,
    last: usize,
    /// the three samples before the packet, then the packet
    buf: Vec<f32>,
}

#[allow(dead_code)]
impl Feed {
    /// rate — of the packets
    pub fn new(rate: u32) -> Feed {
        Feed { clock: Clock::new(RATE as f64 / rate.max(1) as f64, 0.02), next: 0, last: 0, buf: vec![0.0; 3] }
    }

    /// `stamp` — when its first frame is played, on the timeline; not finite — Windows does not know.
    pub fn push(&mut self, far: &Far, mono: impl Iterator<Item = f32>, stamp: f64) {
        if !stamp.is_finite() && self.clock.seen == 0 {
            return;
        }
        let stamp = if stamp.is_finite() { stamp } else { self.clock.at };
        if self.clock.stamp(stamp, self.last) {
            self.buf.iter_mut().for_each(|v| *v = 0.0);
            // the pause was silence
            let to = stamp.max(0.0).ceil() as u64;
            // a stamp far back (never on one PC): the timeline starts anew
            if to + (LEN as u64) < self.next {
                self.next = to;
            }
            for i in self.next.max(to.saturating_sub(LEN as u64))..to {
                far.put(i, 0.0);
            }
            self.next = self.next.max(to);
        }
        self.buf.extend(mono);
        let n = self.buf.len() - 3;
        let (t, step) = (self.clock.at, self.clock.step);
        loop {
            let p = (self.next as f64 - t) / step;
            if p + 3.0 > n as f64 {
                break;
            }
            let i = p.floor();
            let v = |k: isize| usize::try_from(i as isize + 3 + k).ok().and_then(|k| self.buf.get(k)).copied().unwrap_or(0.0);
            far.put(self.next, crate::dsp::catmull(v(-1), v(0), v(1), v(2), (p - i) as f32));
            self.next += 1;
        }
        far.end.store(self.next, Ordering::Release);
        self.buf.drain(..n);
        self.clock.at += n as f64 * step;
        self.last = n;
    }
}

/// Calls of any length in, steps of 10 ms inside; mono, the same in every channel after it.
struct Hops {
    hop: usize,
    inp: Vec<f32>,
    out: Vec<f32>,
    started: bool,
}

impl Hops {
    fn new(hop: usize, frames: usize) -> Hops {
        Hops { hop, inp: Vec::with_capacity(frames + hop), out: Vec::with_capacity(frames + 3 * hop), started: false }
    }

    fn reset(&mut self) {
        self.inp.clear();
        self.out.clear();
        self.started = false;
    }

    /// f(step, frames of the input that come after the step)
    fn run(&mut self, buf: &mut [f32], ch: usize, mut f: impl FnMut(&mut [f32], usize)) {
        let n = buf.len() / ch;
        if !std::mem::replace(&mut self.started, true) && !n.is_multiple_of(self.hop) {
            // steps end inside calls: one step of delay, so there is always enough
            self.out.resize(self.hop, 0.0);
        }
        self.inp.extend(buf.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32));
        let mut at = 0;
        while self.inp.len() - at >= self.hop {
            let rest = self.inp.len() - at - self.hop;
            let step = &mut self.inp[at..at + self.hop];
            f(step, rest);
            self.out.extend_from_slice(step);
            at += self.hop;
        }
        self.inp.drain(..at);
        let short = n.saturating_sub(self.out.len());
        for (i, fr) in buf.chunks_exact_mut(ch).enumerate() {
            fr.fill(if i < short { 0.0 } else { self.out[i - short] });
        }
        self.out.drain(..n - short);
    }
}

/// The canceller of one microphone. On the audio thread: no locks, and no memory after the first second.
pub struct Echo {
    apm: AudioProcessing,
    hops: Hops,
    clock: Clock,
    last: usize,
    /// how loud the microphone was before (power, held a moment): what little is left of that was the PC
    pub heard: f32,
    /// steps left in which the PC counts as playing
    played: u32,
}

/// Rates the canceller takes: a step of 10 ms has whole frames.
fn hop_of(fs: u32) -> Option<usize> {
    ((8000..=192_000).contains(&fs) && fs.is_multiple_of(100)).then_some(fs as usize / 100)
}

/// The canceller must never see what is no sound: one broken sample would stay in its filters.
fn clean(x: &mut [f32]) {
    x.iter_mut().for_each(|v| *v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 });
}

/// The power of a step, falling by 10 dB in 100 ms.
fn held(was: f32, x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).max(was * 0.794)
}

impl Echo {
    /// `frames` — the most of one call. None — not at this rate.
    pub fn new(fs: u32, frames: usize) -> Option<Echo> {
        let hop = hop_of(fs)?;
        let config = Config { echo_canceller: Some(EchoCanceller::default()), ..Default::default() };
        let apm = AudioProcessing::builder().config(config).capture_config(StreamConfig::new(fs, 1)).render_config(StreamConfig::new(RATE, 1)).build();
        Some(Echo { apm, hops: Hops::new(hop, frames), clock: Clock::new(RATE as f64 / fs as f64, 0.002), last: 0, heard: 0.0, played: 0 })
    }

    /// A second of silence: all memory is taken. The clock starts anew after it: these times are made up.
    pub fn warm(&mut self, ch: usize) {
        let (mut buf, far) = (vec![0.0; ch * self.hops.hop], Far::boxed());
        for i in 0..100 {
            self.process(&far, &mut buf, ch, i as f64 * FAR_HOP as f64);
        }
        self.reset();
        self.clock = Clock::new(self.clock.nominal, self.clock.floor);
        (self.last, self.heard, self.played) = (0, 0.0, 0);
    }

    /// After a pause: the sound still inside is old. The room is the same, so what was learnt stays.
    pub fn reset(&mut self) {
        self.hops.reset();
        (self.clock.seen, self.clock.off) = (0, 0);
    }

    /// The PC played something within the last 2 s.
    pub fn playing(&self) -> bool {
        self.played > 0
    }

    /// buf — interleaved, its last frame has just come in; `now` — now() at that moment.
    pub fn process(&mut self, far: &Far, buf: &mut [f32], ch: usize, now: f64) {
        let n = buf.len() / ch.max(1);
        if ch == 0 || n == 0 {
            return;
        }
        // clock.at — the first frame of this call
        self.clock.stamp(now - LAG - n as f64 * self.clock.step, self.last);
        self.last = n;
        let end = far.end.load(Ordering::Acquire);
        self.clock.at += n as f64 * self.clock.step;
        let (stop, step, apm, heard, played) = (self.clock.at, self.clock.step, &mut self.apm, &mut self.heard, &mut self.played);
        self.hops.run(buf, ch, |x, rest| {
            let hop = x.len();
            let from = stop - (rest + hop) as f64 * step;
            let each = hop as f64 * step / FAR_HOP as f64;
            let (mut r, mut o) = ([0f32; FAR_HOP], [0f32; FAR_HOP]);
            for (i, v) in r.iter_mut().enumerate() {
                let p = (from + i as f64 * each).max(1.0);
                let k = p as u64;
                *v = crate::dsp::catmull(far.at(k - 1, end), far.at(k, end), far.at(k + 1, end), far.at(k + 2, end), p.fract() as f32);
            }
            clean(&mut r);
            clean(x);
            *heard = held(*heard, x);
            *played = if held(0.0, &r) > 1e-8 { 200 } else { played.saturating_sub(1) };
            let mut y = [0f32; 1920];
            let y = &mut y[..hop];
            if apm.process_render_f32(&[&r], &mut [&mut o]).is_ok() && apm.process_capture_f32(&[x], &mut [y]).is_ok() {
                clean(y);
                x.copy_from_slice(y);
            }
        });
    }
}

/// Brings a voice the canceller left quiet back up (WebRTC's automatic gain with its limiter): it listens for
/// speech, so pauses are not raised. Neither are the remains of the PC: where nearly all of what the microphone
/// heard is gone, it was not a voice. While the PC is silent nothing was taken out, and nothing is raised.
pub struct Volume {
    apm: AudioProcessing,
    hops: Hops,
    left: f32,
    /// how much of the raised sound is in the result, 0..1
    share: f32,
    /// the end of the last step: at rates WebRTC converts, the raised sound comes this much later
    dry: Vec<f32>,
}

impl Volume {
    /// The most it raises a voice by, dB.
    const MOST: f32 = 12.0;

    pub fn new(fs: u32, frames: usize) -> Option<Volume> {
        let hop = hop_of(fs)?;
        let up = AdaptiveDigital { max_gain_db: Self::MOST, initial_gain_db: 6.0, ..Default::default() };
        let config = Config { gain_controller2: Some(GainController2 { adaptive_digital: Some(up), ..Default::default() }), ..Default::default() };
        let s = StreamConfig::new(fs, 1);
        let make = || AudioProcessing::builder().config(config.clone()).capture_config(s).render_config(s).build();
        // a click tells how late
        let (mut probe, mut top, mut late) = (make(), 0.0, 0);
        for step in 0..4 {
            let (mut x, mut y) = ([0f32; 1920], [0f32; 1920]);
            x[0] = if step == 1 { 0.1 } else { 0.0 };
            if probe.process_capture_f32(&[&x[..hop]], &mut [&mut y[..hop]]).is_err() {
                return None;
            }
            for (i, v) in y[..hop].iter().enumerate().filter(|_| step > 0) {
                if v.abs() > top {
                    (top, late) = (v.abs(), (step - 1) * hop + i);
                }
            }
        }
        Some(Volume { apm: make(), hops: Hops::new(hop, frames), left: 0.0, share: 0.0, dry: vec![0.0; late.min(hop)] })
    }

    pub fn reset(&mut self) {
        self.hops.reset();
        self.dry.fill(0.0);
    }

    /// Whether it is a voice, by the power left: from 1 % down to 0.25 % less and less.
    fn trust(left: f32, heard: f32) -> f32 {
        let heard = if heard.is_finite() { heard.clamp(0.0, 1.0) } else { 0.0 };
        let db = 10.0 * ((left + 1e-12) / (heard + 1e-12)).log10();
        ((db + 26.0) / 6.0).clamp(0.0, 1.0)
    }

    /// heard — Echo::heard, playing — Echo::playing()
    pub fn process(&mut self, buf: &mut [f32], ch: usize, heard: f32, playing: bool) {
        if ch == 0 {
            return;
        }
        let (apm, left, share, dry) = (&mut self.apm, &mut self.left, &mut self.share, &mut self.dry);
        self.hops.run(buf, ch, |x, _| {
            clean(x);
            *left = held(*left, x);
            let (from, to) = (*share, if playing { Self::trust(*left, heard) } else { 0.0 });
            // a voice is there at once, all else fades
            *share = if to > from { from + (to - from) * 0.5 } else { from + (to - from) * if playing { 0.15 } else { 0.03 } };
            let by = (*share - from) / x.len() as f32;
            let mut y = [0f32; 1920];
            let y = &mut y[..x.len()];
            if apm.process_capture_f32(&[x], &mut [y]).is_ok() {
                clean(y);
                // the sound itself as late as the raised one: what is held back comes first
                let late = dry.len();
                x.rotate_right(late);
                x[..late].swap_with_slice(dry);
                x.iter_mut().zip(y).enumerate().for_each(|(i, (x, y))| *x += (*y - *x) * (from + by * (i + 1) as f32));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rand(u32);
    impl Rand {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    /// Something like music: noise without its top, louder and quieter.
    fn song(secs: usize) -> Vec<f32> {
        let (mut r, mut y) = (Rand(9), 0f32);
        (0..secs * 48000).map(|i| {
            y += (r.next() - y) * 0.3;
            y * (0.35 + 0.3 * (i as f32 / 9000.0).sin())
        }).collect()
    }

    fn at(x: &[f32], p: f64) -> f32 {
        let v = |k: i64| usize::try_from(k).ok().and_then(|k| x.get(k)).copied().unwrap_or(0.0);
        let k = p.floor() as i64;
        crate::dsp::catmull(v(k - 1), v(k), v(k + 1), v(k + 2), (p - k as f64) as f32)
    }

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32
    }

    const T0: f64 = 7_654_321_000.25;

    struct Scene {
        fs: u32,
        ch: usize,
        /// frames per call of the microphone
        n: usize,
        /// clocks of the speakers and of the microphone, ppm
        spk: f64,
        mic: f64,
        /// the PC pauses in this second
        pause: Option<usize>,
    }

    /// The song on the speakers, its echo (120 ms later) in a microphone: (before, after) the canceller.
    fn play(s: &Scene, secs: usize) -> (Vec<f32>, Vec<f32>) {
        let x = song(secs + 1);
        let (far, mut feed, mut r) = (Far::boxed(), Feed::new(48000), Rand(5));
        let mut e = Echo::new(s.fs, s.n).unwrap();
        let (ps, pm) = (1.0 + s.spk * 1e-6, (1.0 + s.mic * 1e-6) * 48000.0 / s.fs as f64);
        let paused = |k: usize| s.pause == Some(k / 48000);
        e.warm(s.ch);
        assert_eq!(e.clock.step, 48000.0 / s.fs as f64);
        let (mut sent, mut heard) = (0usize, 0usize);
        let (mut before, mut after) = (Vec::new(), Vec::new());
        while heard as f64 * pm < (secs * 48000) as f64 {
            heard += s.n;
            // the call comes up to 3 ms late
            let now = heard as f64 * pm + 150.0 * (r.next() as f64).abs();
            while (sent * 480) as f64 * ps < now + 432.0 - 480.0 {
                let from = sent * 480;
                if !paused(from) {
                    feed.push(&far, x[from.min(x.len())..(from + 480).min(x.len())].iter().copied(), T0 + from as f64 * ps + r.next() as f64);
                }
                sent += 1;
            }
            let mut buf = Vec::with_capacity(s.n * s.ch);
            for i in heard - s.n..heard {
                let t = i as f64 * pm - 5760.0;
                let v = |back: f64| { let p = (t - back) / ps; if p > 0.0 && paused(p as usize) { 0.0 } else { at(&x, p) } };
                let m = v(0.0) * 0.4 + v(130.0) * 0.2 - v(611.0) * 0.1;
                buf.extend(std::iter::repeat_n(m, s.ch));
            }
            before.extend(buf.iter().step_by(s.ch));
            e.process(&far, &mut buf, s.ch, T0 + now);
            assert!(buf.chunks_exact(s.ch).all(|f| f.iter().all(|v| *v == f[0])));
            after.extend(buf.iter().step_by(s.ch));
        }
        (before, after)
    }

    /// The PC's sound goes at any rate and call length, with clocks apart, and stays away after a pause.
    #[test]
    fn what_the_pc_plays_goes() {
        let s = |fs, ch, n, spk, mic, pause| Scene { fs, ch, n, spk, mic, pause };
        let scenes = [s(48000, 1, 480, 0.0, 0.0, None), s(48000, 2, 480, 150.0, -150.0, None), s(48000, 1, 480, 0.0, 0.0, Some(5)), s(44100, 2, 441, 60.0, 0.0, None), s(16000, 1, 160, 0.0, 80.0, None), s(48000, 1, 333, 0.0, 0.0, None), s(48000, 1, 1056, -100.0, 0.0, None), s(96000, 1, 960, 0.0, 0.0, None)];
        std::thread::scope(|t| {
            for (i, s) in scenes.iter().enumerate() {
                t.spawn(move || {
                    let (b, a) = play(s, 9);
                    let fs = s.fs as usize;
                    let db = |at: std::ops::Range<usize>| 10.0 * (power(&b[at.clone()]) / power(&a[at]).max(1e-12)).log10();
                    let late = db(7 * fs..9 * fs);
                    println!("{i}: {:.1} dB in the 2nd second, {late:.1} dB late", db(fs..2 * fs));
                    assert!(late > 20.0, "{i}: only {late:.1} dB");
                });
            }
        });
    }

    /// Clocks 200 ppm apart for ten minutes: every minute as good as the first.
    #[test]
    #[ignore]
    fn it_stays_for_long() {
        let (b, a) = play(&Scene { fs: 48000, ch: 1, n: 480, spk: 120.0, mic: -80.0, pause: None }, 600);
        for m in 0..10 {
            let at = (m * 60 + 5) * 48000..(m + 1) * 60 * 48000 - 4800;
            let db = 10.0 * (power(&b[at.clone()]) / power(&a[at]).max(1e-12)).log10();
            println!("minute {}: {db:.1} dB", m + 1);
            assert!(db > 25.0);
        }
    }

    /// Packets land where their stamps say, clocks apart or not; a pause is silence.
    #[test]
    fn the_timeline_is_exact() {
        for (rate, ppm) in [(48000, 0.0), (48000, 300.0), (48000, -300.0), (44100, 50.0), (96000, 0.0), (192000, -50.0)] {
            let (far, mut feed, mut r) = (Far::boxed(), Feed::new(rate), Rand(3));
            let (ps, n) = ((1.0 + ppm * 1e-6) * 48000.0 / rate as f64, rate as usize / 100);
            let wave = |t: f64| (t * std::f64::consts::TAU / 48.0).sin() as f32 * 0.5;
            let mut worst = 0f32;
            for p in 0..1500usize {
                if (700..800).contains(&p) {
                    continue;
                }
                let from = (p * n) as f64 * ps;
                feed.push(&far, (0..n).map(|i| wave(from + i as f64 * ps)), T0 + from + r.next() as f64 * 0.5);
                let end = far.end.load(Ordering::Acquire);
                if p == 800 {
                    assert!((2000..20000).all(|k| far.at(end - k, end) == 0.0));
                }
                if p > 600 && !(700..810).contains(&p) {
                    worst = (1..400).fold(worst, |w, k| w.max((far.at(end - k, end) - wave((end - k) as f64 - T0)).abs()));
                }
            }
            assert!(worst < 0.02, "{rate} {ppm}: {worst}");
        }
    }

    /// Without the PC a voice passes, as loud as it was.
    #[test]
    fn a_voice_alone_stays() {
        let (far, mut e) = (Far::boxed(), Echo::new(48000, 480).unwrap());
        let x = song(4);
        let (mut y, mut t) = (x.clone(), 0.0);
        for b in y.chunks_exact_mut(480) {
            t += 480.0;
            e.process(&far, b, 1, T0 + t);
        }
        let db = 10.0 * (power(&y[96000..]) / power(&x[96000..])).log10();
        assert!(db.abs() < 1.0, "{db:.1} dB");
    }

    /// Anything a broken driver or a foreign file may bring: no panic (it would end Windows' audio engine),
    /// and only sound comes out.
    #[test]
    fn nonsense_is_harmless() {
        let far = Far::boxed();
        let mut r = Rand(77);
        for d in far.data.iter() {
            d.store((r.next().to_bits()).rotate_left(7), Ordering::Relaxed);
        }
        let bad = [f32::NAN, f32::INFINITY, -f32::INFINITY, f32::MAX, 1e-42, 0.0, -1.0];
        for fs in [8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 192000, 384000, 0] {
            let (Some(mut e), Some(mut v)) = (Echo::new(fs, 4096), Volume::new(fs, 4096)) else {
                assert!(![16000, 32000, 44100, 48000, 96000].contains(&fs), "{fs}");
                continue;
            };
            for i in 0..400usize {
                far.end.store([0, u64::MAX, T0 as u64, T0 as u64 + 20000, 1][i % 5], Ordering::Relaxed);
                let n = [0, 1, 480, 7, 4096, 441, 160][i % 7];
                let mut b: Vec<f32> = (0..n * 2).map(|k| if i % 3 == 0 { bad[k % 7] } else { r.next() * 3.0 }).collect();
                let now = [T0, f64::NAN, -5.0, 1e18, T0 + 1e5][i / 16 % 5];
                e.process(&far, &mut b, 2, now);
                v.process(&mut b, 2, bad[i % 7], i % 4 != 0);
                assert!(b.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "{fs} {i}");
                if i % 90 == 0 {
                    e.reset();
                    v.reset();
                }
            }
        }
    }

    /// A quiet voice comes up, what is left of the PC does not.
    #[test]
    fn only_the_voice_is_raised() {
        let mut v = Volume::new(48000, 480).unwrap();
        // hums with the rhythm of speech
        let hum = |i: usize, a: f32| (1..12).map(|k| (i as f32 * k as f32 * std::f32::consts::TAU * 130.0 / 48000.0).sin() / k as f32).sum::<f32>() * a * ((i as f32 / 5000.0).sin().max(0.0));
        let mut run = |a: f32, heard: f32, playing: bool| {
            let mut b: Vec<f32> = (0..48000 * 4).map(|i| hum(i, a)).collect();
            let was = power(&b[96000..]);
            b.chunks_exact_mut(480).for_each(|b| v.process(b, 1, heard, playing));
            10.0 * (power(&b[96000..]) / was).log10()
        };
        let voice = run(0.03, 0.0005, true);
        assert!((3.0..12.5).contains(&voice), "{voice:.1} dB");
        let rest = run(0.003, 0.03, true);
        assert!(rest < 1.0, "{rest:.1} dB");
        let silent = run(0.03, 0.0005, false);
        assert!(silent.abs() < 0.3, "the PC silent: {silent:.1} dB");
    }

    /// The raised sound is blended with the one before: they must not be apart in time.
    #[test]
    fn both_come_at_the_same_time() {
        for fs in [16000usize, 24000, 44100, 48000, 88200, 96000, 192000] {
            let hop = fs / 100;
            let run = |playing: bool| {
                let mut v = Volume::new(fs as u32, hop).unwrap();
                let mut b = vec![0f32; hop * 20];
                b[hop * 10 + 77] = 0.3;
                b.chunks_exact_mut(hop).for_each(|b| v.process(b, 1, 0.0, playing));
                (0..b.len()).max_by(|x, y| b[*x].abs().total_cmp(&b[*y].abs())).unwrap()
            };
            let (raised, plain) = (run(true), run(false));
            assert!(raised.abs_diff(plain) <= 1 && plain - (hop * 10 + 77) < fs / 500, "{fs}: {raised} {plain}");
        }
    }

    #[test]
    fn the_layout_is_fixed() {
        assert_eq!(std::mem::size_of::<Far>(), 16 + LEN * 4);
        let f = Far::boxed();
        assert!(!f.ours());
        f.magic.store(MAGIC, Ordering::Relaxed);
        f.version.store(VERSION, Ordering::Relaxed);
        assert!(f.ours() && Far::head()[..4] == MAGIC.to_le_bytes());
        assert!((now() - now()).abs() < 48000.0 && now() > 0.0);
    }
}
