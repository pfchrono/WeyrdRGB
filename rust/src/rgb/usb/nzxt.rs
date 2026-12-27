//! NZXT strip and fan light controllers, Kraken coolers and the Lift mouse. Protocols after OpenRGB's
//! NZXTHue1Controller, NZXTHue2Controller and NZXTMouseController by Adam Honse, its Hue 2 device list by
//! Ferrah Aiko and NZXTKrakenController by Martin Hartl (GPL-2.0-or-later).
//!
//! Most of these run fans and pumps too: only questions and colours are sent, never a speed. The Hue+ is not
//! here: it is a serial port.

use std::time::{Duration, Instant};

use super::{COOLER, Driver, HidIface, LEDSTRIP, Link, MOUSE, Model, Rgb, Zone, fixed, model};

#[derive(Clone, Copy)]
enum Family {
    /// one channel; says by itself what hangs on it
    Hue1,
    /// a zone for each channel; asked what hangs on them
    Hue2(&'static [&'static str]),
    /// one long report for a channel, and each is confirmed
    Plus(&'static [&'static str]),
    Kraken,
    Lift,
}

use Family::*;

pub struct Spec {
    pub model: Model,
    family: Family,
}

/// `out`: the longest report sent, so that an interface which takes no such reports is passed over.
const fn at(pid: u16, kind: u32, name: &'static str, family: Family) -> Spec {
    let out = match family {
        Hue1 => 65,
        Hue2(_) => 64,
        Plus(_) => 124,
        Kraken => 32,
        Lift => 48,
    };
    Spec { model: Model { out, ..model(0x1e71, pid, kind, name, open) }, family }
}

const SIX: &[&str] = &["Hue 2 Channel 1", "Hue 2 Channel 2", "Hue 2 Channel 3", "Hue 2 Channel 4", "Hue 2 Channel 5", "Hue 2 Channel 6"];
const FOUR: &[&str] = SIX.split_at(4).0;
const THREE: &[&str] = SIX.split_at(3).0;
const TWO: &[&str] = SIX.split_at(2).0;
const X3: &[&str] = &["RGB Header", "Ring", "Logo"];

#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
    at(0x1714, LEDSTRIP, "NZXT Smart Device V1", Hue1),
    at(0x2009, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(TWO)),
    at(0x2010, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(TWO)),
    at(0x200e, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(TWO)),
    at(0x2011, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(SIX)),
    at(0x2019, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(SIX)),
    at(0x2020, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(SIX)),
    at(0x201f, LEDSTRIP, "NZXT RGB & Fan Controller", Hue2(SIX)),
    at(0x2022, LEDSTRIP, "NZXT RGB & Fan Controller 2024", Hue2(SIX)),
    at(0x201b, LEDSTRIP, "NZXT B650E Motherboard", Hue2(SIX)),
    at(0x2001, LEDSTRIP, "NZXT Hue 2", Hue2(FOUR)),
    at(0x2002, LEDSTRIP, "NZXT Hue 2 Ambient", Hue2(TWO)),
    at(0x2005, LEDSTRIP, "NZXT Hue 2 Motherboard", Hue2(TWO)),
    at(0x200b, LEDSTRIP, "NZXT Hue 2 Motherboard", Hue2(TWO)),
    at(0x2007, LEDSTRIP, "NZXT Kraken X3 Series", Hue2(X3)),
    at(0x2014, LEDSTRIP, "NZXT Kraken X3 Series RGB", Hue2(X3)),
    at(0x3012, LEDSTRIP, "NZXT Kraken 2024 ELITE Series RGB", Hue2(TWO)),
    at(0x3014, LEDSTRIP, "NZXT Kraken 2024 Plus", Plus(&["Fans"])),
    at(0x2012, LEDSTRIP, "NZXT RGB Controller", Hue2(THREE)),
    at(0x2021, LEDSTRIP, "NZXT RGB Controller", Hue2(THREE)),
    at(0x2006, LEDSTRIP, "NZXT Smart Device V2", Hue2(TWO)),
    at(0x200d, LEDSTRIP, "NZXT Smart Device V2", Hue2(TWO)),
    at(0x200f, LEDSTRIP, "NZXT Smart Device V2", Hue2(TWO)),
    at(0x170e, COOLER, "NZXT Kraken X2", Kraken),
    at(0x1715, COOLER, "NZXT Kraken M2", Kraken),
    Spec { model: Model { mi: Some(0), usage: Some((0xffca, 1)), ..at(0x2100, MOUSE, "NZXT Lift", Lift).model }, family: Lift },
];

