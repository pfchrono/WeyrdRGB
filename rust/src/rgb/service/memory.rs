//! Corsair DDR4 memory with RGB. Protocol after OpenRGB's CorsairDRAMController by Adam Honse and Erik Gilling
//! (GPL-2.0-or-later). Only its "direct" colours are used: they are not saved, so the chip's flash does
//! not wear; sticks with firmware too old for them are left alone.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use super::{
    Finder, Info, Light, Rgb, note,
    smbus::{ALLOWED, Bus, Smbus},
};

const DRAM: u32 = 1;
const CORSAIR: u16 = 0x1b1c;

struct Model {
    pids: [u16; 2],
    name: &'static str,
    leds: u32,
    /// the first LED is at the other end
    reverse: bool,
}

const MODELS: [Model; 4] = [
    Model { pids: [0x0100, 0x0101], name: "Corsair Vengeance RGB Pro DDR4", leds: 10, reverse: false },
    Model { pids: [0x0200, 0x0201], name: "Corsair Dominator Platinum RGB DDR4", leds: 12, reverse: true },
    Model { pids: [0x0300, 0x0301], name: "Corsair Vengeance RGB Pro SL DDR4", leds: 10, reverse: false },
    Model { pids: [0x0400, 0x0401], name: "Corsair Vengeance RGB RS DDR4", leds: 6, reverse: false },
];

mod reg {
    pub const START: u8 = 0x21;
    pub const COLORS_1: u8 = 0x31;
    pub const COLORS_2: u8 = 0x32;
    pub const DATA: u8 = 0x40;
    pub const CHECKSUM: u8 = 0x42;
    pub const SIGN_1: u8 = 0x43;
    pub const SIGN_2: u8 = 0x44;
    pub const DEVICE_INFO: u8 = 0x61;
}

/// CRC-8, polynomial 7.
fn crc(data: &[u8]) -> u8 {
    data.iter().fold(0, |c, b| (0..8).fold(c ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ 7 } else { c << 1 }))
}

/// Reads only: does a Corsair light chip answer here?
fn answers(b: &dyn Bus, chip: u8) -> bool {
    matches!(b.read(chip, reg::SIGN_1), Ok(0x1a..=0x1c)) && matches!(b.read(chip, reg::SIGN_2), Ok(1 | 3 | 4))
}

/// The chip's description of itself with a right checksum.
fn describe(b: &dyn Bus, chip: u8) -> Result<[u8; 32], String> {
    b.write(chip, reg::DEVICE_INFO, 0)?;
    b.write(chip, reg::START, 0)?;
    let mut d = [0; 32];
    for x in &mut d {
        *x = b.read(chip, reg::DATA)?;
    }
    if b.read(chip, reg::CHECKSUM)? != crc(&d) {
        return Err("its description came damaged".into());
    }
    Ok(d)
}

/// No colour is written before all of this is right. Another program that asks the same chip meanwhile
/// (OpenRGB does when it starts) mixes up the answer: it is asked for a few times.
fn identify(b: &dyn Bus, chip: u8) -> Result<&'static Model, String> {
    let mut d = describe(b, chip);
    for _ in 0..4 {
        if d.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        d = describe(b, chip);
    }
    let d = d?;
    let word = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
    let m = MODELS.iter().find(|m| word(0) == CORSAIR && m.pids.contains(&word(2))).ok_or_else(|| format!("unknown memory {:04x}:{:04x}", word(0), word(2)))?;
    if d[28] < 4 {
        return Err(format!("{}: its firmware (protocol {}) only saves colours", m.name, d[28]));
    }
    Ok(m)
}

struct Stick {
    bus: Rc<dyn Bus>,
    chip: u8,
    m: &'static Model,
}

/// LED count, colours, checksum; the first block is always a full one.
fn packet(m: &Model, colors: &[Rgb]) -> Vec<u8> {
    let mut p = vec![m.leds as u8];
    if m.reverse {
        p.extend(colors.iter().rev().flatten());
    } else {
        p.extend(colors.iter().flatten());
    }
    p.push(crc(&p));
    p.resize(p.len().max(32), 0);
    p
}

impl Stick {
    fn show(&self, p: &[u8]) -> Result<(), String> {
        let (a, rest) = p.split_at(p.len().min(32));
        self.bus.block(self.chip, reg::COLORS_1, a)?;
        if rest.is_empty() { Ok(()) } else { self.bus.block(self.chip, reg::COLORS_2, rest) }
    }
}

impl Light for Stick {
    fn info(&self) -> Info {
        Info { id: 0, kind: DRAM, name: self.m.name.into(), zone: "Corsair DRAM".into(), leds: self.m.leds, at: place(self.chip) }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let p = packet(self.m, colors);
        self.show(&p).or_else(|_| {
            std::thread::sleep(Duration::from_millis(20)); // the bus is shared with the sensors
            self.show(&p)
        })
    }
}

/// OpenRGB's words for the chip.
fn place(chip: u8) -> String {
    format!("I2C: PawnIO SMBus PIIX4 0, address 0x{chip:02X}")
}

#[derive(Default)]
pub struct Memory {
    bus: Option<Rc<dyn Bus>>,
    chips: Vec<u8>,
    /// not before this
    again: Option<Instant>,
    scans: u32,
}

/// Chips that answer, `known` ones not asked.
fn scan(b: &dyn Bus, known: &[u8]) -> Vec<u8> {
    ALLOWED
        .filter(|c| !known.contains(c))
        .filter(|c| {
            std::thread::sleep(Duration::from_millis(10));
            answers(b, *c)
        })
        .collect()
}

