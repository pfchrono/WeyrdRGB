//! HyperX keyboards, mice, mouse mats and microphones. Protocols after OpenRGB's HyperX controllers by
//! Adam Honse, KundaPanda, Derek Huber, Volodymyr Nazarchuk, Mike White, carlos jordao, Ricardo Amorim,
//! Santeri Pikarinen, Morgan Guimard, Matt Silva and Logan Phillips (GPL-2.0-or-later).
//!
//! Only what shows a colour now is used; the commands that store one in the device are left out. Most of
//! them go back to their own lights soon after the last report, so the last frame is repeated until
//! `release`, and nothing has to be sent to give the lights back. Only the Pulsefire Dart keeps the last colours.

use std::time::{Duration, Instant};

use super::{Driver, HidIface, KEYBOARD, Link, MICROPHONE, MOUSE, MOUSEMAT, Model, Rgb, Zone, fixed, model};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    AlloyElite,
    AlloyElite2,
    AlloyFps,
    Origins,
    Origins60,
    Origins65,
    OriginsCore,
    Origins2,
    Eve,
    Surge,
    /// one light: FPS Pro and Core
    FpsPro,
    Dart,
    Raid,
    Haste,
    Mat,
    /// two lights only
    MatXl,
    Quadcast,
    Quadcast2,
}

use Family::*;

pub struct Spec {
    pub model: Model,
    family: Family,
}

/// Kingston, and HP that bought the brand.
const KINGSTON: u16 = 0x0951;
const HP: u16 = 0x03f0;

/// An interface number may have several collections: only one that takes reports of this length is right.
const fn lengths(f: Family) -> (u16, u16) {
    match f {
        AlloyElite | AlloyFps | Surge | FpsPro | Raid => (0, 264),
        AlloyElite2 | Origins | Origins60 | Origins65 | Haste | Mat | MatXl | Quadcast => (0, 65),
        OriginsCore | Dart => (65, 0),
        // OpenRGB hands over a 65th byte, always zero, for the first two
        Origins2 | Eve | Quadcast2 => (64, 0),
    }
}

/// `page` and `usage` 0: OpenRGB does not look at them.
const fn spec(vid: u16, pid: u16, kind: u32, name: &'static str, mi: i32, page: u16, usage: u16, family: Family) -> Spec {
    let (out, feat) = lengths(family);
    let usage = match (page, usage) {
        (0, _) => None,
        (_, 0) => Some((page, super::ANY)),
        _ => Some((page, usage)),
    };
    Spec { model: Model { mi: Some(mi), usage, out, feat, ..model(vid, pid, kind, name, open) }, family }
}

#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
    spec(KINGSTON, 0x16be, KEYBOARD, "HyperX Alloy Elite RGB", 2, 0xff01, 0, AlloyElite),
    spec(KINGSTON, 0x1711, KEYBOARD, "HyperX Alloy Elite 2", 3, 0xff90, 0, AlloyElite2),
    spec(HP, 0x058f, KEYBOARD, "HyperX Alloy Elite 2 (HP)", 3, 0xff90, 0, AlloyElite2),
    spec(KINGSTON, 0x16dc, KEYBOARD, "HyperX Alloy FPS RGB", 2, 0xff01, 0, AlloyFps),
    spec(KINGSTON, 0x16e5, KEYBOARD, "HyperX Alloy Origins", 3, 0, 0, Origins),
    spec(HP, 0x0591, KEYBOARD, "HyperX Alloy Origins (HP)", 3, 0xff90, 0, Origins),
    spec(KINGSTON, 0x1734, KEYBOARD, "HyperX Alloy Origins 60", 3, 0, 0, Origins60),
    spec(HP, 0x0c8e, KEYBOARD, "HyperX Alloy Origins 60 (HP)", 3, 0, 0, Origins60),
    spec(HP, 0x038f, KEYBOARD, "HyperX Alloy Origins 65 (HP)", 3, 0, 0, Origins65),
    spec(KINGSTON, 0x16e6, KEYBOARD, "HyperX Alloy Origins Core", 2, 0, 0, OriginsCore),
    spec(HP, 0x098f, KEYBOARD, "HyperX Alloy Origins Core (HP)", 2, 0, 0, OriginsCore),
    spec(HP, 0x0cc2, KEYBOARD, "HyperX Origins 2 65 (HP)", 3, 0, 0, Origins2),
    spec(HP, 0x08c2, KEYBOARD, "HyperX Eve 1800 (HP)", 2, 0, 0, Eve),
    spec(KINGSTON, 0x16d3, MOUSE, "HyperX Pulsefire Surge", 1, 0xff01, 0, Surge),
    spec(HP, 0x0490, MOUSE, "HyperX Pulsefire Surge (HP)", 1, 0xff01, 0, Surge),
    spec(KINGSTON, 0x16d7, MOUSE, "HyperX Pulsefire FPS Pro", 1, 0xff01, 0, FpsPro),
    spec(KINGSTON, 0x16de, MOUSE, "HyperX Pulsefire Core", 1, 0xff01, 0, FpsPro),
    spec(HP, 0x0d8f, MOUSE, "HyperX Pulsefire Core (HP)", 1, 0xff01, 0, FpsPro),
    spec(KINGSTON, 0x16e1, MOUSE, "HyperX Pulsefire Dart (Wireless)", 2, 0xff00, 0, Dart),
    spec(HP, 0x068e, MOUSE, "HyperX Pulsefire Dart (Wireless)", 2, 0xff00, 0, Dart),
    spec(KINGSTON, 0x16e2, MOUSE, "HyperX Pulsefire Dart (Wired)", 1, 0xff13, 0, Dart),
    spec(HP, 0x088e, MOUSE, "HyperX Pulsefire Dart (Wired)", 1, 0xff13, 0, Dart),
    spec(KINGSTON, 0x16e4, MOUSE, "HyperX Pulsefire Raid", 1, 0xff01, 1, Raid),
    spec(KINGSTON, 0x1727, MOUSE, "HyperX Pulsefire Haste", 3, 0xff90, 0, Haste),
    spec(HP, 0x0f8f, MOUSE, "HyperX Pulsefire Haste", 3, 0xff90, 0, Haste),
    spec(KINGSTON, 0x1705, MOUSEMAT, "HyperX Fury Ultra", 0, 0, 0, Mat),
    spec(HP, 0x0f8d, MOUSEMAT, "HyperX Pulsefire Mat", 1, 0xff90, 0xff00, Mat),
    spec(KINGSTON, 0x1741, MOUSEMAT, "HyperX Pulsefire Mat RGB Mouse Pad XL", 1, 0xff90, 0xff00, MatXl),
    spec(KINGSTON, 0x171f, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x0f8b, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x068c, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x0294, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x028c, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x048c, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x0d8b, MICROPHONE, "HyperX Quadcast S", 0, 0, 0, Quadcast),
    spec(HP, 0x098c, MICROPHONE, "HyperX DuoCast", 0, 0, 0, Quadcast),
    spec(HP, 0x02b5, MICROPHONE, "HyperX QuadCast 2 S", 1, 0xff13, 0xff00, Quadcast2),
];

