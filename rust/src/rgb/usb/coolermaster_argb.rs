//! Cooler Master's controllers for addressable strips and fans. After OpenRGB's CMARGBController,
//! CMSmallARGBController and CMARGBGen2A1Controller; the authors are in coolermaster.

use std::time::{Duration, Instant};

use super::{
    Driver, Link, Rgb, Zone,
    coolermaster::{Talk, say},
    fixed, put,
};

pub fn strips(w: Link, small: bool) -> Box<dyn Driver> {
    Box::new(Strips { w: Talk::new(w, 250), small, leds: vec![0; if small { 1 } else { 4 }] })
}

pub fn gen2(w: Link, ports: u8) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(A1::new(w, ports)?))
}

const HEADER_MAX: u32 = 48;

/// The ARGB controller with four headers and the small one. OpenRGB goes back to an effect only by choosing one.
struct Strips {
    w: Talk,
    small: bool,
    leds: Vec<u32>,
}

impl Driver for Strips {
    fn zones(&self) -> Vec<Zone> {
        let zone = |(i, n): (usize, &u32)| Zone { name: format!("Addressable RGB Header {i}"), min: 0, max: HEADER_MAX, leds: *n };
        (1..).zip(&self.leds).map(zone).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        if self.small {
            say(&self.w.w, &[0x80, 0x10, 0x01, 0, 0x02])?;
            return self.w.ask(&[0x80, 0x0b, 0x02, 0x01, 0xfe, 0, 0x10, 0xff, 0, 0, 0]).map(|_| ());
        }
        self.leds.iter().try_for_each(|_| say(&self.w.w, &[0x80, 0x01, 0x01, 0x02]))
    }

    fn resize(&mut self, zone: usize, leds: u32) {
        let Some(n) = self.leds.get_mut(zone) else { return };
        *n = leds.min(HEADER_MAX);
        let n = *n as u8;
        // a device that is gone fails at the next frame
        let _ = say(&self.w.w, &if self.small { [0x80, 0x0d, 0x02, 0x01, 0x0f_u8.saturating_sub(n).max(1), n] } else { [0x80, 0x0d, 0x02, 1 << zone, n, 0x01] });
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut rest = colors;
        for (i, n) in (0u8..).zip(&self.leds) {
            let (now, later) = rest.split_at(rest.len().min(*n as usize));
            rest = later;
            if now.is_empty() {
                continue;
            }
            let n = now.len() as u8;
            let mut b = if self.small { vec![0x10, 0x02, 0xff, n] } else { vec![0x07, i, n] };
            b.extend(now.iter().flatten());
            let last = b.len().div_ceil(63) - 1;
            for (k, part) in b.chunks(63).enumerate() {
                say(&self.w.w, &[&[k as u8 | if k == last { 0x80 } else { 0 }], part].concat())?;
            }
        }
        Ok(())
    }
}

/// What hangs on a port of the Gen 2 controller: a whole port of the first generation, or one device of the second.
struct Target {
    port: u8,
    /// None — first generation, the user says how many lights there are
    sub: Option<u8>,
    leds: u32,
    /// the length the controller keeps for it
    kept: u32,
}

const GEN1_MIN: u32 = 6;
const TARGET_MAX: u32 = 60;
const ANSWER: Duration = Duration::from_millis(150);
const GAP: Duration = Duration::from_millis(2);
const QUIET: Duration = Duration::from_millis(10);
/// Colours begin this long after the second switch to realtime.
const BEGIN: Duration = Duration::from_millis(104);
/// The controller is fed all the time, by OpenRGB every 40 ms; our own frames come about that often.
const KEEP: Duration = Duration::from_millis(50);

struct A1 {
    w: Link,
    targets: Vec<Target>,
    live: bool,
    /// the last frame and when it went out
    shown: Vec<Rgb>,
    sent: Instant,
}

