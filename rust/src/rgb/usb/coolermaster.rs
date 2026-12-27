//! Cooler Master mice, strip controllers, monitors, the GD160 desk and Radeon cards; the keyboards are in
//! coolermaster_keys, the strip controllers in coolermaster_argb. Protocols after OpenRGB's CoolerMasterController by Chris M (Dr_No), Tam D
//! (too.manyhobbies), Wikus van Rooyen, Dracrius, Frans Meulenbroeks, Nic W (midgetspy), Morgan Guimard
//! (morg), Fabian R (kderazorback), Daniel Clark (megadjc), Logan Phillips (Eclipse) and Eric S (edbgon)
//! (GPL-2.0-or-later).
//!
//! Not here: the MP750 mats and the RGB controller (they keep every colour in their memory), the CK351, CK721
//! and MK721 (no direct mode), and the 12 V header of the ARGB controller (the same).

use std::cell::Cell;

use windows::{
    Win32::{
        Devices::HumanInterfaceDevice::HidD_GetSerialNumberString,
        Foundation::CloseHandle,
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    },
    core::HSTRING,
};

use super::{ACCESSORY, Driver, GPU, HidIface, KEYBOARD, LEDSTRIP, Link, MONITOR, MOUSE, Model, Rgb, Zone, coolermaster_argb as argb, coolermaster_keys as keys, fixed, model, put};

#[derive(Clone, Copy)]
pub enum Family {
    Keys1(&'static keys::Keys),
    Keys2(&'static keys::Keys, keys::Start),
    /// the report number of its effects where the direct mode is an effect, and where each light is in a frame
    Mouse(Option<u8>, &'static [usize]),
    Mm712,
    /// true — with a second colour
    Gpu(bool),
    /// a screen's or a desk's light: the sides with their names, the lights on each, the last byte of a frame's head
    Panel(&'static [(u8, &'static str)], u32, u8),
    Argb,
    SmallArgb,
    /// how many ports
    Gen2(u8),
}

pub struct Spec {
    pub model: Model,
    family: Family,
}

const fn at(pid: u16, kind: u32, name: &'static str, mi: Option<i32>, usage: Option<(u16, u16)>, family: Family) -> Spec {
    Spec { model: Model { mi, usage, out: 65, ..model(0x2516, pid, kind, name, open) }, family }
}

const fn board(pid: u16, name: &'static str, family: Family) -> Spec {
    at(pid, KEYBOARD, name, Some(1), VENDOR, family)
}

const VENDOR: Option<(u16, u16)> = Some((0xff00, 1));
const GEN2: Option<(u16, u16)> = Some((0xff01, 1));

use Family::*;
use keys::Start::*;

#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
    board(0x003c, "Cooler Master MasterKeys Pro S", Keys1(&keys::PRO_S)),
    board(0x003b, "Cooler Master MasterKeys Pro L", Keys1(&keys::PRO_L)),
    board(0x0047, "Cooler Master MasterKeys Pro L White", Keys1(&keys::PRO_S)),
    board(0x014b, "Cooler Master SK622 White", Keys2(&keys::SK622, Long(0x09))),
    board(0x0149, "Cooler Master SK622 Black", Keys2(&keys::SK622, Long(0x09))),
    board(0x0089, "Cooler Master SK630", Keys2(&keys::SK630, Profile(0x0c))),
    board(0x008d, "Cooler Master SK650", Keys2(&keys::SK650, Profile(0x0c))),
    board(0x015d, "Cooler Master SK652", Keys2(&keys::SK652, Long(0x0c))),
    board(0x01ab, "Cooler Master SK653", Keys2(&keys::SK652, Long(0x0c))),
    board(0x008f, "Cooler Master MK730", Keys2(&keys::MK730, Fifth(0x0a))),
    board(0x0067, "Cooler Master MK750", Keys2(&keys::MK750, Short)),
    board(0x009f, "Cooler Master CK530", Keys2(&keys::CK530, Fifth(0x0a))),
    board(0x0147, "Cooler Master CK530 V2", Keys2(&keys::CK530_V2, Fifth(0x0a))),
    board(0x0145, "Cooler Master CK550 V2", Keys2(&keys::CK550_V2, Fifth(0x09))),
    board(0x007f, "Cooler Master CK550 V1 / CK552", Keys2(&keys::CK552, Effects)),
    at(0x0065, MOUSE, "Cooler Master MM530", Some(1), VENDOR, Mouse(Some(0x2c), &[11, 5, 8])),
    at(0x0101, MOUSE, "Cooler Master MM711", Some(1), VENDOR, Mouse(None, &[5, 8])),
    at(0x0169, MOUSE, "Cooler Master MM712", Some(3), Some((0xff0a, 2)), Mm712),
    at(0x0141, MOUSE, "Cooler Master MM720", Some(1), VENDOR, Mouse(Some(0x2b), &[5, 8])),
    at(0x0165, MOUSE, "Cooler Master MM730", Some(1), VENDOR, Mouse(Some(0x2b), &[5, 8])),
    at(0x1011, LEDSTRIP, "Cooler Master ARGB", Some(0), VENDOR, Argb),
    at(0x1000, LEDSTRIP, "Cooler Master Small ARGB", Some(0), VENDOR, SmallArgb),
    at(0x0173, LEDSTRIP, "Cooler Master ARGB Gen 2 A1", Some(1), GEN2, Gen2(3)),
    at(0x01c9, LEDSTRIP, "Cooler Master ARGB Gen 2 A1 V2", Some(1), GEN2, Gen2(3)),
    at(0x01cb, LEDSTRIP, "Cooler Master ARGB Gen 2 A1 Mini", Some(1), GEN2, Gen2(1)),
    at(0x01bb, MONITOR, "Cooler Master GM27-FQS ARGB Monitor", Some(0), VENDOR, Panel(&[(2, "Monitor")], 47, 0x80)),
    at(0x01bf, MONITOR, "Cooler Master GM34-CWQ ARGB Monitor", Some(0), VENDOR, Panel(&[(2, "Monitor")], 47, 0x80)),
    at(0x01a9, ACCESSORY, "Cooler Master GD160 ARGB Gaming Desk", Some(0), VENDOR, Panel(&[(1, "Front Desk"), (2, "Back Desk")], 96, 0xff)),
    at(0x014d, GPU, "Cooler Master Radeon RX 6000 GPU", Some(1), None, Gpu(false)),
    at(0x015b, GPU, "Cooler Master Radeon RX 6900 GPU", Some(1), None, Gpu(true)),
];

