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
#[allow(dead_code)]
#[path = "../../src/voice.rs"]
mod voice;
#[allow(dead_code)]
#[path = "../../src/dfnet.rs"]
mod dfnet;
mod record;
mod wav;

use std::time::Instant;

use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};

pub fn dfn_model() -> &'static [u8] {
    include_bytes!("../../../assets/dfn3.bin")
}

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
    deep_at(name, file, x, gate, limit, gain, (30.0, 20.0))
}

/// `clean` — above these ratios the band gains and the filter are left out.
fn deep_at(name: &str, file: &str, x: &[f32], gate: f32, limit: f32, gain: f32, clean: (f32, f32)) -> Run {
    let p = RuntimeParams::default_with_ch(1).with_thresholds(gate, clean.0, clean.1).with_atten_lim(limit);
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

/// testdata/dfn_ref.bin: the original on the signal of the tests (rnnoise.rs), all of the network and stock.
fn reference(path: &str) {
    let mut seed = 12345u32;
    let x: Vec<f32> = (0..200 * HOP)
        .map(|n| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = ((seed >> 16) & 0x7fff) as i32 - 16384;
            let (f, period) = (n / HOP, (180 + ((n / 4800) % 5) * 45) as i32);
            let saw = ((n as i32 % period) * 12000) / period - 6000;
            let s = match f {
                0..40 => saw + noise / 8,
                40..45 => 0,
                45..80 => noise / 3,
                _ => saw / 3 + noise / 4,
            };
            s as f32 / 32768.0
        })
        .collect();
    let mut out = Vec::new();
    for r in [deep_at("", "", &x, -100.0, 100.0, 0.0, (100.0, 100.0)), deep("", "", &x, -10.0, 100.0, 0.0)] {
        for f in r.out.chunks_exact(HOP) {
            let level = (f.iter().map(|v| v * v).sum::<f32>() / HOP as f32).sqrt();
            for v in [level].iter().chain(f.iter().step_by(20)) {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    std::fs::write(path, out).expect("the reference");
}

fn main() {
    if let Ok(p) = std::env::var("LAB_REF") {
        return reference(&p);
    }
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
    if std::env::var_os("LAB_OWN").is_some() {
        // the app's own engine against the original, sample by sample
        for (name, t) in [("own stock", dfnet::STOCK), ("own steady", dfnet::Tune { gate: -100.0, df_max: 100.0, erb_max: 100.0, floor: 0.0 })] {
            let mut own = dfnet::State::new(t).expect("model");
            let a = run(name, "own.wav", &x, |b| own.process_frame(b));
            let b = if t.gate == -10.0 { deep("original stock", "o.wav", &x, -10.0, 100.0, 0.0) } else { deep_at("original steady", "o.wav", &x, -100.0, 100.0, 0.0, (100.0, 100.0)) };
            println!("{name}: {:.1} dB from the original", si_sdr(&b.out, &a.out));
            let e: Vec<f64> = a.out.chunks(HOP).zip(b.out.chunks(HOP)).map(|(a, b)| db(a.iter().zip(b).map(|(p, q)| ((p - q) as f64).powi(2)).sum::<f64>() / HOP as f64)).collect();
            let bad: Vec<String> = e.iter().enumerate().filter(|v| *v.1 > -80.0).map(|v| format!("{}:{:.0}", v.0, v.1)).collect();
            println!("  frames off by more than -80 dB: {} of {}: {}", bad.len(), e.len(), bad.iter().take(24).cloned().collect::<Vec<_>>().join(" "));
            runs.push(a);
            runs.push(b);
        }
    } else if std::env::var_os("LAB_TUNE").is_some() {
        for (kind, gate, erb_max, df_max) in [("stock", -10.0, 30.0, 20.0), ("no gate", -100.0, 30.0, 20.0), ("steady", -100.0, 100.0, 100.0)] {
            for limit in [0.0f32, 30.0, 24.0, 18.0] {
                let floor = if limit == 0.0 { 0.0 } else { 10f32.powf(-limit / 20.0) };
                let mut own = dfnet::State::new(dfnet::Tune { gate, erb_max, df_max, floor }).expect("model");
                runs.push(run(&format!("{kind} -{limit}"), &format!("{}-{limit}.wav", kind.replace(' ', "")), &x, |b| own.process_frame(b)));
            }
        }
    } else if std::env::var_os("LAB_ALL").is_some() {
        for gate in [-10.0, -60.0] {
            for limit in [100.0, 24.0, 15.0] {
                for gain in [0.0, 12.0] {
                    runs.push(deep(&format!("D g{gate} l{limit} +{gain}"), "variant.wav", &x, gate, limit, gain));
                }
            }
        }
    } else {
        runs.push(deep("DeepFilterNet 3", "deepfilternet.wav", &x, -10.0, 100.0, 0.0));
        let mut own = dfnet::State::new(dfnet::VOICE).expect("model");
        runs.push(run("WeyrdRGB's own", "deepfilternet-weyrdrgb.wav", &x, |b| own.process_frame(b)));
        // as the app runs it: with what brings back lost voices
        let mut own = rnnoise::Denoiser::deep(48000);
        runs.push(run("WeyrdRGB's own, voices brought back", "voice.wav", &x, |b| own.process(b, 1)));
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
