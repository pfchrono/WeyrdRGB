//! SteelSeries keyboards, mice and mouse mats. Protocols after OpenRGB's SteelSeriesController by
//! Edbgon, Chris M, Paul K. Gerke, Filipe S., Joseph East, Florian Heilmann, David Lee, B Horn,
//! Bobby Quantum, Ensar S, A Ingram and others (GPL-2.0-or-later).
//!
//! Not here: the Arctis headsets and the Rival 5 (what shows a colour may also store it in the device,
//! which must not happen with every frame), the Siberia 350 and the Rival 650. The light of the Aerox 5
//! and 9 that reacts to clicks keeps the colour it has.

use std::time::{Duration, Instant};

use super::{Driver, HidIface, KEYBOARD, Link, MOUSE, MOUSEMAT, Model, Rgb, Zone, fixed, model, put};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Apex3,
    Apex3Tkl,
    /// a colour for each key; the firmware decides on Apex 9 and the older Pro TKL which way it is
    Apex(Keys),
    ApexM750,
    ApexOld,
    /// three zones
    Aerox,
    AeroxWireless { radio: bool },
    Rival100,
    Rival300,
    Rival600,
    Rival700,
    Rival3,
    Rival3Wireless,
    Sensei,
    Qck,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Keys {
    First,
    /// from firmware 1.19.7 on like `Third`
    FirstOrThird,
    Second,
    SecondOrThird,
    Third,
    ThirdWireless,
}

/// Interface 3 and 1 with the vendor's own usage.
const V3: (Option<i32>, Option<(u16, u16)>) = (Some(3), Some((0xffc0, 1)));
const V1: (Option<i32>, Option<(u16, u16)>) = (Some(1), Some((0xffc0, 1)));

const fn on(mi: i32) -> (Option<i32>, Option<(u16, u16)>) {
    (Some(mi), None)
}

pub struct Spec {
    pub model: Model,
    family: Family,
}

/// An interface number may have several collections: only one that takes reports of this length is right.
const fn lengths(f: Family) -> (u16, u16) {
    match f {
        Family::Apex3 | Family::Apex3Tkl => (33, 0),
        Family::Apex(_) => (3, 3 + 4 * KEYS.len() as u16),
        Family::ApexM750 => (0, 9 + 3 * M750_CELLS as u16),
        Family::ApexOld => (23, 0),
        Family::Aerox => (12, 2),
        Family::AeroxWireless { .. } => (7, 2),
        Family::Rival100 | Family::Rival300 => (6, 0),
        Family::Rival600 => (7, 0),
        Family::Rival700 => (0, 14),
        Family::Rival3 => (8, 0),
        Family::Rival3Wireless => (6, 2),
        Family::Sensei => (0x23, 0),
        Family::Qck => (2, 0x1d),
    }
}

const fn spec(pid: u16, kind: u32, name: &'static str, (mi, usage): (Option<i32>, Option<(u16, u16)>), family: Family) -> Spec {
    let (out, feat) = lengths(family);
    Spec { model: Model { mi, usage, out, feat, ..model(0x1038, pid, kind, name, open) }, family }
}

use Family::*;