const NO: u8 = 0xff;
/// Which LED is where on each keyboard, row by row, and how wide a row is.
type Grid = (usize, &'static [u8]);

/// The keys of the Alloy Elite and FPS.
#[rustfmt::skip]
const ALLOY: Grid = (23, &[
    0, NO, 16, 30, 44, 54, NO, 65, 75, 84, 95, NO, 8, 23, 38, 6, 22, 36, 49, NO, NO, NO, NO,
    1, 17, 31, 45, 55, 66, 76, 85, 96, 9, 24, NO, 39, 7, 37, NO, 60, 70, 80, 52, 63, 73, 82,
    2, NO, 18, 32, 46, 56, NO, 67, 77, 86, 97, 10, 25, 40, 90, 101, 50, 61, 71, 51, 62, 72, 93,
    3, NO, 19, 33, 47, 57, NO, 68, 78, 87, 98, 11, 26, 41, 28, 14, NO, NO, NO, 92, 103, 53, NO,
    4, 20, 34, 48, 58, 69, NO, 79, NO, 88, 99, 12, 27, 42, 81, NO, NO, 102, NO, 64, 74, 83, 104,
    5, 21, 35, NO, NO, NO, NO, 59, NO, NO, NO, NO, 89, 100, 13, 91, 15, 29, 43, 94, NO, 105, NO,
]);
/// The Alloy Elite 2: media keys and strip above the keys.
#[rustfmt::skip]
const ELITE2: Grid = (22, &[
    NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, NO, 104, 107, 108, 98, NO, NO,
    110, 111, 112, 113, NO, 114, 115, 116, NO, 117, 118, 119, 120, NO, 121, 122, 123, NO, 124, 125, 126, 127,
    0, 12, 18, 23, 28, NO, 34, 39, 44, 50, 56, 62, 66, 70, NO, 76, 80, 85, NO, NO, NO, NO,
    1, 7, 13, 19, 24, 29, 35, 40, 45, 51, 57, 63, 67, 71, NO, 77, 81, 86, 89, 94, 99, 105,
    2, NO, 8, 14, 20, 25, 30, 36, 41, 46, 52, 58, 64, 68, 72, 78, 82, 87, 90, 95, 100, 106,
    3, NO, 9, 15, 21, 26, 31, 37, 42, 47, 53, 59, 65, 69, 73, NO, NO, NO, 91, 96, 101, NO,
    4, 6, NO, 10, 16, 22, 27, 32, 38, 43, 48, 54, 60, 74, NO, NO, 83, NO, 92, 97, 102, 109,
    5, 11, 17, NO, NO, NO, NO, 33, NO, NO, NO, 49, 61, 55, 75, 79, 84, 88, 93, NO, 103, NO,
]);
/// F12 (71) is there twice in OpenRGB too; the first place is right.
#[rustfmt::skip]
const ORIGINS: Grid = (23, &[
    0, NO, 12, 18, 23, 28, NO, 34, 39, 44, 50, NO, 55, 61, 65, 71, 77, 81, 86, NO, NO, NO, NO,
    1, 7, 13, 19, 24, 29, 35, 40, 45, 51, 56, NO, 62, 66, 71, 72, 78, 82, 87, 90, 95, 99, 104,
    2, NO, 8, 14, 20, 25, NO, 30, 36, 41, 46, 52, 57, 63, 67, 73, 79, 83, 88, 91, 96, 100, 105,
    3, NO, 9, 15, 21, 26, NO, 31, 37, 42, 47, 53, 58, 64, 68, 74, NO, NO, NO, 92, 97, 101, NO,
    4, 6, 10, 16, 22, 27, NO, 32, NO, 38, 43, 48, 54, 59, 69, 75, NO, 84, NO, 93, 98, 102, 106,
    5, 11, 17, NO, NO, NO, NO, 33, NO, NO, NO, NO, 49, 60, 70, 76, 80, 85, 89, 94, NO, 103, NO,
]);
#[rustfmt::skip]
const ORIGINS60: Grid = (14, &[
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15,
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, NO, 43,
    44, NO, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, NO, 57,
    58, 59, 60, 61, NO, NO, 62, NO, NO, 63, 64, 65, 66, 70,
]);
#[rustfmt::skip]
const ORIGINS65: Grid = (15, &[
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 69,
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 70,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, NO, 43, 71,
    44, NO, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 57, 73, 72,
    58, 59, 60, 61, NO, NO, 62, NO, NO, 63, 64, 68, 74, 75, 76,
]);
#[rustfmt::skip]
const ORIGINS2: Grid = (15, &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14,
    15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, NO, 29,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44,
    45, 61, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 59,
    60, 62, 63, 65, NO, NO, 66, NO, NO, 68, 69, 70, 71, 72, 73,
]);
/// The Origins Core by the numbers of its LEDs: all 94, so that keys of any country are lit (83 is Brazilian).
#[rustfmt::skip]
const CORE: Grid = (17, &[
    0, NO, 1, 2, 3, 4, 5, 6, 7, 48, 49, 50, 51, 52, 53, 54, 55,
    8, 9, 10, 11, 12, 13, 14, 15, 16, 56, 57, 58, 59, 60, 61, 62, 63,
    17, 18, 19, 20, 21, 22, 23, 24, 64, 65, 66, 67, 68, 69, 70, 71, 72,
    25, 26, 27, 28, 29, 30, 31, 32, 73, 74, 75, 76, 77, 78, NO, NO, NO,
    33, 34, 35, 36, 37, 38, 39, 40, 79, 80, 81, 82, 83, 84, NO, 85, NO,
    41, 42, 43, NO, NO, NO, 45, NO, NO, NO, 86, 87, 88, 89, 90, 91, 92,
]);
/// The microphone unrolled: six columns of the front, six of the back.
#[rustfmt::skip]
const QUADCAST2: Grid = (12, &[
    26, 27, 44, 45, 62, 63, 80, 81, 98, 99, 8, 9,
    25, 28, 43, 46, 61, 64, 79, 82, 97, 100, 7, 10,
    24, 29, 42, 47, 60, 65, 78, 83, 96, 101, 6, 11,
    23, 30, 41, 48, 59, 66, 77, 84, 95, 102, 5, 12,
    22, 31, 40, 49, 58, 67, 76, 85, 94, 103, 4, 13,
    21, 32, 39, 50, 57, 68, 75, 86, 93, 104, 3, 14,
    20, 33, 38, 51, 56, 69, 74, 87, 92, 105, 2, 15,
    19, 34, 37, 52, 55, 70, 73, 88, 91, 106, 1, 16,
    18, 35, 36, 53, 54, 71, 72, 89, 90, 107, 0, 17,
]);
/// The strip under the media keys of the first Alloy Elite, as on the second, and those four keys.
const ELITE_MORE: [u8; 22] = [0, 1, 2, 3, 5, 6, 7, 9, 10, 11, 12, 14, 15, 16, 18, 19, 20, 21, 16, 17, 18, 19];

