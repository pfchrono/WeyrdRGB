//! Roccat keyboards, mice and headset, and the Turtle Beach Vulcans. Protocols after OpenRGB's
//! RoccatController by Mola19, Morgan Guimard, Garrett Denham (GardenOfWyers), Plunti, Thibaud M (enlight3d),
//! Julian and Flora Aubry (GPL-2.0-or-later).
//!
//! Not here: the Kova (every colour is stored in the mouse), the Kone XP and the Sense Aimo mats (direct
//! colours need the stored profile read and written back) and the Burst Pro Air (its colours go out in the
//! report the other Roccat mice store their profile with).

use std::{
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    time::{Duration, Instant},
};

use windows::Win32::{Devices::HumanInterfaceDevice::HidD_GetFeature, Foundation::HANDLE};

use super::{Driver, HEADSET, HidIface, KEYBOARD, Link, MOUSE, Model, Port, Rgb, Zone, fixed, hid, model, put, roccat_keys::*};

const ROCCAT: u16 = 0x1e7d;
const TURTLE_BEACH: u16 = 0x10f5;

/// Reads the feature report of a number.
type Ask = Box<dyn Fn(u8) -> Option<Vec<u8>>>;

#[derive(Clone, Copy)]
enum Family {
    Vulcan(&'static Board),
    Horde,
    /// Burst and Kone Pro, with so many lights
    Burst(u32),
    KoneAimo,
    KoneProAir,
    KoneXtd,
    Elo,
}

/// A Vulcan keyboard or one of its kin. It takes commands on interface 1 and colours on another one.
struct Board {
    /// the length it is told for a frame, and that of the report that sets the mode
    frame: usize,
    mode: usize,
    /// so many reds, then as many greens and blues; 0 — all reds, all greens, all blues
    run: usize,
    /// the first generation: a header in the first packet only, and other report numbers
    old: bool,
    /// the light interface: its number and usage page
    light: (i32, u16),
    /// the lights of the US, UK (DE, FR) and Japanese keyboard
    keys: [Keys; 3],
}

const VULCAN: Board = Board { frame: 436, mode: 443, run: 12, old: true, light: (3, 1), keys: [VULCAN_120_US, VULCAN_120_UK, VULCAN_120_UK] };
const TKL: Board = Board { keys: [TKL_US, TKL_UK, TKL_UK], ..VULCAN };
const PRO: Board = Board { frame: 384, mode: 371, run: 12, old: false, light: (3, 0xff00), keys: [PYRO_US, PYRO_UK, PYRO_UK] };
const TKL_PRO: Board = Board { keys: TKL.keys, ..PRO };
const PYRO: Board = Board { frame: 378, mode: 365, run: 1, ..PRO };
const MAGMA: Board = Board { frame: 64, mode: 26, run: 5, keys: [MAGMA_US; 3], ..PRO };
// OpenRGB has only the UK keys of these two
const VULCAN_II: Board = Board { frame: 396, mode: 377, run: 1, keys: [VULCAN_II_UK; 3], ..PRO };
const TKL_II_PRO: Board = Board { frame: 320, mode: 284, run: 0, light: (4, 0xff00), keys: [TKL_II_PRO_UK; 3], ..PRO };
const MINI: Board = Board { frame: 345, mode: 332, run: 1, keys: [VULCAN_II_MINI_UK; 3], ..PRO };
const MAX: Board = Board { frame: 567, mode: 542, run: 1, keys: [VULCAN_II_MAX_US, VULCAN_II_MAX_US, VULCAN_II_MAX_JP], ..PRO };

impl Board {
    fn is_mini(&self) -> bool {
        self.frame == MINI.frame
    }
}

pub struct Spec {
    pub model: Model,
    family: Family,
}

/// `out` and `feat`: the longest reports of the family.
const fn spec(vid: u16, pid: u16, kind: u32, name: &'static str, mi: i32, usage: (u16, u16), family: Family) -> Spec {
    let (out, feat) = match family {
        Family::Vulcan(b) => (0, b.mode as u16),
        Family::Horde => (0, 24),
        Family::Burst(_) => (0, 11),
        Family::KoneAimo => (0, 46),
        Family::KoneXtd => (0, 16),
        Family::KoneProAir | Family::Elo => (16, 0),
    };
    Spec { model: Model { mi: Some(mi), usage: Some(usage), out, feat, ..model(vid, pid, kind, name, open) }, family }
}

const fn board(vid: u16, pid: u16, name: &'static str, page: u16, b: &'static Board) -> Spec {
    spec(vid, pid, KEYBOARD, name, 1, (page, super::ANY), Family::Vulcan(b))
}

const fn mouse(pid: u16, name: &'static str, mi: i32, usage: (u16, u16), family: Family) -> Spec {
    spec(ROCCAT, pid, MOUSE, name, mi, usage, family)
}

#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
    spec(ROCCAT, 0x303e, KEYBOARD, "Roccat Horde Aimo", 1, (0x0b, 0), Family::Horde),
    board(ROCCAT, 0x3124, "Roccat Magma", 0xff01, &MAGMA),
    board(ROCCAT, 0x69a0, "Roccat Magma Mini", 0xff01, &MAGMA),
    board(ROCCAT, 0x314c, "Roccat Pyro", 0xff01, &PYRO),
    board(ROCCAT, 0x307a, "Roccat Vulcan 100 Aimo", 0x0b, &VULCAN),
    board(ROCCAT, 0x3098, "Roccat Vulcan 120-Series Aimo", 0x0b, &VULCAN),
    board(ROCCAT, 0x2fee, "Roccat Vulcan TKL", 0x0b, &TKL),
    board(ROCCAT, 0x30f7, "Roccat Vulcan Pro", 0xff01, &PRO),
    board(ROCCAT, 0x311a, "Roccat Vulcan TKL Pro", 0xff01, &TKL_PRO),
    board(ROCCAT, 0x2f4e, "Roccat Vulcan II", 0xff01, &VULCAN_II),
    board(ROCCAT, 0x2ee2, "Roccat Vulcan II Max", 0xff01, &MAX),
    board(ROCCAT, 0x2f09, "Roccat Vulcan II Mini", 0xff01, &MINI),
    board(TURTLE_BEACH, 0x501b, "Turtle Beach Vulcan II", 0xff01, &VULCAN_II),
    board(TURTLE_BEACH, 0x5023, "Turtle Beach Vulcan II TKL", 0x0b, &TKL),
    board(TURTLE_BEACH, 0x5001, "Turtle Beach Vulcan II TKL Pro", 0x01, &TKL_II_PRO),
    mouse(0x2de6, "Roccat Burst Core", 3, (0xff01, 1), Family::Burst(1)),
    mouse(0x2de1, "Roccat Burst Pro", 3, (0xff01, 1), Family::Burst(2)),
    mouse(0x2e27, "Roccat Kone Aimo", 0, (0x0b, 0), Family::KoneAimo),
    mouse(0x2e2c, "Roccat Kone Aimo 16K", 0, (0x0b, 0), Family::KoneAimo),
    mouse(0x2c88, "Roccat Kone Pro", 3, (0xff01, 1), Family::Burst(2)),
    mouse(0x2c8e, "Roccat Kone Pro Air", 2, (0xff00, 1), Family::KoneProAir),
    mouse(0x2c92, "Roccat Kone Pro Air (Wired)", 1, (0xff13, 1), Family::KoneProAir),
    mouse(0x2e22, "Roccat Kone XTD", 0, (0x0b, 0), Family::KoneXtd),
    spec(ROCCAT, 0x3a34, HEADSET, "Roccat Elo 7.1", 3, (0x0c, 1), Family::Elo),
];