#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
    spec(0x161a, KEYBOARD, "SteelSeries Apex 3", on(3), Apex3),
    spec(0x1622, KEYBOARD, "SteelSeries Apex 3 TKL", V1, Apex3Tkl),
    spec(0x161c, KEYBOARD, "SteelSeries Apex 5", on(1), Apex(Keys::First)),
    spec(0x1612, KEYBOARD, "SteelSeries Apex 7", on(1), Apex(Keys::First)),
    spec(0x1618, KEYBOARD, "SteelSeries Apex 7 TKL", on(1), Apex(Keys::First)),
    spec(0x1634, KEYBOARD, "SteelSeries Apex 9 TKL", on(1), Apex(Keys::SecondOrThird)),
    spec(0x1620, KEYBOARD, "SteelSeries Apex 9 Mini", on(1), Apex(Keys::SecondOrThird)),
    spec(0x1610, KEYBOARD, "SteelSeries Apex Pro", on(1), Apex(Keys::First)),
    spec(0x1614, KEYBOARD, "SteelSeries Apex Pro TKL", on(1), Apex(Keys::FirstOrThird)),
    spec(0x1640, KEYBOARD, "SteelSeries Apex Pro 3", on(1), Apex(Keys::First)),
    spec(0x1628, KEYBOARD, "SteelSeries Apex Pro TKL 2023 Wired", on(1), Apex(Keys::Second)),
    spec(0x1630, KEYBOARD, "SteelSeries Apex Pro TKL 2023 Wireless", V3, Apex(Keys::ThirdWireless)),
    spec(0x1632, KEYBOARD, "SteelSeries Apex Pro TKL 2023 Wireless", V3, Apex(Keys::ThirdWireless)),
    spec(0x1642, KEYBOARD, "SteelSeries Apex Pro TKL Gen 3 Wired", on(1), Apex(Keys::Third)),
    spec(0x1644, KEYBOARD, "SteelSeries Apex Pro TKL Gen 3 Wireless", V3, Apex(Keys::ThirdWireless)),
    spec(0x1646, KEYBOARD, "SteelSeries Apex Pro TKL Gen 3 Wireless", V3, Apex(Keys::ThirdWireless)),
    spec(0x0616, KEYBOARD, "SteelSeries Apex M750", on(2), ApexM750),
    spec(0x1202, KEYBOARD, "SteelSeries Apex (OG)/Apex Fnatic", on(0), ApexOld),
    spec(0x1206, KEYBOARD, "SteelSeries Apex 350", on(0), ApexOld),
    spec(0x1836, MOUSE, "SteelSeries Aerox 3 Wired", V3, Aerox),
    spec(0x1838, MOUSE, "SteelSeries Aerox 3 Wireless", V3, AeroxWireless { radio: true }),
    spec(0x183a, MOUSE, "SteelSeries Aerox 3 Wireless Wired", V3, AeroxWireless { radio: false }),
    spec(0x1878, MOUSE, "SteelSeries Aerox 3 CS2 Dragon Lore Edition Wireless", V3, AeroxWireless { radio: true }),
    spec(0x187a, MOUSE, "SteelSeries Aerox 3 CS2 Dragon Lore Edition Wireless Wired", V3, AeroxWireless { radio: false }),
    spec(0x1890, MOUSE, "SteelSeries Aerox 3 Wireless Gen 2", V3, AeroxWireless { radio: true }),
    spec(0x1850, MOUSE, "SteelSeries Aerox 5 Wired", V3, Aerox),
    spec(0x1852, MOUSE, "SteelSeries Aerox 5 Wireless", V3, AeroxWireless { radio: true }),
    spec(0x1854, MOUSE, "SteelSeries Aerox 5 Wireless Wired", V3, AeroxWireless { radio: false }),
    spec(0x185c, MOUSE, "SteelSeries Aerox 5 Destiny 2 Edition Wireless", V3, AeroxWireless { radio: true }),
    spec(0x185e, MOUSE, "SteelSeries Aerox 5 Destiny 2 Edition Wireless Wired", V3, AeroxWireless { radio: false }),
    spec(0x1860, MOUSE, "SteelSeries Aerox 5 Diablo IV Edition Wireless", V3, AeroxWireless { radio: true }),
    spec(0x1862, MOUSE, "SteelSeries Aerox 5 Diablo IV Edition Wireless Wired", V3, AeroxWireless { radio: false }),
    spec(0x1858, MOUSE, "SteelSeries Aerox 9 Wireless", V3, AeroxWireless { radio: true }),
    spec(0x185a, MOUSE, "SteelSeries Aerox 9 Wireless Wired", V3, AeroxWireless { radio: false }),
    spec(0x1702, MOUSE, "SteelSeries Rival 100", on(0), Rival100),
    spec(0x170c, MOUSE, "SteelSeries Rival 100 DotA 2 Edition", on(0), Rival100),
    spec(0x1814, MOUSE, "SteelSeries Rival 105", on(0), Rival100),
    spec(0x1816, MOUSE, "SteelSeries Rival 106", on(0), Rival100),
    spec(0x1729, MOUSE, "SteelSeries Rival 110", on(0), Rival100),
    spec(0x1710, MOUSE, "SteelSeries Rival 300", on(0), Rival300),
    spec(0x1714, MOUSE, "Acer Predator Gaming Mouse (Rival 300)", on(0), Rival300),
    spec(0x1394, MOUSE, "SteelSeries Rival 300 CS:GO Fade Edition", on(0), Rival300),
    spec(0x1716, MOUSE, "SteelSeries Rival 300 CS:GO Fade Edition (stm32)", on(0), Rival300),
    spec(0x171a, MOUSE, "SteelSeries Rival 300 CS:GO Hyperbeast Edition", on(0), Rival300),
    spec(0x1392, MOUSE, "SteelSeries Rival 300 Dota 2 Edition", on(0), Rival300),
    spec(0x1718, MOUSE, "SteelSeries Rival 300 HP Omen Edition", on(0), Rival300),
    spec(0x1720, MOUSE, "SteelSeries Rival 310", on(0), Sensei),
    spec(0x171e, MOUSE, "SteelSeries Rival 310 CS:GO Howl Edition", on(0), Sensei),
    spec(0x1736, MOUSE, "SteelSeries Rival 310 PUBG Edition", on(0), Sensei),
    spec(0x1724, MOUSE, "SteelSeries Rival 600", on(0), Rival600),
    spec(0x172e, MOUSE, "SteelSeries Rival 600 Dota 2 Edition", on(0), Rival600),
    spec(0x1700, MOUSE, "SteelSeries Rival 700", on(0), Rival700),
    spec(0x1730, MOUSE, "SteelSeries Rival 710", on(0), Rival700),
    spec(0x1824, MOUSE, "SteelSeries Rival 3 (Old Firmware)", on(3), Rival3),
    spec(0x184c, MOUSE, "SteelSeries Rival 3", on(3), Rival3),
    spec(0x1830, MOUSE, "SteelSeries Rival 3 Wireless", V3, Rival3Wireless),
    spec(0x1832, MOUSE, "SteelSeries Sensei TEN", on(0), Sensei),
    spec(0x1834, MOUSE, "SteelSeries Sensei TEN CS:GO Neon Rider Edition", on(0), Sensei),
    spec(0x1722, MOUSE, "SteelSeries Sensei 310", on(0), Sensei),
    spec(0x150a, MOUSEMAT, "SteelSeries QCK Prism Cloth Medium", on(0), Qck),
    spec(0x150d, MOUSEMAT, "SteelSeries QCK Prism Cloth XL", on(0), Qck),
    spec(0x151e, MOUSEMAT, "SteelSeries QCK Prism Cloth XL Destiny Ed.", on(0), Qck),
    spec(0x1520, MOUSEMAT, "SteelSeries QCK Prism Cloth XL Destiny 2 Lightfall Ed.", on(0), Qck),
    spec(0x1514, MOUSEMAT, "SteelSeries QCK Prism Cloth XL CS:GO Neon Rider Ed.", on(0), Qck),
    spec(0x151c, MOUSEMAT, "SteelSeries QCK Prism Cloth XL CS:GO Neo Noir Ed.", on(0), Qck),
    spec(0x1516, MOUSEMAT, "SteelSeries QCK Prism Cloth 3XL", on(0), Qck),
    spec(0x1518, MOUSEMAT, "SteelSeries QCK Prism Cloth 4XL", on(0), Qck),
    spec(0x151a, MOUSEMAT, "SteelSeries QCK Prism Cloth 5XL", on(0), Qck),
];