/// The firmware with a direct mode: these two tell it by their serial number, the same on all of them.
const ARGB_28: &str = "A202105291658";
const SMALL_12: &str = "A202104052336";

pub fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = SPECS.iter().find(|s| s.model.pid == h.pid).ok_or("not in the list")?.family;
    if let Some(want) = match family {
        Argb => Some(ARGB_28),
        SmallArgb => Some(SMALL_12),
        _ => None,
    } {
        let s = serial(&h.path);
        if s != want {
            return Err(format!("firmware {s:?} is not known to take colours"));
        }
    }
    build(w, family)
}

pub fn build(w: Link, family: Family) -> Result<Box<dyn Driver>, String> {
    Ok(match family {
        Keys1(k) => keys::first(w, k)?,
        Keys2(k, start) => keys::second(w, k, start)?,
        Mouse(effects, spots) => {
            let w = Talk::new(w, 250);
            w.ask(&[0x41, 0x80])?;
            let own = w.ask(&[0x52, 0x28])?.filter(|r| r.len() > 5 && r[1..3] == [0x52, 0x28]).map(|r| r[5]);
            Box::new(Mice { w, effects, spots, own: own.filter(|m| *m != CUSTOM), begun: false })
        }
        Mm712 => {
            let w = Talk::new(w, 250);
            w.ask(&[0x44, 0x81, 0x02])?;
            let own = w.ask(&[0x4c, 0x81, 0x07])?.filter(|r| r.len() > 4 && r[1..3] == [0x4c, 0x81]).map(|r| r[4]);
            // 4: colours from software, left on by a program that crashed
            let own = own.filter(|m| *m != 4);
            Box::new(Wireless { w, own, begun: false })
        }
        Gpu(two) => Box::new(Card { w: Talk::new(w, 250), two }),
        Panel(sides, leds, tail) => {
            if sides.len() > 1 {
                // the desk may be in a bad state
                for r in [&[0x80, 0x11][..], &[0x80, 0x0b, 0x01, 0x02], &[0x80, 0x18, 0x01, 0x02]] {
                    say(&w, r)?;
                }
            }
            Box::new(Screen { w, sides, leds, tail, begun: false })
        }
        Argb => argb::strips(w, false),
        SmallArgb => argb::strips(w, true),
        Gen2(ports) => argb::gen2(w, ports)?,
    })
}

