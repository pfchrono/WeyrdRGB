//! ASUS motherboards with an Aura USB controller: the lights on the board and the addressable headers.
//! Protocol after OpenRGB's AsusAuraUSBController by Martin Hartl and contributors
//! (GPL-2.0-or-later).

use std::time::Duration;

use super::{Driver, HidIface, Link, Rgb, Zone, fixed, put};

const ID: u8 = 0xec;
const DIRECT: u8 = 0xff;
/// the direct channel of the lights on the board; the headers are 0, 1, 2...
const ON_BOARD: u8 = 0x04;
const PER_REPORT: usize = 20;
const HEADER_MAX: u32 = 500;
/// Until the user says how many LEDs hang on a header: enough for a fan, and more than there are does no harm.
const HEADER_LEDS: u32 = 30;

struct Aura {
    w: Link,
    on_board: u32,
    headers: Vec<u32>,
    channels: Vec<u8>,
}

pub fn open(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    let t = ask(&w, &[ID, 0xb0]).filter(|r| r.len() > 0x1f && r[1] == 0x30).ok_or("no configuration from the Aura chip")?;
    let (headers, on_board) = (t[6], t[0x1f]);
    if headers > 8 {
        return Err(format!("odd Aura configuration: {headers} headers"));
    }
    let channels = channels(&channel_list(&w), on_board, headers);
    Ok(Box::new(Aura { w, on_board: on_board.into(), headers: vec![HEADER_LEDS; headers.into()], channels }))
}

/// Sends a request and gives its answer; what came earlier is dropped.
fn ask(w: &Link, request: &[u8]) -> Option<Vec<u8>> {
    for _ in 0..64 {
        if w.read(10).is_none() {
            break;
        }
    }
    w.write(request).ok()?;
    w.read(500).filter(|r| r.len() > 5)
}

/// (effect channel, type) as newer chips report them; empty from the older ones.
fn channel_list(w: &Link) -> Vec<(u8, u8)> {
    let mut all = Vec::new();
    for ch in 0..16 {
        if w.write(&[ID, 0x31, ch]).is_err() {
            break;
        }
        match ask(w, &[ID, 0xb1]) {
            Some(r) if r[1] == 0x31 && r[2] == ch && r[3] != 0 => all.push((ch, r[3])),
            _ => break,
        }
    }
    all
}

/// The effect channels to switch to direct control.
fn channels(list: &[(u8, u8)], on_board: u8, headers: u8) -> Vec<u8> {
    let fixed = list.iter().any(|(_, t)| t & 0xf0 == 0x10);
    let has = |i: u8| list.iter().any(|(_, t)| *t == 0x20 | i);
    if !list.is_empty() && (on_board == 0 || fixed) && (0..headers).all(has) {
        return list.iter().map(|(ch, _)| *ch).collect();
    }
    // no such report: one for the board and one for each header, numbered from 0
    (0..headers + u8::from(on_board > 0)).collect()
}

/// The reports that show the colours on a direct channel.
fn direct(channel: u8, colors: &[Rgb]) -> Vec<[u8; 65]> {
    let packs = colors.len().div_ceil(PER_REPORT);
    let one = |(i, c): (usize, &[Rgb])| {
        let at = i * PER_REPORT;
        let mut r = [0u8; 65];
        let last = if i + 1 == packs { 0x80 } else { 0 };
        let high = if at > 255 { 0x10 } else { 0 };
        (r[0], r[1], r[2], r[3], r[4]) = (ID, 0x40, channel | last | high, at as u8, c.len() as u8);
        put(&mut r[5..], c);
        r
    };
    colors.chunks(PER_REPORT).enumerate().map(one).collect()
}

impl Driver for Aura {
    fn zones(&self) -> Vec<Zone> {
        let mut z = Vec::new();
        if self.on_board > 0 {
            z.push(fixed("Aura Mainboard", self.on_board));
        }
        z.extend(self.headers.iter().enumerate().map(|(i, n)| Zone { name: format!("Addressable RGB Header {}", i + 1), min: 0, max: HEADER_MAX, leds: *n }));
        z
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.w.write(&[ID, 0x52, 0x53, 0x00, 0x01])?; // the protocol used here
        self.w.read(100);
        std::thread::sleep(Duration::from_millis(50));
        self.channels.iter().try_for_each(|ch| self.w.write(&[ID, 0x35, *ch, 0, 0, DIRECT]))
    }

    fn resize(&mut self, zone: usize, leds: u32) {
        if let Some(n) = zone.checked_sub(usize::from(self.on_board > 0)).and_then(|i| self.headers.get_mut(i)) {
            *n = leds.min(HEADER_MAX);
        }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let parts = (self.on_board > 0).then_some((ON_BOARD, self.on_board)).into_iter().chain((0..).zip(self.headers.iter().copied()));
        let mut rest = colors;
        for (channel, n) in parts {
            let (now, later) = rest.split_at(rest.len().min(n as usize));
            rest = later;
            direct(channel, now).iter().try_for_each(|r| self.w.write(r))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    /// A PRIME X570-PRO: 8 LEDs on the board, one addressable header, no channel list.
    fn board() -> (Fake, Box<dyn Driver>) {
        let w = Fake::default();
        let mut t = vec![0u8; 65];
        (t[0], t[1], t[6], t[0x1f]) = (ID, 0x30, 1, 8);
        w.0.borrow_mut().replies.push((vec![ID, 0xb0], t));
        let d = open(Box::new(w.clone()), &HidIface::default()).unwrap();
        w.0.borrow_mut().sent.clear();
        (w, d)
    }

    #[test]
    fn colours_go_to_the_board_then_the_header() {
        let (w, mut d) = board();
        d.resize(0, 99); // the board's own lights keep their number
        d.resize(1, 21);
        assert_eq!(d.zones().iter().map(|z| z.leds).collect::<Vec<_>>(), [8, 21]);
        d.write(&[vec![[1, 2, 3]; 8], vec![[4, 5, 6]; 21]].concat()).unwrap();
        let s = &w.0.borrow().sent;
        let heads: Vec<&[u8]> = s.iter().map(|r| &r[..8]).collect();
        assert_eq!(heads, [[ID, 0x40, 0x84, 0, 8, 1, 2, 3], [ID, 0x40, 0x00, 0, 20, 4, 5, 6], [ID, 0x40, 0x80, 20, 1, 4, 5, 6]]);
    }

    #[test]
    fn control_is_taken_on_every_channel() {
        let (w, mut d) = board();
        d.take_control().unwrap();
        assert_eq!(w.0.borrow().sent[1..], [[ID, 0x35, 0, 0, 0, DIRECT], [ID, 0x35, 1, 0, 0, DIRECT]]);
    }

    #[test]
    fn long_strips_pass_the_eight_bit_offset() {
        let r = direct(0, &[[0; 3]; 300]);
        assert_eq!((r[12][2], r[12][3], r[13][2], r[13][3], r[14][2], r[14][3]), (0, 240, 0x10, 4, 0x90, 24));
    }

    #[test]
    fn channel_numbers() {
        assert_eq!(channels(&[], 8, 2), [0, 1, 2]);
        assert_eq!(channels(&[(0, 0x10), (1, 0x11), (3, 0x20), (4, 0x21)], 8, 2), [0, 1, 3, 4]);
        assert_eq!(channels(&[(0, 0x10)], 8, 1), [0, 1]); // the header is missing from the list
    }

    #[test]
    fn a_silent_chip_is_refused() {
        assert!(open(Box::new(Fake::default()), &HidIface::default()).is_err());
    }
}