/// Places without an LED among those the Alloy Elite 2 and the Alloy Origins are sent.
const ELITE2_SKIP: &[usize] = &[23, 29, 41, 47, 70, 71, 76, 77, 87, 88, 93, 99, 100, 102, 108, 113];
const ORIGINS_SKIP: &[usize] = &[23, 29, 41, 47, 59, 70, 71, 87, 88, 93, 99, 100, 102, 108, 113, 114, 120, 123, 124];

/// Where in the report of one colour channel the Alloy Elite and FPS take each key.
#[rustfmt::skip]
const KEYS: [u8; 106] = [
    0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d,
    0x1e, 0x20, 0x21, 0x22, 0x23, 0x24, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f, 0x30, 0x31, 0x32, 0x33, 0x34, 0x37,
    0x38, 0x39, 0x3a, 0x3b, 0x3c, 0x3e, 0x3f, 0x41, 0x44, 0x45, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f, 0x51, 0x54, 0x55, 0x58,
    0x59, 0x5a, 0x5b, 0x5c, 0x5e, 0x5f, 0x61, 0x64, 0x65, 0x68, 0x69, 0x6a, 0x6b, 0x6c, 0x6e, 0x6f, 0x74, 0x75, 0x78, 0x79, 0x7a, 0x7b,
    0x7c, 0x7d, 0x7e, 0x7f, 0x81, 0x84, 0x85, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e, 0x8f, 0x91, 0x94, 0x95,
];
/// The same for the strip and the media keys of the Alloy Elite: all three channels in one report.
#[rustfmt::skip]
const MORE: [[u8; 22]; 3] = [
    [0x08, 0x48, 0x88, 0x09, 0x89, 0x0a, 0x8a, 0x0b, 0x8b, 0x0c, 0x8c, 0x0d, 0x8d, 0x0e, 0x8f, 0x8e, 0x0f, 0x4f, 0x92, 0x13, 0x93, 0x12],
    [0x29, 0x28, 0x78, 0x19, 0x79, 0x1a, 0x7a, 0x1b, 0x7b, 0x1c, 0x7c, 0x1d, 0x7d, 0x1e, 0x6e, 0x7e, 0x1f, 0x6f, 0x82, 0x23, 0x83, 0x22],
    [0x39, 0x38, 0x68, 0x3a, 0x69, 0x2a, 0x6a, 0x2b, 0x6b, 0x2c, 0x6c, 0x2d, 0x6d, 0x2e, 0x5e, 0x5d, 0x2f, 0x5f, 0x72, 0x33, 0x73, 0x32],
];

