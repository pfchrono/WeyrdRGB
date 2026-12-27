//! Our own drivers for lights on USB and Bluetooth. A new device of a known protocol is a line in
//! MODELS; a new protocol is a file with a `Driver`.

mod aura;
mod coolermaster;
mod coolermaster_argb;
mod coolermaster_keys;
mod corsair;
mod corsair_models;
mod lianli;
mod hyperx;
mod logitech;
mod nzxt;
mod razer;
mod razer_models;
mod roccat;
mod roccat_keys;
mod sony;
mod steelseries;
mod turn;

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{Backend, Device, Poll, Rgb, Zone};
use crate::{
    devs::hid::{self, HidIface, Port},
    logf,
};

/// Whole HID reports to and from one interface.
trait Wire {
    fn write(&self, report: &[u8]) -> Result<(), String>;
    fn feature(&self, report: &[u8]) -> Result<(), String>;
    /// None — nothing came within `ms`.
    fn read(&self, ms: u32) -> Option<Vec<u8>>;
    /// The device's feature report number 0.
    fn get_feature(&self) -> Option<Vec<u8>> {
        None
    }
}

impl Wire for Port {
    fn write(&self, report: &[u8]) -> Result<(), String> {
        Port::write(self, report)
    }
    fn feature(&self, report: &[u8]) -> Result<(), String> {
        Port::feature(self, report)
    }
    fn read(&self, ms: u32) -> Option<Vec<u8>> {
        Port::read(self, ms)
    }
    fn get_feature(&self) -> Option<Vec<u8>> {
        Port::get_feature(self)
    }
}

type Link = Box<dyn Wire>;

trait Driver {
    fn zones(&self) -> Vec<Zone>;
    /// Switches the device from its own effects to colours set by software.
    fn take_control(&mut self) -> Result<(), String>;
    fn resize(&mut self, _zone: usize, _leds: u32) {}
    /// See `Device::cols`.
    fn columns(&self) -> Vec<u8> {
        Vec::new()
    }
    /// Called all the time, also while nothing is written.
    fn idle(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// A colour for each LED, zone after zone.
    fn write(&mut self, colors: &[Rgb]) -> Result<(), String>;
    /// The lights are not ours any more; without a way back the last colours stay.
    fn release(&mut self) -> Result<(), String> {
        Ok(())
    }
}

struct Model {
    vid: u16,
    pid: u16,
    /// interface number, None — any
    mi: Option<i32>,
    /// usage page and usage, None — any; usage ANY — any on that page
    usage: Option<(u16, u16)>,
    /// the shortest output and feature reports, with the number in front, that will do
    out: u16,
    feat: u16,
    /// OpenRGB's device type
    kind: u32,
    /// OpenRGB's name, so settings made with it stay; "" — a motherboard, named by Windows
    name: &'static str,
    open: fn(Link, &HidIface) -> Result<Box<dyn Driver>, String>,
}

const ANY: u16 = 0xffff;

const BOARD: u32 = 0;
const COOLER: u32 = 3;
const GPU: u32 = 2;
const LEDSTRIP: u32 = 4;
const KEYBOARD: u32 = 5;
const MOUSE: u32 = 6;
const MOUSEMAT: u32 = 7;
const HEADSET: u32 = 8;
const GAMEPAD: u32 = 10;
const MICROPHONE: u32 = 16;
const ACCESSORY: u32 = 17;
const KEYPAD: u32 = 18;
const LAPTOP: u32 = 19;
const MONITOR: u32 = 20;

const fn model(vid: u16, pid: u16, kind: u32, name: &'static str, open: fn(Link, &HidIface) -> Result<Box<dyn Driver>, String>) -> Model {
    Model { vid, pid, mi: None, usage: None, out: 0, feat: 0, kind, name, open }
}

const MODELS: &[Model] = &[
    model(0x054c, 0x0ce6, GAMEPAD, "Sony DualSense", sony::open),
    model(0x054c, 0x0df2, GAMEPAD, "Sony DualSense Edge", sony::open),
    model(0x0b05, 0x18f3, BOARD, "", aura::open),
    model(0x0b05, 0x1939, BOARD, "", aura::open),
    Model { usage: Some((0xff72, 0xa1)), ..model(0x0b05, 0x19af, BOARD, "", aura::open) },
    model(0x0b05, 0x1aa6, BOARD, "", aura::open),
    model(0x0b05, 0x1bed, BOARD, "", aura::open),
];

fn models() -> impl Iterator<Item = &'static Model> {
    MODELS.iter().chain(razer_models::SPECS.iter().map(|s| &s.model)).chain(steelseries::SPECS.iter().map(|s| &s.model)).chain(corsair::SPECS.iter().chain(corsair_models::SPECS).map(|s| &s.model)).chain(logitech::MODELS).chain(nzxt::SPECS.iter().map(|s| &s.model)).chain(lianli::MODELS).chain(hyperx::SPECS.iter().map(|s| &s.model)).chain(roccat::SPECS.iter().map(|s| &s.model)).chain(coolermaster::SPECS.iter().map(|s| &s.model))
}

