//! Voices a noise remover took for noise, brought back. After voice_analysis.h, voice_keeper.h, whisper_keeper.cpp
//! and the LevelMatcher of https://github.com/Swiftlyx/OpenChatMix by Swiftlyx (MIT, THIRD_PARTY.md).
//!
//! For the audio thread: after the start nothing here allocates or locks. Frames of 10 ms at 48 kHz within ±1; what
//! tells voices from other sounds is looked for in the band up to 3.5 kHz, at 8 kHz.

use std::sync::LazyLock;

use crate::rnnoise::{FRAME, State};

const STEP: usize = 6;
const LOW: usize = FRAME / STEP;
/// 30 ms around the frame
const WINDOW: usize = 240;
/// 2 kHz: finds beeps, whose lower multiples would pass for a voice
const MIN_LAG: usize = 4;
/// 800 Hz
const MIN_VOICE_LAG: usize = 10;
/// 70 Hz
const MAX_LAG: usize = 114;
const TAPS: usize = 48;
/// 60 Hz at 48 and at 8 kHz
const RUMBLE: f32 = 0.9922;
const LOW_RUMBLE: f32 = 0.955;

/// One pole of a filter that takes out what lies below voices.
#[derive(Clone, Copy, Default)]
struct HighPass {
    x: f32,
    y: f32,
}

impl HighPass {
    fn run(&mut self, x: f32, k: f32) -> f32 {
        self.y = k * (self.y + x - self.x);
        self.x = x;
        self.y
    }
}

fn high_pass(f: &mut [HighPass; 2], x: f32, k: f32) -> f32 {
    let y = f[0].run(x, k);
    f[1].run(y, k)
}

static LOW_TAPS: LazyLock<[f32; TAPS]> = LazyLock::new(|| {
    use std::f32::consts::PI;
    let mut taps: [f32; TAPS] = std::array::from_fn(|i| {
        let x = i as f32 - (TAPS - 1) as f32 / 2.0;
        (2.0 * PI * 3500.0 / 48000.0 * x).sin() / x * (0.5 - 0.5 * (2.0 * PI * (i as f32 + 0.5) / TAPS as f32).cos())
    });
    let sum: f32 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t /= sum);
    taps
});

/// The band up to 3.5 kHz without rumble, at 8 kHz.
struct LowBand {
    tail: [f32; TAPS],
    high: [HighPass; 2],
}

impl LowBand {
    fn new() -> Self {
        LazyLock::force(&LOW_TAPS); // not first on the audio thread
        LowBand { tail: [0.0; TAPS], high: Default::default() }
    }

    fn run(&mut self, x: &[f32; FRAME]) -> [f32; LOW] {
        let mut line = [0f32; TAPS + FRAME];
        line[..TAPS].copy_from_slice(&self.tail);
        line[TAPS..].copy_from_slice(x);
        self.tail.copy_from_slice(&line[FRAME..]);
        std::array::from_fn(|i| {
            let sum: f32 = line[(i + 1) * STEP..].iter().zip(LOW_TAPS.iter()).map(|(a, b)| a * b).sum();
            high_pass(&mut self.high, sum, LOW_RUMBLE)
        })
    }
}

/// dB
fn level(x: &[f32]) -> f32 {
    10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-14).log10()
}

/// Drops the oldest samples and puts `new` at the end.
fn shift(line: &mut [f32], new: &[f32]) {
    line.copy_within(new.len().., 0);
    let at = line.len() - new.len();
    line[at..].copy_from_slice(new);
}

/// How closely the window around the frame at `at` repeats itself after each lag, up to 1.
fn repetition(line: &[f32], at: usize) -> [f32; MAX_LAG + 2] {
    let from = at + LOW / 2 - WINDOW / 2;
    let now = &line[from..from + WINDOW];
    let energy = now.iter().map(|v| v * v).sum::<f32>() + 1e-12;
    let mut m = [0.0; MAX_LAG + 2];
    for lag in MIN_LAG - 1..=MAX_LAG {
        let (mut product, mut past) = (0f32, 1e-12f32);
        for (a, b) in now.iter().zip(&line[from - lag..]) {
            product += a * b;
            past += b * b;
        }
        m[lag] = product / (energy * past).sqrt();
    }
    m
}