fn family_of(h: &HidIface) -> Option<Family> {
    SPECS.iter().find(|s| (s.model.vid, s.model.pid) == (h.vid, h.pid)).map(|s| s.family)
}

/// A second handle without access: enough for feature reports, also where Windows keeps the device to itself.
fn asker(h: &HidIface) -> Option<Ask> {
    let f = std::fs::OpenOptions::new().access_mode(0).share_mode(3).open(&h.path).ok()?;
    let len = usize::from(h.feat_len.max(1));
    Some(Box::new(move |number| {
        let mut b = vec![0u8; len];
        b[0] = number;
        unsafe { HidD_GetFeature(HANDLE(f.as_raw_handle()), b.as_mut_ptr().cast(), len as u32) }.then_some(b)
    }))
}

/// The keyboard's other interface; the two have only the container in common, not the path.
fn light_port(h: &HidIface, (mi, page): (i32, u16)) -> Option<Link> {
    let all = hid::find(|v, p| (v, p) == (h.vid, h.pid));
    let mut fit = all.iter().filter(|l| l.mi == mi && l.usage_page == page && l.container == h.container && usize::from(l.out_len) >= PACKET);
    let l = fit.next()?;
    // two of the same keyboard that cannot be told apart: neither is guessed
    if fit.next().is_some() {
        return None;
    }
    Some(Box::new(Port::open(l)?))
}

fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = family_of(h).ok_or("not in the list")?;
    let ask = asker(h).ok_or("cannot be asked")?;
    match family {
        Family::Vulcan(b) => {
            let light = light_port(h, b.light).ok_or("its light interface cannot be opened")?;
            Ok(Box::new(Vulcan::new(b, w, light, ask)))
        }
        _ => Ok(Box::new(Simple { w, ask, family, begun: false })),
    }
}

/// A packet of colours with the report number in front.
const PACKET: usize = 65;

const PATIENCE: Duration = Duration::from_secs(2);
/// The mode for colours from software, and the keyboard's own colours.
const DIRECT: u8 = 0x0b;
const OWN: u8 = 0x02;

struct Vulcan {
    b: &'static Board,
    w: Link,
    light: Link,
    ask: Ask,
    keys: Keys,
    /// firmware 1.16 and later want the length of a frame with the high byte first
    big_endian: bool,
    begun: bool,
    /// it did not say in time that it is ready: it is not waited for again
    deaf: bool,
}

impl Vulcan {
    fn new(b: &'static Board, w: Link, light: Link, ask: Ask) -> Self {
        // asked twice, as OpenRGB does: the second answer counts
        let number = if b.old { 0x0f } else { 0x09 };
        let first = ask(number);
        let info = ask(number).or(first).unwrap_or_default();
        let at = |i: usize| info.get(i).copied().unwrap_or(0);
        let keys = match at(6) {
            1..=3 => b.keys[1],
            6 => b.keys[2],
            _ => b.keys[0],
        };
        let big_endian = !b.is_mini() && at(2) / 100 >= 1 && at(2) % 100 >= 16;
        Vulcan { b, w, light, ask, keys, big_endian, begun: false, deaf: false }
    }

