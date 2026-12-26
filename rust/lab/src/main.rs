//! Compares the noise suppressors on one recording: RNNoise (the one of the app) and DeepFilterNet 3.
//!
//! denoise-lab                 records the default microphone for 15 s, without Windows' effects, then compares
//! denoise-lab noisy.wav       compares on a file (48 kHz)
//! denoise-lab noisy.wav clean.wav   also says how close each comes to the clean voice
//!
//! The results go to the folder denoise-lab-result: a WAV per version and index.html to listen to them.

mod dsp {
    /// as in the app's dsp.rs
    pub fn catmull(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
        b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
    }
}
#[allow(dead_code)]
#[path = "../../src/rnnoise.rs"]
mod rnnoise;
mod record;
mod wav;

use std::time::Instant;

use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};

const HOP: usize = 480;

struct Run {
    name: String,
    file: String,
    out: Vec<f32>,
    /// ms per 10 ms of sound: mean, 99.9 % and the worst
    ms: [f64; 3],
}

fn run(name: &str, file: &str, x: &[f32], mut f: impl FnMut(&mut [f32])) -> Run {
    let mut out = x.to_vec();
    let mut t = Vec::new();
    for b in out.chunks_exact_mut(HOP) {
        let s = Instant::now();
        f(b);
        t.push(s.elapsed().as_secs_f64() * 1000.0);
    }
    let mean = t.iter().sum::<f64>() / t.len() as f64;
    t.sort_by(f64::total_cmp);
    Run { name: name.into(), file: file.into(), out, ms: [mean, t[(t.len() - 1) * 999 / 1000], t[t.len() - 1]] }
}

fn db(x: f64) -> f64 {
    10.0 * x.max(1e-12).log10()
}