/// The most LEDs a channel takes, and those that go into one report of the Hue 1 and 2.
const CHANNEL_MAX: u32 = 40;
const PER_REPORT: usize = 20;
/// An answer takes up to 200 ms; status reports come in between.
const ANSWER: Duration = Duration::from_secs(1);
/// Milliseconds for a confirmation, and for the next one after there was none: all lights share one thread.
const ACK: u32 = 100;
const SILENT: u32 = 5;

pub fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = SPECS.iter().find(|s| s.model.pid == h.pid).ok_or("not in the list")?.family;
    let leds = match family {
        Hue1 => {
            // OpenRGB sends 01 5c first, but that one makes the device detect its fans anew: left out
            let r = ask(&w, &[0x01, 0x5d], |r| r.len() >= 21)?.ok_or("no status from the device")?;
            vec![(u32::from(r[0x11]) * if r[0x10] >> 3 == 0 { 10 } else { 8 }).min(CHANNEL_MAX)]
        }
        Hue2(zones) | Plus(zones) => {
            ask(&w, &[0x10, 0x01], |r| r.starts_with(&[0x11, 0x01]))?; // its version
            let r = ask(&w, &[0x20, 0x03], |r| r.starts_with(&[0x21, 0x03]) && r.len() >= 0x0f + 6 * zones.len())?;
            match (r, family) {
                (Some(r), _) => r[0x0f..].chunks(6).take(zones.len()).map(|c| channel_leds(c, family)).collect(),
                (None, Plus(_)) => vec![channel_leds(&[], family); zones.len()],
                (None, _) => return Err("the device does not say what is connected".into()),
            }
        }
        Kraken => Vec::new(),
        Lift => {
            ask(&w, &[0x43, 0x81, 0, 0x01], |r| r.starts_with(&[0x43, 0x86]))?; // its version
            Vec::new()
        }
    };
    Ok(Box::new(Nzxt { w, family, leds, wait: ACK }))
}

/// Sends a question and gives its answer; other reports are passed over.
fn ask(w: &Link, question: &[u8], answer: impl Fn(&[u8]) -> bool) -> Result<Option<Vec<u8>>, String> {
    w.write(question)?;
    let end = Instant::now() + ANSWER;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match w.read(left.as_millis() as u32) {
            Some(r) if answer(&r) => return Ok(Some(r)),
            Some(_) => {}
            None => break,
        }
    }
    Ok(None)
}

/// The LEDs of one thing on a channel.
fn accessory_leds(id: u8) -> u32 {
    match id {
        0x01 | 0x04 | 0x0a => 10,                                    // Hue 1 and 2 strips, 200 mm underglow
        0x02 | 0x05 | 0x0b | 0x0c | 0x10 | 0x17 | 0x18 | 0x19 => 8, // Aer 1 and 2, short strip, Kraken X3 ring, F120 and F140 Core
        0x06 => 6,                                                   // the shortest strip
        0x08 => 14,                                                  // cable comb
        0x09 => 15,                                                  // 300 mm underglow
        0x11 => 1,                                                   // Kraken X3 logo
        0x13 | 0x14 => 18,                                           // F120 and F140 RGB
        0x15 | 0x16 => 20,                                           // F120 and F140 Duo
        0x1c => 16,                                                  // F280 Core
        0x1d | 0x1e | 0x1f | 0x2a => 24,                             // F360, Kraken Elite ring, F420, Kraken 2024 Plus fans
        _ => 0,
    }
}

fn channel_leds(ids: &[u8], family: Family) -> u32 {
    match ids.iter().map(|id| accessory_leds(*id)).sum() {
        0 if matches!(family, Plus(_)) => 24, // unknown fans: three of eight, as on this cooler
        n => n.min(CHANNEL_MAX),
    }
}

fn grb(colors: &[Rgb]) -> Vec<u8> {
    colors.iter().flat_map(|[r, g, b]| [*g, *r, *b]).collect()
}

struct Nzxt {
    w: Link,
    family: Family,
    /// on each channel
    leds: Vec<u32>,
    wait: u32,
}

impl Nzxt {
    fn hue1(&self, colors: &[Rgb]) -> Result<(), String> {
        let (first, second) = colors.split_at(colors.len().min(PER_REPORT));
        self.w.write(&[&[0x02, 0x4b, 0, 0, 0], &grb(first)[..]].concat())?;
        // OpenRGB repeats the first colours here, surely by mistake: it counts only what is left over
        self.w.write(&[&[0x03], &grb(second)[..]].concat())
    }