    /// Up to PATIENCE, once: all other lights stand still meanwhile. OpenRGB goes on after its 2.5 s too.
    fn wait_until_ready(&mut self) {
        let end = Instant::now() + PATIENCE;
        while !self.deaf && !(self.ask)(0x04).is_some_and(|r| r.get(1) == Some(&1)) {
            self.deaf = Instant::now() >= end;
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Chooses a mode, at full brightness. No colours in it.
    fn mode(&self, mode: u8) -> Vec<u8> {
        const SPEED: u8 = 0x06;
        const BRIGHTNESS: u8 = 0x45;
        let n = self.b.mode;
        let mut r = vec![if self.b.old { 0x0d } else { 0x11 }, n as u8];
        if n > 255 {
            r.push((n >> 8) as u8);
        }
        r.extend(if self.b.old {
            [0, mode, SPEED, 0, BRIGHTNESS, 0]
        } else if self.b.is_mini() {
            [0x02, mode, SPEED, BRIGHTNESS, 0xfb, 0]
        } else if n == TKL_II_PRO.mode {
            [0x03, mode, SPEED, BRIGHTNESS, 0x0b, 0x01]
        } else {
            [0, mode, SPEED, BRIGHTNESS, 0, 0]
        });
        r.resize(n - 2, 0);
        let sum: u16 = r.iter().map(|b| u16::from(*b)).sum();
        r.extend(sum.to_le_bytes());
        r
    }

    fn direct(&self, on: bool) -> Result<(), String> {
        if self.b.old { self.w.feature(&[0x15, 0, on.into()]) } else { self.w.feature(&[0x0e, 0x05, on.into(), 0, 0]) }
    }

    fn packets(&self, colors: &[Rgb]) -> Vec<[u8; PACKET]> {
        let len = self.b.frame;
        let mut all = vec![[0u8; PACKET]; len.div_ceil(PACKET - 1)];
        for (p, i) in all.iter_mut().zip(1..) {
            if i == 1 || !self.b.old {
                (p[1], p[2]) = (0xa1, i);
            }
        }
        // the bytes of the header, for which later packets leave room too, except in the first generation
        let head = if len > 255 { 4 } else { 3 };
        let [low, high, ..] = len.to_le_bytes();
        if head == 3 {
            all[0][3] = low;
        } else {
            (all[0][3], all[0][4]) = if self.big_endian { (high, low) } else { (low, high) };
        }
        let mut set = |at: usize, v: u8| {
            let (packet, byte) = if self.b.old { ((at + head) / (PACKET - 1), (at + head) % (PACKET - 1) + 1) } else { (at / (PACKET - 1 - head), at % (PACKET - 1 - head) + head + 1) };
            if let Some(p) = all.get_mut(packet) {
                p[byte] = v;
            }
        };
        let lights = self.keys.iter().map(|(n, _)| usize::from(*n) + 1).max().unwrap_or(0);
        for ((number, _), c) in self.keys.iter().zip(colors) {
            let number = if self.b.is_mini() { usize::from(MINI_SLOTS[usize::from(*number)]) } else { usize::from(*number) };
            let run = if self.b.run == 0 { lights } else { self.b.run };
            for (i, v) in c.iter().enumerate() {
                set(number / run * 3 * run + number % run + i * run, *v);
            }
        }
        all
    }
}

/// Where the Vulcan II Mini keeps each of its lights.
#[rustfmt::skip]
const MINI_SLOTS: [u8; 69] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
    18, 19, 20, 21, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33,
    34, 35, 36, 37, 38, 39, 40, 42, 43, 45, 46, 48, 49, 50, 51,
    52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 64, 65, 66, 68,
    70, 71, 72, 73, 74, 75, 76,
];

/// The second lights and the palm rest of the Vulcan II Max, after the keys.
#[rustfmt::skip]
const MAX_ZONES: [(&str, u32); 7] = [
    ("F-Key Indicators", 15), ("Nav Cluster Indicators", 3), ("Num Lock Indicator", 1), ("Nav Cluster Indicators 2", 3),
    ("Caps Lock Indicator", 1), ("Win Key Indicator", 1), ("Palm Rest", 16),
];

impl Driver for Vulcan {
    fn zones(&self) -> Vec<Zone> {
        let more: &[(&str, u32)] = if self.b.frame == MAX.frame { &MAX_ZONES } else { &[] };
        let keys = self.keys.len() as u32 - more.iter().map(|z| z.1).sum::<u32>();
        std::iter::once(&("Keyboard", keys)).chain(more).map(|(name, n)| fixed(name, *n)).collect()
    }

    fn columns(&self) -> Vec<u8> {
        self.keys.iter().map(|k| k.1).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        self.w.feature(&self.mode(DIRECT))?;
        self.wait_until_ready();
        self.direct(true)?;
        self.wait_until_ready();
        Ok(())
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.packets(colors).iter().try_for_each(|p| self.light.write(p))?;
        // old answers away, then the one to this frame
        for _ in 0..64 {
            if self.light.read(0).is_none() {
                break;
            }
        }
        self.light.read(20);
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.begun) {
            self.w.feature(&self.mode(OWN))?;
            self.wait_until_ready();
            self.direct(false)?;
        }
        Ok(())
    }
}

