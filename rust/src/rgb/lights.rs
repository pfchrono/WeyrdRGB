//! All lights of the PC: those our own drivers reach, in the app or in our light service, then
//! the rest through OpenRGB while it runs.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use super::{Backend, Device, Poll, Rgb, helper::Helper, keyed, openrgb::OpenRgb, usb::Usb};
use crate::config;

/// Set in the numbers of OpenRGB's devices.
const THEIRS: u32 = 1 << 31;
/// Set in the numbers of the light service's devices.
const HELPER: u32 = 1 << 30;
const RETRY: Duration = Duration::from_secs(5);

/// Is this device driven by us, not through OpenRGB?
pub fn own(id: u32) -> bool {
    id & THEIRS == 0
}

pub struct Lights {
    own: Usb,
    helper: Helper,
    orgb: Option<OpenRgb>,
    /// a connection being made: without a server that takes a while
    joining: Option<Receiver<Result<OpenRgb, String>>>,
    retry: Instant,
    /// times in a row that it did not list its devices: each one holds up all lights
    stuck: u32,
    err: String,
    changed: bool,
}

impl Lights {
    pub fn new() -> Self {
        Lights { own: Usb::new(), helper: Helper::new(), orgb: None, joining: None, retry: Instant::now(), stuck: 0, err: String::new(), changed: false }
    }

    fn lost(&mut self, e: String) {
        (self.orgb, self.err, self.changed) = (None, e, true);
        self.retry = Instant::now() + RETRY * (1 << self.stuck.min(6));
    }

    fn join(&mut self) {
        if let Some(rx) = &self.joining {
            let r = match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("connecting failed".into()),
                Ok(r) => r,
            };
            self.joining = None;
            match r {
                Ok(o) => (self.orgb, self.err, self.changed) = (Some(o), String::new(), true),
                Err(e) => {
                    self.retry = Instant::now() + RETRY;
                    self.changed |= self.err != e;
                    self.err = e;
                }
            }
        } else if self.orgb.is_none() && Instant::now() >= self.retry {
            let (tx, rx) = mpsc::channel();
            self.joining = Some(rx); // a thread that did not start shows as disconnected
            let _ = std::thread::Builder::new().name("openrgb-join".into()).spawn(move || tx.send(OpenRgb::connect()));
        }
    }
}

impl Backend for Lights {
    fn devices(&mut self) -> Result<Vec<Device>, String> {
        let mut devs = self.own.devices()?;
        devs.extend(self.helper.devices()?.into_iter().map(|d| Device { id: d.id | HELPER, ..d }));
        match self.orgb.as_mut().map(|o| o.devices()) {
            Some(Ok(theirs)) => {
                self.stuck = 0;
                let (rest, twins) = split(&devs, theirs);
                keep_sizes(&devs, &twins);
                devs.extend(rest.into_iter().map(|d| Device { id: d.id | THEIRS, ..d }));
            }
            Some(Err(e)) => {
                self.stuck += 1;
                self.lost(e);
            }
            None => {}
        }
        Ok(devs)
    }

    fn take_control(&mut self, id: u32) -> Result<(), String> {
        self.on(id, |b, id| b.take_control(id))
    }

    fn release(&mut self, id: u32) -> Result<(), String> {
        self.on(id, |b, id| b.release(id))
    }

    fn resize_zone(&mut self, id: u32, zone: u32, leds: u32) -> Result<(), String> {
        self.on(id, |b, id| b.resize_zone(id, zone, leds))
    }

    fn write(&mut self, id: u32, colors: &[Rgb]) -> Result<(), String> {
        self.on(id, |b, id| b.write(id, colors))
    }

    fn poll(&mut self) -> Poll {
        self.join();
        self.changed |= matches!(self.own.poll(), Poll::Changed);
        self.changed |= matches!(self.helper.poll(), Poll::Changed);
        match self.orgb.as_mut().map(|o| o.poll()) {
            Some(Poll::Changed) => self.changed = true,
            Some(Poll::Closed) => self.lost("OpenRGB closed the connection".into()),
            _ => {}
        }
        if std::mem::take(&mut self.changed) { Poll::Changed } else { Poll::Idle }
    }