/// The keys of all Apex keyboards by their USB codes; a keyboard ignores those it does not have.
#[rustfmt::skip]
const KEYS: [u8; 112] = [
    0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17,
    0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b,
    0x2c, 0x2d, 0x2e, 0x2f, 0x30, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f, 0x40,
    0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f, 0x50, 0x51, 0x52, 0x64, 0xe0,
    0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xf0, 0x31, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58,
    0x59, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f, 0x60, 0x61, 0x62, 0x63, 0xfb,
];
const NO: u8 = 0xff;
/// Where each of KEYS is on the keyboard: six rows of 22 columns.
#[rustfmt::skip]
const PLACES: [[u8; 22]; 6] = [
    [37, NO, 53, 54, 55, 56, NO, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, NO, NO, NO, NO],
    [48, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 41, 42, 38, NO, 68, 69, 70, 94, 95, 96, 97],
    [39, NO, 16, 22, 4, 17, 19, 24, 20, 8, 14, 15, 43, 44, 88, 71, 72, 73, 106, 107, 108, 98],
    [52, NO, 0, 18, 3, 5, 6, 7, 9, 10, 11, 46, 47, 36, NO, NO, NO, NO, 103, 104, 105, NO],
    [80, NO, 25, 23, 2, 21, 1, 13, 12, 49, 50, 51, 84, NO, NO, NO, 77, NO, 100, 101, 102, 99],
    [79, 82, 81, NO, NO, NO, NO, 40, NO, NO, NO, 85, 86, 87, 83, 75, 76, 74, 109, NO, 110, NO],
];
/// Keys of European and Japanese keyboards, and the media key.
const PLACES_MORE: [(u8, u8); 8] = [(45, 13), (78, 1), (89, 12), (90, 11), (91, 13), (92, 10), (93, 3), (111, 17)];