impl A1 {
    /// Only asks: which generation a port is set to is kept in the controller and stays as it is.
    fn new(w: Link, ports: u8) -> Result<A1, String> {
        let mut a = A1 { w, targets: Vec::new(), live: false, shown: Vec::new(), sent: Instant::now() };
        let mut any = false;
        for port in 0..ports {
            let mask = 1 << port;
            match a.command(0x0b, 0x01, &[mask])?.map(|r| r[4]) {
                Some(1) => {
                    let leds = a.command(0x06, 0x01, &[mask])?.map_or(0, |r| r[5]);
                    a.targets.push(Target { port, sub: None, leds: u32::from(leds).clamp(GEN1_MIN, TARGET_MAX), kept: leds.into() });
                }
                Some(0) => {
                    // an empty port may not answer
                    let r = a.command(0x07, 0x01, &[mask])?.unwrap_or_else(|| vec![0; 64]);
                    let found = r[5..].chunks_exact(2).take(r[4].min(5).into()).filter(|d| d[0] != 0 && d[1] != 0);
                    a.targets.extend(found.map(|d| Target { port, sub: Some(d[0]), leds: u32::from(d[1]).min(TARGET_MAX), kept: 0 }));
                }
                _ => continue,
            }
            any = true;
        }
        match (any, a.targets.is_empty()) {
            (false, _) => Err("the controller does not say what is connected".into()),
            (_, true) => Err("nothing is connected to the controller".into()),
            _ => Ok(a),
        }
    }

    /// The answer from its first byte, 0x80; None — refused or nothing came. It repeats the request's data.
    fn command(&self, cmd: u8, op: u8, data: &[u8]) -> Result<Option<Vec<u8>>, String> {
        for _ in 0..64 {
            if self.w.read(1).is_none() {
                break;
            }
        }
        say(&self.w, &[&[0x80, cmd, op], data].concat())?;
        let end = Instant::now() + ANSWER;
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            let Some(mut r) = (left > 0).then(|| self.w.read(left)).flatten() else { return Ok(None) };
            r.resize(65, 0);
            r.remove(0);
            if r[..2] == [0x80, cmd] && r[3..].starts_with(data) {
                return Ok((r[2] == 0x03).then_some(r));
            }
        }
    }

    fn realtime(&self, on: bool) -> Result<bool, String> {
        Ok(self.command(0x01, 0x02, &[on.into()])?.is_some())
    }

    fn frame(&self, port: u8, sub: u8, colors: &[Rgb]) -> Result<(), String> {
        let mut b = [0u8; 3 * TARGET_MAX as usize];
        put(&mut b, colors);
        for r in [[&[0, 0x09, port, sub, 0x3c], &b[..59]].concat(), [&[0x01, 0x09], &b[59..121]].concat(), [&[0x82, 0x09], &b[121..]].concat()] {
            say(&self.w, &r)?;
            std::thread::sleep(GAP);
        }
        Ok(())
    }

    fn cycle(&mut self) -> Result<(), String> {
        let mut rest = &self.shown[..];
        for t in &self.targets {
            let (now, later) = rest.split_at(rest.len().min(t.leds as usize));
            rest = later;
            self.frame(1 << t.port, t.sub.unwrap_or(0), now)?;
        }
        // from its end: with many targets a round takes longer than KEEP
        self.sent = Instant::now();
        Ok(())
    }
}

impl Driver for A1 {
    fn zones(&self) -> Vec<Zone> {
        let one = |t: &Target| match t.sub {
            Some(mask) => fixed(&format!("Port {}, Gen2 Subport {}", t.port + 1, 8 - mask.leading_zeros()), t.leds),
            None => Zone { name: format!("Port {} (Gen1)", t.port + 1), min: GEN1_MIN, max: TARGET_MAX, leds: t.leds },
        };
        self.targets.iter().map(one).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        if self.live {
            return Ok(());
        }
        let refused = || "the controller does not switch to realtime".to_string();
        if !self.realtime(true)? {
            return Err(refused());
        }
        self.live = true; // whatever fails now, it is to leave realtime again
        let black = |n| (0..n).try_for_each(|_| self.frame(0xff, 0xff, &[]));
        black(2)?;
        let second = Instant::now();
        if !self.realtime(true)? {
            return Err(refused());
        }
        black(5)?;
        std::thread::sleep(BEGIN.saturating_sub(second.elapsed()));
        Ok(())
    }

