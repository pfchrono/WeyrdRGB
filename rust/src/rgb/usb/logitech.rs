//! Logitech G mice, keyboards and headsets on a cable or with a receiver of their own, and the X56 HOTAS.
//! They are asked what they can do (HID++ 2.0), so one driver serves them all. Protocol after OpenRGB's
//! LogitechController by Adam Honse, Chris M, TheRogueZeta, Cheerpipe, Edbgon and others (GPL-2.0-or-later).
//!
//! What is written lasts until the device is switched off: nothing is stored in it, and its own profiles
//! with their buttons and sensitivity stay in charge of the rest.
//!
//! Not here: devices behind a shared receiver (Lightspeed, Powerplay), keyboards that take colours on a
//! second interface only (G410, G512, G513, G810, G910, G Pro) and the G600, which stores every colour.

use std::time::{Duration, Instant};

use super::{Driver, GAMEPAD, HEADSET, HidIface, KEYBOARD, Link, MOUSE, Model, Rgb, Zone, fixed, model, steelseries::column};

const LOGITECH: u16 = 0x046d;
const G213: u16 = 0xc336;
/// a long report
const LONG: usize = 20;

const fn hidpp(pid: u16, kind: u32, name: &'static str, mi: Option<i32>, usage: (u16, u16)) -> Model {
    Model { mi, usage: Some(usage), out: LONG as u16, ..model(LOGITECH, pid, kind, name, open) }
}

const fn mouse(pid: u16, name: &'static str, mi: Option<i32>) -> Model {
    hidpp(pid, MOUSE, name, mi, (0xff00, 2))
}

const fn headset(pid: u16, name: &'static str) -> Model {
    hidpp(pid, HEADSET, name, Some(3), (0xff43, 0x0202))
}

const fn x56(pid: u16, usage: u16, name: &'static str) -> Model {
    Model { mi: Some(2), usage: Some((0xff00, usage)), feat: 64, ..model(0x0738, pid, GAMEPAD, name, open_x56) }
}

#[rustfmt::skip]
pub const MODELS: &[Model] = &[
    hidpp(G213, KEYBOARD, "Logitech G213", Some(1), (0xff43, 0x0602)),
    hidpp(0xc232, KEYBOARD, "Logitech G813 RGB Mechanical Gaming Keyboard", Some(1), (0xff43, 0x0602)),
    hidpp(0xc33f, KEYBOARD, "Logitech G815 RGB Mechanical Gaming Keyboard", Some(1), (0xff43, 0x0602)),
    hidpp(0xc33e, KEYBOARD, "Logitech G915 Wireless RGB Mechanical Gaming Keyboard (Wired)", Some(2), (0xff00, 2)),
    hidpp(0xc343, KEYBOARD, "Logitech G915TKL Wireless RGB Mechanical Gaming Keyboard (Wired)", Some(2), (0xff00, 2)),
    mouse(0xc084, "Logitech G203 Prodigy", Some(1)),
    mouse(0xc092, "Logitech G203 Lightsync", Some(1)),
    mouse(0xc09d, "Logitech G203 Lightsync", Some(1)),
    mouse(0xc080, "Logitech G303 Daedalus Apex", Some(1)),
    mouse(0xc08f, "Logitech G403 HERO", Some(1)),
    mouse(0xc085, "Logitech G Pro Gaming Mouse", Some(1)),
    mouse(0xc08c, "Logitech G Pro HERO Gaming Mouse", Some(1)),
    mouse(0xc08d, "Logitech G502 Wireless Gaming Mouse (wired)", None),
    mouse(0xc332, "Logitech G502 Proteus Spectrum Gaming Mouse", Some(1)),
    mouse(0xc08b, "Logitech G502 HERO Gaming Mouse", Some(1)),
    mouse(0xc083, "Logitech G403 Prodigy Gaming Mouse", Some(1)),
    mouse(0xc082, "Logitech G403 Wireless Gaming Mouse (wired)", Some(1)),
    mouse(0xc087, "Logitech G703 Wireless Gaming Mouse (wired)", Some(1)),
    mouse(0xc090, "Logitech G703 HERO Wireless Gaming Mouse (wired)", None),
    mouse(0xc081, "Logitech G900 Wireless Gaming Mouse (wired)", Some(1)),
    mouse(0xc086, "Logitech G903 Wireless Gaming Mouse (wired)", Some(1)),
    mouse(0xc091, "Logitech G903 HERO Wireless Gaming Mouse (wired)", Some(2)),
    mouse(0xc088, "Logitech G Pro Wireless Gaming Mouse (wired)", Some(2)),
    headset(0x0a5b, "Logitech G933 Lightsync Headset"),
    headset(0x0a5c, "Logitech G633 Gaming Headset"),
    headset(0x0a89, "Logitech G635 Gaming Headset"),
    headset(0x0ab5, "Logitech G733 Gaming Headset"),
    headset(0x0afe, "Logitech G733 Gaming Headset"),
    headset(0x0b1f, "Logitech G733 Gaming Headset"),
    headset(0x0a87, "Logitech G935 Gaming Headset"),
    // one of the two places, by firmware
    x56(0x2221, 1, "Logitech X56 Rhino Hotas Joystick"),
    x56(0x2221, 3, "Logitech X56 Rhino Hotas Joystick"),
    x56(0xa221, 1, "Logitech X56 Rhino Hotas Throttle"),
    x56(0xa221, 3, "Logitech X56 Rhino Hotas Throttle"),
];