/// The column of a key given by its USB code.
pub fn column(usage: u8) -> Option<u8> {
    let k = KEYS.iter().position(|u| *u == usage)? as u8;
    let place = PLACES.iter().find_map(|r| r.iter().position(|p| *p == k)).map(|c| c as u8);
    place.or_else(|| PLACES_MORE.iter().find(|(m, _)| *m == k).map(|(_, c)| *c))
}

/// The M750 takes six rows of 22 cells, the lowest first; those without a key get a colour of their own.
const M750_CELLS: usize = 132;
const M750_KEYS: &[u8; M750_CELLS] = b"###.#....####..###.#.#\
    ###########.#...#.####\
    ############.#....###.\
    #############.########\
    #############.########\
    #####.####.#######....";
/// How long a wireless mouse that did not answer is not waited for: all lights share one thread.
const ASLEEP: Duration = Duration::from_secs(5);

struct Steel {
    w: Link,
    family: Family,
    /// told that software sets the colours
    begun: bool,
    asleep: Option<Instant>,
}

pub fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = SPECS.iter().find(|s| s.model.pid == h.pid).ok_or("not in the list")?.family;
    Ok(Box::new(Steel { w, family, begun: false, asleep: None }))
}

/// "1.19.7" and later talk like the third generation.
fn is_third(version: &str) -> bool {
    let mut n = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let mut next = || n.next().unwrap_or(0);
    (next(), next(), next()) >= (1, 19, 7)
}

impl Steel {
    /// The version's digits and dots out of the answer: [0, 0x90, "1.19.7", 0...].
    fn version(&self) -> Option<String> {
        self.w.write(&[0, 0x90]).ok()?;
        for _ in 0..8 {
            let r = self.w.read(100)?;
            // some firmware leaves the 0x90 out
            if r.get(1).is_some_and(|b| *b == 0x90 || b.is_ascii_digit()) {
                let text: String = r[1..].iter().skip_while(|b| **b == 0x90).filter(|b| **b != 0).map(|b| *b as char).collect();
                return Some(text.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect());
            }
        }
        None
    }

    fn leds(&self) -> u32 {
        match self.family {
            Apex3 => 10,
            Apex3Tkl | Rival600 => 8,
            Apex(_) => KEYS.len() as u32,
            ApexM750 => M750_CELLS as u32,
            ApexOld => 5,
            Rival3 => 4,
            Aerox | AeroxWireless { .. } => 3,
            Rival300 | Rival700 | Sensei | Qck => 2,
            Rival100 | Rival3Wireless => 1,
        }
    }

    fn m750(&self, colors: &[Rgb]) -> Vec<u8> {
        let mut r = vec![0u8; 9 + 3 * M750_CELLS];
        r[3..9].copy_from_slice(&[0x01, 0x8e, 0x01, 0x03, 0x06, 0x16]);
        put(&mut r[9..], colors);
        for (cell, _) in r[9..].chunks_exact_mut(3).zip(M750_KEYS).filter(|(_, k)| **k == b'.') {
            cell.copy_from_slice(&[0xff, 0x32, 0]);
        }
        r
    }

    /// Lets software set the colours of these mice. Once is enough, and it may touch the sensitivity too.
    fn begin(&mut self) -> Result<(), String> {
        if !self.begun {
            self.w.feature(&[0, 0x2d])?;
            self.begun = true;
        }
        Ok(())
    }

    /// The receiver answers each report, but not while the mouse sleeps.
    fn answer(&mut self) {
        if self.asleep.is_none_or(|t| t.elapsed() > ASLEEP) {
            self.asleep = self.w.read(50).is_none().then(Instant::now);
        }
    }
}

/// A report with `colors` from byte `at` on.
fn with(head: &[u8], at: usize, colors: &[Rgb]) -> Vec<u8> {
    let mut r = vec![0u8; at + 3 * colors.len()];
    r[..head.len()].copy_from_slice(head);
    put(&mut r[at..], colors);
    r
}