/// The delay of `y` against `x` in samples, by correlation (0–100 ms).
fn delay(x: &[f32], y: &[f32]) -> usize {
    let n = x.len().min(y.len()) - 4800;
    let at = |d: usize| (0..n).step_by(3).map(|i| x[i] as f64 * y[i + d] as f64).sum::<f64>();
    (0..4800).map(|d| (d, at(d))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0
}

/// Level of the quietest tenth of the 20 ms pieces: the noise between words.
fn floor(x: &[f32]) -> f64 {
    let mut l: Vec<f64> = x.chunks_exact(960).map(|c| c.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / 960.0).collect();
    l.sort_by(f64::total_cmp);
    let n = (l.len() / 10).max(1);
    db(l[..n].iter().sum::<f64>() / n as f64)
}

/// How much quieter the voice came out: the mean and the worst of the 100 ms pieces with voice, dB.
fn lost(x: &[f32], y: &[f32]) -> (f64, f64) {
    let level = |c: &[f32]| db(c.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / c.len() as f64);
    let l: Vec<(f64, f64)> = x.chunks_exact(4800).zip(y.chunks_exact(4800)).map(|(a, b)| (level(a), level(b))).collect();
    let top = l.iter().map(|v| v.0).fold(-120.0, f64::max);
    let d: Vec<f64> = l.iter().filter(|v| v.0 > top - 25.0).map(|v| v.0 - v.1).collect();
    (d.iter().sum::<f64>() / d.len().max(1) as f64, d.iter().cloned().fold(0.0, f64::max))
}

/// DeepFilterNet; `gate` — below this speech to noise ratio (dB) a frame is muted, `limit` — the most it takes away
/// (dB), `gain` — the voice is raised by this much for the network and lowered again after it.
fn deep(name: &str, file: &str, x: &[f32], gate: f32, limit: f32, gain: f32) -> Run {
    let p = RuntimeParams::default_with_ch(1).with_thresholds(gate, 30.0, 20.0).with_atten_lim(limit);
    let mut d = DfTract::new(DfParams::default(), &p).expect("DeepFilterNet");
    let (mut tmp, g) = ([0f32; HOP], 10f32.powf(gain / 20.0));
    run(name, file, x, move |b| {
        tmp.iter_mut().zip(b.iter()).for_each(|(t, v)| *t = v * g);
        let i = ArrayView2::from_shape((1, HOP), &tmp).unwrap();
        d.process(i, ArrayViewMut2::from_shape((1, HOP), &mut *b).unwrap()).expect("DeepFilterNet");
        b.iter_mut().for_each(|v| *v /= g);
    })
}

/// Scale-invariant signal to distortion ratio against the clean voice.
fn si_sdr(clean: &[f32], y: &[f32]) -> f64 {
    let n = clean.len().min(y.len());
    let dot = |a: &[f32], b: &[f32]| a[..n].iter().zip(&b[..n]).map(|(p, q)| *p as f64 * *q as f64).sum::<f64>();
    let k = dot(clean, y) / dot(clean, clean).max(1e-12);
    let e = (0..n).map(|i| (y[i] as f64 - k * clean[i] as f64).powi(2)).sum::<f64>();
    db(k * k * dot(clean, clean) / e.max(1e-12))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let x = match args.first() {
        Some(p) => wav::read(p),
        None => record::microphone(15),
    };
    let x = x.unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let clean = args.get(1).map(|p| wav::read(p).expect("clean.wav"));
    if x.len() < 48000 * 2 {
        eprintln!("the recording is shorter than 2 s");
        std::process::exit(1);
    }

    let mut rn = rnnoise::Denoiser::new(48000);
    let mut runs = vec![run("RNNoise", "rnnoise.wav", &x, |b| rn.process(b, 1))];
    if std::env::var_os("LAB_ALL").is_some() {
        for gate in [-10.0, -60.0] {
            for limit in [100.0, 24.0, 15.0] {
                for gain in [0.0, 12.0] {
                    runs.push(deep(&format!("D g{gate} l{limit} +{gain}"), "variant.wav", &x, gate, limit, gain));
                }
            }
        }
    } else {
        runs.push(deep("DeepFilterNet 3", "deepfilternet.wav", &x, -10.0, 100.0, 0.0));
        runs.push(deep("DeepFilterNet soft", "deepfilternet-soft.wav", &x, -60.0, 15.0, 0.0));
    }

    let dir = std::path::Path::new("denoise-lab-result");
    std::fs::create_dir_all(dir).expect("the folder of the results");
    wav::write(&dir.join("original.wav"), &x).unwrap();
    println!("{:.1} s of sound\n", x.len() as f64 / 48000.0);
    println!("{:<18} {:>8} {:>12} {:>24} {:>10} {:>18}", "", "delay", "noise floor", "ms per 10 ms (99.9%/max)", "SI-SDR", "voice lost (max)");
    let sdr = |y: &[f32]| clean.as_ref().map_or("-".into(), |c| format!("{:.1} dB", si_sdr(c, y)));
    println!("{:<18} {:>8} {:>9.1} dB {:>24} {:>10}", "Original", "", floor(&x), "", sdr(&x));
    let mut rows = String::from("<h2>Original</h2><audio controls src=original.wav></audio>");
    for r in &runs {
        let d = delay(clean.as_deref().unwrap_or(&x), &r.out);
        let y = &r.out[d..];
        wav::write(&dir.join(&r.file), y).unwrap();
        let (mean, worst) = lost(clean.as_deref().unwrap_or(&x), y);
        println!("{:<18} {:>5.1} ms {:>9.1} dB {:>24} {:>10} {mean:>8.1} ({worst:.1}) dB", r.name, d as f64 / 48.0, floor(y), format!("{:.3} ({:.3}/{:.3})", r.ms[0], r.ms[1], r.ms[2]), sdr(y));
        rows += &format!("<h2>{}</h2><audio controls src={}></audio><p>delay {:.0} ms, processor {:.1} % of one core, noise floor {:.0} dB (original {:.0} dB)</p>", r.name, r.file, d as f64 / 48.0, r.ms[0] * 10.0, floor(y), floor(&x));
    }
    std::fs::write(dir.join("index.html"), format!("<!DOCTYPE html><meta charset=utf-8><title>Noise suppression</title><style>body{{font:16px system-ui;max-width:640px;margin:40px auto;background:#120d1c;color:#eee}}audio{{width:100%}}p{{color:#aaa}}</style><h1>One recording, the noise suppressors</h1>{rows}")).unwrap();
    println!("\nlisten: {}", dir.join("index.html").canonicalize().unwrap().display().to_string().trim_start_matches(r"\\?\"));
}
