//! Lighting effects: the colours of a device's LEDs at a moment. Pure functions of time and of what
//! the PC plays and shows, so devices
//! with the same look stay in step with each other.

use serde::{Deserialize, Serialize};

use super::{
    Rgb,
    screen::{COLUMNS, Screen},
    sound::{BANDS, Sound},
};

pub const EFFECTS: [&str; 22] = [
    "static", "gradient", "breathe", "heartbeat", "fade", "wave", "wipe", "chase", "comet", "scanner", "twinkle", "fire", "aurora", "ocean", "cycle", "rainbow", "off", "pulse",
    "meter", "spectrum", "party", "screen",
];

/// What the PC plays and shows, for the effects that follow it.
#[derive(Clone, Debug, Default)]
pub struct Around {
    pub sound: Sound,
    pub screen: Screen,
    /// what a game shows (live/mod.rs)
    pub live: Screen,
}

/// What a device shows.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Look {
    /// one of EFFECTS
    pub fx: String,
    /// "#RRGGBB"
    pub c1: String,
    /// the second colour ("gradient", "fade", "wave", "wipe", "chase", "meter")
    pub c2: String,
    /// 1..100
    pub speed: i32,
}

impl Default for Look {
    fn default() -> Self {
        Look { fx: "static".into(), c1: "#8A2BFF".into(), c2: "#00D0FF".into(), speed: 50 }
    }
}

impl Look {
    pub fn animated(&self) -> bool {
        !matches!(self.fx.as_str(), "static" | "gradient" | "off")
    }

    /// It follows what the PC plays.
    pub fn hears(&self) -> bool {
        matches!(self.fx.as_str(), "pulse" | "meter" | "spectrum" | "party")
    }

    /// It copies the main screen.
    pub fn sees(&self) -> bool {
        self.fx == "screen"
    }
}