const REPEAT: Duration = Duration::from_millis(50);
const REPEAT_SLOW: Duration = Duration::from_secs(1);
/// How long the QuadCast 2 S may take to answer a report: all lights share one thread.
const ANSWER: Duration = Duration::from_millis(100);
/// So many silent frames in a row, and it is let go.
const PATIENCE: u32 = 3;

struct HyperX {
    w: Link,
    family: Family,
    /// when the last report went out
    sent: Option<Instant>,
    /// the frame to repeat, and when it was sent; None — the lights are not ours
    shown: Option<(Instant, Vec<Rgb>)>,
    /// frames in a row without an answer
    silent: u32,
}

fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = SPECS.iter().find(|s| (s.model.vid, s.model.pid) == (h.vid, h.pid)).ok_or("not in the list")?.family;
    Ok(Box::new(HyperX { w, family, sent: None, shown: None, silent: 0 }))
}

/// A report of `len` bytes that starts with `head`.
fn report(len: usize, head: &[u8]) -> Vec<u8> {
    let mut r = head.to_vec();
    r.resize(len, 0);
    r
}

/// Colours for 16 lights, each after a mark.
fn marked(colors: &[Rgb]) -> Vec<u8> {
    let mut r = vec![0];
    r.extend(colors.iter().flat_map(|c| [0x81, c[0], c[1], c[2]]));
    report(65, &r)
}

/// The colours with black in the places that have no LED.
fn spread(colors: &[Rgb], skip: &[usize]) -> Vec<Rgb> {
    let mut all = Vec::with_capacity(colors.len() + skip.len());
    for c in colors {
        while skip.contains(&all.len()) {
            all.push([0; 3]);
        }
        all.push(*c);
    }
    all
}

impl HyperX {
    fn leds(&self) -> usize {
        self.zones().iter().map(|z| z.leds as usize).sum()
    }

    /// The least time between two reports.
    fn gap(&self) -> Duration {
        Duration::from_millis(match self.family {
            Quadcast => 15,
            AlloyFps | Raid => 10,
            AlloyElite => 5,
            Dart => 2,
            _ => 0,
        })
    }

    /// How often a frame is repeated; None — it stays by itself.
    fn repeat(&self) -> Option<Duration> {
        match self.family {
            Dart => None,
            AlloyElite2 | Raid | Quadcast2 => Some(REPEAT_SLOW),
            _ => Some(REPEAT),
        }
    }

    fn pace(&mut self) {
        if let Some(t) = self.sent {
            std::thread::sleep(self.gap().saturating_sub(t.elapsed()));
        }
    }

    fn feature(&mut self, r: &[u8]) -> Result<(), String> {
        self.pace();
        let done = self.w.feature(r);
        self.sent = Some(Instant::now());
        done
    }

    fn output(&mut self, r: &[u8]) -> Result<(), String> {
        self.pace();
        let done = self.w.write(r);
        self.sent = Some(Instant::now());
        done
    }

    /// `packets` reports of 16 lights; those past the last light hold `rest`.
    fn direct(&mut self, count: u8, all: &[Rgb], packets: usize, rest: &[Rgb]) -> Result<(), String> {
        self.feature(&report(65, &[0, 0x04, 0xf2, 0, 0, 0, 0, 0, 0, count]))?;
        let mut parts = all.chunks(16);
        (0..packets).try_for_each(|_| self.feature(&marked(parts.next().unwrap_or(rest))))
    }

    /// One report for each colour channel, the keys at their places.
    fn channels(&mut self, colors: &[Rgb]) -> Result<(), String> {
        for ch in 0..3u8 {
            let mut r = report(264, &[0x07, 0x16, ch + 1, 0xa0]);
            KEYS.iter().zip(colors).for_each(|(at, c)| r[usize::from(*at)] = c[usize::from(ch)]);
            self.feature(&r)?;
        }
        Ok(())
    }