    fn hue2(&self, bit: u8, colors: &[Rgb]) -> Result<(), String> {
        for (group, part) in (0x10u8..).zip(colors.chunks(PER_REPORT)) {
            self.w.write(&[&[0x22, group, bit, 0], &grb(part)[..]].concat())?;
        }
        self.w.write(&[0x22, 0xa0, bit, 0, 0x01, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 0x01])
    }

    fn plus(&mut self, bit: u8, colors: &[Rgb]) -> Result<(), String> {
        self.w.write(&[&[0x26, 0x14, bit, bit], &grb(colors)[..]].concat())?;
        for _ in 0..5 {
            let Some(r) = self.w.read(self.wait) else {
                self.wait = SILENT;
                break;
            };
            if r.starts_with(&[0xff, 0x01]) && r.get(0x0e..0x10) == Some(&[0x26, 0x14]) {
                self.wait = ACK;
                break;
            }
        }
        Ok(())
    }

    /// The logo wants green first, the ring red.
    fn kraken(&self, colors: &[Rgb]) -> Result<(), String> {
        let (logo, ring) = colors.split_at(colors.len().min(1));
        self.w.write(&[&[0x02, 0x4c, 0, 0, 0x02], &grb(logo)[..], ring.as_flattened()].concat())
    }

    fn lift(&self, colors: &[Rgb]) -> Result<(), String> {
        let mut r = [0u8; 48];
        r[..6].copy_from_slice(&[0x43, 0xae, 0, 0x10, 0x02, 0x3f]);
        r[24] = 0x06;
        for (at, c) in [33, 29, 25, 37, 41, 45].into_iter().zip(colors) {
            r[at..at + 3].copy_from_slice(c);
        }
        self.w.write(&r)
    }
}

impl Driver for Nzxt {
    fn zones(&self) -> Vec<Zone> {
        let channels = |names: &[&str]| names.iter().zip(&self.leds).map(|(n, leds)| Zone { name: (*n).into(), min: 0, max: CHANNEL_MAX, leds: *leds }).collect();
        match self.family {
            Hue1 => channels(&["Hue 1 Channel"]),
            Hue2(names) | Plus(names) => channels(names),
            Kraken => vec![fixed("Logo", 1), fixed("Ring", 8)],
            Lift => vec![fixed("Left", 3), fixed("Right", 3)],
        }
    }