fn model_of(h: &HidIface) -> Option<&'static Model> {
    models().find(|m| {
        (m.vid, m.pid) == (h.vid, h.pid) && m.mi.is_none_or(|i| i == h.mi) && m.usage.is_none_or(|(p, u)| p == h.usage_page && (u == ANY || u == h.usage)) && h.out_len >= m.out && h.feat_len >= m.feat
    })
}

fn board_name() -> String {
    let name = crate::util::reg_open_hklm64(r"HARDWARE\DESCRIPTION\System\BIOS").and_then(|k| k.string("BaseBoardProduct")).unwrap_or_default();
    format!("ASUS {}", if name.trim().is_empty() { "motherboard" } else { name.trim() })
}

struct Open {
    id: u32,
    path: String,
    kind: u32,
    name: String,
    drv: Box<dyn Driver>,
    since: Instant,
}

pub struct Usb {
    open: Vec<Open>,
    next_id: u32,
    /// interfaces that did not work → how often in a row, when to try them again
    failed: HashMap<String, (usize, Instant)>,
    look: Instant,
    changed: bool,
}

const LOOK: Duration = Duration::from_secs(3);
/// Seconds until the next try after one failure, two, more: each try takes every device over again.
const RETRY: [u64; 3] = [10, 30, 300];
/// A device that worked this long is given its failures back: some take a few frames before they fail again.
const PROVEN: Duration = Duration::from_secs(60);

fn note_failure(failed: &mut HashMap<String, (usize, Instant)>, path: String, now: Instant) {
    let e = failed.entry(path).or_insert((0, now));
    *e = (e.0 + 1, now + Duration::from_secs(RETRY[e.0.min(RETRY.len() - 1)]));
}

impl Usb {
    pub fn new() -> Self {
        let mut u = Usb { open: Vec::new(), next_id: 0, failed: HashMap::new(), look: Instant::now(), changed: false };
        u.look();
        u
    }

    /// Opens what was plugged in and drops what is gone.
    fn look(&mut self) {
        let now = Instant::now();
        self.look = now + LOOK;
        let found: Vec<(HidIface, &Model)> = hid::find(|v, p| models().any(|m| (m.vid, m.pid) == (v, p))).into_iter().filter_map(|h| model_of(&h).map(|m| (h, m))).collect();
        let before = self.open.len();
        self.open.retain(|o| found.iter().any(|(h, _)| h.path == o.path));
        self.changed |= self.open.len() != before;
        self.failed.retain(|p, _| found.iter().any(|(h, _)| h.path == *p));
        for (h, m) in found {
            if self.failed.get(&h.path).is_some_and(|(_, t)| *t > now) || self.open.iter().any(|o| o.path == h.path) {
                continue;
            }
            let name = if m.name.is_empty() { board_name() } else { m.name.into() };
            // all its reports are feature reports: it works without access too
            let port = Port::open(&h).or_else(|| (m.out == 0 && m.feat > 0).then(|| Port::open_features(&h)).flatten());
            match port.ok_or("cannot be opened".to_string()).and_then(|p| (m.open)(Box::new(p), &h)) {
                Ok(drv) => {
                    logf!("rgb: own driver for {name}");
                    self.open.push(Open { id: self.next_id, path: h.path, kind: m.kind, name, drv, since: now });
                    self.next_id += 1;
                    self.changed = true;
                }
                Err(e) => {
                    logf!("rgb: {name}: {e}");
                    note_failure(&mut self.failed, h.path, now);
                }
            }
        }
    }