    /// The colours, 20 in a report, after one that opens the frame.
    /// False — the device fell silent, and the rest was not sent.
    fn pages(&mut self, count: u8, colors: &[Rgb]) -> Result<bool, String> {
        if !self.page(&[0x44, 0x01, count])? {
            return Ok(false);
        }
        for (i, part) in (0u8..).zip(colors.chunks(20)) {
            let mut r = vec![0x44, 0x02, i, 0];
            r.extend(part.iter().flatten());
            if !self.page(&r)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// False — the microphone, which answers each report, is silent.
    fn page(&mut self, r: &[u8]) -> Result<bool, String> {
        self.output(&report(64, r))?;
        Ok(self.family != Quadcast2 || self.answered(r))
    }

    /// The microphone repeats the first two bytes of a report in its answer.
    fn answered(&self, r: &[u8]) -> bool {
        let end = Instant::now() + ANSWER;
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            let Some(a) = (left > 0).then(|| self.w.read(left)).flatten() else { return false };
            // OpenRGB counts from the report number, unless that is 0
            let a = a.strip_prefix(&[0]).unwrap_or(&a);
            if a.get(14..16) == Some(&r[..2]) {
                return true;
            }
        }
    }

    fn frame(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let one = colors.first().copied().unwrap_or_default();
        match self.family {
            AlloyElite2 => self.direct(0, &spread(colors, ELITE2_SKIP), 9, &[]),
            Origins => self.direct(9, &spread(colors, ORIGINS_SKIP), 9, &[[0; 3]]),
            Origins60 | Origins65 => self.direct(5, colors, 5, &[[0; 3]]),
            Mat | MatXl => {
                let mut all = colors.to_vec();
                all.resize(32, [0; 3]);
                self.direct(2, &all, 2, &[])
            }
            AlloyFps => self.channels(colors),
            AlloyElite => {
                self.channels(colors)?;
                let mut r = report(264, &[0x07, 0x16, 0x04, 0xa0]);
                for (ch, places) in MORE.iter().enumerate() {
                    places.iter().zip(colors.iter().skip(KEYS.len())).for_each(|(at, c)| r[usize::from(*at)] = c[ch]);
                }
                self.feature(&r)
            }
            OriginsCore => {
                // six greens, six more, then the reds and the blues of the same twelve
                let mut data = [0u8; 380];
                for (i, c) in colors.iter().enumerate() {
                    let at = i / 12 * 48 + i / 6 % 2 * 8 + i % 6;
                    (data[at], data[at + 16], data[at + 32]) = (c[1], c[0], c[2]);
                }
                (0u8..).zip(data.chunks(60)).try_for_each(|(i, part)| self.output(&[&[0, 0xa2, i, 0, part.len() as u8], part].concat()))
            }
            Origins2 | Eve | Quadcast2 => {
                self.silent = if self.pages(if self.family == Quadcast2 { 6 } else { 4 }, colors)? { 0 } else { self.silent + 1 };
                if self.silent < PATIENCE { Ok(()) } else { Err("no answer".into()) }
            }
            Surge => {
                let mut r = report(264, &[0x07, 0x14, 0, 0xa0]);
                for (i, c) in colors.iter().take(32).enumerate() {
                    (r[0x08 + i], r[0x28 + i], r[0x48 + i]) = (c[0], c[1], c[2]);
                }
                if let Some(logo) = colors.get(32) {
                    r[0x6c..0x6f].copy_from_slice(logo);
                }
                self.feature(&r)
            }
            FpsPro => self.feature(&report(264, &[0x07, 0x0a, one[0], one[1], one[2], 0, 0, 0, 0xa0])),
            Raid => {
                let mut r = report(264, &[0x07, 0x0a, 0, 0, 0, 0, 0, 0, 0xa0]);
                super::put(&mut r[2..8], colors);
                self.feature(&r)
            }
            Haste => {
                self.feature(&report(65, &[0, 0x04, 0xf2, 0, 0, 0, 0, 0, 0x02]))?;
                self.feature(&report(65, &[0, 0x81, one[0], one[1], one[2], 0, 0, 0, 0x02]))
            }
            // wheel, logo; a steady light of full brightness
            Dart => [0x10, 0].iter().zip(colors).try_for_each(|(led, [r, g, b])| self.output(&report(65, &[0, 0xd2, *led, 0, 8, *r, *g, *b, *r, *g, *b, 0x64, 0]))),
            Quadcast => {
                self.feature(&marked(colors))?;
                self.feature(&report(65, &[0, 0x04, 0xf2, 0, 0, 0, 0, 0, 0, 1]))
            }
        }
    }
}

/// The column of each LED; one without a place gets that of the next.
fn columns((wide, grid): Grid, leds: usize) -> Vec<u8> {
    let mut next = 0;
    let mut cols: Vec<u8> = (0..leds)
        .rev()
        .map(|led| {
            next = grid.iter().position(|k| usize::from(*k) == led).map_or(next, |at| (at % wide) as u8);
            next
        })
        .collect();
    cols.reverse();
    cols
}

impl Driver for HyperX {
    fn zones(&self) -> Vec<Zone> {
        let keyboard = |n| vec![fixed("Keyboard", n)];
        match self.family {
            AlloyElite => vec![fixed("Keyboard", 106), fixed("RGB Strip", 18), fixed("Media Keys", 4)],
            AlloyElite2 => keyboard(128),
            AlloyFps => keyboard(106),
            Origins => keyboard(107),
            Origins60 => keyboard(71),
            Origins65 => keyboard(77),
            OriginsCore => keyboard(94),
            Origins2 => keyboard(74),
            Eve => keyboard(10),
            Surge => vec![fixed("LED Strip", 32), fixed("Logo", 1)],
            FpsPro | Haste => vec![fixed("Logo", 1)],
            Dart | Raid => vec![fixed("Scroll Wheel", 1), fixed("Logo", 1)],
            Mat => vec![fixed("Underglow", 15), fixed("LED Strip", 5)],
            MatXl => vec![fixed("Underglow", 2)],
            Quadcast => vec![fixed("Microphone", 2)],
            Quadcast2 => vec![fixed("Microphone", 108)],
        }
    }

    fn columns(&self) -> Vec<u8> {
        let grid = match self.family {
            AlloyElite => return [columns(ALLOY, KEYS.len()), ELITE_MORE.to_vec()].concat(),
            AlloyFps => ALLOY,
            AlloyElite2 => ELITE2,
            Origins => ORIGINS,
            Origins60 => ORIGINS60,
            Origins65 => ORIGINS65,
            OriginsCore => CORE,
            Origins2 => ORIGINS2,
            Quadcast2 => QUADCAST2,
            _ => return Vec::new(),
        };
        columns(grid, self.leds())
    }

    /// Any frame takes the lights over; two keyboards have a brightness of their own on top.
    fn take_control(&mut self) -> Result<(), String> {
        match self.family {
            OriginsCore => self.output(&report(65, &[0, 0xa7, 0, 0, 0x01, 0xff])),
            Eve => self.output(&report(64, &[0x40, 0x01, 0, 0, 0xff])),
            _ => Ok(()),
        }
    }

    fn idle(&mut self) -> Result<(), String> {
        let Some(every) = self.repeat() else { return Ok(()) };
        match self.shown.take() {
            Some((t, colors)) if t.elapsed() > every => self.write(&colors),
            shown => {
                self.shown = shown;
                Ok(())
            }
        }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let colors = &colors[..colors.len().min(self.leds())];
        self.shown = Some((Instant::now(), colors.to_vec()));
        self.frame(colors)
    }