/// Features by their numbers in HID++.
const COLOR_LED_EFFECTS: u16 = 0x8070;
const RGB_EFFECTS: u16 = 0x8071;
const PER_KEY: u16 = 0x8081;
const DISABLE_KEYS: u16 = 0x4522;
/// Marks our questions, so that the answers to others are not taken for ours.
const OURS: u8 = 0x07;
const BUSY: u8 = 0x08;
const STATIC: u16 = 1;
const LOOK_WAIT: Duration = Duration::from_millis(300);
const FRAME_WAIT: Duration = Duration::from_millis(100);
/// Reports on their way without an answer; more would get lost.
const WINDOW: usize = 8;
/// So many silent frames in a row, and the device is let go.
const PATIENCE: u32 = 3;

#[derive(Debug, PartialEq)]
enum Fault {
    Silent,
    Refused(u8),
    Broken(String),
}

impl From<Fault> for String {
    fn from(f: Fault) -> String {
        match f {
            Fault::Silent => "no answer".into(),
            Fault::Refused(code) => format!("refused with code {code}"),
            Fault::Broken(e) => e,
        }
    }
}

type Data = [u8; 16];

/// The device's side of HID++ 2.0.
struct Talk(Link);

impl Talk {
    fn send(&self, feature: u8, function: u8, data: &[u8]) -> Result<(), Fault> {
        let mut r = vec![0x11, 0xff, feature, function | OURS];
        r.extend(data);
        r.resize(LONG, 0);
        self.0.write(&r).map_err(Fault::Broken)
    }

    /// The answer to a question sent before; what the device says on its own is passed over.
    fn answer(&self, feature: u8, function: u8, wait: Duration) -> Result<Data, Fault> {
        let end = Instant::now() + wait;
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            let r = self.0.read(left.max(1)).filter(|_| left > 0).ok_or(Fault::Silent)?;
            if r.len() < 6 || !(0x10..=0x12).contains(&r[0]) || r[1] != 0xff {
                continue;
            }
            if r[2] == 0xff && r[3] == feature && r[4] == function | OURS {
                return Err(Fault::Refused(r[5]));
            }
            if r[2] == feature && r[3] == function | OURS {
                let mut d = Data::default();
                d.iter_mut().zip(&r[4..]).for_each(|(d, b)| *d = *b);
                return Ok(d);
            }
        }
    }

    fn ask(&self, feature: u8, function: u8, data: &[u8], wait: Duration) -> Result<Data, Fault> {
        self.send(feature, function, data)?;
        self.answer(feature, function, wait)
    }

    /// Where the device keeps a feature; None — it has none.
    fn find(&self, feature: u16) -> Result<Option<u8>, Fault> {
        let at = self.ask(0, 0, &feature.to_be_bytes(), LOOK_WAIT)?[0];
        Ok((at != 0).then_some(at))
    }
}

/// The feature that shows effects in zones: 0x8071, or 0x8070 on older devices.
#[derive(Clone, Copy)]
struct Effects {
    at: u8,
    new: bool,
}