fn serial(path: &str) -> String {
    let mut b = [0u16; 128];
    unsafe {
        let Ok(h) = CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { return String::new() };
        let ok = HidD_GetSerialNumberString(h, b.as_mut_ptr().cast(), std::mem::size_of_val(&b) as u32);
        let _ = CloseHandle(h);
        if ok { crate::util::from_wide(&b) } else { String::new() }
    }
}

/// A report without its number, 0.
pub fn say(w: &Link, body: &[u8]) -> Result<(), String> {
    w.write(&[&[0], body].concat())
}

/// Requests that are answered one by one.
pub struct Talk {
    pub w: Link,
    ms: Cell<u32>,
    wait: Cell<u32>,
    /// answers that did not come, less those that did
    missed: Cell<u32>,
    most: u32,
}

/// Milliseconds for an answer after there was none, and after one that came again: all lights share one thread.
const SILENT: u32 = 5;
const AGAIN: u32 = 20;

impl Talk {
    pub fn new(w: Link, ms: u32) -> Self {
        Talk { w, ms: Cell::new(ms), wait: Cell::new(ms), missed: Cell::new(0), most: u32::MAX }
    }

    /// A device that answers everything: without `most` answers it is let go.
    pub fn strict(w: Link, ms: u32, most: u32) -> Self {
        Talk { most, ..Talk::new(w, ms) }
    }

    pub fn ask(&self, body: &[u8]) -> Result<Option<Vec<u8>>, String> {
        say(&self.w, body)?;
        let r = self.w.read(self.wait.get());
        if r.is_some() {
            self.wait.set(self.ms.get());
            self.missed.set(self.missed.get().saturating_sub(1));
        } else {
            self.ms.set(self.ms.get().min(AGAIN));
            self.wait.set(SILENT);
            self.missed.set(self.missed.get().saturating_add(1));
            if self.missed.get() >= self.most {
                return Err("no answer".into());
            }
        }
        Ok(r)
    }
}

/// The mode with a colour for each light.
const CUSTOM: u8 = 0xb0;

struct Mice {
    w: Talk,
    effects: Option<u8>,
    spots: &'static [usize],
    /// the mode it had before us
    own: Option<u8>,
    begun: bool,
}

impl Mice {
    fn apply(&self, mode: u8) -> Result<(), String> {
        self.w.ask(&[0x51, 0x28, 0, 0, mode]).map(|_| ())
    }
}

impl Driver for Mice {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("Mouse", self.spots.len() as u32)]
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        // OpenRGB switches the MM711 to nothing: it takes the colours as it is
        let Some(effects) = self.effects else { return self.w.ask(&[0x41, 0x80]).map(|_| ()) };
        self.w.ask(&[0x51, 0x30])?;
        let mut r = [0xff; 64];
        r[..16].copy_from_slice(&[0x51, effects, 0, 0, CUSTOM, 0, 0x20, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0]);
        self.w.ask(&r)?;
        self.apply(CUSTOM)
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut r = [0u8; 13];
        (r[0], r[1]) = (0x51, 0xa8);
        for (at, c) in self.spots.iter().zip(colors) {
            r[at - 1..][..3].copy_from_slice(c);
        }
        self.w.ask(&r).map(|_| ())
    }

    fn release(&mut self) -> Result<(), String> {
        match self.own {
            Some(m) if std::mem::take(&mut self.begun) => self.apply(m),
            _ => Ok(()),
        }
    }
}

