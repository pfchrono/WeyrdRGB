//! An app's sound in the microphone: the ring it travels through and the mixing into the voice. Used by the app
//! (processing through a virtual cable) and by the module in the audio engine, which maps the ring from a file
//! (apo/src/shared.rs APP). The idea and the numbers of the mix are after OpenChatMix by Swiftlyx (MIT).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Frames per second in the ring (mono, f32).
pub const RATE: u32 = 48000;
const LEN: usize = 16384;
const MAGIC: u32 = 0x5050_4157; // "WAPP"
const VERSION: u32 = 1;
/// Frames kept waiting: Windows hands an app's sound over in steps of 10 ms, not quite in time.
const TARGET: i32 = 1920;

/// One writer (the app), any readers. Every bit pattern is valid: what is in it only becomes sound, clamped.
#[repr(C)]
pub struct Ring {
    magic: AtomicU32,
    version: AtomicU32,
    /// the microphone it is for (shared::key_of its GUID); 0 — none
    pub key: AtomicU64,
    /// loudness for the others, f32 bits, 0..2
    pub level: AtomicU32,
    /// 1 — quieter while the microphone hears speech
    pub duck: AtomicU32,
    /// frames written so far, wrapping
    written: AtomicU32,
    _pad: AtomicU32,
    data: [AtomicU32; LEN],
}

#[allow(dead_code)] // each side uses its part
impl Ring {
    /// The start of a new file of size_of::<Ring>() bytes; the rest is zero.
    pub fn head() -> [u8; 8] {
        let mut b = [0; 8];
        b[..4].copy_from_slice(&MAGIC.to_le_bytes());
        b[4..].copy_from_slice(&VERSION.to_le_bytes());
        b
    }

    pub fn ours(&self) -> bool {
        self.magic.load(Ordering::Acquire) == MAGIC && self.version.load(Ordering::Acquire) == VERSION
    }

    pub fn boxed() -> Box<Ring> {
        // SAFETY: all-zero bytes are a valid Ring (atomics only)
        unsafe { Box::<Ring>::new_zeroed().assume_init() }
    }

    pub fn push(&self, mono: impl Iterator<Item = f32>) {
        let mut w = self.written.load(Ordering::Relaxed);
        for v in mono {
            self.data[w as usize % LEN].store(v.to_bits(), Ordering::Relaxed);
            w = w.wrapping_add(1);
        }
        self.written.store(w, Ordering::Release);
    }

    /// Nothing of the app's sound stays behind.
    pub fn clear(&self) {
        self.key.store(0, Ordering::Release);
        self.level.store(0, Ordering::Release);
        self.data.iter().for_each(|d| d.store(0, Ordering::Relaxed));
    }

    /// The last n frames written.
    #[cfg(test)]
    pub fn recent(&self, n: u32) -> Vec<f32> {
        let end = self.written.load(Ordering::Acquire);
        (0..n).map(|i| self.at(end.wrapping_sub(n - i))).collect()
    }

    fn at(&self, i: u32) -> f32 {
        let v = f32::from_bits(self.data[i as usize % LEN].load(Ordering::Relaxed));
        if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
    }
}

/// Mixes the ring into the blocks of one microphone, on its audio thread: no locks, no memory.
pub struct Mixer {
    rate: f32,
    /// frames of the ring per frame of the microphone, without the drift
    step: f64,
    /// the next frame to read and the part of it already passed
    pos: u32,
    frac: f64,
    on: bool,
    /// frames waiting, smoothed: the two clocks drift apart, the reading speed follows
    fill: f64,
    /// the last sample, fading out when the sound stops
    tail: f32,
    gain: f32,
    duck: f32,
    /// frames the app stays quieter after the last speech
    hold: usize,
    limit: f32,
}

impl Mixer {
    /// The app under speech, and how loud speech is (rms).
    const DUCKED: f32 = 0.3;
    const SPEECH: f32 = 0.01;
    const CEIL: f32 = 0.98;

    pub fn new(rate: f64) -> Mixer {
        let rate = rate.max(8000.0);
        Mixer { rate: rate as f32, step: RATE as f64 / rate, pos: 0, frac: 0.0, on: false, fill: TARGET as f64, tail: 0.0, gain: 0.0, duck: 1.0, hold: 0, limit: 1.0 }
    }