impl Drop for Vulcan {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// The devices with one interface and a frame of one report.
struct Simple {
    w: Link,
    ask: Ask,
    family: Family,
    begun: bool,
}

/// A report of `len` bytes that begins with `head`.
fn report(head: &[u8], len: usize) -> Vec<u8> {
    let mut r = head.to_vec();
    r.resize(len, 0);
    r
}

impl Driver for Simple {
    fn zones(&self) -> Vec<Zone> {
        match self.family {
            Family::Horde => vec![fixed("Keyboard", 6)],
            Family::Burst(n) => vec![fixed("Mouse", n)],
            Family::KoneAimo => vec![fixed("Scroll Wheel", 1), fixed("Strip left", 4), fixed("Strip right", 4), fixed("Lower left", 1), fixed("Lower right", 1)],
            Family::KoneProAir => vec![fixed("Mouse", 2)],
            Family::KoneXtd => vec![fixed("Mouse", 4)],
            Family::Elo => vec![fixed("Headset", 1)],
            Family::Vulcan(_) => Vec::new(), // has a driver of its own
        }
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        match self.family {
            Family::Horde => self.w.feature(&report(&[0x13, 0x08, 0x01], 8)),
            Family::Burst(_) => self.w.feature(&[0x0e, 0x06, 0x01, 0x01, 0, 0xff]),
            Family::KoneAimo => {
                (self.ask)(0); // Roccat's own program does it
                self.w.feature(&[0x0e, 0x06, 0x01, 0x01, 0, 0xff])
            }
            Family::Elo => {
                for head in [&[0xff, 0x01][..], &[0xff, 0x02], &[0xff, 0x03, 0, 0x01], &[0xff, 0x04], &[0xff, 0x01]] {
                    self.w.write(&report(head, 16))?;
                }
                Ok(())
            }
            Family::KoneProAir | Family::KoneXtd | Family::Vulcan(_) => Ok(()),
        }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        match self.family {
            Family::Horde => {
                let mut r = report(&[0x18, 24, 0xff, 0xff], 22);
                put(&mut r[4..], colors);
                let sum: u16 = r.iter().map(|b| u16::from(*b)).sum();
                r.extend(sum.to_le_bytes());
                self.w.feature(&r)
            }
            Family::Burst(n) => {
                let mut r = report(&[0x0d, 0x0b], 11);
                put(&mut r[2..2 + 3 * n as usize], colors);
                self.w.feature(&r)
            }
            Family::KoneAimo => {
                let mut r = report(&[0x0d, 0x2e], 46);
                for (cell, c) in r[2..].chunks_exact_mut(4).zip(colors) {
                    cell[..3].copy_from_slice(c);
                }
                self.w.feature(&r)?;
                (self.ask)(0x0d); // Roccat's own program does it
                Ok(())
            }
            Family::KoneProAir => {
                // software's colours: brightness of both lights and of all, then the speed
                let mut r = report(&[0, 0x10, 0x10, 0x0b, 0, 0x09, 0x64, 0x64, 0x64, 0x0b], 16);
                put(&mut r[10..], colors);
                self.w.write(&r)
            }
            Family::KoneXtd => {
                let mut r = report(&[0x10, 0x10, 0x02, 0x01], 16);
                put(&mut r[4..], colors);
                self.w.feature(&r)
            }
            Family::Elo => {
                let mut r = report(&[0xff, 0x04], 16);
                put(&mut r[4..7], colors);
                self.w.write(&r)
            }
            Family::Vulcan(_) => Ok(()),
        }
    }

    /// Only where OpenRGB knows the way back.
    fn release(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.begun) {
            return Ok(());
        }
        match self.family {
            Family::Burst(_) => self.w.feature(&[0x0e, 0x06, 0x01, 0, 0, 0xff]),
            Family::KoneXtd => self.w.feature(&report(&[0x10, 0x10, 0, 0xff], 16)),
            _ => Ok(()),
        }
    }
}

impl Drop for Simple {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    /// All that is sent, in order; a question is one byte, its number. `version` and `layout` are what the
    /// keyboard says about itself.
    fn device(vid: u16, pid: u16, version: u8, layout: u8) -> (Fake, Box<dyn Driver>) {
        let w = Fake::default();
        let log = w.clone();
        let ask: Ask = Box::new(move |n| {
            log.0.borrow_mut().sent.push(vec![n]);
            Some(if n == 0x04 { vec![n, 1, 0] } else { vec![n, 0, version, 0, 0, 0, layout, 0, 0] })
        });
        let link = || Box::new(w.clone());
        let d: Box<dyn Driver> = match family_of(&HidIface { vid, pid, ..Default::default() }).unwrap() {
            Family::Vulcan(b) => Box::new(Vulcan::new(b, link(), link(), ask)),
            family => Box::new(Simple { w: link(), ask, family, begun: false }),
        };
        (w, d)
    }

    fn leds(d: &dyn Driver) -> usize {
        d.zones().iter().map(|z| z.leds as usize).sum()
    }

    /// Takes control and paints [1, 2, 3], [4, 5, 6]...: what was sent.
    fn sent(pid: u16) -> Vec<Vec<u8>> {
        let (w, mut d) = device(ROCCAT, pid, 103, 0);
        d.take_control().unwrap();
        d.write(&(0..leds(&*d)).map(|i| [1, 2, 3].map(|c| (3 * i + c) as u8)).collect::<Vec<_>>()).unwrap();
        let s = w.0.borrow().sent.clone();
        s
    }