impl Drop for Mice {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

struct Wireless {
    w: Talk,
    own: Option<u8>,
    begun: bool,
}

impl Driver for Wireless {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("Mouse", 1)]
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        say(&self.w.w, &[0x5a, 0x81, 0x02])
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let Some([r, g, b]) = colors.first().copied() else { return Ok(()) };
        say(&self.w.w, &[0x5a, 0x81, 0x02])?; // before every colour, as OpenRGB does
        say(&self.w.w, &[0x5a, 0x81, 0x03, r, g, b])
    }

    fn release(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.begun) {
            return Ok(());
        }
        say(&self.w.w, &[0x5a, 0x81, 0x01])?;
        self.w.ask(&[0x44, 0x81, 0x02])?;
        self.own.map_or(Ok(()), |m| self.w.ask(&[0x4c, 0x81, 0x08, m]).map(|_| ()))
    }
}

impl Drop for Wireless {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// OpenRGB knows no way back to the card's own light.
struct Card {
    w: Talk,
    two: bool,
}

impl Driver for Card {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("GPU", 1)]
    }

    fn take_control(&mut self) -> Result<(), String> {
        Ok(()) // with every colour
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let Some([r, g, b]) = colors.first().copied() else { return Ok(()) };
        self.w.ask(&[0x41, 0x80])?;
        if self.two {
            self.w.ask(&[0x51, 0x9c, 0x01, 0, r, g, b])?;
        }
        let mut m = [0xff; 64];
        m[..16].copy_from_slice(&[0x51, 0x2c, 0x01, 0, 0, 0xff, 0, 0xff, 0xff, 0xff, r, g, b, 0, 0, 0]);
        say(&self.w.w, &m)?;
        self.w.ask(&[0x51, 0xa0, 0x01, 0, 0, 0x03, 0, 0, 0x05, 0x06])?;
        self.w.ask(&[0x51, 0x28, 0, 0, 0xe0]).map(|_| ())
    }
}

struct Screen {
    w: Link,
    sides: &'static [(u8, &'static str)],
    leds: u32,
    tail: u8,
    begun: bool,
}

impl Screen {
    fn software(&self, on: bool) -> Result<(), String> {
        self.sides.iter().try_for_each(|(side, _)| say(&self.w, &[0x80, 0x07, 0x02, *side, 0, on.into()]))
    }
}