    /// buf — interleaved, the voice after its processing.
    pub fn add(&mut self, ring: &Ring, buf: &mut [f32], ch: usize) {
        let n = buf.len() / ch.max(1);
        if ch == 0 || n == 0 {
            return;
        }
        let end = ring.written.load(Ordering::Acquire);
        let mut wait = end.wrapping_sub(self.pos) as i32;
        // the first look, a long pause, or a new ring: from the target on
        if !(0..TARGET * 4).contains(&wait) {
            (self.pos, self.frac, self.fill) = (end.wrapping_sub(TARGET as u32), 0.0, TARGET as f64);
            wait = TARGET;
            // what waited there may be old: the sound starts when more comes
            if !self.on {
                self.pos = end;
                wait = 0;
            }
        }
        if !self.on && wait >= TARGET {
            (self.on, self.fill, self.gain) = (true, wait as f64, 0.0);
        }
        if !self.on && self.tail.abs() < 1e-5 && self.limit > 0.999 {
            return;
        }
        let level = f32::from_bits(ring.level.load(Ordering::Relaxed));
        let level = if level.is_finite() { level.clamp(0.0, 2.0) } else { 0.0 };
        let rms = (buf.iter().map(|v| v * v).sum::<f32>() / buf.len() as f32).sqrt();
        if rms > Self::SPEECH {
            self.hold = (self.rate * 0.6) as usize;
        } else {
            self.hold = self.hold.saturating_sub(n);
        }
        let duck = if ring.duck.load(Ordering::Relaxed) != 0 && self.hold > 0 { Self::DUCKED } else { 1.0 };
        self.fill += (wait as f64 - self.fill) * 0.02;
        let step = self.step * (1.0 + ((self.fill / TARGET as f64 - 1.0) * 0.01).clamp(-0.005, 0.005));
        // one-pole steps for the level (10 ms), quieter and louder again (50 and 300 ms), the limit let go (100 ms)
        let pole = |s: f32| 1.0 - (-1.0 / (self.rate * s)).exp();
        let (kg, kd, kl) = (pole(0.01), pole(if duck < self.duck { 0.05 } else { 0.3 }), pole(0.1));
        for f in buf.chunks_exact_mut(ch) {
            if self.on && (end.wrapping_sub(self.pos) as i32) < 4 {
                self.on = false;
            }
            if self.on {
                let p = |i: u32| ring.at(self.pos.wrapping_add(i));
                self.tail = catmull(p(0), p(1), p(2), p(3), self.frac as f32);
                self.frac += step;
                let whole = self.frac as u32;
                self.pos = self.pos.wrapping_add(whole);
                self.frac -= whole as f64;
            } else {
                self.tail *= 0.98;
            }
            self.gain += (level - self.gain) * kg;
            self.duck += (duck - self.duck) * kd;
            let x = self.tail * self.gain * self.duck;
            let peak = f.iter().fold(0f32, |m, v| m.max((v + x).abs()));
            self.limit += (1.0 - self.limit) * kl;
            if peak * self.limit > Self::CEIL {
                self.limit = Self::CEIL / peak;
            }
            f.iter_mut().for_each(|v| *v = (*v + x) * self.limit);
        }
    }
}