    /// What OpenRGB's own RoccatVulcanKeyboardController.cpp and its layouts sent, compiled as they are against
    /// a hidapi that only sums up (FNV-1a) the bytes: product, layout, firmware, sum of the questions about
    /// the keyboard, the start of direct mode and one frame.
    #[rustfmt::skip]
    const OPENRGB: &[(u16, u8, u8, u64)] = &[
        (0x307a, 0, 103, 0x24923899d0260b11),
        (0x307a, 0, 116, 0x3fa0ef9ed2f3c397),
        (0x307a, 2, 103, 0x32edbcabd6932237),
        (0x307a, 2, 116, 0x0693d96ac13d6f45),
        (0x3098, 0, 103, 0x24923899d0260b11),
        (0x3098, 0, 116, 0x3fa0ef9ed2f3c397),
        (0x3098, 2, 103, 0x32edbcabd6932237),
        (0x3098, 2, 116, 0x0693d96ac13d6f45),
        (0x2fee, 0, 103, 0x46f3dc51d0000859),
        (0x2fee, 0, 116, 0xb82fef459d61ee77),
        (0x2fee, 2, 103, 0x84946fcf7a07e90a),
        (0x2fee, 2, 116, 0xffe50b889e365f4c),
        (0x30f7, 0, 103, 0x5280cda400385b75),
        (0x30f7, 0, 116, 0x3b14b434a29dc5e7),
        (0x30f7, 2, 103, 0xa2a4caac7d5e37f5),
        (0x30f7, 2, 116, 0x2f3391b76b07965f),
        (0x311a, 0, 103, 0xe1a1f89ab32d73f9),
        (0x311a, 0, 116, 0xb505c32b993b99bb),
        (0x311a, 2, 103, 0x440cd5b7608dc95a),
        (0x311a, 2, 116, 0x2818c83165489d28),
        (0x2f4e, 2, 103, 0xcded026221e84d05),
        (0x2f4e, 2, 116, 0x5c5834ee69e9e60f),
        (0x2f09, 0, 103, 0xaf1918e082ed7f7f),
        (0x2f09, 0, 116, 0xaf1918e082ed7f7f),
        (0x2f09, 2, 103, 0xaf1918e082ed7f7f),
        (0x2f09, 2, 116, 0xaf1918e082ed7f7f),
        (0x2ee2, 0, 103, 0x5c323b4983ad9b70),
        (0x2ee2, 0, 116, 0x19c21e53d82d0e22),
        (0x2ee2, 6, 103, 0xc3758d4e87709207),
        (0x2ee2, 6, 116, 0xb2eba73fe69f75a9),
        (0x314c, 0, 103, 0x4c97a6daa8124591),
        (0x314c, 0, 116, 0x466e55af3c621e1f),
        (0x314c, 2, 103, 0xc9600f29ba7787b5),
        (0x314c, 2, 116, 0x7ea9beca5fdb6d5b),
        (0x3124, 0, 103, 0x3f3f7b23d232b82f),
        (0x3124, 0, 116, 0x3f3f7b23d232b82f),
        (0x69a0, 0, 103, 0x3f3f7b23d232b82f),
        (0x69a0, 0, 116, 0x3f3f7b23d232b82f),
        (0x501b, 2, 103, 0xcded026221e84d05),
        (0x501b, 2, 116, 0x5c5834ee69e9e60f),
        (0x5023, 0, 103, 0x46f3dc51d0000859),
        (0x5023, 0, 116, 0xb82fef459d61ee77),
        (0x5023, 2, 103, 0x84946fcf7a07e90a),
        (0x5023, 2, 116, 0xffe50b889e365f4c),
        (0x5001, 2, 103, 0x7f4db8ee8e634d8e),
        (0x5001, 2, 116, 0x41dc400352481f38),
    ];