impl Driver for Screen {
    fn zones(&self) -> Vec<Zone> {
        self.sides.iter().map(|(_, name)| fixed(name, self.leds)).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        self.software(true)
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        for ((side, _), c) in self.sides.iter().zip(colors.chunks(self.leds as usize)) {
            let mut b = [0u8; 58 + 6 * 63];
            put(&mut b, c);
            let (head, rest) = b.split_at(58);
            say(&self.w, &[&[0, 0x07, 0x02, *side, 0x01, self.tail], head].concat())?;
            for (i, part) in (1u8..).zip(rest.chunks(63)) {
                say(&self.w, &[&[if i == 6 { 0x86 } else { i }], part].concat())?;
            }
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.begun) { self.software(false) } else { Ok(()) }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
pub mod tests {
    use super::{super::tests::Fake, *};

    pub fn family(pid: u16) -> Family {
        SPECS.iter().find(|s| s.model.pid == pid).unwrap().family
    }

    /// The driver of a model, with these answers prepared; what it sent while opening is kept.
    pub fn driver(pid: u16, replies: &[(&[u8], &[u8])]) -> (Fake, Box<dyn Driver>) {
        let w = Fake::default();
        w.0.borrow_mut().replies = replies.iter().map(|(q, a)| (q.to_vec(), a.to_vec())).collect();
        let d = build(Box::new(w.clone()), family(pid)).unwrap();
        (w, d)
    }

    pub fn sent(w: &Fake) -> Vec<Vec<u8>> {
        std::mem::take(&mut w.0.borrow_mut().sent)
    }

    /// Distinct colours without a zero or a repeated byte nearby.
    pub fn colors(n: usize) -> Vec<Rgb> {
        (0..n).map(|i| [i as u8 + 1, 100, 255 - i as u8]).collect()
    }

    pub fn flat(c: &[Rgb]) -> Vec<u8> {
        c.concat()
    }

    /// A report as Windows sends it, cut to `n`.
    fn padded(r: &[u8], n: usize) -> Vec<u8> {
        assert!(r.len() <= 65);
        let mut r = r.to_vec();
        r.resize(65.max(n), 0);
        r
    }

    #[test]
    fn mice_with_a_custom_mode() {
        let (w, mut d) = driver(0x0141, &[(&[0, 0x41, 0x80], &[0; 65]), (&[0, 0x52, 0x28], &[0, 0x52, 0x28, 0, 0, 3])]);
        assert_eq!(sent(&w), [vec![0, 0x41, 0x80], vec![0, 0x52, 0x28]]);
        d.take_control().unwrap();
        let s = sent(&w);
        assert_eq!((s.len(), &s[0][..], &s[2][..]), (3, &[0, 0x51, 0x30][..], &[0, 0x51, 0x28, 0, 0, 0xb0][..]));
        assert_eq!(s[1][..17], [0, 0x51, 0x2b, 0, 0, 0xb0, 0, 0x20, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0]);
        assert!(s[1].len() == 65 && s[1][17..].iter().all(|b| *b == 0xff));
        // wheel, logo, and the buttons of the MM530 black
        d.write(&[[1, 2, 3], [4, 5, 6]]).unwrap();
        assert_eq!(sent(&w), [[0, 0x51, 0xa8, 0, 0, 1, 2, 3, 4, 5, 6, 0, 0, 0]]);
        d.release().unwrap();
        d.release().unwrap();
        assert_eq!(sent(&w), [[0, 0x51, 0x28, 0, 0, 3]]);

        let (w, mut d) = driver(0x0065, &[]);
        sent(&w);
        d.take_control().unwrap();
        assert_eq!(sent(&w)[1][..6], [0, 0x51, 0x2c, 0, 0, 0xb0]);
        // wheel, buttons, logo
        d.write(&[[1, 2, 3], [4, 5, 6], [7, 8, 9]]).unwrap();
        assert_eq!(sent(&w), [[0, 0x51, 0xa8, 0, 0, 4, 5, 6, 7, 8, 9, 1, 2, 3]]);
        // it did not say what it showed before
        d.release().unwrap();
        assert!(sent(&w).is_empty());
    }

    #[test]
    fn mm711_and_mm712() {
        let (w, mut d) = driver(0x0101, &[]);
        sent(&w);
        d.take_control().unwrap();
        d.write(&[[1, 2, 3], [4, 5, 6]]).unwrap();
        assert_eq!(sent(&w), [vec![0, 0x41, 0x80], vec![0, 0x51, 0xa8, 0, 0, 1, 2, 3, 4, 5, 6, 0, 0, 0]]);

        let (w, mut d) = driver(0x0169, &[(&[0, 0x44], &[0; 65]), (&[0, 0x4c, 0x81, 0x07], &[0, 0x4c, 0x81, 0x07, 2])]);
        assert_eq!(sent(&w), [[0, 0x44, 0x81, 0x02], [0, 0x4c, 0x81, 0x07]]);
        d.take_control().unwrap();
        assert_eq!(sent(&w), [[0, 0x5a, 0x81, 0x02]]);
        d.write(&[[1, 2, 3]]).unwrap();
        assert_eq!(sent(&w), [vec![0, 0x5a, 0x81, 0x02], vec![0, 0x5a, 0x81, 0x03, 1, 2, 3]]);
        d.release().unwrap();
        assert_eq!(sent(&w), [vec![0, 0x5a, 0x81, 0x01], vec![0, 0x44, 0x81, 0x02], vec![0, 0x4c, 0x81, 0x08, 2]]);
    }

    #[test]
    fn radeon_cards() {
        for (pid, two) in [(0x014d, false), (0x015b, true)] {
            let (w, mut d) = driver(pid, &[]);
            d.take_control().unwrap();
            assert!(sent(&w).is_empty());
            d.write(&[[1, 2, 3]]).unwrap();
            let mut s = sent(&w);
            assert_eq!(s.remove(0), [0, 0x41, 0x80]);
            if two {
                assert_eq!(padded(&s.remove(0), 65)[..12], [0, 0x51, 0x9c, 0x01, 0, 1, 2, 3, 0, 0, 0, 0]);
            }
            assert_eq!(s[0][..17], [0, 0x51, 0x2c, 0x01, 0, 0, 0xff, 0, 0xff, 0xff, 0xff, 1, 2, 3, 0, 0, 0]);
            assert!(s[0].len() == 65 && s[0][17..].iter().all(|b| *b == 0xff));
            assert_eq!(s[1..], [vec![0, 0x51, 0xa0, 0x01, 0, 0, 0x03, 0, 0, 0x05, 0x06], vec![0, 0x51, 0x28, 0, 0, 0xe0]]);
        }
    }

    #[test]
    fn monitor_and_desk() {
        let check = |s: &[Vec<u8>], side, tail, c: &[Rgb]| {
            assert_eq!(s.len(), 7);
            assert!(s.iter().all(|r| r.len() == 65));
            assert_eq!(s[0][..7], [0, 0, 0x07, 0x02, side, 0x01, tail]);
            assert_eq!(s[1..].iter().map(|r| r[1]).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 0x86]);
            let all = [&s[0][7..], &s[1..].iter().flat_map(|r| r[2..].to_vec()).collect::<Vec<_>>()].concat();
            assert_eq!(all[..3 * c.len()], flat(c));
            assert!(all[3 * c.len()..].iter().all(|b| *b == 0));
        };
        let (w, mut d) = driver(0x01bb, &[]);
        d.take_control().unwrap();
        assert_eq!(sent(&w), [[0, 0x80, 0x07, 0x02, 0x02, 0, 1]]);
        let c = colors(47);
        assert_eq!(d.zones(), [fixed("Monitor", 47)]);
        d.write(&c).unwrap();
        check(&sent(&w), 2, 0x80, &c);
        d.release().unwrap();
        assert_eq!(sent(&w), [[0, 0x80, 0x07, 0x02, 0x02, 0, 0]]);

        let (w, mut d) = driver(0x01a9, &[]);
        assert_eq!(sent(&w), [vec![0, 0x80, 0x11], vec![0, 0x80, 0x0b, 0x01, 0x02], vec![0, 0x80, 0x18, 0x01, 0x02]]);
        d.take_control().unwrap();
        assert_eq!(sent(&w), [[0, 0x80, 0x07, 0x02, 1, 0, 1], [0, 0x80, 0x07, 0x02, 2, 0, 1]]);
        let c = colors(192);
        assert_eq!(d.zones().iter().map(|z| z.leds).sum::<u32>(), 192);
        d.write(&c).unwrap();
        let s = sent(&w);
        check(&s[..7], 1, 0xff, &c[..96]);
        check(&s[7..], 2, 0xff, &c[96..]);
        d.release().unwrap();
        assert_eq!(sent(&w), [[0, 0x80, 0x07, 0x02, 1, 0, 0], [0, 0x80, 0x07, 0x02, 2, 0, 0]]);
    }

    #[test]
    fn no_command_saves() {
        // 50 55, 54 81 01
        for s in SPECS.iter().filter(|s| !matches!(s.family, Gen2(_))) {
            let w = Fake::default();
            w.0.borrow_mut().awake = true;
            let mut d = build(Box::new(w.clone()), s.family).unwrap();
            d.take_control().unwrap();
            d.write(&colors(d.zones().iter().map(|z| z.leds as usize).sum())).unwrap();
            d.release().unwrap();
            assert!(sent(&w).iter().all(|r| r.len() <= 65 && r[0] == 0 && r[1] != 0x50 && r[1] != 0x54), "{}", s.model.name);
        }
    }
}