fn catmull(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    p1 + 0.5 * t * (p2 - p0 + t * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3 + t * (3.0 * (p1 - p2) + p3 - p0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `secs` of the app's 1 kHz tone (amplitude 0.5) through the ring into a microphone at `rate` that hears
    /// `voice`; the writer's clock runs `drift` times as fast.
    fn run(rate: f64, ch: usize, drift: f64, secs: usize, voice: impl Fn(usize) -> f32, set: impl Fn(&Ring, usize)) -> Vec<f32> {
        let (ring, mut m) = (Ring::boxed(), Mixer::new(rate));
        ring.level.store(1f32.to_bits(), Ordering::Relaxed);
        let (mut out, mut wrote, mut i) = (Vec::new(), 0usize, 0usize);
        let block = rate as usize / 100;
        for b in 0..secs * 100 {
            set(&ring, b);
            let due = ((b + 1) as f64 * 480.0 * drift) as usize;
            ring.push((wrote..due).map(|k| (k as f32 * std::f32::consts::TAU / 48.0).sin() * 0.5));
            wrote = due;
            let mut buf: Vec<f32> = (0..block).flat_map(|k| std::iter::repeat_n(voice(i + k), ch)).collect();
            i += block;
            m.add(&ring, &mut buf, ch);
            out.extend(buf.iter().step_by(ch));
        }
        out
    }
    fn peak(b: &[f32]) -> f32 {
        b.iter().fold(0f32, |m, v| m.max(v.abs()))
    }

    #[test]
    fn the_app_is_heard_at_any_rate_without_gaps() {
        for (rate, ch, drift) in [(48000.0, 1, 1.0), (44100.0, 2, 1.0), (16000.0, 1, 1.0), (48000.0, 2, 1.0005), (48000.0, 2, 0.9995)] {
            let out = run(rate, ch, drift, 20, |_| 0.0, |_, _| {});
            let late = &out[rate as usize..];
            for part in late.chunks(rate as usize / 50) {
                assert!((peak(part) - 0.5).abs() < 0.03, "{rate} {ch} {drift}: {}", peak(part));
            }
            // no jumps: a 1 kHz tone moves by at most this much per frame
            let most = 0.5 * std::f32::consts::TAU * 1000.0 / rate as f32 * 1.1;
            assert!(late.windows(2).all(|w| (w[1] - w[0]).abs() < most), "{rate} {drift}");
        }
    }

    #[test]
    fn the_voice_stays_as_it_is_without_the_app() {
        let (ring, mut m) = (Ring::boxed(), Mixer::new(48000.0));
        for n in [480, 441, 1, 0] {
            let mut b = vec![0.7; n];
            m.add(&ring, &mut b, 1);
            assert!(b.iter().all(|v| *v == 0.7));
        }
    }

    #[test]
    fn it_ducks_mutes_and_never_clips() {
        // speech in the middle second
        let speech = |i: usize| if (48000..96000).contains(&i) { 0.02 } else { 0.0 };
        let out = run(48000.0, 1, 1.0, 4, speech, |r, _| r.duck.store(1, Ordering::Relaxed));
        assert!(peak(&out[80000..90000]) < 0.2 && peak(&out[180000..]) > 0.45);
        let out = run(48000.0, 1, 1.0, 2, |_| 0.0, |r, b| r.level.store(if b < 100 { 1f32 } else { 0.0 }.to_bits(), Ordering::Relaxed));
        assert!(peak(&out[60000..]) < 1e-3, "level 0: silence");
        let out = run(48000.0, 1, 1.0, 2, |_| 0.9, |r, _| r.level.store(2f32.to_bits(), Ordering::Relaxed));
        assert!(peak(&out) <= 0.9801);
        let out = run(48000.0, 1, 1.0, 1, |_| 0.0, |r, _| r.level.store(f32::NAN.to_bits(), Ordering::Relaxed));
        assert!(out.iter().all(|v| *v == 0.0));
    }

    /// The app stops: its sound fades, the voice goes on; it plays again: no old sound.
    #[test]
    fn a_stop_and_a_new_start() {
        let (ring, mut m) = (Ring::boxed(), Mixer::new(48000.0));
        ring.level.store(1f32.to_bits(), Ordering::Relaxed);
        let go = |push: Option<f32>, m: &mut Mixer| {
            if let Some(v) = push {
                ring.push(std::iter::repeat_n(v, 480));
            }
            let mut b = [0f32; 480];
            m.add(&ring, &mut b, 1);
            b[479]
        };
        let up: Vec<f32> = (0..30).map(|_| go(Some(0.4), &mut m)).collect();
        assert!((up[29] - 0.4).abs() < 0.01);
        let down: Vec<f32> = (0..30).map(|_| go(None, &mut m)).collect();
        assert_eq!(down[29], 0.0);
        let again: Vec<f32> = (0..30).map(|_| go(Some(-0.3), &mut m)).collect();
        assert!(again.iter().all(|v| *v <= 1e-3), "nothing of the old sound: {again:?}");
        assert!((again[29] + 0.3).abs() < 0.01);
    }

    #[test]
    fn the_layout_is_fixed() {
        assert_eq!(std::mem::size_of::<Ring>(), 32 + LEN * 4);
        let r = Ring::boxed();
        assert!(!r.ours());
        r.magic.store(MAGIC, Ordering::Relaxed);
        r.version.store(VERSION, Ordering::Relaxed);
        assert!(r.ours());
        assert_eq!(Ring::head()[..4], MAGIC.to_le_bytes());
    }
}