impl Finder for Memory {
    /// Memory does not come and go: a chip once found stays. One may be missed while another program uses the
    /// bus, so the search goes on, often in the first minute.
    fn places(&mut self) -> Vec<String> {
        let now = Instant::now();
        if self.again.is_none_or(|t| now >= t) {
            if self.bus.is_none() {
                match Smbus::open() {
                    Ok(b) => self.bus = Some(Rc::new(b)),
                    Err(e) => {
                        note(format!("memory: {e}"));
                        self.again = Some(now + Duration::from_secs(10)); // PawnIO may be installed meanwhile
                    }
                }
            }
            if let Some(b) = &self.bus {
                self.chips.extend(scan(b.as_ref(), &self.chips));
                self.scans += 1;
                self.again = Some(now + Duration::from_secs(if self.scans < 6 { 10 } else { 300 }));
            }
        }
        self.chips.iter().map(|c| place(*c)).collect()
    }

    fn open(&mut self, at: &str) -> Result<Box<dyn Light>, String> {
        let chip = *self.chips.iter().find(|c| place(**c) == at).ok_or("gone")?;
        let bus = self.bus.clone().ok_or("no bus")?;
        let m = identify(bus.as_ref(), chip)?;
        Ok(Box::new(Stick { bus, chip, m }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A bus with one stick at 0x5a; keeps what is written.
    struct Fake {
        info: [u8; 32],
        at: Cell<usize>,
        sent: RefCell<Vec<(u8, u8, Vec<u8>)>>,
        /// this many descriptions come damaged
        damaged: Cell<u32>,
    }

    impl Fake {
        fn new(vid: u16, pid: u16, protocol: u8) -> Fake {
            let mut info = [0; 32];
            info[..2].copy_from_slice(&vid.to_le_bytes());
            info[2..4].copy_from_slice(&pid.to_le_bytes());
            info[28] = protocol;
            Fake { info, at: Cell::new(0), sent: RefCell::default(), damaged: Cell::new(0) }
        }
    }

    impl Bus for Fake {
        fn read(&self, chip: u8, r: u8) -> Result<u8, String> {
            if chip != 0x5a {
                return Err("nobody".into());
            }
            Ok(match r {
                reg::SIGN_1 => 0x1a,
                reg::SIGN_2 => 4,
                reg::DATA => self.info[self.at.replace(self.at.get() + 1) % 32],
                reg::CHECKSUM => crc(&self.info) ^ (self.damaged.replace(self.damaged.get().saturating_sub(1)) > 0) as u8,
                _ => 0,
            })
        }
        fn write(&self, chip: u8, r: u8, v: u8) -> Result<(), String> {
            self.sent.borrow_mut().push((chip, r, vec![v]));
            Ok(())
        }
        fn block(&self, chip: u8, r: u8, d: &[u8]) -> Result<(), String> {
            assert!(d.len() <= 32);
            self.sent.borrow_mut().push((chip, r, d.to_vec()));
            Ok(())
        }
    }

    #[test]
    fn crc_8() {
        assert_eq!(crc(b"123456789"), 0xf4);
    }

    #[test]
    fn looking_writes_nothing() {
        let b = Fake::new(CORSAIR, 0x100, 4);
        assert_eq!((scan(&b, &[]), scan(&b, &[0x5a])), (vec![0x5a], vec![]));
        assert!(b.sent.borrow().is_empty());
    }

    #[test]
    fn only_known_sticks() {
        assert_eq!(identify(&Fake::new(CORSAIR, 0x101, 4), 0x5a).unwrap().leds, 10);
        assert!(identify(&Fake::new(CORSAIR, 0x100, 3), 0x5a).is_err()); // would save every frame
        assert!(identify(&Fake::new(CORSAIR, 0x9999, 4), 0x5a).is_err());
        assert!(identify(&Fake::new(0x1234, 0x100, 4), 0x5a).is_err());
        let damaged = |n| Fake { damaged: Cell::new(n), ..Fake::new(CORSAIR, 0x100, 4) };
        assert!(identify(&damaged(3), 0x5a).is_ok() && identify(&damaged(9), 0x5a).is_err());
    }

    #[test]
    fn colours() {
        let b = Rc::new(Fake::new(CORSAIR, 0x100, 4));
        let mut s = Stick { bus: b.clone(), chip: 0x5a, m: &MODELS[0] };
        s.write(&[[1, 2, 3]; 10]).unwrap();
        let mut d = Stick { bus: b.clone(), chip: 0x5a, m: &MODELS[1] };
        let mut c = [[0; 3]; 12];
        c[11] = [7, 8, 9];
        d.write(&c).unwrap();
        let sent = b.sent.borrow();
        assert_eq!((sent[0].1, sent[0].2.len(), &sent[0].2[..4]), (reg::COLORS_1, 32, &[10, 1, 2, 3][..]));
        assert_eq!(sent[0].2[31], crc(&sent[0].2[..31]));
        // the last LED first, the rest in a second block
        assert_eq!((&sent[1].2[..4], sent[2].1, sent[2].2.len()), (&[12, 7, 8, 9][..], reg::COLORS_2, 6));
        assert_eq!(sent.len(), 3);
        assert_eq!(packet(&MODELS[3], &[[1; 3]; 6]).len(), 32);
    }
}