impl Driver for Steel {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed(if matches!(self.family, Apex3 | Apex3Tkl) { "Keyboard" } else { "LEDs" }, self.leds())]
    }

    fn columns(&self) -> Vec<u8> {
        match self.family {
            ApexM750 => (0..6).flat_map(|_| 0..22).collect(),
            Apex(_) => KEYS.iter().map(|k| column(*k).unwrap_or(0)).collect(),
            _ => Vec::new(),
        }
    }

    /// Full brightness where the device has one for software; nothing is stored in it.
    fn take_control(&mut self) -> Result<(), String> {
        if let Apex(k @ (Keys::FirstOrThird | Keys::SecondOrThird)) = self.family {
            let third = self.version().is_some_and(|v| is_third(&v));
            self.family = Apex(if third {
                Keys::Third
            } else if k == Keys::FirstOrThird {
                Keys::First
            } else {
                Keys::Second
            });
        }
        if let Apex(_) = self.family {
            self.begun = true;
        }
        match self.family {
            // the keyboard's own keys can lower it afterwards
            Apex3 => self.w.write(&[0, 0x0a, 0, 0x64]),
            Apex3Tkl => self.w.write(&[0, 0x23, 0x10]),
            Apex(Keys::Third | Keys::ThirdWireless) => self.w.feature(&[0, 0x4b]),
            ApexM750 => {
                self.w.feature(&[0, 0, 0, 0, 0x01, 0, 0x85])?;
                self.w.feature(&[0, 0, 0, 0, 0x03, 0x01, 0, 0xff])?;
                self.w.feature(&[0, 0, 0, 0, 0x01, 0, 0x85, 0xff])
            }
            Aerox => {
                self.begin()?;
                self.w.write(&[0, 0x23, 0x64])
            }
            AeroxWireless { radio } => {
                self.begin()?;
                self.w.write(&[0, 0x23 | if radio { 0x40 } else { 0 }, 10])
            }
            Rival3Wireless => {
                self.begin()?;
                self.w.write(&[0, 0x23, 10])
            }
            Rival100 => self.w.write(&[0, 0x07, 0, 0x01]),
            Rival300 => {
                self.w.write(&[0, 0x07, 1, 0x01])?;
                self.w.write(&[0, 0x07, 2, 0x01])
            }
            Apex(_) | ApexOld | Rival3 | Rival600 | Rival700 | Sensei | Qck => Ok(()),
        }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let colors = &colors[..colors.len().min(self.leds() as usize)];
        // the lights that take a report each, by their numbers
        let each = |leds: &[u8], report: &dyn Fn(u8, Rgb) -> Vec<u8>| leds.iter().zip(colors).try_for_each(|(led, c)| self.w.write(&report(*led, *c)));
        match self.family {
            Apex3 => self.w.write(&with(&[0, 0x0b], 3, colors)),
            Apex3Tkl => self.w.write(&with(&[0, 0x21, 0xff], 3, colors)),
            Apex(k) => {
                let command = match k {
                    Keys::First | Keys::FirstOrThird => 0x3a,
                    Keys::Second | Keys::SecondOrThird | Keys::Third => 0x40,
                    Keys::ThirdWireless => 0x61,
                };
                let mut r = vec![0, command, colors.len() as u8];
                r.extend(KEYS.iter().zip(colors).flat_map(|(k, c)| [*k, c[0], c[1], c[2]]));
                self.w.feature(&r)
            }
            ApexM750 => self.w.feature(&self.m750(colors)),
            ApexOld => {
                let mut r = vec![0, 0x07, 0];
                r.extend(colors.iter().flat_map(|c| [c[0], c[1], c[2], 8])); // 8: full brightness
                self.w.write(&r)
            }
            Aerox => each(&[0, 1, 2], &|z, c| {
                std::thread::sleep(Duration::from_millis(2));
                with(&[0, 0x21, 1 << z], 3 + 3 * z as usize, &[c])
            }),
            AeroxWireless { radio } => (0u8..).zip(colors).try_for_each(|(z, c)| {
                self.w.write(&with(&[0, 0x21 | if radio { 0x40 } else { 0 }, 0x01, z], 4, &[*c]))?;
                if radio {
                    self.answer();
                }
                Ok(())
            }),
            Rival100 => self.w.write(&with(&[0, 0x05, 0], 3, colors)),
            Rival300 => each(&[1, 2], &|z, c| with(&[0, 0x08, z], 3, &[c])),
            Rival600 => each(&[1, 0, 2, 4, 6, 3, 5, 7], &|z, c| with(&[0x1c, 0x27, 0, 1 << z], 4, &[c])),
            Rival700 => (0u8..).zip(colors).try_for_each(|(z, c)| {
                let mut r = with(&[0, 0x05, 0, z], 4, &[*c]);
                r.resize(14, 0);
                (r[12], r[13]) = (z, 1);
                self.w.feature(&r)
            }),
            Rival3 => {
                each(&[1, 2, 3, 4], &|z, c| [with(&[0, 0x05, 0, z], 4, &[c]), vec![0x64]].concat())?;
                self.w.write(&[0, 0x06, 0, 0x04]) // a steady light
            }
            Rival3Wireless => self.w.write(&with(&[0, 0x13, 1], 3, colors)),
            Sensei => each(&[0, 1], &|z, c| {
                let mut r = with(&[0, 0x5b, 0, z], 0x1d, &[c, c]);
                (r[0x14], r[0x1c]) = (1, 1); // a steady light of one colour
                r
            }),
            Qck => {
                let mut r = with(&[0, 0x0e, 0, 0x02, 0], 0x1a, &[[1, 0, 1]]);
                for (at, c) in [0x05, 0x11].into_iter().zip(colors) {
                    put(&mut r[at..at + 3], &[*c]);
                    r[at + 3..at + 6].copy_from_slice(&[0xff, 0x32, 0xc8]);
                }
                (r[0x0e], r[0x19]) = (1, 1);
                self.w.feature(&r)?;
                self.w.write(&[0, 0x0d])
            }
        }
    }

    /// The keyboard's own profiles show again only after this.
    fn release(&mut self) -> Result<(), String> {
        let Apex(k) = self.family else { return Ok(()) };
        if !std::mem::take(&mut self.begun) {
            return Ok(());
        }
        self.w.write(&[0, if matches!(k, Keys::Third | Keys::ThirdWireless) { 0x41 } else { 0x3b }])
    }
}