    fn openrgb(&self) -> Result<(), String> {
        if self.orgb.is_some() { Ok(()) } else { Err(self.err.clone()) }
    }
}

impl Lights {
    /// Losing OpenRGB does not stop our own devices.
    fn on(&mut self, id: u32, f: impl FnOnce(&mut dyn Backend, u32) -> Result<(), String>) -> Result<(), String> {
        if id & HELPER != 0 && id & THEIRS == 0 {
            return f(&mut self.helper, id & !HELPER);
        }
        if id & THEIRS == 0 {
            return f(&mut self.own, id);
        }
        if let Some(Err(e)) = self.orgb.as_mut().map(|o| f(o, id & !THEIRS)) {
            self.lost(e);
        }
        Ok(())
    }
}

/// OpenRGB's devices without those we drive ourselves (the same HID interface), and these twins.
fn split(own: &[Device], theirs: Vec<Device>) -> (Vec<Device>, Vec<Device>) {
    theirs.into_iter().partition(|d| !own.iter().any(|o| o.at.eq_ignore_ascii_case(&d.at)))
}

/// Header sizes set in OpenRGB before there was a driver of ours: without them the fans would stay partly lit.
fn sizes(own: &[Device], twins: &[Device]) -> Vec<(String, u32)> {
    let mut all = Vec::new();
    for (key, o) in keyed(own.to_vec()) {
        let Some(t) = twins.iter().find(|t| t.at.eq_ignore_ascii_case(&o.at)) else { continue };
        for (i, (z, tz)) in o.zones.iter().zip(&t.zones).enumerate() {
            if z.resizable() && (z.min, z.max) == (tz.min, tz.max) && tz.leds > 0 {
                all.push((format!("{key}/{i}"), tz.leds));
            }
        }
    }
    all
}

fn keep_sizes(own: &[Device], twins: &[Device]) {
    let mut new = sizes(own, twins);
    new.retain(|(k, _)| !config::with(|c| c.rgb.zones.contains_key(k)));
    if !new.is_empty() && !cfg!(test) {
        config::set_later(|c| new.into_iter().for_each(|(k, n)| _ = c.rgb.zones.entry(k).or_insert(n)));
    }
}

#[cfg(test)]
mod tests {
    use super::{super::Zone, *};

    fn board(at: &str, leds: u32) -> Device {
        let zone = |min, max, leds| Zone { name: "z".into(), min, max, leds };
        Device { id: 1, kind: 0, name: "Board".into(), at: at.into(), leds: 0, zones: vec![zone(8, 8, 8), zone(0, 500, leds)], cols: Vec::new() }
    }

    #[test]
    fn a_device_is_driven_once() {
        let own = [board(r"\\?\hid#vid_0b05", 30)];
        let (rest, twins) = split(&own, vec![board(r"\\?\HID#VID_0B05", 16), board("I2C: 0x5A", 0)]);
        assert_eq!(rest.iter().map(|d| d.at.as_str()).collect::<Vec<_>>(), ["I2C: 0x5A"]);
        assert_eq!(sizes(&own, &twins), [("Board/1".to_string(), 16)]);
        assert!(sizes(&own, &[board(r"\\?\HID#VID_0B05", 0)]).is_empty());
    }

    /// Everything on this PC and who drives it: `cargo test real_lights -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_lights() {
        let mut l = Lights::new();
        for _ in 0..30 {
            l.poll();
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("OpenRGB: {:?}", l.openrgb());
        for d in l.devices().unwrap() {
            println!("{}: {}, {} LEDs", d.name, if own(d.id) { "own driver" } else { "OpenRGB" }, d.leds);
        }
    }
}
