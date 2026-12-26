//! Lighting effects: the colours of a device's LEDs at a moment. Pure functions of time, so devices
//! with the same look stay in step with each other.

use serde::{Deserialize, Serialize};

use super::Rgb;

pub const EFFECTS: [&str; 6] = ["static", "breathe", "fade", "cycle", "rainbow", "off"];

/// What a device shows.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Look {
    /// one of EFFECTS
    pub fx: String,
    /// "#RRGGBB"
    pub c1: String,
    /// the second colour ("fade")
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
        !matches!(self.fx.as_str(), "static" | "off")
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
pub fn frame(look: &Look, leds: usize, phase: f64, brightness: i32) -> Vec<Rgb> {
    let color = |s: &str| parse_color(s).unwrap_or([255, 255, 255]);
    let level = brightness.clamp(0, 100) as f64 / 100.0;
    // 0 → 1 → 0 over a round
    let wave = 0.5 - 0.5 * (phase * std::f64::consts::TAU).cos();
    let whole = |c: Rgb, k: f64| vec![scale(c, k * level); leds];
    match look.fx.as_str() {
        "off" => vec![[0; 3]; leds],
        "breathe" => whole(color(&look.c1), wave),
        "fade" => whole(mix(color(&look.c1), color(&look.c2), wave), 1.0),
        "cycle" => whole(hue(phase), 1.0),
        "rainbow" => (0..leds).map(|i| scale(hue(phase + i as f64 / leds as f64), level)).collect(),
        _ => whole(color(&look.c1), 1.0),
    }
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

    #[test]
    fn speed() {
        assert!((period(1) - 12.0).abs() < 1e-9 && (period(100) - 1.5).abs() < 1e-9);
        assert!(period(80) < period(20));
        assert_eq!(period(0), period(1));
    }
}