    /// Nothing to switch: the first colours end the device's own effect.
    fn take_control(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resize(&mut self, zone: usize, leds: u32) {
        if let Some(n) = self.leds.get_mut(zone) {
            *n = leds.min(CHANNEL_MAX);
        }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        match self.family {
            Kraken => return self.kraken(&colors[..colors.len().min(9)]),
            Lift => return self.lift(colors),
            _ => {}
        }
        let mut rest = colors;
        for channel in 0..self.leds.len() {
            let (now, later) = rest.split_at(rest.len().min(self.leds[channel] as usize));
            rest = later;
            if now.is_empty() {
                continue;
            }
            match self.family {
                Hue1 => self.hue1(now)?,
                Plus(_) => self.plus(1 << channel, now)?,
                _ => self.hue2(1 << channel, now)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    /// The answer to 20 03 with these things on the channels.
    fn list(len: usize, channels: &[&[u8]]) -> Vec<u8> {
        let mut r = vec![0u8; len];
        (r[0], r[1]) = (0x21, 0x03);
        for (i, ids) in channels.iter().enumerate() {
            r[0x0f + 6 * i..][..ids.len()].copy_from_slice(ids);
        }
        r
    }

    fn status(kind: u8, count: u8) -> Vec<u8> {
        let mut r = vec![0u8; 21];
        (r[0], r[0x10], r[0x11]) = (0x04, kind, count);
        r
    }

    fn try_open(pid: u16, question: &[u8], answer: Vec<u8>) -> (Fake, Result<Box<dyn Driver>, String>) {
        let w = Fake::default();
        // a report nobody asked for comes first
        w.0.borrow_mut().waiting.push_back([vec![0x67, 0x02], vec![0x21; 18]].concat());
        w.0.borrow_mut().replies.push((question.to_vec(), answer));
        // the version only where it is asked for
        if question == [0x20, 0x03] {
            w.0.borrow_mut().replies.push((vec![0x10, 0x01], [vec![0x11, 0x01], vec![0; 62]].concat()));
        }
        let d = open(Box::new(w.clone()), &HidIface { pid, ..Default::default() });
        (w, d)
    }

    /// The device and what was sent to open it and take it over.
    fn device(pid: u16, question: &[u8], answer: Vec<u8>) -> (Fake, Box<dyn Driver>, Vec<Vec<u8>>) {
        let (w, d) = try_open(pid, question, answer);
        let mut d = d.unwrap();
        d.take_control().unwrap();
        let start = std::mem::take(&mut w.0.borrow_mut().sent);
        (w, d, start)
    }

    fn sent(w: &Fake) -> Vec<Vec<u8>> {
        std::mem::take(&mut w.0.borrow_mut().sent)
    }

    /// LED i is red i, green 100 + i, blue 200 + i.
    fn colors(n: usize) -> Vec<Rgb> {
        (0..n as u8).map(|i| [i, 100 + i, 200 + i]).collect()
    }

    /// LEDs a to b as green, red, blue.
    fn wire(a: u8, b: u8) -> Vec<u8> {
        (a..b).flat_map(|i| [100 + i, i, 200 + i]).collect()
    }

    fn leds(d: &dyn Driver) -> Vec<u32> {
        d.zones().iter().map(|z| z.leds).collect()
    }

    #[test]
    fn hue1_counts_strips_or_fans() {
        let count = |kind, n| leds(device(0x1714, &[1, 0x5d], status(kind, n)).1.as_ref())[0];
        assert_eq!([count(0, 3), count(1 << 3, 3), count(7, 1), count(0, 9)], [30, 24, 10, 40]);
        assert_eq!(count(0, 0), 0);
        assert!(try_open(0x1714, &[9], Vec::new()).1.is_err());
    }

    #[test]
    fn hue1_frame() {
        let (w, mut d, start) = device(0x1714, &[1, 0x5d], status(0, 3));
        assert_eq!(start, [[1, 0x5d]]); // without 01 5c, which detects fans
        d.write(&colors(30)).unwrap();
        assert_eq!(sent(&w), [[vec![2, 0x4b, 0, 0, 0], wire(0, 20)].concat(), [vec![3], wire(20, 30)].concat()]);
        // the second report goes out even when it is empty
        d.resize(0, 2);
        d.write(&colors(2)).unwrap();
        assert_eq!(sent(&w), [vec![2, 0x4b, 0, 0, 0, 100, 0, 200, 101, 1, 201], vec![3]]);
    }

    #[test]
    fn hue2_counts_what_hangs_on_a_channel() {
        let (_, d, start) = device(0x2011, &[0x20, 3], list(64, &[&[1, 2, 6], &[0x13, 0x13, 0x13], &[], &[0x77, 0x11], &[8, 9], &[0, 0, 0, 0, 0, 0x1c]]));
        assert_eq!(start, [[0x10, 1], [0x20, 3]]);
        assert_eq!(leds(d.as_ref()), [24, 40, 0, 1, 29, 16]);
        assert_eq!(d.zones()[5].name, "Hue 2 Channel 6");
        // the numbers of UpdateDeviceList
        let all = [(1, 10), (2, 8), (3, 0), (4, 10), (5, 8), (6, 6), (7, 0), (8, 14), (9, 15), (0x0a, 10), (0x0b, 8), (0x0c, 8), (0x10, 8), (0x11, 1), (0x13, 18), (0x14, 18), (0x15, 20), (0x16, 20), (0x17, 8), (0x18, 8), (0x19, 8), (0x1c, 16), (0x1d, 24), (0x1e, 24), (0x1f, 24), (0x2a, 24)];
        for (id, n) in all {
            assert_eq!(accessory_leds(id), n, "{id:#x}");
        }
        assert_eq!((0..=255).filter(|id| accessory_leds(*id) > 0).count(), 24);
        // silence is not "nothing connected"
        assert!(try_open(0x2011, &[9], Vec::new()).1.is_err());
    }

    #[test]
    fn hue2_frame() {
        let (w, mut d, _) = device(0x2001, &[0x20, 3], list(64, &[&[2], &[], &[4, 4, 6], &[0x15, 0x15]]));
        assert_eq!(leds(d.as_ref()), [8, 0, 26, 40]);
        d.write(&colors(50)).unwrap(); // the last channel gets 16 of its 40
        let apply = |bit| vec![0x22, 0xa0, bit, 0, 1, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 1];
        let part = |group, bit, a, b| [vec![0x22, group, bit, 0], wire(a, b)].concat();
        assert_eq!(sent(&w), [part(0x10, 1, 0, 8), apply(1), part(0x10, 4, 8, 28), part(0x11, 4, 28, 34), apply(4), part(0x10, 8, 34, 50), apply(8)]);
    }

    #[test]
    fn kraken_x3_has_a_ring_and_a_logo() {
        let (w, mut d, _) = device(0x2007, &[0x20, 3], list(64, &[&[], &[0x10], &[0x11]]));
        assert_eq!(d.zones().iter().map(|z| (z.name.as_str(), z.leds)).collect::<Vec<_>>(), [("RGB Header", 0), ("Ring", 8), ("Logo", 1)]);
        d.write(&colors(9)).unwrap();
        let s = sent(&w);
        assert_eq!((s.len(), &s[0][..3], &s[2][..]), (4, &[0x22, 0x10, 2][..], &[0x22, 0x10, 4, 0, 108, 8, 208][..]));
    }

    #[test]
    fn kraken_2024_plus() {
        for d in [device(0x3014, &[0x20, 3], list(512, &[&[0x2a]])), device(0x3014, &[0x20, 3], list(512, &[&[0x99]])), device(0x3014, &[9], Vec::new())] {
            assert_eq!(leds(d.1.as_ref()), [24]);
        }
        let (w, mut d, _) = device(0x3014, &[0x20, 3], list(512, &[&[0x2a]]));
        let mut ack = vec![0u8; 512];
        (ack[0], ack[1], ack[0x0e], ack[0x0f]) = (0xff, 1, 0x26, 0x14);
        // another report, the confirmation, and one that stays for later
        w.0.borrow_mut().waiting.extend([vec![0x75; 512], ack, vec![0x75; 512]]);
        d.write(&colors(24)).unwrap();
        assert_eq!(sent(&w), [[vec![0x26, 0x14, 1, 1], wire(0, 24)].concat()]);
        assert_eq!(w.0.borrow().waiting.len(), 1);
        d.write(&colors(24)).unwrap(); // not confirmed: no error
    }

    #[test]
    fn kraken_x2_logo_is_grb_and_ring_rgb() {
        let (w, mut d, start) = device(0x170e, &[9], Vec::new());
        assert!(start.is_empty());
        assert_eq!(leds(d.as_ref()), [1, 8]);
        d.write(&colors(9)).unwrap();
        let ring: Vec<u8> = (1..9).flat_map(|i| [i, 100 + i, 200 + i]).collect();
        assert_eq!(sent(&w), [[vec![2, 0x4c, 0, 0, 2, 100, 0, 200], ring].concat()]);
    }

    #[test]
    fn lift() {
        let (w, mut d, start) = device(0x2100, &[0x43, 0x81], vec![0x43, 0x86, 0, 1, 2, 3]);
        assert_eq!(start, [[0x43, 0x81, 0, 1]]);
        d.write(&colors(6)).unwrap();
        let mut r = vec![0x43, 0xae, 0, 0x10, 2, 0x3f];
        r.resize(24, 0);
        r.extend([6, 2, 102, 202, 0, 1, 101, 201, 0, 0, 100, 200, 0, 3, 103, 203, 0, 4, 104, 204, 0, 5, 105, 205]);
        assert_eq!(sent(&w), [r]);
    }

    /// Fans and pumps are 02 4d, 62 xx and 72 xx, their detection 01 5c and 60 03. Only what is listed here may go out.
    #[test]
    fn only_lights_are_touched() {
        for s in SPECS {
            let (question, answer): (&[u8], _) = match s.family {
                Hue1 => (&[1, 0x5d], status(0, 4)),
                _ => (&[0x20, 3], list(512, &[&[4u8; 6][..]; 6])),
            };
            let (w, d) = try_open(s.model.pid, question, answer);
            let mut d = d.unwrap();
            d.take_control().unwrap();
            for i in 0..d.zones().len() {
                d.resize(i, 99);
            }
            let n = leds(d.as_ref()).iter().sum::<u32>() as usize;
            assert!(n > 0, "{}", s.model.name);
            d.write(&vec![[0x4d, 0x62, 0x72]; n]).unwrap();
            d.idle().unwrap();
            d.release().unwrap();
            drop(d);
            for r in sent(&w) {
                let ok = match s.family {
                    Hue1 => matches!(r[..], [1, 0x5d] | [2, 0x4b, ..] | [3, ..]),
                    Hue2(_) => matches!(r[..], [0x10, 1] | [0x20, 3] | [0x22, 0x10 | 0x11 | 0xa0, ..]),
                    Plus(_) => matches!(r[..], [0x10, 1] | [0x20, 3] | [0x26, 0x14, ..]),
                    Kraken => matches!(r[..], [2, 0x4c, ..]),
                    Lift => matches!(r[..], [0x43, 0x81 | 0xae, ..]),
                };
                assert!(ok && r.len() <= s.model.out.into(), "{}: {r:x?}", s.model.name);
            }
        }
    }
}
