//! What the PC plays, for the lights that follow sound: bands, loudness and beats of Windows' default
//! output, heard as a loopback. Never a microphone, and nothing is kept but these few numbers.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use windows::Win32::{
    Media::Audio::{Endpoints::IAudioMeterInformation, IMMDeviceEnumerator, eRender},
    System::Com::CLSCTX_ALL,
};

use crate::{
    audio::com,
    logf,
    rnnoise::{Cpx, FRAME, FREQ, WINDOW, Work, apply_window, forward},
    router::wasapi,
};

pub const BANDS: usize = 12;

/// The sound at a moment; everything 0..1. It rises at once and falls slowly, so lights drawn less
/// often than the sound is heard still show each beat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sound {
    /// low to high
    pub bands: [f32; BANDS],
    pub level: f32,
    /// 1 at a beat, then fading
    pub beat: f32,
    /// how many beats so far
    pub beats: u32,
}

/// Turns samples into `Sound`, a hundred times a second. Quiet music fills the lights as loud music
/// does: levels are measured from the loudest of the last seconds.
struct Analyser {
    /// frames averaged into one sample: about 48 kHz are left
    k: usize,
    rate: f32,
    acc: f32,
    n: usize,
    win: Vec<f32>,
    work: Work,
    freq: Vec<Cpx>,
    /// the loudest band and the loudest moment lately, dB
    top: f32,
    top_level: f32,
    /// the bass during the last half second or so, and a moment ago
    bass_avg: f32,
    bass_was: f32,
    since_beat: f32,
    out: Sound,
}

const FLOOR: f32 = -55.0;
const RANGE: f32 = 36.0;

fn db(power: f32) -> f32 {
    10.0 * (power + 1e-12).log10()
}

impl Analyser {
    fn new(rate: u32) -> Self {
        let k = ((rate as f32 / 48000.0).round() as usize).max(1);
        Analyser {
            k,
            rate: rate as f32 / k as f32,
            acc: 0.0,
            n: 0,
            win: Vec::with_capacity(WINDOW),
            work: Work::new(),
            freq: vec![Cpx::default(); FREQ],
            top: FLOOR,
            top_level: FLOOR,
            bass_avg: 0.0,
            bass_was: 0.0,
            since_beat: 1.0,
            out: Sound::default(),
        }
    }

    fn push(&mut self, buf: &[f32], channels: usize) {
        for f in buf.chunks_exact(channels) {
            let v = f.iter().sum::<f32>() / channels as f32;
            self.sample(if v.is_finite() { v.clamp(-4.0, 4.0) } else { 0.0 });
        }
    }

    /// Nothing was played for this long.
    fn silence(&mut self, d: Duration) {
        for _ in 0..(d.as_secs_f32().min(1.0) * self.rate) as usize * self.k {
            self.sample(0.0);
        }
    }

    fn sample(&mut self, v: f32) {
        self.acc += v;
        self.n += 1;
        if self.n < self.k {
            return;
        }
        self.win.push(self.acc / self.k as f32);
        (self.acc, self.n) = (0.0, 0);
        if self.win.len() == WINDOW {
            self.step();
            self.win.drain(..FRAME);
        }
    }

    /// The strongest power between two frequencies.
    fn power(&self, from: f32, to: f32) -> f32 {
        let bin = self.rate / WINDOW as f32;
        let a = ((from / bin).round() as usize).clamp(1, FREQ - 1);
        let b = ((to / bin).round() as usize).clamp(a + 1, FREQ);
        self.freq[a..b].iter().map(|c| c.r * c.r + c.i * c.i).fold(0.0, f32::max)
    }

    fn step(&mut self) {
        let dt = FRAME as f32 / self.rate;
        let loud = db(self.win[WINDOW - FRAME..].iter().map(|v| v * v).sum::<f32>() / FRAME as f32);
        let mut x = self.win.clone();
        apply_window(&mut x);
        forward(&mut self.work, &mut self.freq, &x);

        // 50 Hz to 14 kHz; music has less in the highs, so they count for more
        let edge = |i: usize| 50.0 * (14000.0f32 / 50.0).powf(i as f32 / BANDS as f32);
        let bands: [f32; BANDS] = std::array::from_fn(|i| db(self.power(edge(i), edge(i + 1))) + 2.0 * i as f32);
        let fall = |tau: f32| (-dt / tau).exp();
        self.top = bands.into_iter().fold((self.top - 3.0 * dt).max(FLOOR), f32::max);
        self.top_level = loud.max(self.top_level - 3.0 * dt).max(FLOOR);
        let part = |v: f32, top: f32| ((v - top) / RANGE + 1.0).clamp(0.0, 1.0);
        for (o, v) in self.out.bands.iter_mut().zip(bands) {
            *o = part(v, self.top).max(*o * fall(0.18));
        }
        self.out.level = part(loud, self.top_level).max(self.out.level * fall(0.18));

        // a beat: the bass jumps up, over what it was lately
        let bass = self.power(40.0, 160.0).sqrt();
        self.since_beat += dt;
        self.out.beat *= fall(0.22);
        if bass > (1.4 * self.bass_avg).max(1.2 * self.bass_was) && db(bass * bass) > FLOOR.max(self.top - 20.0) && self.since_beat > 0.2 {
            self.out.beat = 1.0;
            self.out.beats = self.out.beats.wrapping_add(1);
            self.since_beat = 0.0;
        }
        self.bass_avg += (bass - self.bass_avg) * (1.0 - fall(0.6));
        self.bass_was += (bass - self.bass_was) * (1.0 - fall(0.05));
    }
}