    /// The controller takes the number as two factors of its 60 lights.
    fn resize(&mut self, zone: usize, leds: u32) {
        let Some(t) = self.targets.get_mut(zone).filter(|t| t.sub.is_none()) else { return };
        let leds = leds.clamp(GEN1_MIN, TARGET_MAX);
        let a = TARGET_MAX.div_ceil(leds);
        let kept = t.kept == TARGET_MAX / a;
        t.leds = leds;
        let port = t.port;
        // the controller stores it: only what is new, and never in the middle of colours
        if kept || self.release().is_err() {
            return;
        }
        let data = [1 << port, a as u8, (TARGET_MAX / a) as u8];
        if let Ok(Some(_)) = self.command(0x06, 0x02, &data) {
            self.targets[zone].kept = TARGET_MAX / a;
        }
    }

    fn idle(&mut self) -> Result<(), String> {
        if self.live && !self.shown.is_empty() && self.sent.elapsed() >= KEEP { self.cycle() } else { Ok(()) }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.shown = colors.to_vec();
        self.cycle()
    }

    fn release(&mut self) -> Result<(), String> {
        self.shown.clear();
        if !self.live {
            return Ok(());
        }
        for _ in 0..2 {
            std::thread::sleep(QUIET);
            if self.realtime(false)? {
                self.live = false;
                return Ok(());
            }
        }
        Err("the controller does not leave realtime".into())
    }
}