/// How closely the sound around the frame repeats itself, up to 1 (0 outside the range of voices), and its period
/// in samples at 8 kHz.
fn pitch(line: &[f32], at: usize) -> (f32, f32) {
    let m = repetition(line, at);
    // peaks between the samples, as high voices have few samples in a period
    let peak = |lag: usize| {
        let (l, r) = (m[lag - 1], m[lag + 1]);
        let bend = l - 2.0 * m[lag] + r;
        if m[lag] < l || m[lag] <= r || bend >= 0.0 { 0.0 } else { (m[lag] - (l - r) * (l - r) / (8.0 * bend)).min(1.0) }
    };
    let best = (MIN_LAG..MAX_LAG).map(peak).fold(0.0, f32::max);
    // the first peak about as high as the best one is the pitch; the later ones are its multiples
    match (MIN_LAG..MAX_LAG).find(|lag| peak(*lag) > 0.9 * best) {
        Some(lag) => (if lag < MIN_VOICE_LAG { 0.0 } else { best }, lag as f32),
        None => (0.0, 1.0),
    }
}

/// Mixes `other` into the frame, its share moving from `from` to `to`.
fn mix_in(frame: &mut [f32; FRAME], other: &[f32], from: f32, to: f32) {
    for (i, (v, o)) in frame.iter_mut().zip(other).enumerate() {
        *v += (o - *v) * (from + (to - from) * (i + 1) as f32 / FRAME as f32);
    }
}

/// Fall of a share per frame.
const RELEASE: f32 = 0.34;

/// Brings speech to the level DeepFilterNet knows: speech below about -50 dBFS, usual for headset microphones,
/// passes for noise with it. The gain is taken back after it, sample by sample, so the volume stays as it was.
pub struct Leveler {
    /// of the samples still inside the network and of the current frame
    gains: Vec<f32>,
    speech_db: f32,
    gain_db: f32,
}

impl Leveler {
    const TARGET: f32 = -20.0;
    const START: f32 = 20.0;
    const MAX: f32 = 40.0;
    /// says nothing about the level of speech
    const SILENCE: f32 = -85.0;

    pub fn new(delay: usize) -> Self {
        Leveler { gains: vec![10f32.powf(Self::START / 20.0); delay + FRAME], speech_db: Self::TARGET - Self::START, gain_db: Self::START }
    }

    pub fn raise(&mut self, frame: &mut [f32; FRAME]) {
        let db = level(frame);
        if db > Self::SILENCE {
            self.speech_db = if db > self.speech_db { self.speech_db + (db - self.speech_db) * 0.25 } else { self.speech_db - 0.1 };
        }
        let wanted = (Self::TARGET - self.speech_db).clamp(0.0, Self::MAX);
        let next = self.gain_db + (wanted - self.gain_db).clamp(-3.0, 0.1);
        // evenly in dB within the frame
        let step = 10f32.powf((next - self.gain_db) / 20.0 / FRAME as f32);
        let mut gain = 10f32.powf(self.gain_db / 20.0);
        self.gain_db = next;
        self.gains.copy_within(FRAME.., 0);
        let at = self.gains.len() - FRAME;
        for (v, g) in frame.iter_mut().zip(&mut self.gains[at..]) {
            gain *= step;
            *g = gain;
            *v *= gain;
        }
    }

    /// Takes back the gain the filtered frame went in with.
    pub fn restore(&self, frame: &mut [f32; FRAME]) {
        frame.iter_mut().zip(&self.gains).for_each(|(v, g)| *v /= g);
    }

    /// dB, of the last raised frame
    pub fn gain(&self) -> f32 {
        self.gain_db
    }

    /// dB, of the filtered frame
    pub fn filtered_gain(&self) -> f32 {
        20.0 * self.gains[0].log10()
    }
}

/// Noise removers get used to a sound that goes on: a vowel held for a second or two looks like steady noise to them
/// and disappears. This follows sounds with the pitch of a voice. A sound the remover kept for a while is the voice,
/// and wherever it gets lost after that the unfiltered sound is mixed in for as much as is missing. A remover that
/// lost a held note misses the start of the next ones too, so for some time sounds about as loud as the voice need
/// not be kept first. Everything else, such as music or a hum, stays out.
pub struct VoiceKeeper {
    delay: usize,
    /// the input from the frame now at the output on
    dry: Vec<f32>,
    /// the same at 8 kHz, with the past the window and the lags need
    dry_low: Vec<f32>,
    rumble: [HighPass; 2],
    input: LowBand,
    output: LowBand,
    floor_db: f32,
    // the sound being followed: frames until it is given up, its period and level, how many of its frames were kept
    // and lost, whether it is the voice or only expected to be
    hold: u32,
    lag: f32,
    sound_db: f32,
    kept: u32,
    lost: u32,
    is_voice: bool,
    is_expected: bool,
    // the voice: its level, the frames since it was heard and since a held note of it was lost
    voice_db: f32,
    away: u32,
    lost_ago: u32,
    /// share of the unfiltered sound at the end of the last frame
    mix: f32,
}