    /// Without the repeated frame the device soon shows its own lights.
    fn release(&mut self) -> Result<(), String> {
        self.shown = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{Wire, model_of, tests::Fake},
        *,
    };

    /// Checks also that a report goes the way it does in OpenRGB, in full length; answers like the QuadCast 2 S.
    #[derive(Clone)]
    struct Strict {
        fake: Fake,
        /// output reports of this length; 0 — feature reports
        out: usize,
        feat: usize,
        mute: bool,
    }

    impl Wire for Strict {
        fn write(&self, r: &[u8]) -> Result<(), String> {
            assert!(r.len() <= self.out && r.len() + 40 >= self.out, "{} of {}", r.len(), self.out);
            if !self.mute {
                let mut a = vec![0; 64];
                (a[0], a[14], a[15]) = (r[0], r[0], r[1]);
                self.fake.0.borrow_mut().waiting.extend([vec![r[0]; 5], a]); // something else first
            }
            Wire::write(&self.fake, r)
        }
        fn feature(&self, r: &[u8]) -> Result<(), String> {
            assert_eq!(r.len(), self.feat);
            Wire::feature(&self.fake, r)
        }
        fn read(&self, ms: u32) -> Option<Vec<u8>> {
            self.fake.read(ms)
        }
    }

    fn with(vid: u16, pid: u16, out: usize, feat: usize, mute: bool) -> (Fake, Box<dyn Driver>) {
        let fake = Fake::default();
        let d = open(Box::new(Strict { fake: fake.clone(), out, feat, mute }), &HidIface { vid, pid, ..Default::default() }).unwrap();
        (fake, d)
    }

    fn sent(w: &Fake) -> Vec<Vec<u8>> {
        std::mem::take(&mut w.0.borrow_mut().sent)
    }

    /// LED i is [i + 1, i + 51, i + 101].
    fn colors(n: usize) -> Vec<Rgb> {
        (0..n as u8).map(|i| [i + 1, i + 51, i + 101]).collect()
    }

    /// What taking control sends, and then a frame of `colors`.
    fn run(vid: u16, pid: u16, out: usize, feat: usize) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (w, mut d) = with(vid, pid, out, feat, false);
        d.take_control().unwrap();
        let first = sent(&w);
        d.write(&colors(d.zones().iter().map(|z| z.leds as usize).sum())).unwrap();
        (first, sent(&w))
    }

    /// `head` and zeroes up to `len`.
    fn full(len: usize, head: &[u8]) -> Vec<u8> {
        [head, &vec![0; len - head.len()]].concat()
    }

    /// The light in cell `i` of a report of 16.
    fn cell(r: &[u8], i: usize) -> [u8; 4] {
        r[1 + 4 * i..][..4].try_into().unwrap()
    }

    #[test]
    fn alloy_elite_2() {
        let (first, s) = run(KINGSTON, 0x1711, 0, 65);
        assert!(first.is_empty());
        assert_eq!((s.len(), &s[0]), (10, &full(65, &[0, 0x04, 0xf2])));
        assert!(s[1..].iter().all(|r| r[0] == 0));
        assert_eq!((cell(&s[1], 0), cell(&s[1], 15)), ([0x81, 1, 51, 101], [0x81, 16, 66, 116]));
        // place 23 is skipped, so LED 23 is in place 24
        assert_eq!((cell(&s[2], 6), cell(&s[2], 7), cell(&s[2], 8)), ([0x81, 23, 73, 123], [0x81, 0, 0, 0], [0x81, 24, 74, 124]));
        // 128 LEDs and 16 gaps fill nine reports
        assert_eq!(cell(&s[9], 15), [0x81, 128, 178, 228]);
    }

    #[test]
    fn alloy_origins() {
        for (vid, pid) in [(KINGSTON, 0x16e5), (HP, 0x0591)] {
            let (first, s) = run(vid, pid, 0, 65);
            assert!(first.is_empty());
            assert_eq!((s.len(), &s[0]), (10, &full(65, &[0, 0x04, 0xf2, 0, 0, 0, 0, 0, 0, 9])));
            assert_eq!((cell(&s[2], 7), cell(&s[2], 8)), ([0x81, 0, 0, 0], [0x81, 24, 74, 124]));
            // the last of 107 is in place 125; then nothing, then a report with one black light
            assert_eq!((cell(&s[8], 12), cell(&s[8], 13), cell(&s[8], 14)), ([0x81, 0, 0, 0], [0x81, 107, 157, 207], [0; 4]));
            assert_eq!(s[9], full(65, &[0, 0x81]));
        }
    }

    #[test]
    fn alloy_origins_60_and_65() {
        for (vid, pid, n) in [(KINGSTON, 0x1734, 71u8), (HP, 0x0c8e, 71), (HP, 0x038f, 77)] {
            let (first, s) = run(vid, pid, 0, 65);
            assert!(first.is_empty());
            assert_eq!((s.len(), &s[0]), (6, &full(65, &[0, 0x04, 0xf2, 0, 0, 0, 0, 0, 0, 5])));
            let left = usize::from(n) - 64;
            assert_eq!((cell(&s[2], 0), cell(&s[5], left - 1), cell(&s[5], left)), ([0x81, 17, 67, 117], [0x81, n, n + 50, n + 100], [0; 4]));
        }
    }