impl Drop for Steel {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    fn device(pid: u16) -> (Fake, Box<dyn Driver>) {
        let w = Fake::default();
        let d = open(Box::new(w.clone()), &HidIface { pid, ..Default::default() }).unwrap();
        (w, d)
    }

    /// What two or more colours make: [1, 2, 3], [4, 5, 6]...
    fn sent(pid: u16) -> Vec<Vec<u8>> {
        let (w, mut d) = device(pid);
        let n = d.zones()[0].leds as u8;
        let colors: Vec<Rgb> = (0..n).map(|i| [1, 2, 3].map(|c: u8| c.wrapping_add(i.wrapping_mul(3)))).collect();
        d.write(&colors).unwrap();
        w.0.borrow().sent.clone()
    }

    #[test]
    fn apex_3() {
        let (w, mut d) = device(0x161a);
        d.take_control().unwrap();
        d.write(&[[1, 2, 3]; 10]).unwrap();
        let s = &w.0.borrow().sent;
        assert_eq!(s[0], [0, 0x0a, 0, 0x64]);
        assert_eq!(s[1][..6], [0, 0x0b, 0, 1, 2, 3]);
        assert_eq!((s[1].len(), s[1][32]), (33, 3));
        assert_eq!(sent(0x1622)[0][..6], [0, 0x21, 0xff, 1, 2, 3]);
    }

    /// Whatever the list says fits the reports.
    #[test]
    fn every_model_can_be_driven() {
        for s in SPECS {
            let (w, mut d) = device(s.model.pid);
            let n = d.zones()[0].leds as usize;
            d.take_control().unwrap();
            d.write(&vec![[1, 2, 3]; n]).unwrap();
            assert!(d.columns().is_empty() || d.columns().len() == n, "{}", s.model.name);
            let most = w.0.borrow().sent.iter().map(Vec::len).max().unwrap();
            assert!(most <= usize::from(s.model.out.max(s.model.feat)), "{}: {most}", s.model.name);
        }
    }

    #[test]
    fn keys_have_places() {
        let (_, d) = device(0x1610);
        let c = d.columns();
        assert_eq!((c[37], c[0], c[97], c[40]), (0, 2, 21, 7)); // Esc, A, keypad minus, space
        let placed = |k: u8| PLACES.iter().flatten().any(|p| *p == k) || PLACES_MORE.iter().any(|(m, _)| *m == k);
        assert!((0..KEYS.len() as u8).all(placed));
    }