    #[test]
    fn vulcans_send_what_openrgb_sends() {
        for &(pid, layout, version, want) in OPENRGB {
            let vid = if pid & 0xf000 == 0x5000 { TURTLE_BEACH } else { ROCCAT };
            let (w, mut d) = device(vid, pid, version, layout);
            d.take_control().unwrap();
            d.write(&(0..leds(&*d)).map(|i| [i as u8 + 1, i as u8 + 50, 255 - i as u8]).collect::<Vec<_>>()).unwrap();
            let sum = w.0.borrow().sent.iter().flatten().fold(0xcbf29ce484222325, |h: u64, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3));
            assert_eq!(sum, want, "{pid:04x} layout {layout} firmware {version}");
        }
        let boards = SPECS.iter().filter(|s| matches!(s.family, Family::Vulcan(_)));
        assert!(boards.clone().count() == 14 && boards.clone().all(|s| OPENRGB.iter().any(|o| o.0 == s.model.pid)));
    }

    #[test]
    fn a_vulcan_goes_back_to_its_own_colours_and_is_waited_for_once() {
        let (w, mut d) = device(ROCCAT, 0x3124, 103, 0);
        d.take_control().unwrap();
        w.0.borrow_mut().sent.clear();
        d.release().unwrap();
        d.release().unwrap();
        let s = w.0.borrow().sent.clone();
        assert_eq!((s.len(), &s[0][..6], &s[1][..], &s[2][..]), (3, &[0x11, 26, 0, OWN, 6, 0x45][..], &[0x04][..], &[0x0e, 5, 0, 0, 0][..]));
        let w = Fake::default();
        let Some(Family::Vulcan(b)) = family_of(&HidIface { vid: ROCCAT, pid: 0x3124, ..Default::default() }) else { panic!() };
        let mut d = Vulcan::new(b, Box::new(w.clone()), Box::new(w), Box::new(|_| None));
        let t = Instant::now();
        d.take_control().unwrap();
        d.take_control().unwrap();
        d.release().unwrap();
        assert!(t.elapsed() < PATIENCE * 3 / 2, "{:?}", t.elapsed());
    }

    #[test]
    fn vulcans_in_plain_bytes() {
        let s = sent(0x3124);
        assert_eq!(s[..2], [[0x09], [0x09]]);
        assert_eq!((s[2].len(), &s[2][..8], &s[2][24..]), (26, &[0x11, 26, 0, 0x0b, 6, 0x45, 0, 0][..], &[0x81, 0][..]));
        assert_eq!(s[3..6], [vec![0x04], vec![0x0e, 5, 1, 0, 0], vec![0x04]]);
        assert_eq!((s.len(), s[6].len()), (7, 65));
        assert_eq!(s[6][..19], [0, 0xa1, 1, 64, 1, 4, 7, 10, 13, 2, 5, 8, 11, 14, 3, 6, 9, 12, 15]);
        let s = sent(0x307a);
        assert_eq!((s[0][0], s[2].len(), &s[2][..9]), (0x0f, 443, &[0x0d, 0xbb, 1, 0, 0x0b, 6, 0, 0x45, 0][..]));
        assert_eq!((&s[4][..], s.len()), (&[0x15, 0, 1][..], 6 + 7));
        // Escape and the grave accent are lights 0 and 1: red, twelve bytes on green, blue
        let p = &s[6];
        assert_eq!((&p[..7], &p[17..19], &p[29..31]), (&[0, 0xa1, 1, 0xb4, 1, 1, 4][..], &[2, 5][..], &[3, 6][..]));
    }

    #[test]
    fn every_light_has_a_place_of_its_own() {
        for s in SPECS.iter().filter(|s| matches!(s.family, Family::Vulcan(_))) {
            for layout in [0, 1, 2, 3, 6] {
                let (w, mut d) = device(s.model.vid, s.model.pid, 103, layout);
                let n = leds(&*d);
                let lit = |w: &Fake| w.0.borrow_mut().sent.drain(..).flatten().filter(|b| *b == 0xee).count();
                d.write(&vec![[0xee; 3]; n]).unwrap();
                assert_eq!(lit(&w), 3 * n, "{}", s.model.name);
                assert_eq!(d.columns().len(), n);
            }
        }
    }

    #[test]
    fn layouts_and_columns() {
        let count = |pid, layout| leds(&*device(ROCCAT, pid, 103, layout).1);
        assert_eq!([0, 1, 2, 3, 9].map(|l| count(0x3098, l)), [104, 105, 105, 105, 104]);
        assert_eq!([0, 2, 6].map(|l| count(0x2ee2, l)), [148, 148, 151]);
        assert_eq!(count(0x2f4e, 0), 108); // only the UK keys are known
        let max = device(ROCCAT, 0x2ee2, 103, 0).1;
        assert_eq!(max.zones().iter().map(|z| z.leds).collect::<Vec<_>>(), [108, 15, 3, 1, 3, 1, 1, 16]);
        let c = max.columns();
        // Escape, F1 and its second light, Print Screen's, Num Lock's, the ends of the palm rest
        assert_eq!([c[0], c[9], c[108], c[120], c[126], c[132], c[147]], [0, 2, 2, 16, 20, 0, 23]);
    }

    #[test]
    fn one_report_devices() {
        assert_eq!(sent(0x2de6), [vec![0x0e, 6, 1, 1, 0, 0xff], vec![0x0d, 0x0b, 1, 2, 3, 0, 0, 0, 0, 0, 0]]);
        for pid in [0x2de1, 0x2c88] {
            assert_eq!(sent(pid), [vec![0x0e, 6, 1, 1, 0, 0xff], vec![0x0d, 0x0b, 1, 2, 3, 4, 5, 6, 0, 0, 0]]);
        }
        assert_eq!(sent(0x2c8e), [[0, 0x10, 0x10, 0x0b, 0, 9, 0x64, 0x64, 0x64, 0x0b, 1, 2, 3, 4, 5, 6]]);
        assert_eq!(sent(0x2e22), [[0x10, 0x10, 2, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]]);
        let horde = sent(0x303e);
        assert_eq!(horde[0], [0x13, 8, 1, 0, 0, 0, 0, 0]);
        // 0x18 + 0x18 + 0xff + 0xff + (1 + ... + 18) = 0x02d9
        assert_eq!(horde[1..], [[0x18, 0x18, 0xff, 0xff, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 0xd9, 0x02]]);
        let elo = sent(0x3a34);
        assert!(elo.iter().all(|r| r.len() == 16 && r[7..].iter().all(|b| *b == 0)));
        let heads: Vec<&[u8]> = elo.iter().map(|r| &r[..7]).collect();
        assert_eq!(heads, [[0xff, 1, 0, 0, 0, 0, 0], [0xff, 2, 0, 0, 0, 0, 0], [0xff, 3, 0, 1, 0, 0, 0], [0xff, 4, 0, 0, 0, 0, 0], [0xff, 1, 0, 0, 0, 0, 0], [0xff, 4, 0, 0, 1, 2, 3]]);
    }

    #[test]
    fn kone_aimo() {
        let s = sent(0x2e27);
        assert_eq!((&s[0][..], &s[1][..], &s[3][..], s.len()), (&[0][..], &[0x0e, 6, 1, 1, 0, 0xff][..], &[0x0d][..], 4));
        assert_eq!((s[2].len(), &s[2][..10], &s[2][42..]), (46, &[0x0d, 0x2e, 1, 2, 3, 0, 4, 5, 6, 0][..], &[31, 32, 33, 0][..]));
    }

    #[test]
    fn own_effects_come_back() {
        let back = |pid| {
            let (w, mut d) = device(ROCCAT, pid, 103, 0);
            w.0.borrow_mut().sent.clear();
            d.release().unwrap();
            assert!(w.0.borrow().sent.is_empty()); // nothing was taken
            d.take_control().unwrap();
            w.0.borrow_mut().sent.clear();
            drop(d);
            let s = w.0.borrow().sent.clone();
            s
        };
        // the mode of its own colours first
        assert_eq!((&back(0x307a)[0][..5], &back(0x307a)[1..]), (&[0x0d, 0xbb, 1, 0, OWN][..], &[vec![0x04], vec![0x15, 0, 0]][..]));
        assert_eq!((&back(0x2f09)[0][..5], &back(0x2f09)[1..]), (&[0x11, 0x4c, 1, 0x02, OWN][..], &[vec![0x04], vec![0x0e, 5, 0, 0, 0]][..]));
        assert_eq!(back(0x2de1), [[0x0e, 6, 1, 0, 0, 0xff]]);
        assert_eq!(back(0x2e22), [[0x10, 0x10, 0, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]]);
        assert!(back(0x2e27).is_empty() && back(0x3a34).is_empty());
    }

    /// Whatever the list says fits the reports.
    #[test]
    fn reports_fit() {
        for s in SPECS {
            let (w, mut d) = device(s.model.vid, s.model.pid, 103, 0);
            d.take_control().unwrap();
            d.write(&vec![[9; 3]; leds(&*d)]).unwrap();
            let light = matches!(s.family, Family::Vulcan(_));
            let most = w.0.borrow().sent.iter().map(Vec::len).filter(|n| !light || *n != PACKET).max().unwrap();
            assert_eq!(most, usize::from(s.model.out.max(s.model.feat)), "{}", s.model.name);
        }
    }
}