    #[test]
    fn alloy_origins_core() {
        let (first, s) = run(KINGSTON, 0x16e6, 65, 0);
        assert_eq!(first, [full(65, &[0, 0xa7, 0, 0, 1, 0xff])]);
        assert_eq!(s.iter().map(Vec::len).collect::<Vec<_>>(), [65, 65, 65, 65, 65, 65, 25]);
        assert!((0u8..).zip(&s).all(|(i, r)| r[..5] == [0, 0xa2, i, 0, if i == 6 { 20 } else { 60 }]));
        let data: Vec<u8> = s.iter().flat_map(|r| r[5..].to_vec()).collect();
        // green, red, blue of the first twelve
        assert_eq!(data[..16], [51, 52, 53, 54, 55, 56, 0, 0, 57, 58, 59, 60, 61, 62, 0, 0]);
        assert_eq!((&data[16..24], &data[32..40]), (&[1, 2, 3, 4, 5, 6, 0, 0][..], &[101, 102, 103, 104, 105, 106, 0, 0][..]));
        // LED 93: segment 7, second half, fourth
        assert_eq!((data.len(), data[347], data[363], data[379]), (380, 144, 94, 194));
    }

    #[test]
    fn origins_2_and_eve() {
        let (first, s) = run(HP, 0x0cc2, 64, 0);
        assert!(first.is_empty());
        assert_eq!((s.len(), &s[0]), (5, &full(64, &[0x44, 1, 4])));
        assert_eq!((&s[1][..7], &s[1][61..]), (&[0x44, 2, 0, 0, 1, 51, 101][..], &[20, 70, 120][..]));
        assert_eq!((&s[4][..7], &s[4][43..47]), (&[0x44, 2, 3, 0, 61, 111, 161][..], &[74, 124, 174, 0][..]));

        let (first, s) = run(HP, 0x08c2, 64, 0);
        assert_eq!(first, [full(64, &[0x40, 1, 0, 0, 0xff])]);
        assert_eq!((s.len(), &s[0]), (2, &full(64, &[0x44, 1, 4])));
        assert_eq!((&s[1][..7], &s[1][31..35]), (&[0x44, 2, 0, 0, 1, 51, 101][..], &[10, 60, 110, 0][..]));
    }

    #[test]
    fn alloy_fps_and_elite() {
        for (pid, reports) in [(0x16dc, 3), (0x16be, 4)] {
            let (first, s) = run(KINGSTON, pid, 0, 264);
            assert!(first.is_empty());
            assert_eq!(s.len(), reports);
            for (ch, r) in (0u8..).zip(&s[..3]) {
                let c = |led: u8| led + 1 + 50 * ch;
                assert_eq!(r[..9], [7, 0x16, ch + 1, 0xa0, 0, 0, 0, 0, c(0)]);
                // no key at 0x1f, LED 23 after it; the last at 0x95
                assert_eq!((&r[0x1e..0x21], &r[0x94..0x97]), (&[c(22), 0, c(23)][..], &[c(104), c(105), 0][..]));
            }
        }
        let r = &run(KINGSTON, 0x16be, 0, 264).1[3];
        assert_eq!(r[..8], [7, 0x16, 4, 0xa0, 0, 0, 0, 0]);
        // the first of the strip is LED 106, the last media key 127
        assert_eq!((r[0x08], r[0x29], r[0x39]), (107, 157, 207));
        assert_eq!((r[0x12], r[0x22], r[0x32]), (128, 178, 228));
    }

    #[test]
    fn mice() {
        let (first, s) = run(KINGSTON, 0x16d3, 0, 264);
        assert!(first.is_empty());
        let r = &s[0];
        assert_eq!((s.len(), &r[..9]), (1, &[7, 0x14, 0, 0xa0, 0, 0, 0, 0, 1][..]));
        assert_eq!((r[0x27], r[0x28], r[0x47], r[0x48], r[0x67]), (32, 51, 82, 101, 132));
        assert_eq!(r[0x68..0x70], [0, 0, 0, 0, 33, 83, 133, 0]);

        assert_eq!(run(HP, 0x0d8f, 0, 264), (vec![], vec![full(264, &[7, 0x0a, 1, 51, 101, 0, 0, 0, 0xa0])]));
        assert_eq!(run(KINGSTON, 0x16e4, 0, 264), (vec![], vec![full(264, &[7, 0x0a, 1, 51, 101, 2, 52, 102, 0xa0])]));
        assert_eq!(run(HP, 0x0f8f, 0, 65), (vec![], vec![full(65, &[0, 4, 0xf2, 0, 0, 0, 0, 0, 2]), full(65, &[0, 0x81, 1, 51, 101, 0, 0, 0, 2])]));
        let dart = |led, r, g, b| full(65, &[0, 0xd2, led, 0, 8, r, g, b, r, g, b, 100, 0]);
        assert_eq!(run(KINGSTON, 0x16e1, 65, 0), (vec![], vec![dart(0x10, 1, 51, 101), dart(0, 2, 52, 102)]));
    }

    #[test]
    fn mats() {
        for (vid, pid, n) in [(KINGSTON, 0x1705, 20u8), (HP, 0x0f8d, 20), (KINGSTON, 0x1741, 2)] {
            let (first, s) = run(vid, pid, 0, 65);
            assert!(first.is_empty());
            assert_eq!((s.len(), &s[0]), (3, &full(65, &[0, 4, 0xf2, 0, 0, 0, 0, 0, 0, 2])));
            for i in 0..32u8 {
                let c = if i < n { [0x81, i + 1, i + 51, i + 101] } else { [0x81, 0, 0, 0] };
                assert_eq!(cell(&s[1 + usize::from(i / 16)], usize::from(i % 16)), c);
            }
        }
    }