impl VoiceKeeper {
    const LOWEST_FLOOR: f32 = -85.0;
    /// frames the voice's level and a lost note count
    const MEMORY: u32 = 1000;

    /// `delay`: samples from the remover's input to its output, whole frames, at least one.
    pub fn new(delay: usize) -> Self {
        VoiceKeeper {
            delay,
            dry: vec![0.0; delay + FRAME],
            dry_low: vec![0.0; delay / STEP + LOW + WINDOW / 2 + MAX_LAG],
            rumble: Default::default(),
            input: LowBand::new(),
            output: LowBand::new(),
            floor_db: Self::LOWEST_FLOOR,
            hold: 0,
            lag: 1.0,
            sound_db: 0.0,
            kept: 0,
            lost: 0,
            is_voice: false,
            is_expected: false,
            voice_db: 0.0,
            away: Self::MEMORY,
            lost_ago: Self::MEMORY,
            mix: 0.0,
        }
    }

    /// Forgets the sound still inside.
    pub fn reset(&mut self) {
        self.dry.fill(0.0);
        self.dry_low.fill(0.0);
        (self.hold, self.mix) = (0, 0.0);
    }

    /// The remover's next input frame.
    pub fn feed(&mut self, x: &[f32; FRAME]) {
        let dry: [f32; FRAME] = std::array::from_fn(|i| high_pass(&mut self.rumble, x[i], RUMBLE));
        shift(&mut self.dry, &dry);
        shift(&mut self.dry_low, &self.input.run(x));
    }