static NOW: Mutex<Sound> = Mutex::new(Sound { bands: [0.0; BANDS], level: 0.0, beat: 0.0, beats: 0 });
static WANTED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn now() -> Sound {
    *NOW.lock().unwrap_or_else(|p| p.into_inner())
}

fn set(s: Sound) {
    *NOW.lock().unwrap_or_else(|p| p.into_inner()) = s;
}

/// Called all the time by the lights' thread: listens only while a look needs it.
pub fn want(on: bool) {
    WANTED.store(on, Ordering::Release);
    if on && !RUNNING.swap(true, Ordering::AcqRel) {
        struct Over;
        impl Drop for Over {
            fn drop(&mut self) {
                set(Sound::default());
                RUNNING.store(false, Ordering::Release);
            }
        }
        let over = Over; // dropped with the closure if the thread cannot start
        let _ = std::thread::Builder::new().name("rgb-sound".into()).spawn(move || {
            let _over = over;
            crate::util::safely("rgb-sound", listen);
        });
    }
}

fn wanted() -> bool {
    WANTED.load(Ordering::Acquire)
}

fn listen() {
    let _thread = wasapi::audio_thread();
    let mut en = com::Enum::default();
    let mut told = String::new();
    while wanted() {
        let from = Instant::now();
        let r = match en.get() {
            Some(en) => {
                let id = com::default_id(en, eRender);
                let (mut check, mut same) = (Instant::now(), true);
                hear(en, &id, &mut || {
                    // another default output: start over with that one (`hear` asks more than once)
                    if check.elapsed() > Duration::from_secs(1) {
                        check = Instant::now();
                        same &= com::default_id(en, eRender) == id;
                    }
                    same && wanted()
                })
            }
            None => Err("no audio device enumerator".into()),
        };
        if let Err(e) = r {
            set(Sound::default());
            // the same error over and over is told once
            if e != told || from.elapsed() > Duration::from_secs(60) {
                logf!("rgb: cannot hear what plays: {e}");
                told = e;
            }
            let from = Instant::now();
            while wanted() && from.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// An open stream can keep the PC from sleeping: after this long without sound it is closed, and
/// Windows' own level meter says when to open it again.
const REST: Duration = Duration::from_secs(10);

/// Hears an output device while `go` says so.
fn hear(en: &IMMDeviceEnumerator, id: &str, go: &mut dyn FnMut() -> bool) -> Result<(), String> {
    if id.is_empty() {
        return Err("there is no output".into());
    }
    let dev = com::get_device(en, id).ok_or("device not found")?;
    let meter: IAudioMeterInformation = unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|e| wasapi::hr_err("meter", &e))?;
    let mut tmp = Vec::new();
    while go() {
        if unsafe { meter.GetPeakValue() }.map_err(|e| wasapi::hr_err("meter", &e))? < 1e-4 {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let c = wasapi::open(en, id, false, true)?;
        let mut a = Analyser::new(c.fmt.rate);
        a.out.beats = now().beats;
        c.start(0)?;
        let (mut packet, mut heard) = (Instant::now(), Instant::now());
        while heard.elapsed() < REST && go() {
            std::thread::sleep(Duration::from_millis(10));
            let mut got = false;
            c.capture_all(&mut tmp, |buf, _| {
                got = true;
                if buf.iter().any(|v| v.abs() > 1e-4) {
                    heard = Instant::now();
                }
                a.push(buf, c.fmt.channels);
            })
            .map_err(|e| wasapi::hr_err("sound", &e))?;
            if got {
                packet = Instant::now();
            } else if packet.elapsed() > Duration::from_millis(60) {
                // nothing plays, so nothing comes
                a.silence(packet.elapsed());
                packet = Instant::now();
            }
            set(a.out);
        }
        set(Sound { beats: a.out.beats, ..Sound::default() });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `secs` of a sound at 48 kHz, both channels.
    fn feed(a: &mut Analyser, rate: usize, secs: f32, f: impl Fn(f32) -> f32) {
        let n = (rate as f32 * secs) as usize;
        a.push(&(0..n).flat_map(|i| [f(i as f32 / rate as f32); 2]).collect::<Vec<_>>(), 2);
    }

    fn tone(hz: f32, t: f32) -> f32 {
        (t * hz * std::f32::consts::TAU).sin()
    }

    fn loudest(s: &Sound) -> usize {
        (0..BANDS).max_by(|a, b| s.bands[*a].total_cmp(&s.bands[*b])).unwrap()
    }

    #[test]
    fn tones_light_their_band() {
        for rate in [44100, 48000, 96000, 192000] {
            let at = |hz: f32| {
                let mut a = Analyser::new(rate);
                feed(&mut a, rate as usize, 0.5, |t| 0.3 * tone(hz, t));
                (loudest(&a.out), a.out)
            };
            let (low, s) = at(60.0);
            assert!(low <= 1, "{rate}: {low}");
            assert!(s.bands[8] < 0.3 && s.level > 0.9, "{rate}: {s:?}");
            assert!((4..=6).contains(&at(800.0).0), "{rate}");
            assert!(at(12000.0).0 >= 10, "{rate}");
        }
    }

    #[test]
    fn quiet_music_counts_as_much() {
        let level = |k: f32| {
            let mut a = Analyser::new(48000);
            feed(&mut a, 48000, 1.0, |t| k * tone(300.0, t));
            a.out.level
        };
        assert!((level(0.5) - level(0.01)).abs() < 0.05);
        assert!(level(0.00001) < 0.05, "noise is not music");
    }

    #[test]
    fn beats_are_counted() {
        // a drum twice a second over a steady high tone
        let mut a = Analyser::new(48000);
        feed(&mut a, 48000, 5.0, |t| 0.7 * tone(70.0, t) * (-(t % 0.5) * 18.0).exp() + 0.05 * tone(2000.0, t));
        assert!((9..=11).contains(&a.out.beats), "{}", a.out.beats);
        // a steady bass tone is one beat, not many
        let mut a = Analyser::new(48000);
        feed(&mut a, 48000, 3.0, |t| 0.5 * tone(70.0, t));
        assert!(a.out.beats <= 2, "{}", a.out.beats);
    }

    #[test]
    fn silence_goes_dark() {
        let mut a = Analyser::new(48000);
        a.push(&[f32::NAN, f32::INFINITY], 2);
        assert_eq!(a.out, Sound::default());
        feed(&mut a, 48000, 1.0, |t| 0.5 * tone(70.0, t));
        assert!(a.out.level > 0.9);
        for _ in 0..20 {
            a.silence(Duration::from_millis(100));
        }
        assert!(a.out.level < 0.01 && a.out.beat < 0.01 && a.out.bands.iter().all(|v| *v < 0.01), "{:?}", a.out);
    }

    /// Prints what the lights would hear now, for ten seconds: `cargo test hears_this_pc -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn hears_this_pc() {
        want(true);
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            let s = now();
            let bars: String = s.bands.iter().map(|v| b" .:-=+*#"[(v * 7.0) as usize] as char).collect();
            println!("[{bars}] level {:.2} beat {:.2} beats {}", s.level, s.beat, s.beats);
        }
        want(false);
    }

    /// Plays drums on an output nobody listens to and hears them back:
    /// `SOUND_DEV=<part of its name> cargo test hears_an_output -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn hears_an_output() {
        use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;
        let name = std::env::var("SOUND_DEV").expect("SOUND_DEV");
        let _thread = wasapi::audio_thread();
        let mut e = com::Enum::default();
        let en = e.get().unwrap();
        let dev = com::devices(en, eRender, DEVICE_STATE_ACTIVE).into_iter().find(|d| com::friendly_name(d).contains(&name)).expect("no such output");
        let id = com::device_id(&dev);
        let play = id.clone();
        let player = std::thread::spawn(move || {
            let _thread = wasapi::audio_thread();
            let mut e = com::Enum::default();
            let c = wasapi::open(e.get().unwrap(), &play, true, false).unwrap();
            c.start(0).unwrap();
            let (mut tmp, mut at, from) = (Vec::new(), 0usize, Instant::now());
            while from.elapsed() < Duration::from_secs(4) {
                c.wait(50);
                let n = c.buf_frames - c.padding().unwrap();
                c.render_frames(n, &mut tmp, |buf, _| {
                    for f in buf.chunks_exact_mut(c.fmt.channels) {
                        let t = at as f32 / c.fmt.rate as f32;
                        f.fill(0.5 * tone(70.0, t) * (-(t % 0.5) * 18.0).exp());
                        at += 1;
                    }
                })
                .unwrap();
            }
        });
        let (from, mut best) = (Instant::now(), 0.0f32);
        hear(en, &id, &mut || {
            best = best.max(now().level);
            from.elapsed() < Duration::from_secs(6)
        })
        .unwrap();
        player.join().unwrap();
        let s = now();
        println!("{} beats, level up to {best}, at the end {s:?}", s.beats);
        assert!((6..=10).contains(&s.beats) && best > 0.9 && s.level < 0.05);
    }
}