    #[test]
    fn quadcast_s() {
        let t = Instant::now();
        assert_eq!(run(KINGSTON, 0x171f, 0, 65), (vec![], vec![full(65, &[0, 0x81, 1, 51, 101, 0x81, 2, 52, 102]), full(65, &[0, 4, 0xf2, 0, 0, 0, 0, 0, 0, 1])]));
        assert!(t.elapsed() >= Duration::from_millis(15));
    }

    #[test]
    fn quadcast_2_s() {
        let (first, s) = run(HP, 0x02b5, 64, 0);
        assert!(first.is_empty());
        assert_eq!((s.len(), &s[0]), (7, &full(64, &[0x44, 1, 6])));
        assert_eq!((&s[1][..7], &s[2][..7]), (&[0x44, 2, 0, 0, 1, 51, 101][..], &[0x44, 2, 1, 0, 21, 71, 121][..]));
        assert_eq!((&s[6][..4], &s[6][25..29]), (&[0x44, 2, 5, 0][..], &[108, 158, 208, 0][..]));
        // one that says nothing is asked once a frame and then let go
        let (w, mut d) = with(HP, 0x02b5, 64, 0, true);
        let c = colors(108);
        assert!(d.write(&c).is_ok() && d.write(&c).is_ok() && d.write(&c).is_err());
        assert_eq!(sent(&w).len(), 3);
    }

    /// Every LED's red, green and blue are somewhere in the frame, and a report fits the model's lengths.
    #[test]
    fn a_frame_has_all_leds() {
        for s in SPECS {
            let m = &s.model;
            let (w, mut d) = with(m.vid, m.pid, m.out.into(), m.feat.into(), false);
            let n = d.zones().iter().map(|z| z.leds as usize).sum::<usize>();
            assert!(d.columns().is_empty() || d.columns().len() == n, "{}", m.name);
            d.write(&vec![[0; 3]; n]).unwrap();
            let black = sent(&w).concat();
            for ch in 0..3 {
                let mut c = vec![[0; 3]; n];
                (1u8..).zip(&mut c).for_each(|(i, c)| c[ch] = i);
                d.write(&c).unwrap();
                let mut seen: Vec<u8> = sent(&w).concat().iter().zip(&black).filter(|(a, b)| a != b).map(|(a, _)| *a).collect();
                seen.sort();
                seen.dedup();
                assert!(seen.iter().copied().eq(1..=n as u8), "{} {ch}: {seen:?}", m.name);
            }
        }
    }

    #[test]
    fn frames_repeat_until_the_lights_are_given_back() {
        let (w, mut d) = with(KINGSTON, 0x16d7, 0, 264, false);
        let wait = || std::thread::sleep(REPEAT + Duration::from_millis(5));
        d.idle().unwrap();
        assert!(sent(&w).is_empty());
        d.write(&[[1, 2, 3]]).unwrap();
        d.idle().unwrap();
        let frame = sent(&w);
        assert_eq!(frame.len(), 1); // too early
        for _ in 0..2 {
            wait();
            d.idle().unwrap();
            assert_eq!(sent(&w), frame);
        }
        d.release().unwrap();
        wait();
        d.idle().unwrap();
        assert!(sent(&w).is_empty());
        // the Dart keeps a colour by itself
        let (w, mut d) = with(KINGSTON, 0x16e2, 65, 0, false);
        d.write(&colors(2)).unwrap();
        wait();
        d.idle().unwrap();
        assert_eq!(sent(&w).len(), 2);
    }

    #[test]
    fn keys_have_places() {
        let cols = |vid, pid| with(vid, pid, 0, 0, false).1.columns();
        // Esc, A, space, keypad Enter
        let c = cols(KINGSTON, 0x1711);
        assert_eq!((c[0], c[9], c[33], c[109], c[110], c[127]), (0, 2, 7, 21, 0, 21));
        let c = cols(KINGSTON, 0x16e5);
        assert_eq!((c[0], c[9], c[33], c[71], c[106]), (0, 2, 7, 15, 22));
        let c = cols(KINGSTON, 0x16be);
        assert_eq!((c[0], c[19], c[59], c[104], c[106], c[123], c[124]), (0, 2, 7, 22, 0, 21, 16));
        let c = cols(HP, 0x038f);
        assert_eq!((c[1], c[31], c[62], c[76]), (0, 1, 6, 14));
        let c = cols(KINGSTON, 0x16e6);
        assert_eq!((c[0], c[26], c[45], c[82], c[84], c[92]), (0, 1, 6, 11, 13, 16));
        // the right part of the space bar, for which OpenRGB has no place
        let c = cols(HP, 0x0cc2);
        assert_eq!((c[0], c[66], c[67], c[73]), (0, 6, 9, 14));
        let c = cols(HP, 0x02b5);
        assert_eq!((c[26], c[18], c[9], c[17]), (0, 0, 11, 11));
    }

    #[test]
    fn found_where_openrgb_looks() {
        let name = |vid, pid, mi, usage_page, usage| model_of(&HidIface { vid, pid, mi, usage_page, usage, out_len: 65, feat_len: 264, ..Default::default() }).map(|m| m.name);
        assert_eq!(name(KINGSTON, 0x1711, 3, 0xff90, 7), Some("HyperX Alloy Elite 2"));
        assert_eq!(name(KINGSTON, 0x1711, 0, 0xff90, 7), None);
        assert_eq!(name(KINGSTON, 0x16e5, 3, 1, 6), Some("HyperX Alloy Origins"));
        assert_eq!(name(HP, 0x02b5, 1, 0xff13, 0xff00), Some("HyperX QuadCast 2 S"));
        assert_eq!(name(HP, 0x02b5, 1, 0xff13, 1), None);
    }
}