    #[test]
    fn the_firmware_decides() {
        let start = |version: &[u8]| {
            let (w, mut d) = device(0x1614);
            w.0.borrow_mut().replies.push((vec![0, 0x90], [&[0, 0x90], version, &[0, 0]].concat()));
            d.take_control().unwrap();
            d.write(&[[1, 2, 3]; 112]).unwrap();
            w.0.borrow().sent[1..].iter().map(|r| r[1]).collect::<Vec<_>>()
        };
        assert_eq!(start(b"1.19.6"), [0x3a]);
        assert_eq!(start(b"1.19.7"), [0x4b, 0x40]);
        assert_eq!(start(b""), [0x3a]);
        assert!(is_third("2.0.1") && is_third("1.20.0") && !is_third("1.9.30"));
        assert_eq!(sent(0x1630)[0][..7], [0, 0x61, 112, 4, 1, 2, 3]);
    }

    #[test]
    fn mice() {
        assert_eq!(sent(0x1836)[1..], [vec![0, 0x21, 2, 0, 0, 0, 4, 5, 6], vec![0, 0x21, 4, 0, 0, 0, 0, 0, 0, 7, 8, 9]]);
        assert_eq!(sent(0x1838)[2], [0, 0x61, 1, 2, 7, 8, 9]);
        assert_eq!(sent(0x183a)[2], [0, 0x21, 1, 2, 7, 8, 9]);
        assert_eq!(sent(0x1702)[0], [0, 5, 0, 1, 2, 3]);
        assert_eq!(sent(0x1710)[1], [0, 8, 2, 4, 5, 6]);
        assert_eq!(sent(0x1724)[2], [0x1c, 0x27, 0, 4, 7, 8, 9]);
        assert_eq!(sent(0x1700)[1], [0, 5, 0, 1, 4, 5, 6, 0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(sent(0x184c)[3], [0, 5, 0, 4, 10, 11, 12, 0x64]);
        assert_eq!(sent(0x1830)[0], [0, 0x13, 1, 1, 2, 3]);
        assert_eq!(sent(0x184c)[4], [0, 6, 0, 4]);
        let sensei = &sent(0x1832)[1];
        assert_eq!((sensei.len(), &sensei[..4], sensei[0x14], &sensei[0x1c..]), (0x23, &[0, 0x5b, 0, 1][..], 1, &[1, 4, 5, 6, 4, 5, 6][..]));
    }

    #[test]
    fn keyboards_get_their_own_profiles_back() {
        let (w, mut d) = device(0x1642);
        d.release().unwrap();
        assert!(w.0.borrow().sent.is_empty()); // nothing was taken
        d.take_control().unwrap();
        d.release().unwrap();
        d.take_control().unwrap();
        drop(d);
        assert_eq!(w.0.borrow().sent[..], [[0, 0x4b], [0, 0x41], [0, 0x4b], [0, 0x41]]);
        let (w, mut d) = device(0x1610);
        d.take_control().unwrap();
        drop(d);
        assert_eq!(w.0.borrow().sent[..], [[0, 0x3b]]);
    }

    #[test]
    fn a_mouse_is_set_up_once() {
        let (w, mut d) = device(0x1838);
        d.take_control().unwrap();
        d.take_control().unwrap();
        assert_eq!(w.0.borrow().sent.iter().filter(|r| r[1] == 0x2d).count(), 1);
    }

    #[test]
    fn mats_and_old_keyboards() {
        let s = sent(0x150a);
        assert_eq!(s[0], [0, 0x0e, 0, 2, 0, 1, 2, 3, 0xff, 0x32, 0xc8, 0, 0, 0, 1, 0, 0, 4, 5, 6, 0xff, 0x32, 0xc8, 0, 0, 1, 1, 0, 1]);
        assert_eq!(s[1], [0, 0x0d]);
        assert_eq!(sent(0x1202)[0][..11], [0, 7, 0, 1, 2, 3, 8, 4, 5, 6, 8]);
        let m = &sent(0x0616)[0];
        assert_eq!(m[..12], [0, 0, 0, 1, 0x8e, 1, 3, 6, 0x16, 1, 2, 3]);
        assert_eq!((&m[18..21], &m[402..]), (&[0xffu8, 0x32, 0][..], &[0xffu8, 0x32, 0][..]));
        assert_eq!(M750_KEYS.iter().filter(|k| **k == b'#').count(), 104);
    }
}