    /// A device that fails is let go and tried again later; the others go on.
    fn on(&mut self, id: u32, f: impl FnOnce(&mut dyn Driver) -> Result<(), String>) -> Result<(), String> {
        let Some(i) = self.open.iter().position(|o| o.id == id) else { return Ok(()) };
        if let Err(e) = f(self.open[i].drv.as_mut()) {
            let o = self.open.remove(i);
            logf!("rgb: {}: {e}", o.name);
            note_failure(&mut self.failed, o.path, Instant::now());
            self.changed = true;
        }
        Ok(())
    }
}

impl Backend for Usb {
    fn devices(&mut self) -> Result<Vec<Device>, String> {
        let one = |o: &Open| {
            let zones = o.drv.zones();
            Device { id: o.id, kind: o.kind, name: o.name.clone(), at: o.path.clone(), leds: zones.iter().map(|z| z.leds as usize).sum(), zones, cols: o.drv.columns() }
        };
        Ok(self.open.iter().map(one).collect())
    }

    fn take_control(&mut self, id: u32) -> Result<(), String> {
        self.on(id, |d| d.take_control())
    }

    fn release(&mut self, id: u32) -> Result<(), String> {
        self.on(id, |d| d.release())
    }

    fn resize_zone(&mut self, id: u32, zone: u32, leds: u32) -> Result<(), String> {
        self.on(id, |d| {
            d.resize(zone as usize, leds);
            Ok(())
        })
    }

    fn write(&mut self, id: u32, colors: &[Rgb]) -> Result<(), String> {
        self.on(id, |d| d.write(colors))?;
        if let Some(o) = self.open.iter().find(|o| o.id == id && o.since.elapsed() >= PROVEN) {
            self.failed.remove(&o.path); // it works
        }
        Ok(())
    }

    fn poll(&mut self) -> Poll {
        if Instant::now() >= self.look {
            self.look();
        }
        for id in self.open.iter().map(|o| o.id).collect::<Vec<_>>() {
            let _ = self.on(id, |d| d.idle());
        }
        if std::mem::take(&mut self.changed) { Poll::Changed } else { Poll::Idle }
    }
}

fn fixed(name: &str, leds: u32) -> Zone {
    Zone { name: name.into(), min: leds, max: leds, leds }
}