/// "#RRGGBB" → colour.
pub fn parse_color(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Seconds one round of the effect takes: 12 s at speed 1, 1.5 s at speed 100.
pub fn period(speed: i32) -> f64 {
    let x = (speed.clamp(1, 100) - 1) as f64 / 99.0;
    12.0 * (1.5f64 / 12.0).powf(x)
}

/// The colours of `leds` LEDs, `phase` rounds into the effect; `brightness` 0..100.
pub fn frame(look: &Look, leds: usize, phase: f64, brightness: i32, around: &Around) -> Vec<Rgb> {
    let heard = &around.sound;
    let color = |s: &str| parse_color(s).unwrap_or([255, 255, 255]);
    let level = brightness.clamp(0, 100) as f64 / 100.0;
    // 0 → 1 → 0 over a round
    let wave = 0.5 - 0.5 * (phase * std::f64::consts::TAU).cos();
    let whole = |c: Rgb, k: f64| vec![scale(c, k * level); leds];
    let (c1, c2) = (color(&look.c1), color(&look.c2));
    // each LED by its number and its place, 0..1, along the device
    let each = |f: &dyn Fn(usize, f64) -> Rgb| (0..leds).map(|i| scale(f(i, (i as f64 + 0.5) / leds as f64), level)).collect();
    // how far into the round, 0..1
    let round = phase.rem_euclid(1.0);
    match look.fx.as_str() {
        "off" => vec![[0; 3]; leds],
        "breathe" => whole(color(&look.c1), wave),
        "fade" => whole(mix(color(&look.c1), color(&look.c2), wave), 1.0),
        "cycle" => whole(hue(phase), 1.0),
        "gradient" => each(&|i, _| mix(c1, c2, i as f64 / (leds.max(2) - 1) as f64)),
        "heartbeat" => {
            let beat = |at: f64| (-((round - at) / 0.06).powi(2)).exp();
            whole(c1, (beat(0.2) + 0.6 * beat(0.45)).min(1.0))
        }
        "wave" => each(&|_, x| mix(c1, c2, 0.5 - 0.5 * ((x - phase) * std::f64::consts::TAU).cos())),
        // the first colour runs over the second one, then the other way round
        "wipe" => each(&|i, _| {
            let k = ((round * 2.0).fract() * leds as f64 - i as f64).clamp(0.0, 1.0);
            if round < 0.5 { mix(c2, c1, k) } else { mix(c1, c2, k) }
        }),
        // dots four LEDs apart
        "chase" => each(&|i, _| {
            let d = (i as f64 / 4.0 - phase * 4.0).rem_euclid(1.0);
            mix(c2, c1, (1.0 - d.min(1.0 - d) * 4.0).max(0.0))
        }),
        "comet" => each(&|_, x| {
            let behind = (phase - x).rem_euclid(1.0);
            scale(c1, (1.0 - behind / 0.5).max(0.0).powi(2))
        }),
        "scanner" => each(&|_, x| {
            let far = (x - (1.0 - (round * 2.0 - 1.0).abs())).abs();
            scale(c1, (1.0 - far / (1.5 / leds as f64).max(0.15)).max(0.0))
        }),
        // every LED lights up now and then on its own
        "twinkle" => each(&|i, _| {
            let t = phase * 2.0 + random(i as i64, 0);
            let lit = random(i as i64, t.floor() as i64 + 1) < 0.45;
            scale(c1, if lit { (t.fract() * std::f64::consts::PI).sin().powi(2) } else { 0.0 })
        }),
        "fire" => each(&|i, _| {
            let heat = 0.35 + 0.65 * (0.6 * noise(phase * 12.0, i as i64) + 0.4 * noise(phase * 5.0, -1));
            scale([255, (heat * heat * 150.0) as u8, (heat.powi(4) * 25.0) as u8], heat)
        }),
        "aurora" => each(&|_, x| {
            let h = 0.33 + 0.45 * noise(x * 2.0 + phase, 1);
            scale(hue(h), 0.25 + 0.75 * noise(x * 3.0 - phase * 1.5, 2))
        }),
        "ocean" => each(&|_, x| {
            let k = noise(x * 3.0 + phase * 2.0, 3);
            scale(mix([0, 20, 160], [0, 220, 200], k), 0.4 + 0.6 * noise(x * 4.0 - phase * 2.0, 4))
        }),
        // those that follow sound keep a glow while nothing plays
        "pulse" => whole(c1, 0.06 + 0.94 * heard.beat.max(0.5 * heard.level * heard.level) as f64),
        "meter" => each(&|i, x| scale(mix(c1, c2, x), 0.04 + 0.96 * (heard.level as f64 * leds as f64 - i as f64).clamp(0.0, 1.0))),
        "spectrum" => each(&|_, x| {
            let at = x * (BANDS - 1) as f64;
            let (i, k) = (at as usize, at.fract());
            let v = heard.bands[i] as f64 * (1.0 - k) + heard.bands[(i + 1).min(BANDS - 1)] as f64 * k;
            scale(hue(x * 0.85), 0.04 + 0.96 * v * v)
        }),
        // "live" is no effect to choose: it covers the chosen one
        fx @ ("screen" | "live") => each(&|_, x| {
            let from = if fx == "live" { &around.live } else { &around.screen };
            let at = (x * COLUMNS as f64 - 0.5).clamp(0.0, (COLUMNS - 1) as f64);
            let (i, k) = (at as usize, at.fract() as f32);
            let (a, b) = (from[i], from[(i + 1).min(COLUMNS - 1)]);
            std::array::from_fn(|c| ((a[c] * (1.0 - k) + b[c] * k) * 255.0).round() as u8)
        }),
        // another colour with every beat, far from the last one
        "party" => whole(hue(heard.beats as f64 * 0.382), 0.2 + 0.8 * heard.beat as f64),
        "rainbow" => (0..leds).map(|i| scale(hue(phase + i as f64 / leds as f64), level)).collect(),
        _ => whole(color(&look.c1), 1.0),
    }
}

/// A number 0..1, always the same one for these two.
fn random(a: i64, b: i64) -> f64 {
    let mut h = (a as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (b as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((h ^ (h >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// Random numbers 0..1 at whole `x`, smooth between them; another curve for each `seed`.
fn noise(x: f64, seed: i64) -> f64 {
    let (at, k) = (x.floor(), x - x.floor());
    let k = k * k * (3.0 - 2.0 * k);
    let (a, b) = (random(seed, at as i64), random(seed, at as i64 + 1));
    a + (b - a) * k
}

fn scale(c: Rgb, k: f64) -> Rgb {
    c.map(|v| (v as f64 * k).round() as u8)
}

fn mix(a: Rgb, b: Rgb, k: f64) -> Rgb {
    std::array::from_fn(|i| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * k).round() as u8)
}

/// A full-strength colour of the wheel; h in rounds (0 and 1 — red).
fn hue(h: f64) -> Rgb {
    let part = |offset: f64| {
        let x = ((h + offset).rem_euclid(1.0) * 6.0 - 3.0).abs() - 1.0;
        (x.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    [part(0.0), part(2.0 / 3.0), part(1.0 / 3.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(look: &Look, leds: usize, phase: f64, brightness: i32) -> Vec<Rgb> {
        super::frame(look, leds, phase, brightness, &Around::default())
    }

    fn look(fx: &str) -> Look {
        Look { fx: fx.into(), c1: "#FF8000".into(), c2: "#0000FF".into(), speed: 50 }
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#ff8000"), Some([255, 128, 0]));
        for bad in ["", "ff8000", "#fff", "#gg0000", "#ff80000", "#+f8000"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
        assert_eq!([hue(0.0), hue(1.0 / 3.0), hue(2.0 / 3.0)], [[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
    }

    #[test]
    fn frames() {
        assert_eq!(frame(&look("static"), 2, 0.7, 100), [[255, 128, 0]; 2]);
        assert_eq!(frame(&look("static"), 1, 0.0, 50), [[128, 64, 0]]);
        assert_eq!(frame(&look("off"), 1, 0.0, 100), [[0, 0, 0]]);
        assert_eq!(frame(&look("breathe"), 1, 0.0, 100), [[0, 0, 0]]);
        assert_eq!(frame(&look("breathe"), 1, 0.5, 100), [[255, 128, 0]]);
        assert_eq!(frame(&look("fade"), 1, 0.0, 100), [[255, 128, 0]]);
        assert_eq!(frame(&look("fade"), 1, 0.5, 100), [[0, 0, 255]]);
        assert_eq!(frame(&look("gradient"), 3, 0.7, 100), [[255, 128, 0], [128, 64, 128], [0, 0, 255]]);
        assert_eq!(frame(&look("gradient"), 1, 0.0, 100), [[255, 128, 0]]);
        // half of the way over the LEDs, then all of it
        assert_eq!(frame(&look("wipe"), 2, 0.25, 100), [[255, 128, 0], [0, 0, 255]]);
        assert_eq!(frame(&look("wipe"), 2, 0.5, 100), [[255, 128, 0]; 2]);
        assert_eq!(frame(&look("chase"), 4, 0.0, 100)[..2], [[255, 128, 0], [0, 0, 255]]);
        let r = frame(&look("rainbow"), 3, 0.0, 100);
        assert_eq!(r, [[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
    }

    #[test]
    fn every_effect_fits_any_device() {
        for fx in EFFECTS {
            for n in [0, 1, 500] {
                assert_eq!(frame(&look(fx), n, 0.3, 100).len(), n);
                assert!(frame(&look(fx), n, 0.3, 0).iter().all(|c| *c == [0; 3]), "{fx}: dark at 0%");
            }
        }
    }

    /// What moves is seen on a light with a single LED too, without jumps from one picture to the next.
    #[test]
    fn moving_effects_move() {
        for fx in EFFECTS.into_iter().filter(|f| look(f).animated() && !look(f).hears() && !look(f).sees()) {
            for n in [1, 6, 48] {
                let all: Vec<_> = (0..800).map(|i| frame(&look(fx), n, i as f64 / 200.0, 100)).collect();
                assert!(all.iter().any(|f| *f != all[0]), "{fx} stands still on {n}");
                let lit = all.iter().flatten().flatten().any(|v| *v > 100);
                assert!(lit, "{fx} is too dark on {n}");
            }
        }
    }

    #[test]
    fn sound_effects_follow_sound() {
        let loud = Around { sound: Sound { bands: [1.0; BANDS], level: 1.0, beat: 1.0, beats: 1 }, ..Default::default() };
        let sum = |f: Vec<Rgb>| f.iter().flatten().map(|v| *v as u32).sum::<u32>();
        for fx in EFFECTS.into_iter().filter(|f| look(f).hears()) {
            for n in [1, 6, 48] {
                let quiet = sum(frame(&look(fx), n, 0.0, 100));
                assert!(quiet > 0 && sum(super::frame(&look(fx), n, 0.0, 100, &loud)) > 3 * quiet, "{fx} on {n}");
            }
        }
        // half as loud: the first half of the LEDs
        let half = Around { sound: Sound { level: 0.5, ..Default::default() }, ..Default::default() };
        let f = super::frame(&look("meter"), 4, 0.0, 100, &half);
        assert!(f[1].iter().any(|v| *v > 100) && f[2].iter().all(|v| *v < 12), "{f:?}");
    }

    #[test]
    fn the_screen_from_left_to_right() {
        let mut a = Around::default();
        a.screen[..COLUMNS / 2].fill([1.0, 0.0, 0.0]);
        a.screen[COLUMNS / 2..].fill([0.0, 0.0, 1.0]);
        let f = super::frame(&look("screen"), 6, 0.0, 100, &a);
        assert_eq!((f[0], f[5]), ([255, 0, 0], [0, 0, 255]));
        assert_eq!(super::frame(&look("screen"), 1, 0.0, 50, &a), [[64, 0, 64]]);
    }

    #[test]
    fn random_numbers() {
        let all: Vec<f64> = (0..1000).map(|i| random(i % 10, i / 10)).collect();
        assert!(all.iter().all(|v| (0.0..1.0).contains(v)));
        assert!((all.iter().sum::<f64>() / 1000.0 - 0.5).abs() < 0.05);
        assert!((noise(3.0, 1) - noise(2.9999, 1)).abs() < 0.01);
    }

    #[test]
    fn speed() {
        assert!((period(1) - 12.0).abs() < 1e-9 && (period(100) - 1.5).abs() < 1e-9);
        assert!(period(80) < period(20));
        assert_eq!(period(0), period(1));
    }
}