    /// Repairs the remover's output frame; `gain_db` — what the input went in with.
    pub fn repair(&mut self, frame: &mut [f32; FRAME], gain_db: f32) {
        let low = self.output.run(frame);
        let at = self.dry_low.len() - self.delay / STEP - LOW;
        let dry_db = level(&self.dry_low[at..at + LOW]);
        let loss = dry_db - level(&low);
        let db = dry_db - gain_db;

        // the noise floor drops at once and rises slowly: a hum that goes on becomes part of it
        self.floor_db = db.min(self.floor_db + 0.01).max(Self::LOWEST_FLOOR);
        let (strength, lag) = if db > self.floor_db + 10.0 { pitch(&self.dry_low, at) } else { (0.0, 1.0) };
        let voiced = strength > if self.hold > 0 { 0.75 } else { 0.85 };
        // the periodic share of the frame is the voice's; the rest may well be noise that was removed
        let voice_loss = loss + 10.0 * strength.max(0.5).log10();
        let kept = voice_loss < 6.0;
        let goes_on = self.hold > 0 && self.continues(lag) && db > self.sound_db - 12.0;
        let as_loud = self.away < Self::MEMORY && db > self.voice_db - 9.0;
        let expected = as_loud && self.lost_ago < Self::MEMORY;
        if voiced && (goes_on || expected || kept) {
            if !goes_on {
                self.sound_db = db;
                (self.kept, self.lost, self.is_voice, self.is_expected) = (0, 0, false, false);
            }
            if kept {
                self.sound_db += (db - self.sound_db) * 0.1;
                self.kept += 1;
            }
            self.is_voice |= self.kept >= if as_loud { 8 } else { 15 };
            self.is_expected |= expected;
            self.hold = 4;
            self.lag = lag;
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
        let repairable = self.hold > 0 && (self.is_voice || self.is_expected);
        if repairable && voiced && kept {
            self.voice_db = if self.away == Self::MEMORY { self.sound_db } else { self.voice_db + (db - self.voice_db) * if db > self.voice_db { 0.05 } else { 0.005 } };
        }
        self.away = if repairable && voiced { 0 } else { (self.away + 1).min(Self::MEMORY) };

        let wanted = if repairable { ((voice_loss - 8.0) / 6.0).clamp(0.0, 1.0) } else { 0.0 };
        self.lost_ago = (self.lost_ago + 1).min(Self::MEMORY);
        if wanted == 1.0 && self.is_voice {
            self.lost += 1;
            if self.lost >= 15 {
                self.lost_ago = 0;
            }
        }
        let next = wanted.max(self.mix - RELEASE);
        if next > 0.0 || self.mix > 0.0 {
            mix_in(frame, &self.dry, self.mix, next);
        }
        self.mix = next;
    }

    /// The pitch follows the last one; the octaves around it are mistakes of the search.
    fn continues(&self, lag: f32) -> bool {
        let octaves = (lag / self.lag).log2();
        octaves.abs() < 1.5 && (octaves - octaves.round()).abs() < 0.07
    }
}

/// The level of a frame at 8 kHz where whispers sound: the first difference leaves out most of what lies below 1 kHz,
/// such as rumble that RNNoise removes from under them.
fn whisper_level(low: &[f32]) -> f32 {
    let steps: [f32; LOW - 1] = std::array::from_fn(|i| low[i + 1] - 0.9 * low[i]);
    level(&steps)
}

/// A whisper has no pitch, so VoiceKeeper cannot follow it, and DeepFilterNet often drops it as a whole. RNNoise keeps
/// whispers and removes breath, rustling, typing and hums. It runs along, and where the network lost a sound that
/// RNNoise kept for a while and that does not repeat itself as music and beeps do, RNNoise's version is mixed in.
pub struct WhisperKeeper {
    rnn: Box<State>,
    /// RNNoise's output from the frame at the network's output on, and at 8 kHz
    kept: Vec<f32>,
    kept_low: Vec<f32>,
    dry_low: [f32; LOW * 2 + WINDOW / 2 + MAX_LAG],
    dry_band: LowBand,
    kept_band: LowBand,
    out_band: LowBand,
    last_gain: f32,
    // the noise floor: frames until it is measured, the quietest frame of this stretch and of the one before
    warm_up: u32,
    floor_db: f32,
    past_floor: f32,
    floor_frames: u32,
    // the sound being heard: its loudest frame, its score, the last frames that did not count, how many frames a
    // whisper still counts, how many of it the network lost
    peak_db: f32,
    score: u32,
    missed: u32,
    hold: u32,
    lost: u32,
    /// frames in which another whisper is expected
    expected: u32,
    mix: f32,
}

impl WhisperKeeper {
    /// `delay`: samples from the network's input to its output, whole frames, at least RNNoise's one.
    pub fn new(delay: usize) -> Self {
        WhisperKeeper {
            rnn: State::new(),
            kept: vec![0.0; delay],
            kept_low: vec![0.0; delay / STEP],
            dry_low: [0.0; LOW * 2 + WINDOW / 2 + MAX_LAG],
            dry_band: LowBand::new(),
            kept_band: LowBand::new(),
            out_band: LowBand::new(),
            last_gain: 0.0,
            warm_up: 30,
            floor_db: 0.0,
            past_floor: 0.0,
            floor_frames: 0,
            peak_db: 0.0,
            score: 0,
            missed: 0,
            hold: 0,
            lost: 0,
            expected: 0,
            mix: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.rnn.forget();
        self.kept.fill(0.0);
        self.kept_low.fill(0.0);
        self.dry_low.fill(0.0);
        (self.warm_up, self.score, self.hold, self.mix) = (30, 0, 0, 0.0);
    }

    /// The network's next input frame; `gain_db` — what it goes in with.
    pub fn feed(&mut self, x: &[f32; FRAME], gain_db: f32) {
        let mut kept = x.map(|v| v * 32768.0);
        self.rnn.process_frame(&mut kept);
        kept.iter_mut().for_each(|v| *v /= 32768.0);
        shift(&mut self.kept, &kept);
        let kept_low = self.kept_band.run(&kept);
        shift(&mut self.kept_low, &kept_low);
        shift(&mut self.dry_low, &self.dry_band.run(x));

        // RNNoise's output belongs to the input frame before the last
        let at = self.dry_low.len() - 2 * LOW;
        let db = whisper_level(&self.dry_low[at..at + LOW]);
        let kept_db = whisper_level(&kept_low);
        let like = self.over_floor(db - self.last_gain) && self.like_whisper(at, db, kept_db);
        self.last_gain = gain_db;
        if like && self.score == 0 {
            self.peak_db = db;
        }
        // a knock falls off at once, so its tail does not count; a word may well have quieter sounds in it
        if like && db > self.peak_db - 12.0 {
            self.peak_db = self.peak_db.max(db);
            self.score += if db - kept_db < 1.0 { 2 } else { 1 };
            self.missed = 0;
        } else {
            self.missed += 1;
            if self.missed > if like { 12 } else { 3 } {
                self.score = 0;
            }
        }
        if self.missed == 0 && self.score >= if self.expected > 0 { 6 } else { 9 } {
            self.hold = 20;
        } else if self.hold > 0 {
            self.hold -= 1;
            if self.hold == 0 {
                self.lost = 0;
            }
        }
        self.expected = self.expected.saturating_sub(1);
    }

    /// Repairs the network's output frame.
    pub fn repair(&mut self, frame: &mut [f32; FRAME]) {
        let low = self.out_band.run(frame);
        let mut wanted = 0.0;
        if self.hold > 0 {
            wanted = ((whisper_level(&self.kept_low[..LOW]) - whisper_level(&low) - 6.0) / 6.0).clamp(0.0, 1.0);
            if wanted == 1.0 {
                self.lost += 1;
                if self.lost >= 9 {
                    self.expected = 300;
                }
            }
        }
        let next = wanted.max(self.mix - RELEASE);
        if next > 0.0 || self.mix > 0.0 {
            mix_in(frame, &self.kept, self.mix, next);
        }
        self.mix = next;
    }

    fn over_floor(&mut self, db: f32) -> bool {
        // the filters and the microphone take a moment to start, which would pass for silence
        if self.warm_up > 0 {
            self.warm_up -= 1;
            (self.floor_db, self.past_floor) = (db, db);
            return false;
        }
        self.floor_frames += 1;
        if self.floor_frames == 80 {
            self.floor_frames = 0;
            self.past_floor = self.floor_db;
            self.floor_db = db;
        }
        self.floor_db = self.floor_db.min(db);
        db > self.floor_db.min(self.past_floor) + 8.0
    }

    fn like_whisper(&self, at: usize, db: f32, kept_db: f32) -> bool {
        // sounds that repeat themselves this closely have a pitch; formants still repeat within less than 20 samples
        db >= -60.0 && db - kept_db <= 6.0 && repetition(&self.dry_low, at)[20..MAX_LAG].iter().fold(0f32, |a, b| a.max(*b)) < 0.55
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice-like sound: harmonics of `hz`, at `amp`.
    fn voice(hz: f32, amp: f32, n: usize) -> [f32; FRAME] {
        std::array::from_fn(|i| {
            let t = (n * FRAME + i) as f32 / 48000.0;
            (1..12).map(|h| (std::f32::consts::TAU * (hz * h as f32 * t).fract()).sin() / h as f32).sum::<f32>() * amp
        })
    }

    /// Runs a keeper beside a "remover" of 10 ms delay that lets through `share(n)`; the levels of its output.
    fn kept(sound: impl Fn(usize) -> [f32; FRAME], share: impl Fn(usize) -> f32, frames: usize) -> Vec<f32> {
        let mut k = VoiceKeeper::new(FRAME);
        let mut last = [0.0; FRAME];
        (0..frames)
            .map(|n| {
                let x = sound(n);
                k.feed(&x);
                let mut y = last.map(|v| v * share(n));
                last = x;
                k.repair(&mut y, 0.0);
                level(&y)
            })
            .collect()
    }

    #[test]
    fn a_held_note_comes_back_and_a_hum_does_not() {
        let quiet = |n: usize| if n < 20 { [0.0; FRAME] } else { voice(180.0, 0.05, n) };
        let full = level(&voice(180.0, 0.05, 99));
        let held = kept(quiet, |n| if n < 80 { 1.0 } else { 0.01 }, 200);
        assert!(held[90..].iter().all(|db| (db - full).abs() < 3.0), "{full} {:?}", &held[80..100]);
        // never kept by the remover: noise
        let hum = kept(quiet, |_| 0.01, 200);
        assert!(hum[30..].iter().all(|db| *db < full - 30.0));
    }

    #[test]
    fn the_gain_is_taken_back() {
        let mut l = Leveler::new(3 * FRAME);
        let mut line = std::collections::VecDeque::from(vec![[0.0; FRAME]; 3]);
        for n in 0..600 {
            let x = voice(150.0, if n < 300 { 0.0005 } else { 0.05 }, n);
            let mut y = x;
            l.raise(&mut y);
            if n == 299 {
                assert!(l.gain() > 30.0 && level(&y) > -40.0, "{} {}", l.gain(), level(&y));
            }
            line.push_back(y);
            let mut y = line.pop_front().unwrap();
            l.restore(&mut y);
            if n >= 3 {
                let x = voice(150.0, if n - 3 < 300 { 0.0005 } else { 0.05 }, n - 3);
                assert!(x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 1e-5), "frame {n}");
            }
        }
    }

    #[test]
    fn silence_and_a_reset() {
        let (mut k, mut w) = (VoiceKeeper::new(3 * FRAME), WhisperKeeper::new(3 * FRAME));
        for n in 0..50 {
            let x = [0.0; FRAME];
            k.feed(&x);
            w.feed(&x, 0.0);
            let mut y = x;
            k.repair(&mut y, 0.0);
            w.repair(&mut y);
            assert!(y.iter().all(|v| v.abs() < 1e-6));
            if n == 25 {
                k.reset();
                w.reset();
            }
        }
    }
}