/// Puts the colours into a report one after another.
fn put(report: &mut [u8], colors: &[Rgb]) {
    for (b, c) in report.chunks_exact_mut(3).zip(colors) {
        b.copy_from_slice(c);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        collections::VecDeque,
        rc::Rc,
    };

    use super::*;

    /// Keeps what is sent and answers a request with the replies prepared for it.
    #[derive(Default)]
    pub struct Log {
        pub sent: Vec<Vec<u8>>,
        pub replies: Vec<(Vec<u8>, Vec<u8>)>,
        pub waiting: VecDeque<Vec<u8>>,
        pub feature: Option<Vec<u8>>,
        /// something comes back whatever is sent
        pub awake: bool,
    }

    #[derive(Clone, Default)]
    pub struct Fake(pub Rc<RefCell<Log>>);

    impl Wire for Fake {
        fn write(&self, r: &[u8]) -> Result<(), String> {
            let mut l = self.0.borrow_mut();
            if let Some(i) = l.replies.iter().position(|(q, _)| r.starts_with(q)) {
                let a = l.replies.remove(i).1;
                l.waiting.push_back(a);
            }
            l.sent.push(r.to_vec());
            Ok(())
        }
        fn feature(&self, r: &[u8]) -> Result<(), String> {
            Wire::write(self, r)
        }
        fn read(&self, _: u32) -> Option<Vec<u8>> {
            let mut l = self.0.borrow_mut();
            let awake = l.awake;
            l.waiting.pop_front().or_else(|| awake.then(|| vec![0; 65]))
        }
        fn get_feature(&self) -> Option<Vec<u8>> {
            self.0.borrow_mut().feature.take()
        }
    }

    #[test]
    fn a_failing_device_is_tried_less_and_less() {
        struct Broken(bool);
        impl Driver for Broken {
            fn zones(&self) -> Vec<Zone> {
                vec![fixed("z", 1)]
            }
            fn take_control(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn write(&mut self, _: &[Rgb]) -> Result<(), String> {
                if std::mem::take(&mut self.0) { Ok(()) } else { Err("stuck".into()) }
            }
        }
        let mut u = Usb { open: Vec::new(), next_id: 0, failed: HashMap::new(), look: Instant::now(), changed: false };
        for wait in [10, 30, 300, 300] {
            u.open.push(Open { id: 7, path: "p".into(), kind: 0, name: "x".into(), drv: Box::new(Broken(true)), since: Instant::now() });
            u.take_control(7).unwrap();
            // the first frame goes well: that alone proves nothing
            u.write(7, &[[0; 3]]).unwrap();
            u.write(7, &[[0; 3]]).unwrap();
            assert!(u.open.is_empty() && std::mem::take(&mut u.changed));
            let left = u.failed["p"].1 - Instant::now();
            assert!(left.as_secs().abs_diff(wait) <= 1, "{left:?}");
        }
        if let Some(long_ago) = Instant::now().checked_sub(PROVEN) {
            u.open.push(Open { id: 7, path: "p".into(), kind: 0, name: "x".into(), drv: Box::new(Broken(true)), since: long_ago });
            u.write(7, &[[0; 3]]).unwrap();
            assert!(u.failed.is_empty(), "it worked for a while");
        }
    }

    #[test]
    fn models_are_told_apart_by_interface() {
        let h = |vid, pid, mi, usage_page, usage| HidIface { vid, pid, mi, usage_page, usage, out_len: 65, feat_len: 91, ..Default::default() };
        let name = |h: &HidIface| model_of(h).map(|m| m.name);
        assert_eq!(name(&h(0x1532, 0x0517, 1, 1, 3)), Some("Razer Nommo Chroma"));
        assert_eq!(name(&h(0x1532, 0x0517, 0, 12, 1)), None);
        assert_eq!(name(&h(0x1038, 0x161a, 0, 1, 6)), None);
        assert_eq!(name(&h(0x0b05, 0x19af, 2, 0xff72, 0xa1)), Some(""));
        assert_eq!(name(&h(0x0b05, 0x19af, 2, 1, 1)), None);
        // the mouse part of the same interface takes no reports
        assert_eq!(name(&HidIface { out_len: 0, ..h(0x1038, 0x1702, 0, 1, 2) }), None);
        assert_eq!(name(&h(0x1038, 0x1702, 0, 0xffc0, 1)), Some("SteelSeries Rival 100"));
        // any usage, but only on its page and with long enough reports
        assert_eq!(name(&h(0x1b1c, 0x1b17, 1, 0xffc2, 4)), Some("Corsair K65 RGB"));
        assert_eq!(name(&h(0x1b1c, 0x1b17, 1, 1, 4)), None);
        assert_eq!(name(&HidIface { out_len: 7, ..h(0x1b1c, 0x1b17, 1, 0xffc2, 3) }), None);
        assert_eq!(name(&h(0x046d, 0xc08b, 1, 0xff00, 2)), Some("Logitech G502 HERO Gaming Mouse"));
        assert_eq!(name(&h(0x046d, 0xc08b, 1, 0xff00, 1)), None);
    }

    #[test]
    fn a_place_belongs_to_one_model() {
        let all: Vec<&Model> = models().collect();
        assert!(all.len() > 250);
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| (a.vid, a.pid, a.mi, a.usage) != (b.vid, b.pid, b.mi, b.usage)), "{} twice", a.name);
        }
    }

    /// The devices of this PC: `cargo test real_usb -- --ignored --nocapture`. Changes no light.
    #[test]
    #[ignore]
    fn real_usb() {
        let t = Instant::now();
        let mut u = Usb::new();
        println!("opened in {:?}", t.elapsed());
        for d in u.devices().unwrap() {
            println!("{} at {}: {:?}", d.name, d.at, d.zones);
        }
    }

    /// Paints every device green 25 times: `cargo test real_paint -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_paint() {
        let mut u = Usb::new();
        for d in u.devices().unwrap() {
            u.take_control(d.id).unwrap();
            let t = Instant::now();
            for _ in 0..25 {
                u.write(d.id, &vec![[0, 255, 0]; d.leds]).unwrap();
            }
            println!("{}: {:?} a frame, still open: {}", d.name, t.elapsed() / 25, u.open.iter().any(|o| o.id == d.id));
        }
    }
}