impl Drop for A1 {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            coolermaster::{
                build,
                tests::{colors, driver, family, flat, sent},
            },
            tests::Fake,
        },
        *,
    };

    #[test]
    fn argb_controller() {
        let (w, mut d) = driver(0x1011, &[]);
        d.take_control().unwrap();
        assert_eq!(sent(&w), vec![[0, 0x80, 0x01, 0x01, 0x02]; 4]);
        d.resize(1, 48);
        d.resize(3, 2);
        assert_eq!(sent(&w), [[0, 0x80, 0x0d, 0x02, 2, 48, 1], [0, 0x80, 0x0d, 0x02, 8, 2, 1]]);
        assert_eq!(d.zones().iter().map(|z| z.leds).collect::<Vec<_>>(), [0, 48, 0, 2]);
        let c = colors(50);
        d.write(&c).unwrap();
        let s = sent(&w);
        assert_eq!(s.len(), 4);
        let b = flat(&c[..48]);
        assert_eq!(s[0], [&[0, 0, 0x07, 1, 48], &b[..60]].concat());
        assert_eq!(s[1], [&[0, 1], &b[60..123]].concat());
        assert_eq!(s[2], [&[0, 0x82], &b[123..]].concat());
        assert_eq!(s[3], [&[0, 0x80, 0x07, 3, 2], &flat(&c[48..])[..]].concat());
    }

    #[test]
    fn small_argb_controller() {
        let (w, mut d) = driver(0x1000, &[]);
        d.take_control().unwrap();
        assert_eq!(sent(&w), [vec![0, 0x80, 0x10, 0x01, 0, 0x02], vec![0, 0x80, 0x0b, 0x02, 0x01, 0xfe, 0, 0x10, 0xff, 0, 0, 0]]);
        d.resize(0, 10);
        d.resize(0, 48);
        assert_eq!(sent(&w), [[0, 0x80, 0x0d, 0x02, 1, 5, 10], [0, 0x80, 0x0d, 0x02, 1, 1, 48]]);
        let c = colors(48);
        d.write(&c).unwrap();
        let (s, b) = (sent(&w), flat(&c));
        assert_eq!(s, [[&[0, 0, 0x10, 0x02, 0xff, 48], &b[..59]].concat(), [&[0, 1], &b[59..122]].concat(), [&[0, 0x82], &b[122..]].concat()]);
    }

    fn target(s: &[Vec<u8>], port: u8, sub: u8, c: &[Rgb]) {
        assert_eq!(s.len(), 3);
        assert!(s[0][..6] == [0, 0, 0x09, port, sub, 0x3c] && s[1][..3] == [0, 1, 0x09] && s[2][..3] == [0, 0x82, 0x09]);
        let mut want = flat(c);
        want.resize(180, 0);
        assert_eq!([&s[0][6..], &s[1][3..], &s[2][3..]].concat(), want);
    }

    /// Port 1 of the first generation, port 2 with two devices of the second, port 3 of the second and empty.
    #[test]
    fn gen2_controller() {
        let on: (&[u8], &[u8]) = (&[0, 0x80, 0x01, 0x02, 1], &[0, 0x80, 0x01, 0x03, 1]);
        let replies: &[(&[u8], &[u8])] = &[
            (&[0, 0x80, 0x0b, 0x01, 1], &[0, 0x80, 0x0b, 0x03, 1, 1]),
            (&[0, 0x80, 0x06, 0x01, 1], &[0, 0x80, 0x06, 0x03, 1, 3, 20]),
            (&[0, 0x80, 0x0b, 0x01, 2], &[0, 0x80, 0x0b, 0x03, 2, 0]),
            (&[0, 0x80, 0x07, 0x01, 2], &[0, 0x80, 0x07, 0x03, 2, 2, 1, 8, 4, 16]),
            (&[0, 0x80, 0x0b, 0x01, 4], &[0, 0x80, 0x0b, 0x03, 4, 0]),
            (&[0, 0x80, 0x06, 0x02], &[0, 0x80, 0x06, 0x03, 1, 2, 30]),
            on,
            on,
            on,
            on,
            (&[0, 0x80, 0x01, 0x02, 0], &[0, 0x80, 0x01, 0x03, 0]),
        ];
        let (w, mut d) = driver(0x0173, replies);
        assert!(sent(&w).iter().all(|r| r[3] == 0x01), "opening only asks");
        let z: Vec<_> = d.zones().into_iter().map(|z| (z.name, z.min, z.max, z.leds)).collect();
        assert_eq!(z, [("Port 1 (Gen1)".into(), 6, 60, 20), ("Port 2, Gen2 Subport 1".into(), 8, 8, 8), ("Port 2, Gen2 Subport 3".into(), 16, 16, 16)]);
        d.resize(0, 25); // kept as 3 times 20 already
        assert!(sent(&w).is_empty() && d.zones()[0].leds == 25);
        d.resize(0, 30);
        assert_eq!(sent(&w), [[0, 0x80, 0x06, 0x02, 1, 2, 30]]);
        d.resize(0, 25);
        assert_eq!(sent(&w), [[0, 0x80, 0x06, 0x02, 1, 3, 20]]);

        let t = Instant::now();
        d.take_control().unwrap();
        assert!(t.elapsed() >= BEGIN);
        let s = sent(&w);
        assert_eq!(s.len(), 2 + 7 * 3);
        assert!(s[0] == [0, 0x80, 0x01, 0x02, 1] && s[7] == s[0]);
        s[1..7].chunks(3).chain(s[8..].chunks(3)).for_each(|f| target(f, 0xff, 0xff, &[]));

        let c = colors(25 + 8 + 16);
        d.write(&c).unwrap();
        let s = sent(&w);
        target(&s[..3], 1, 0, &c[..25]);
        target(&s[3..6], 2, 1, &c[25..33]);
        target(&s[6..], 2, 4, &c[33..]);
        // fed with the same frame when nothing new comes
        std::thread::sleep(KEEP);
        d.idle().unwrap();
        assert_eq!(sent(&w), s);
        d.idle().unwrap();
        assert!(sent(&w).is_empty());
        d.release().unwrap();
        assert_eq!(sent(&w), [[0, 0x80, 0x01, 0x02, 0]]);
        d.idle().unwrap();
        assert!(sent(&w).is_empty());
    }

    #[test]
    fn gen2_controller_refuses() {
        let w = Fake::default();
        assert!(build(Box::new(w.clone()), family(0x01cb)).is_err());
        assert_eq!(sent(&w), [[0, 0x80, 0x0b, 0x01, 1]], "the Mini has one port");
    }
}
