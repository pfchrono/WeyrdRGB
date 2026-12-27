//! Lian Li hubs for UNI FANs, the Strimer cables and the Galahad II coolers. Protocols after OpenRGB's
//! LianLiUniHubALController, LianLiUniHubSLV2Controller, LianLiUniHubSLInfinityController,
//! LianLiStrimerLConnectController and LianLiGAIITrinityController by Oliver P, Luca Lovisa, Will Kennedy,
//! Simon McKenna, Chris M and Michael Losert (GPL-2.0-or-later).
//!
//! Lights only: the hubs and coolers run fans and pumps too, and nothing here sets or syncs their speed. The
//! number of fans on a channel is sent because the lights are addressed by it.
//!
//! Not here: the first SL hub, whose OpenRGB driver is GPL-2.0-only and does not go with our licence, and
//! what OpenRGB reaches past HID (the first Uni Hub, the AL hub with firmware 1.0, the Universal Screen).

use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Devices::HumanInterfaceDevice::HidD_GetProductString,
        Foundation::CloseHandle,
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    },
    core::HSTRING,
};

use super::{COOLER, Driver, HidIface, LEDSTRIP, Link, Model, Rgb, Zone, fixed, model, put};

const AL: u16 = 0xa101;
const INFINITY: u16 = 0xa102;

const fn ene(pid: u16, kind: u32, name: &'static str, open: fn(Link, &HidIface) -> Result<Box<dyn Driver>, String>) -> Model {
    Model { mi: Some(1), usage: Some((0xff72, 0xa1)), ..model(0x0cf2, pid, kind, name, open) }
}

/// Any usage, so the length of its reports tells the right collection.
const fn galahad(pid: u16, name: &'static str) -> Model {
    Model { mi: Some(2), out: 64, ..model(0x0416, pid, COOLER, name, open_galahad) }
}

pub const MODELS: &[Model] = &[
    ene(AL, COOLER, "Lian Li Uni Hub - AL", open_hub),
    ene(0xa103, COOLER, "Lian Li Uni Hub - SL V2", open_hub),
    ene(0xa104, COOLER, "Lian Li Uni Hub - AL V2", open_hub),
    ene(0xa105, COOLER, "Lian Li Uni Hub - SL V2 v0.5", open_hub),
    ene(INFINITY, COOLER, "Lian Li Uni Hub - SL Infinity", open_hub),
    ene(0xa200, LEDSTRIP, "Lian Li Strimer L Connect", open_strimer),
    galahad(0x7373, "Lian Li GA II Trinity"),
    galahad(0x7371, "Lian Li GA II Trinity Performance"),
];

const ID: u8 = 0xe0;
/// The hubs get this long after every report.
const PACE: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, PartialEq)]
enum Family {
    /// 8 lights around the hub of a fan and 12 on its edge, sent apart
    Al,
    /// SL V2 and AL V2
    V2,
    /// two channels for each row of fans: the hubs of the fans and their sides
    Infinity,
}

impl Family {
    fn channels(self) -> usize {
        if self == Family::Infinity { 8 } else { 4 }
    }

    fn per_fan(self) -> usize {
        if self == Family::Al { 20 } else { 16 }
    }

    fn most(self) -> u32 {
        if self == Family::Al { 80 } else { 96 }
    }

    /// The length of the colour report, and of the others.
    fn lengths(self) -> (usize, usize) {
        match self {
            Family::Al => (146, 65),
            Family::V2 => (353, 353),
            Family::Infinity => (353, 65),
        }
    }

    /// The brightness OpenRGB starts with, on top of the limit.
    fn scale(self) -> f32 {
        if self == Family::V2 { 1.0 } else { 37.0 / 50.0 }
    }

    /// A colour in the hub's order (red, blue, green), held down so that the LEDs do not get too much current.
    fn color(self, c: Rgb) -> Rgb {
        let sum: u16 = c.iter().map(|v| u16::from(*v)).sum();
        let (c, scale) = match self {
            Family::Al if c[0] > 153 && c[0] == c[1] && c[0] == c[2] => ([153; 3], self.scale()),
            Family::V2 | Family::Infinity if sum > 460 => (c, self.scale() * (460.0 / f32::from(sum))),
            _ => (c, self.scale()),
        };
        [c[0], c[2], c[1]].map(|v| (f32::from(v) * scale) as u8)
    }
}