impl Effects {
    /// The zones that can show a steady colour, with the number of that effect.
    fn zones(self, t: &Talk) -> Result<Vec<(u8, u8)>, Fault> {
        let count = if self.new { t.ask(self.at, 0, &[0xff, 0xff, 0], LOOK_WAIT)?[2] } else { t.ask(self.at, 0, &[], LOOK_WAIT)?[0] };
        let mut zones = Vec::new();
        for zone in 0..count.min(16) {
            let effects = if self.new { t.ask(self.at, 0, &[zone, 0xff], LOOK_WAIT)?[4] } else { t.ask(self.at, 0x10, &[zone, 0], LOOK_WAIT)?[3] };
            for effect in 0..effects.min(32) {
                match t.ask(self.at, if self.new { 0 } else { 0x20 }, &[zone, effect, 0, 0], LOOK_WAIT) {
                    Ok(d) if u16::from_be_bytes([d[2], d[3]]) == STATIC => {
                        zones.push((zone, effect));
                        break;
                    }
                    Ok(_) | Err(Fault::Refused(_)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(zones)
    }

    /// Software's turn, or the device's own effects again.
    fn control(self, t: &Talk, ours: bool) -> Result<(), Fault> {
        match (self.new, ours) {
            (true, true) => t.ask(self.at, 0x50, &[1, 3, 5], LOOK_WAIT),
            (true, false) => t.ask(self.at, 0x50, &[1, 0, 0], LOOK_WAIT),
            (false, _) => t.ask(self.at, 0x80, &[ours.into(), ours.into()], LOOK_WAIT),
        }
        .map(|_| ())
    }

    fn set(self, t: &Talk, zone: u8, effect: u8, [r, g, b]: Rgb) -> Result<(), Fault> {
        // the byte after the colour marks a steady one; the thirteenth, zero, that it is not to be stored
        let steady = if [r, g, b] == [0; 3] { 0 } else { 2 };
        t.ask(self.at, if self.new { 0x10 } else { 0x30 }, &[zone, effect, r, g, b, steady], FRAME_WAIT).map(|_| ())
    }
}

/// The lights that have a colour of their own, by their numbers.
fn keys(t: &Talk, at: u8) -> Result<Vec<u8>, Fault> {
    let mut all = Vec::new();
    for page in 0..3u8 {
        let d = match t.ask(at, 0, &[0, page, 0], LOOK_WAIT) {
            Ok(d) => d,
            Err(Fault::Refused(_)) => continue,
            Err(e) => return Err(e),
        };
        let bits = (0..112usize).filter(|b| d[2 + b / 8] >> (b % 8) & 1 == 1);
        all.extend(bits.filter_map(|b| u8::try_from(usize::from(page) * 112 + b).ok()).filter(|z| *z != 0));
    }
    Ok(all)
}

/// A key's column on the keyboard. The numbers follow USB's, less three.
fn key_column(zone: u8) -> u8 {
    match zone {
        98 => 12, // menu
        1..=103 => column(zone + 3).unwrap_or(0),
        104..=111 => column(zone - 104 + 0xe0).unwrap_or(0),
        150..=158 => zone - 150 + 13, // media keys
        _ => 0,                       // G keys and the logo
    }
}

enum Lights {
    /// zone and the number of its steady effect
    Zones(Vec<(u8, u8)>),
    Keys { at: u8, keys: Vec<u8> },
}

struct Logitech {
    t: Talk,
    kind: u32,
    effects: Option<Effects>,
    lights: Lights,
    cols: Vec<u8>,
    begun: bool,
    /// silent frames in a row
    silent: u32,
}

fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let kind = MODELS.iter().find(|m| m.pid == h.pid).ok_or("not in the list")?.kind;
    let t = Talk(w);
    let effects = match t.find(RGB_EFFECTS)? {
        Some(at) => Some(Effects { at, new: true }),
        None => t.find(COLOR_LED_EFFECTS)?.map(|at| Effects { at, new: false }),
    };
    let keys = match t.find(PER_KEY)? {
        Some(at) => Some((at, keys(&t, at)?)).filter(|(_, k)| !k.is_empty()),
        None => None,
    };
    let (lights, cols) = match (keys, effects) {
        (Some((at, keys)), _) => {
            let cols = if kind == KEYBOARD { keys.iter().map(|k| key_column(*k)).collect() } else { Vec::new() };
            (Lights::Keys { at, keys }, cols)
        }
        // its zone 0 is all the others together
        (None, Some(_)) if h.pid == G213 => (Lights::Zones((1..=5).map(|z| (z, 1)).collect()), vec![1, 5, 10, 16, 20]),
        (None, Some(e)) => (Lights::Zones(e.zones(&t)?), Vec::new()),
        (None, None) => return Err("no lights that software can set".into()),
    };
    if matches!(&lights, Lights::Zones(z) if z.is_empty()) {
        return Err("no zone that shows a steady colour".into());
    }
    Ok(Box::new(Logitech { t, kind, effects, lights, cols, begun: false, silent: 0 }))
}

impl Logitech {
    fn frame(&self, colors: &[Rgb]) -> Result<(), Fault> {
        match (&self.lights, self.effects) {
            (Lights::Zones(zones), Some(e)) => zones.iter().zip(colors).try_for_each(|((zone, effect), c)| match e.set(&self.t, *zone, *effect, *c) {
                Err(Fault::Refused(_)) => Ok(()), // the next frame may do better
                r => r,
            }),
            (Lights::Zones(_), None) => Ok(()),
            (Lights::Keys { at, keys }, _) => {
                self.keys(*at, keys, colors)?;
                // the mice show a colour only with the next one
                if self.kind == MOUSE { self.keys(*at, keys, colors) } else { Ok(()) }
            }
        }
    }

    fn keys(&self, at: u8, keys: &[u8], colors: &[Rgb]) -> Result<(), Fault> {
        const SET: u8 = 0x10;
        const SHOW: u8 = 0x70;
        let answer = || match self.t.answer(at, SET, FRAME_WAIT) {
            Err(Fault::Refused(_)) | Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        let all: Vec<[u8; 4]> = keys.iter().zip(colors).map(|(k, c)| [*k, c[0], c[1], c[2]]).collect();
        let reports = all.chunks(4);
        let n = reports.len();
        for (i, part) in reports.enumerate() {
            if i >= WINDOW {
                answer()?;
            }
            let mut data = part.concat();
            if data.len() < 16 {
                data.push(0xff); // no more of them
            }
            self.t.send(at, SET, &data)?;
        }
        (0..n.min(WINDOW)).try_for_each(|_| answer())?;
        let end = Instant::now() + Duration::from_millis(250);
        loop {
            match self.t.ask(at, SHOW, &[], FRAME_WAIT) {
                Err(Fault::Refused(BUSY)) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
                Err(Fault::Refused(_)) | Ok(_) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }

    /// Per-key colours show only when the keyboard's own effects are off. Not stored either.
    fn effects_off(&self, e: Effects) -> Result<(), Fault> {
        let tolerant = |r: Result<Data, Fault>| match r {
            Err(Fault::Refused(_)) | Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        if let Some(at) = self.t.find(DISABLE_KEYS)? {
            tolerant(self.t.ask(at, 0x30, &[], LOOK_WAIT))?;
            tolerant(self.t.ask(at, 0x10, &[], LOOK_WAIT))?;
        }
        let count = self.t.ask(e.at, 0, &[0xff, 0xff, 0], LOOK_WAIT)?[2];
        (0..count.min(16)).try_for_each(|zone| tolerant(self.t.ask(e.at, 0x10, &[zone, 0], LOOK_WAIT)))
    }
}

impl Driver for Logitech {
    fn zones(&self) -> Vec<Zone> {
        let n = match &self.lights {
            Lights::Zones(z) => z.len(),
            Lights::Keys { keys, .. } => keys.len(),
        };
        vec![fixed(if self.kind == KEYBOARD { "Keyboard" } else { "LEDs" }, n as u32)]
    }

    fn columns(&self) -> Vec<u8> {
        self.cols.clone()
    }

    fn take_control(&mut self) -> Result<(), String> {
        let Some(e) = self.effects else { return Ok(()) };
        self.begun = true;
        e.control(&self.t, true)?;
        if self.kind == KEYBOARD && e.new && matches!(self.lights, Lights::Keys { .. }) {
            self.effects_off(e)?;
        }
        Ok(())
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        match self.frame(colors) {
            Err(Fault::Silent) if self.silent + 1 < PATIENCE => self.silent += 1,
            r => {
                r?;
                self.silent = 0;
            }
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        match self.effects {
            Some(e) if std::mem::take(&mut self.begun) => Ok(e.control(&self.t, false)?),
            _ => Ok(()),
        }
    }
}

impl Drop for Logitech {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// Joystick or throttle: one light, and no way back to its own colour but plugging it in again.
struct X56(Link);

fn open_x56(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(X56(w)))
}

impl Driver for X56 {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("LEDs", 1)]
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.0.feature(&[0x09, 0, 0x02, 100]) // full brightness
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        colors.first().map_or(Ok(()), |c| self.0.feature(&[0x09, 0, 0x03, c[0], c[1], c[2]]))
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    use super::{
        super::{Wire, tests::Fake},
        *,
    };

    /// A device that knows HID++: features by index, and what was sent to it.
    #[derive(Default)]
    struct State {
        features: Vec<(u16, u8)>,
        zones: u8,
        keys: Vec<u8>,
        /// how often it says that it is busy
        busy: u32,
        mute: bool,
        sent: Vec<Vec<u8>>,
        waiting: VecDeque<Vec<u8>>,
    }

    #[derive(Clone, Default)]
    struct Device(Rc<RefCell<State>>);

    impl Wire for Device {
        fn write(&self, r: &[u8]) -> Result<(), String> {
            assert_eq!((r.len(), r[0], r[1], r[3] & 0x0f), (LONG, 0x11, 0xff, OURS));
            let s = &mut *self.0.borrow_mut();
            s.sent.push(r[2..].to_vec());
            if s.mute {
                return Ok(());
            }
            let mut a = r.to_vec();
            a[4..].fill(0);
            let feature = s.features.iter().find(|(_, at)| *at == r[2]).map_or(0, |(f, _)| *f);
            match (feature, r[3] & 0xf0) {
                (0, _) => a[4] = s.features.iter().find(|(f, _)| f.to_be_bytes() == r[4..6]).map_or(0, |(_, at)| *at),
                (RGB_EFFECTS, 0) if r[4] == 0xff => a[6] = s.zones,
                (RGB_EFFECTS, 0) if r[5] == 0xff => a[8] = 3,
                (COLOR_LED_EFFECTS, 0) => a[4] = s.zones,
                (COLOR_LED_EFFECTS, 0x10) => a[7] = 3,
                // the steady effect is the third of zone 1 and the second of the others
                (RGB_EFFECTS, 0) | (COLOR_LED_EFFECTS, 0x20) => a[4..8].copy_from_slice(&[r[4], r[5], 0, u8::from(r[5] == if r[4] == 1 { 2 } else { 1 })]),
                (PER_KEY, 0) => {
                    for k in s.keys.iter().filter(|k| **k / 112 == r[5]).map(|k| usize::from(*k % 112)) {
                        a[6 + k / 8] |= 1 << (k % 8);
                    }
                }
                (PER_KEY, 0x70) if s.busy > 0 => {
                    s.busy -= 1;
                    a = [&[0x11, 0xff, 0xff, r[2], r[3], BUSY], &[0; 14][..]].concat();
                }
                _ => {}
            }
            s.waiting.push_back(vec![0x11, 0xff, r[2], 0x00, 9, 9, 9]); // something of its own first
            s.waiting.push_back(a);
            Ok(())
        }
        fn feature(&self, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
        fn read(&self, _: u32) -> Option<Vec<u8>> {
            self.0.borrow_mut().waiting.pop_front()
        }
    }

    fn device(pid: u16, features: &[(u16, u8)], zones: u8, keys: &[u8]) -> (Device, Result<Box<dyn Driver>, String>) {
        let w = Device::default();
        *w.0.borrow_mut() = State { features: features.to_vec(), zones, keys: keys.to_vec(), ..Default::default() };
        let d = open(Box::new(w.clone()), &HidIface { pid, ..Default::default() });
        w.0.borrow_mut().sent.clear();
        (w, d)
    }

    /// The first bytes of what was sent since the last time.
    fn sent(w: &Device, n: usize) -> Vec<Vec<u8>> {
        std::mem::take(&mut w.0.borrow_mut().sent).iter().map(|r| r[..n].to_vec()).collect()
    }

    #[test]
    fn older_mice() {
        let (w, d) = device(0xc08b, &[(COLOR_LED_EFFECTS, 5)], 2, &[]);
        let mut d = d.unwrap();
        assert_eq!((d.zones()[0].leds, d.columns().len()), (2, 0));
        d.take_control().unwrap();
        assert_eq!(sent(&w, 4), [[5, 0x87, 1, 1]]);
        d.write(&[[1, 2, 3], [0, 0, 0]]).unwrap();
        // byte 14 would store it
        assert_eq!(sent(&w, 15), [[5, 0x37, 0, 1, 1, 2, 3, 2, 0, 0, 0, 0, 0, 0, 0], [5, 0x37, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]]);
        drop(d);
        assert_eq!(sent(&w, 4), [[5, 0x87, 0, 0]]);
    }

    #[test]
    fn newer_zones() {
        let (w, d) = device(0x0ab5, &[(RGB_EFFECTS, 7)], 1, &[]);
        let mut d = d.unwrap();
        d.take_control().unwrap();
        d.write(&[[1, 2, 3]]).unwrap();
        d.release().unwrap();
        d.release().unwrap();
        assert_eq!(sent(&w, 8), [[7, 0x57, 1, 3, 5, 0, 0, 0], [7, 0x17, 0, 1, 1, 2, 3, 2], [7, 0x57, 1, 0, 0, 0, 0, 0]]);
    }

    #[test]
    fn keyboards_with_a_colour_for_each_key() {
        let keys: Vec<u8> = (1..=49).chain([98, 104, 153, 210]).collect();
        let (w, d) = device(0xc33f, &[(RGB_EFFECTS, 15), (PER_KEY, 16), (DISABLE_KEYS, 8)], 2, &keys);
        let mut d = d.unwrap();
        assert_eq!(d.zones()[0].leds, 53);
        // A, Esc, menu, left control, a media key, the logo
        let c = d.columns();
        assert_eq!((c[0], c[37], c[49], c[50], c[51], c[52]), (2, 0, 12, 0, 16, 0));
        d.take_control().unwrap();
        assert_eq!(sent(&w, 5)[..], [[15, 0x57, 1, 3, 5], [0, 7, 0x45, 0x22, 0], [8, 0x37, 0, 0, 0], [8, 0x17, 0, 0, 0], [15, 7, 0xff, 0xff, 0], [15, 0x17, 0, 0, 0], [15, 0x17, 1, 0, 0]]);
        w.0.borrow_mut().busy = 2;
        d.write(&[[7, 8, 9]; 53]).unwrap();
        let s = sent(&w, 18);
        assert_eq!(s[0], [16, 0x17, 1, 7, 8, 9, 2, 7, 8, 9, 3, 7, 8, 9, 4, 7, 8, 9]);
        assert_eq!((s.len(), &s[13][2..7]), (14 + 3, &[210, 7, 8, 9, 0xff][..]));
        assert!(s[14..].iter().all(|r| r[..3] == [16, 0x77, 0]));
        assert!(w.0.borrow().waiting.is_empty()); // every answer was read
    }

    #[test]
    fn the_g203_gets_each_frame_twice() {
        let (w, d) = device(0xc092, &[(RGB_EFFECTS, 14), (PER_KEY, 18)], 1, &[1, 2, 3]);
        let mut d = d.unwrap();
        assert!(d.columns().is_empty());
        d.write(&[[1, 2, 3], [4, 5, 6], [7, 8, 9]]).unwrap();
        let s = sent(&w, 15);
        assert_eq!((s.len(), &s[0][..]), (4, &[18, 0x17, 1, 1, 2, 3, 2, 4, 5, 6, 3, 7, 8, 9, 0xff][..]));
        assert_eq!((&s[1][..3], &s[2]), (&[18, 0x77, 0][..], &s[0]));
    }

    #[test]
    fn the_g213_has_five_zones() {
        let (w, d) = device(G213, &[(COLOR_LED_EFFECTS, 12)], 6, &[]);
        let mut d = d.unwrap();
        assert_eq!((d.zones()[0].leds, d.columns().len()), (5, 5));
        d.write(&[[1, 2, 3]; 5]).unwrap();
        assert_eq!(sent(&w, 8)[4], [12, 0x37, 5, 1, 1, 2, 3, 2]);
    }

    #[test]
    fn silence_and_missing_features() {
        assert!(device(0xc08b, &[], 0, &[]).1.is_err());
        assert!(device(0xc08b, &[(COLOR_LED_EFFECTS, 5)], 0, &[]).1.is_err());
        let w = Device::default();
        w.0.borrow_mut().mute = true;
        assert!(open(Box::new(w.clone()), &HidIface { pid: 0xc08b, ..Default::default() }).is_err());
        assert_eq!(w.0.borrow().sent.len(), 1); // it is not asked further

        let (w, d) = device(0xc08b, &[(COLOR_LED_EFFECTS, 5)], 1, &[]);
        let mut d = d.unwrap();
        w.0.borrow_mut().mute = true;
        assert!(d.write(&[[1; 3]]).is_ok() && d.write(&[[1; 3]]).is_ok() && d.write(&[[1; 3]]).is_err());
    }

    #[test]
    fn hotas() {
        let w = Fake::default();
        let mut d = open_x56(Box::new(w.clone()), &HidIface::default()).unwrap();
        d.take_control().unwrap();
        d.write(&[[1, 2, 3]]).unwrap();
        assert_eq!(w.0.borrow().sent[..], [vec![9, 0, 2, 100], vec![9, 0, 3, 1, 2, 3]]);
    }
}