struct Hub {
    w: Link,
    family: Family,
    /// LEDs on each channel; 0 — not in use, and nothing is sent to it
    leds: Vec<u32>,
    frame: Vec<Rgb>,
    /// channels that do not show `frame` yet
    due: Vec<bool>,
    next: usize,
}

/// The end of the product's name, like "v1.7".
fn firmware(product: &str) -> String {
    product.rsplit('-').next().unwrap_or("").chars().take(4).collect()
}

fn product(h: &HidIface) -> Option<String> {
    let mut b = [0u16; 40];
    unsafe {
        let f = CreateFileW(&HSTRING::from(&h.path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let ok = HidD_GetProductString(f, b.as_mut_ptr().cast(), size_of_val(&b) as u32);
        let _ = CloseHandle(f);
        ok.then(|| crate::util::from_wide(&b))
    }
}

fn open_hub(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = match h.pid {
        AL => {
            // the older firmware speaks another protocol under the same number
            known_al(&product(h).unwrap_or_default())?;
            Family::Al
        }
        INFINITY => Family::Infinity,
        _ => Family::V2,
    };
    Ok(Box::new(hub(w, family)))
}

fn known_al(product: &str) -> Result<(), String> {
    match firmware(product).as_str() {
        "v1.7" => Ok(()),
        v => Err(format!("firmware “{v}”, only v1.7 is known")),
    }
}

fn hub(w: Link, family: Family) -> Hub {
    let n = family.channels();
    Hub { w, family, leds: vec![0; n], frame: Vec::new(), due: vec![false; n], next: 0 }
}

impl Hub {
    fn send(&self, head: &[u8], colors: &[Rgb], len: usize) -> Result<(), String> {
        let mut r = vec![0u8; len];
        r[..head.len()].copy_from_slice(head);
        put(&mut r[head.len()..], colors);
        self.w.write(&r)?;
        std::thread::sleep(PACE);
        Ok(())
    }

    /// Number of fans, colours, "show these colours", for one set of lights.
    fn part(&self, start: &[u8], set: u8, colors: &[Rgb]) -> Result<(), String> {
        let (long, short) = self.family.lengths();
        self.send(start, &[], short)?;
        self.send(&[ID, 0x30 + set], colors, long)?;
        // still colours, slowest, left to right, full brightness
        self.send(&[ID, 0x10 + set, 0x01, 0x02, 0, 0], &[], short)
    }

    fn channel(&self, channel: usize, colors: &[Rgb]) -> Result<(), String> {
        let colors: Vec<Rgb> = colors.iter().map(|c| self.family.color(*c)).collect();
        let (ch, fans) = (channel as u8, colors.len().div_ceil(self.family.per_fan()) as u8);
        match self.family {
            Family::Al => {
                let start = [ID, 0x10, 0x40, ch + 1, fans];
                let (mut hubs, mut edges) = (Vec::new(), Vec::new());
                for fan in colors.chunks(20) {
                    let (hub, edge) = fan.split_at(fan.len().min(8));
                    hubs.extend_from_slice(hub);
                    edges.extend_from_slice(edge);
                }
                self.part(&start, 2 * ch, &hubs)?;
                self.part(&start, 2 * ch + 1, &edges)
            }
            Family::V2 => self.part(&[ID, 0x10, 0x60, (ch << 4) + fans], ch, &colors),
            // OpenRGB always says 4 fans here
            Family::Infinity => self.part(&[ID, 0x10, 0x60, 1 + ch / 2, 4], ch, &colors),
        }
    }

    /// One channel at a time: a whole frame can take over 100 ms, and all lights share one thread.
    fn step(&mut self) -> Result<(), String> {
        let n = self.due.len();
        let Some(ch) = (0..n).map(|i| (self.next + i) % n).find(|ch| self.due[*ch]) else { return Ok(()) };
        self.due[ch] = false;
        self.next = ch + 1;
        let at = self.leds[..ch].iter().sum::<u32>() as usize;
        let colors = self.frame.get(at..).unwrap_or_default();
        let colors = &colors[..colors.len().min(self.leds[ch] as usize)];
        if colors.is_empty() { Ok(()) } else { self.channel(ch, colors) }
    }
}

impl Driver for Hub {
    fn zones(&self) -> Vec<Zone> {
        (1..).zip(&self.leds).map(|(i, leds)| Zone { name: format!("Channel {i}"), min: 0, max: self.family.most(), leds: *leds }).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        Ok(()) // with the first colours
    }

    fn resize(&mut self, zone: usize, leds: u32) {
        if let Some(n) = self.leds.get_mut(zone) {
            *n = leds.min(self.family.most());
            self.due.fill(false); // the frame was for the old numbers
        }
    }

    fn idle(&mut self) -> Result<(), String> {
        self.step()
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.frame = colors.to_vec();
        self.due = self.leds.iter().map(|n| *n > 0).collect();
        self.step()
    }

    fn release(&mut self) -> Result<(), String> {
        self.due.fill(false);
        Ok(())
    }
}

/// It stutters with more frames than this lets through.
const STRIMER_GAP: Duration = Duration::from_millis(90);
const STRIMER_LEN: usize = 255;

/// Two cables of six strips each.
struct Strimer {
    w: Link,
    sent: Option<Instant>,
    /// a frame that came too early
    waiting: Option<Vec<Rgb>>,
}

fn open_strimer(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(Strimer { w, sent: None, waiting: None }))
}

fn strip(i: usize) -> usize {
    if i < 6 { 20 } else { 27 }
}

impl Strimer {
    fn send(&self, head: &[u8], colors: &[Rgb]) -> Result<(), String> {
        let mut r = vec![0u8; STRIMER_LEN];
        r[..head.len()].copy_from_slice(head);
        for (b, c) in r[2..].chunks_exact_mut(3).zip(colors) {
            b.copy_from_slice(&[c[0], c[2], c[1]]);
        }
        self.w.write(&r)
    }

    fn show(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut rest = colors;
        for i in 0..12 {
            let (now, later) = rest.split_at(rest.len().min(strip(i)));
            rest = later;
            self.send(&[ID, 0x30 | i as u8], now)?;
            // the last one is the brightness, 100%. OpenRGB sends 0x08 here, which its own table calls 0% and its Off mode uses too
            self.send(&[ID, 0x10 | i as u8, 0x01, 0x02, 0x01, 0x00], &[])?;
        }
        self.send(&[ID, 0x2c, 0x0f, 0xff], &[])?;
        self.sent = Some(Instant::now());
        Ok(())
    }
}

impl Driver for Strimer {
    fn zones(&self) -> Vec<Zone> {
        (0..12).map(|i| fixed(&if i < 6 { format!("24 Pin ATX Strip {i}") } else { format!("8 Pin GPU Strip {}", i - 6) }, strip(i) as u32)).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn idle(&mut self) -> Result<(), String> {
        if self.sent.is_some_and(|t| t.elapsed() <= STRIMER_GAP) {
            return Ok(());
        }
        self.waiting.take().map_or(Ok(()), |f| self.show(&f))
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.waiting = Some(colors.to_vec());
        self.idle()
    }

    fn release(&mut self) -> Result<(), String> {
        self.waiting = None;
        Ok(())
    }
}

/// The two rings on the pump of a Galahad II.
struct Galahad(Link);

fn open_galahad(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(Galahad(w)))
}

impl Driver for Galahad {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("GAII Trinity", 2)]
    }

    fn take_control(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut r = [0u8; 64];
        // lights; both rings, still colours, OpenRGB's brightness of 50%
        (r[0], r[1], r[5]) = (0x01, 0x83, 0x13);
        r[6..9].copy_from_slice(&[2, 3, 2]);
        put(&mut r[10..16], colors);
        self.0.write(&r)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    fn hub_with(family: Family, leds: &[u32]) -> (Fake, Hub) {
        let w = Fake::default();
        let mut d = hub(Box::new(w.clone()), family);
        for (i, n) in leds.iter().enumerate() {
            d.resize(i, *n);
        }
        (w, d)
    }

    /// One frame, all channels of it.
    fn show(w: &Fake, d: &mut Hub, colors: &[Rgb]) -> Vec<Vec<u8>> {
        d.write(colors).unwrap();
        while d.due.contains(&true) {
            d.idle().unwrap();
        }
        std::mem::take(&mut w.0.borrow_mut().sent)
    }

    fn padded(parts: &[&[u8]], len: usize) -> Vec<u8> {
        let mut r = parts.concat();
        r.resize(len, 0);
        r
    }

    /// Different for each LED and dark enough for every limit.
    fn colors(n: u8) -> Vec<Rgb> {
        (0..n).map(|i| [i, i + 1, i + 2]).collect()
    }

    #[test]
    fn v2_frame() {
        let (w, mut d) = hub_with(Family::V2, &[0, 33, 0, 16]);
        let c = colors(49);
        let rbg = |c: &[Rgb]| c.iter().flat_map(|c| [c[0], c[2], c[1]]).collect::<Vec<u8>>();
        let want = [
            padded(&[&[0xe0, 0x10, 0x60, 0x13]], 353), // three fans on the second channel
            padded(&[&[0xe0, 0x31], &rbg(&c[..33])], 353),
            padded(&[&[0xe0, 0x11, 0x01, 0x02, 0, 0]], 353),
            padded(&[&[0xe0, 0x10, 0x60, 0x31]], 353),
            padded(&[&[0xe0, 0x33], &rbg(&c[33..])], 353),
            padded(&[&[0xe0, 0x13, 0x01, 0x02, 0, 0]], 353),
        ];
        assert_eq!(show(&w, &mut d, &c), want);
    }

    #[test]
    fn infinity_frame() {
        let (w, mut d) = hub_with(Family::Infinity, &[0, 0, 0, 0, 0, 2]);
        let want = [
            padded(&[&[0xe0, 0x10, 0x60, 3, 4]], 65), // the third row of fans
            padded(&[&[0xe0, 0x35, 7, 22, 14, 29, 44, 37]], 353), // 37/50 of the colours
            padded(&[&[0xe0, 0x15, 0x01, 0x02, 0, 0]], 65),
        ];
        assert_eq!(show(&w, &mut d, &[[10, 20, 30], [40, 51, 60]]), want);
    }

    #[test]
    fn al_frame_splits_each_fan() {
        let (w, mut d) = hub_with(Family::Al, &[0, 0, 0, 21]);
        let c: Vec<Rgb> = (0..21).map(|i| [10 * i + 1, 0, 0]).collect();
        let red = |i: u8| [((f32::from(10 * i + 1)) * 0.74) as u8, 0, 0];
        let hubs: Vec<u8> = (0..8).chain([20]).flat_map(red).collect();
        let edges: Vec<u8> = (8..20).flat_map(red).collect();
        let start = padded(&[&[0xe0, 0x10, 0x40, 4, 2]], 65);
        let want = [
            start.clone(),
            padded(&[&[0xe0, 0x36], &hubs], 146),
            padded(&[&[0xe0, 0x16, 0x01, 0x02, 0, 0]], 65),
            start,
            padded(&[&[0xe0, 0x37], &edges], 146),
            padded(&[&[0xe0, 0x17, 0x01, 0x02, 0, 0]], 65),
        ];
        assert_eq!(show(&w, &mut d, &c), want);
        // red, blue, green
        assert_eq!(Family::Al.color([10, 20, 30]), [7, 22, 14]);
    }

    #[test]
    fn the_current_is_limited() {
        // SL V2: a sum of 460 at the most
        assert_eq!(Family::V2.color([255; 3]), [153; 3]);
        assert_eq!(Family::V2.color([255, 200, 100]), [211, 82, 165]);
        assert_eq!(Family::V2.color([255, 0, 205]), [255, 205, 0]);
        assert_eq!(Family::Infinity.color([255; 3]), [113; 3]);
        // AL: only pure white and greys, to 153
        assert_eq!(Family::Al.color([255; 3]), [113; 3]);
        assert_eq!(Family::Al.color([255, 255, 254]), [188, 187, 188]);
        for f in [Family::V2, Family::Infinity] {
            for c in (0..=255).flat_map(|r| [[r, 255, 255], [255, r, 128], [r, r, r]]) {
                assert!(f.color(c).iter().map(|v| u16::from(*v)).sum::<u16>() <= 460);
            }
        }
    }

    /// Full channels: every LED gets its colour, and nothing goes out but the three light reports.
    #[test]
    fn hubs_send_lights_only() {
        for (f, channels, most, sets) in [(Family::Al, 4, 80, 8), (Family::V2, 4, 96, 4), (Family::Infinity, 8, 96, 8)] {
            let (w, mut d) = hub_with(f, &[999; 9]);
            assert_eq!(d.zones().iter().map(|z| z.leds).collect::<Vec<_>>(), vec![most; channels]);
            let sent = show(&w, &mut d, &vec![[100; 3]; channels * most as usize]);
            assert_eq!(sent.len(), 3 * sets);
            let mut lit = 0;
            for (i, r) in sent.iter().enumerate() {
                let set = (i / 3) as u8;
                assert_eq!(r[0], 0xe0);
                match i % 3 {
                    0 => {
                        let want: &[u8] = match f {
                            Family::Al => &[0x10, 0x40, set / 2 + 1, 4],
                            Family::V2 => &[0x10, 0x60, set * 16 + 6, 0],
                            Family::Infinity => &[0x10, 0x60, set / 2 + 1, 4],
                        };
                        assert_eq!(&r[1..5], want);
                        assert!(r[5..].iter().all(|b| *b == 0));
                    }
                    1 => {
                        assert_eq!(r[1], 0x30 + set);
                        lit += r[2..].iter().filter(|b| **b != 0).count();
                    }
                    _ => {
                        assert_eq!(r[1..6], [0x10 + set, 1, 2, 0, 0]);
                        assert!(r[6..].iter().all(|b| *b == 0));
                    }
                }
            }
            assert_eq!(lit, 3 * channels * most as usize);
        }
    }

    #[test]
    fn channels_take_turns() {
        let (w, mut d) = hub_with(Family::V2, &[16, 0, 16]);
        let heads = |w: &Fake| std::mem::take(&mut w.0.borrow_mut().sent).iter().filter(|r| r[1] >= 0x30).map(|r| r[1]).collect::<Vec<_>>();
        // new frames all the time do not starve the last channel
        for _ in 0..4 {
            d.write(&[[1; 3]; 32]).unwrap();
        }
        assert_eq!(heads(&w), [0x30, 0x32, 0x30, 0x32]);
        d.release().unwrap();
        d.idle().unwrap();
        // nothing without LEDs on it
        let (w2, mut d) = hub_with(Family::V2, &[]);
        d.write(&[]).unwrap();
        assert!(heads(&w).is_empty() && w2.0.borrow().sent.is_empty());
    }

    #[test]
    fn only_the_known_al_firmware() {
        assert_eq!(firmware("LianLi-UNI FAN-AL-v1.7  "), "v1.7");
        assert!(known_al("LianLi-UNI FAN-AL-v1.7").is_ok());
        assert!(known_al("LianLi-UNI FAN-AL-v1.0").is_err() && known_al("").is_err());
        assert!(open_hub(Box::new(Fake::default()), &HidIface { pid: AL, ..Default::default() }).is_err());
    }

    #[test]
    fn strimer_frame() {
        let w = Fake::default();
        let mut d = Strimer { w: Box::new(w.clone()), sent: None, waiting: None };
        assert_eq!(d.zones().iter().map(|z| z.leds).sum::<u32>(), 6 * 20 + 6 * 27);
        let c: Vec<Rgb> = (0..282u16).map(|i| [(i % 250) as u8, (i / 250) as u8, 7]).collect();
        d.write(&c).unwrap();
        let sent = std::mem::take(&mut w.0.borrow_mut().sent);
        assert_eq!(sent.len(), 25);
        let mut at = 0;
        for z in 0..12u8 {
            let n = if z < 6 { 20 } else { 27 };
            let rbg: Vec<u8> = c[at..at + n].iter().flat_map(|c| [c[0], c[2], c[1]]).collect();
            at += n;
            assert_eq!(sent[2 * usize::from(z)], padded(&[&[0xe0, 0x30 + z], &rbg], 255));
            assert_eq!(sent[2 * usize::from(z) + 1], padded(&[&[0xe0, 0x10 + z, 0x01, 0x02, 0x01, 0x00]], 255));
        }
        assert_eq!((at, &sent[24]), (282, &padded(&[&[0xe0, 0x2c, 0x0f, 0xff]], 255)));
        // too early: it waits, and only the newest is shown
        d.sent = Some(Instant::now() + Duration::from_secs(60));
        d.write(&[[1; 3]; 282]).unwrap();
        d.write(&[[2; 3]; 282]).unwrap();
        assert!(w.0.borrow().sent.is_empty());
        d.sent = None;
        d.idle().unwrap();
        d.sent = None;
        d.idle().unwrap();
        assert_eq!((w.0.borrow().sent.len(), w.0.borrow().sent[0][2]), (25, 2));
    }

    #[test]
    fn galahad_frame() {
        let w = Fake::default();
        let mut d = open_galahad(Box::new(w.clone()), &HidIface::default()).unwrap();
        d.take_control().unwrap();
        d.write(&[[1, 2, 3], [4, 5, 6]]).unwrap();
        d.release().unwrap();
        // 0x83 is the only kind of packet: the lights
        assert_eq!(w.0.borrow().sent, [padded(&[&[0x01, 0x83, 0, 0, 0, 0x13, 2, 3, 2, 0, 1, 2, 3, 4, 5, 6]], 64)]);
    }
}
