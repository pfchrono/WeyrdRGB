//! Corsair keyboards, mice, mats, headsets and strip controllers on a cable. Protocols after OpenRGB's
//! CorsairLightingNodeController, CorsairPeripheralController, CorsairPeripheralV2Controller and
//! CorsairVoidController by Adam Honse, Chris M, Derek Ross and others (GPL-2.0-or-later).
//!
//! Not here: what stands behind a Slipstream receiver, and the coolers and hubs whose lights come only
//! together with their fans and pumps. The Commander Pro is here for its lights, its fans are left alone.

use std::time::{Duration, Instant};

use super::{ANY, Driver, HEADSET, HidIface, LEDSTRIP, Link, Model, Rgb, Zone, corsair_models, fixed, model, put, turn::Turn};

/// The keys as (number for the device, column on the keyboard).
pub type Keys = &'static [(u8, u8)];

#[derive(Clone, Copy)]
pub enum Family {
    /// two headers for strips and fans
    Node,
    Void,
    /// first generation: three zones, all keys, or a row of lights
    K55,
    Keys(Layout, Keys),
    Mouse,
    Mat,
    Stand,
    K55Xt(Keys),
    /// second generation
    V2 { how: How, reg: u8, size: u16, leds: Leds },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Layout {
    Normal,
    K68,
    K70Lux,
    K70Mk2,
    K95,
    K95Platinum,
}

/// How a device of the second generation takes a frame.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    /// all reds, all greens, all blues
    Blocks,
    /// red, green, blue of each light
    Triplets,
    /// the device says which
    Ask,
}

#[derive(Clone, Copy)]
pub enum Leds {
    Row(u8),
    Keys(Keys),
}

pub struct Spec {
    pub model: Model,
    family: Family,
}

/// An interface has several collections: only one that takes reports of this length is right.
const fn length(f: Family) -> u16 {
    match f {
        Void => 20,
        V2 { size, .. } => size,
        _ => 65,
    }
}

const fn at(pid: u16, kind: u32, name: &'static str, mi: Option<i32>, usage: Option<(u16, u16)>, family: Family) -> Spec {
    Spec { model: Model { mi, usage, out: length(family), ..model(0x1b1c, pid, kind, name, open) }, family }
}

/// A line of the generated list: any usage on the page.
pub const fn spec(pid: u16, kind: u32, name: &'static str, mi: Option<i32>, page: u16, family: Family) -> Spec {
    at(pid, kind, name, mi, Some((page, ANY)), family)
}

use Family::*;

#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
    at(0x0c1a, LEDSTRIP, "Corsair Lighting Node Core", None, None, Node),
    at(0x0c0b, LEDSTRIP, "Corsair Lighting Node Pro", None, None, Node),
    at(0x0c10, LEDSTRIP, "Corsair Commander Pro", None, None, Node),
    at(0x0c1e, LEDSTRIP, "Corsair LS100 Lighting Kit", None, None, Node),
    at(0x1d00, LEDSTRIP, "Corsair 1000D Obsidian", None, None, Node),
    at(0x1d04, LEDSTRIP, "Corsair SPEC OMEGA RGB", None, None, Node),
    at(0x0c23, LEDSTRIP, "Corsair LT100", None, None, Node),
    at(0x0a14, HEADSET, "Corsair Void Pro Wireless", None, Some((0xffc5, 1)), Void),
    at(0x0a1a, HEADSET, "Corsair Void Pro Wireless", None, Some((0xffc5, 1)), Void),
    at(0x0a17, HEADSET, "Corsair Void Pro USB", None, Some((0xffc5, 1)), Void),
    at(0x0a1d, HEADSET, "Corsair Void Pro USB", None, Some((0xffc5, 1)), Void),
];

pub fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let family = SPECS.iter().chain(corsair_models::SPECS).find(|s| s.model.pid == h.pid).ok_or("not in the list")?.family;
    Ok(match family {
        Node => Box::new(Strips { w, headers: [0; 2], sent: None, wait: ACK }),
        V2 { how, reg, size, leds } => {
            // this one is only talked at
            let mute = h.pid == 0x1b6e;
            let endpoint = if mute { Some(FIRST) } else { (how == How::Triplets).then_some(SECOND) };
            Box::new(Second { w, command: if mute { 0x80 } else { 0x08 }, mute, blocks: how == How::Blocks, endpoint, reg, size: size.into(), leds, wait: ANSWER, begun: false })
        }
        _ => Box::new(First { w, family, begun: false, host: None }),
    })
}

/// The places of the lights in a frame.
fn spots(leds: Leds) -> Vec<usize> {
    match leds {
        Leds::Row(n) => (0..n.into()).collect(),
        Leds::Keys(k) => k.iter().map(|(at, _)| usize::from(*at)).collect(),
    }
}

fn cols(leds: Leds) -> Vec<u8> {
    match leds {
        Leds::Row(_) => Vec::new(),
        Leds::Keys(k) => k.iter().map(|(_, col)| *col).collect(),
    }
}

/// All reds, all greens, all blues of `n` places each.
fn banks(n: usize, spots: &[usize], colors: &[Rgb]) -> Vec<u8> {
    let mut b = vec![0u8; 3 * n];
    for (at, c) in spots.iter().zip(colors) {
        for (i, v) in c.iter().enumerate() {
            b[i * n + at] = *v;
        }
    }
    b
}

const HEADER_MAX: u32 = 204;
/// Milliseconds for an answer; a silent one is not waited for again.
const ACK: u32 = 15;
/// After 20 seconds of silence these go back to their own rainbow.
const KEEP_ALIVE: Duration = Duration::from_secs(5);

/// Lighting Node and its relatives.
struct Strips {
    w: Link,
    headers: [u32; 2],
    /// the last frame or sign of life; None — the lights are not ours
    sent: Option<Instant>,
    wait: u32,
}

impl Strips {
    /// Corsair's program and others that know its mutex take turns on these.
    fn send(&mut self, r: &[u8]) -> Result<(), String> {
        let _turn = Turn::corsair();
        self.w.write(r)?;
        self.wait = if self.w.read(self.wait).is_some() { ACK } else { 1 };
        Ok(())
    }

    fn commit(&mut self) -> Result<(), String> {
        self.sent = Some(Instant::now());
        self.send(&[0, 0x33, 0xff])
    }
}

impl Driver for Strips {
    fn zones(&self) -> Vec<Zone> {
        (1..).zip(self.headers).map(|(i, leds)| Zone { name: format!("Corsair RGB Header {i}"), min: 0, max: HEADER_MAX, leds }).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resize(&mut self, zone: usize, leds: u32) {
        if let Some(n) = self.headers.get_mut(zone) {
            *n = leds.min(HEADER_MAX);
        }
    }

    fn idle(&mut self) -> Result<(), String> {
        if self.sent.is_some_and(|t| t.elapsed() >= KEEP_ALIVE) { self.commit() } else { Ok(()) }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut rest = colors;
        for (channel, n) in (0u8..).zip(self.headers) {
            let (now, later) = rest.split_at(rest.len().min(n as usize));
            rest = later;
            if now.is_empty() {
                continue;
            }
            self.send(&[0, 0x38, channel, 2])?; // software sets the colours
            for (i, part) in now.chunks(50).enumerate() {
                for c in 0..3u8 {
                    let mut r = vec![0, 0x32, channel, i as u8 * 50, part.len() as u8, c];
                    r.extend(part.iter().map(|rgb| rgb[usize::from(c)]));
                    self.send(&r)?;
                }
            }
            self.commit()?;
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        self.sent = None;
        Ok(())
    }
}

/// Keyboards, mice and mats of the first generation, the K55 PRO XT and the Void headsets.
struct First {
    w: Link,
    family: Family,
    begun: bool,
    /// when the headset was last told whose the lights are
    host: Option<Instant>,
}

/// Key numbers that do not exist, for `key_map`.
const GAPS_ANSI: &[u8] = &[0x31, 0x3f, 0x41, 0x42, 0x51, 0x53, 0x55, 0x6f, 0x7e, 0x7f, 0x80, 0x81];
const GAPS_ISO: &[u8] = &[0x3f, 0x41, 0x42, 0x50, 0x53, 0x55, 0x6f, 0x78, 0x7e, 0x7f, 0x80, 0x81];
const GAPS_ISO_MK2: &[u8] = &[0x3f, 0x41, 0x42, 0x50, 0x53, 0x55, 0x6f, 0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7d, 0x7e, 0x7f, 0x80, 0x81];
const VOID_OURS: Duration = Duration::from_secs(1);
/// the ST100's logo is in the middle of its strip
const STAND: [usize; 9] = [0, 1, 2, 3, 5, 6, 7, 8, 4];
const XT_PLACES: usize = 137;

/// Puts 120 keys under software's control.
fn key_map(gaps: &[u8]) -> Vec<Vec<u8>> {
    let ids: Vec<u8> = (0..=0xffu8).filter(|i| !gaps.contains(i)).take(120).collect();
    ids.chunks(30).map(|c| [vec![0, 0x07, 0x40, 0x1e, 0], c.iter().flat_map(|i| [*i, 0xc0]).collect()].concat()).collect()
}

impl First {
    /// These keyboards need the map of their keys, and it depends on the country.
    fn needs_map(&self) -> bool {
        matches!(self.family, K55 | Keys(Layout::K95Platinum | Layout::K70Mk2 | Layout::K68, _))
    }

    /// Whether the keyboard has the European shape. After a cold start it may be silent for some seconds:
    /// that is an error, and it is tried again later.
    fn is_iso(&self) -> Result<bool, String> {
        while self.w.read(1).is_some() {}
        let ask = [0, 0x0e, 0x01];
        let known = |r: &Vec<u8>| r.len() > 0x18 && matches!(r[0x15], 0xc0..=0xc2);
        for _ in 0..2 {
            self.w.write(&ask)?;
            // some answer with a feature report only
            let r = self.w.read(300).filter(known).or_else(|| self.w.feature(&ask).ok().and_then(|_| self.w.get_feature()).filter(known));
            if let Some(r) = r {
                return Ok(r[0x18] == 1);
            }
        }
        Err("the keyboard does not say which one it is".into())
    }

    fn keys(&self, keys: Keys, colors: &[Rgb], last: usize) -> Result<(), String> {
        const PLACES: usize = 168;
        let all = banks(PLACES, &spots(Leds::Keys(keys)), colors);
        for (channel, bank) in (1u8..).zip(all.chunks(PLACES)) {
            for (n, part) in (1u8..).zip([&bank[..60], &bank[60..120], &bank[120..120 + last]]) {
                self.w.write(&[&[0, 0x7f, n, part.len() as u8, 0], part].concat())?;
            }
            self.w.write(&[0, 0x07, 0x28, channel, 3, if channel == 3 { 2 } else { 1 }])?;
        }
        Ok(())
    }

    fn row(&self, colors: &[Rgb]) -> Result<(), String> {
        let mut r = vec![0u8; 5 + 3 * colors.len()];
        r[..4].copy_from_slice(&[0, 0x07, 0x22, colors.len() as u8]);
        put(&mut r[5..], colors);
        self.w.write(&r)
    }

    fn k55_xt(&self, keys: Keys, colors: &[Rgb]) -> Result<(), String> {
        let all = banks(XT_PLACES, &spots(Leds::Keys(keys)), colors);
        let (head, rest) = all.split_at(53);
        let [low, high] = (all.len() as u16).to_le_bytes();
        self.w.write(&[&[0, 0x08, 0x06, 0, low, high, 0, 0, 0, 0, 0, 0], head].concat())?;
        rest.chunks(61).try_for_each(|c| self.w.write(&[&[0, 0x08, 0x07, 0], c].concat()))
    }

    fn void(&mut self, colors: &[Rgb]) -> Result<(), String> {
        // again and again: the headset may have been off and on
        if self.host.is_none_or(|t| t.elapsed() >= VOID_OURS) {
            self.w.write(&[0xc8, 1, 0])?;
            self.host = Some(Instant::now());
        }
        let mut r = vec![0u8; 20];
        (r[0], r[1]) = (0xcb, 6);
        for (b, (register, v)) in r[2..].chunks_exact_mut(2).zip([0x1c, 0x16, 0x17, 0x1d, 0x18, 0x19].iter().zip(colors.iter().flatten())) {
            b.copy_from_slice(&[*register, *v]);
        }
        self.w.write(&r)
    }
}

impl Driver for First {
    fn zones(&self) -> Vec<Zone> {
        vec![match self.family {
            Keys(_, k) | K55Xt(k) => fixed("Keyboard", k.len() as u32),
            K55 => fixed("Keyboard", 3),
            Void => fixed("Ear Cups", 2),
            Stand => fixed("Headset Stand", 9),
            _ => fixed("LEDs", 15),
        }]
    }

    fn columns(&self) -> Vec<u8> {
        if let Keys(_, k) | K55Xt(k) = self.family { cols(Leds::Keys(k)) } else { Vec::new() }
    }

    fn take_control(&mut self) -> Result<(), String> {
        let device = match self.family {
            Void => return Ok(()), // with the first colour
            K55Xt(_) => {
                self.begun = true;
                self.w.write(&[0, 0x08, 0x01, 0x03, 0, 0x02])?;
                self.w.write(&[0, 0x08, 0x02, 0x5f])?;
                return self.w.write(&[0, 0x08, 0x0d, 0, 0x01]);
            }
            Mouse => 1,
            Mat => 4,
            _ => 3,
        };
        let map = if self.needs_map() {
            let gaps = match (self.is_iso()?, self.family) {
                (false, _) => GAPS_ANSI,
                (true, Keys(Layout::K70Mk2, _)) => GAPS_ISO_MK2,
                (true, _) => GAPS_ISO,
            };
            [vec![vec![0, 0x07, 0x05, 0x08, 0, 0x01]], key_map(gaps)].concat()
        } else {
            Vec::new()
        };
        self.begun = true;
        if !matches!(self.family, Keys(..)) || self.needs_map() {
            self.w.write(&[0, 0x07, 0x04, 0x02])?;
        }
        self.w.write(&[0, 0x07, 0x05, 0x02, 0, device])?;
        map.iter().try_for_each(|r| self.w.write(r))
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let colors = &colors[..colors.len().min(self.zones()[0].leds as usize)];
        match self.family {
            Keys(layout, k) => self.keys(k, colors, if matches!(layout, Layout::K95 | Layout::K95Platinum) { 48 } else { 24 }),
            K55Xt(k) => self.k55_xt(k, colors),
            K55 => {
                let mut r = vec![0u8; 14];
                r[..3].copy_from_slice(&[0, 0x07, 0x25]);
                put(&mut r[5..], colors);
                self.w.write(&r)
            }
            Mouse => {
                let mut r = vec![0, 0x07, 0x22, colors.len() as u8, 0];
                r.extend((0u8..).zip(colors).flat_map(|(i, c)| [i, c[0], c[1], c[2]]));
                self.w.write(&r)
            }
            Stand => {
                let mut out = vec![[0; 3]; STAND.len()];
                for (at, c) in STAND.iter().zip(colors) {
                    out[*at] = *c;
                }
                self.row(&out)
            }
            Void => self.void(colors),
            _ => self.row(colors),
        }
    }

    /// The device's own effects again.
    fn release(&mut self) -> Result<(), String> {
        if self.host.take().is_some() {
            return self.w.write(&[0xc8, 0, 0]);
        }
        if !std::mem::take(&mut self.begun) {
            return Ok(());
        }
        self.w.write(if matches!(self.family, K55Xt(_)) { &[0, 0x08, 0x01, 0x03, 0, 0x01] } else { &[0, 0x07, 0x04, 0x01] })
    }
}

impl Drop for First {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// The two places a frame of the second generation can go to.
const FIRST: u8 = 0x01;
const SECOND: u8 = 0x22;
/// Milliseconds for an answer, and for the next one after there was none: all lights share one thread.
const ANSWER: u32 = 50;
const SILENT: u32 = 5;
const PACE: Duration = Duration::from_millis(2);

struct Second {
    w: Link,
    command: u8,
    /// never answers
    mute: bool,
    /// all reds first whatever the endpoint is
    blocks: bool,
    /// None — not asked yet
    endpoint: Option<u8>,
    reg: u8,
    size: usize,
    leds: Leds,
    wait: u32,
    begun: bool,
}

impl Second {
    fn read(&mut self) -> Option<Vec<u8>> {
        if self.mute {
            return None;
        }
        let r = self.w.read(self.wait);
        self.wait = if r.is_some() { ANSWER } else { SILENT };
        r
    }

    fn send(&mut self, body: &[u8]) -> Result<Option<Vec<u8>>, String> {
        self.w.write(&[&[0, self.command], body].concat())?;
        Ok(self.read())
    }

    fn begin(&mut self, transaction: u8, endpoint: u8) -> Result<Option<Vec<u8>>, String> {
        self.send(&[0x0d, transaction, endpoint])
    }

    fn end(&mut self) -> Result<(), String> {
        self.send(&[0x05, 0x01, 0]).map(|_| ())
    }

    /// The second endpoint, or the first where the device refuses it or says nothing.
    fn ask_endpoint(&mut self) -> Result<u8, String> {
        while self.w.read(1).is_some() {}
        self.wait = ANSWER;
        let ok = self.begin(0, SECOND)?.is_some_and(|r| r.get(3) == Some(&0));
        let endpoint = if ok { SECOND } else { FIRST };
        if !ok {
            self.begin(0, FIRST)?;
        }
        self.end()?;
        Ok(endpoint)
    }

    fn frame(&self, colors: &[Rgb]) -> Vec<u8> {
        let spots = spots(self.leds);
        let n = spots.iter().max().map_or(0, |m| m + 1);
        if self.blocks || self.endpoint == Some(FIRST) {
            return banks(n, &spots, colors);
        }
        let mut b = vec![0u8; 2 + 3 * n];
        b[0] = 0x12;
        for (at, c) in spots.iter().zip(colors) {
            b[2 + 3 * at..][..3].copy_from_slice(c);
        }
        b
    }
}

impl Driver for Second {
    fn zones(&self) -> Vec<Zone> {
        vec![match self.leds {
            Leds::Row(n) => fixed("LEDs", n.into()),
            Leds::Keys(k) => fixed("Keyboard", k.len() as u32),
        }]
    }

    fn columns(&self) -> Vec<u8> {
        cols(self.leds)
    }

    fn take_control(&mut self) -> Result<(), String> {
        if self.endpoint.is_none() {
            self.endpoint = Some(self.ask_endpoint()?);
        }
        self.begun = true;
        self.send(&[0x01, 0x03, 0, 0x02])?;
        self.send(&[0x02, self.reg]).map(|_| ())
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let data = self.frame(colors);
        let (head, rest) = data.split_at(data.len().min(self.size - 8));
        let [low, high] = (data.len() as u16).to_le_bytes();
        self.begin(1, self.endpoint.unwrap_or(FIRST))?;
        self.w.write(&[&[0, self.command, 0x06, 0x01, low, high, 0, 0], head].concat())?;
        // some lose what comes too soon after this one
        if !self.mute && self.w.read(3).is_none() {
            std::thread::sleep(PACE);
        }
        for part in rest.chunks(self.size - 4) {
            self.w.write(&[&[0, self.command, 0x07, 0x01], part].concat())?;
            std::thread::sleep(PACE);
        }
        self.end()
    }

    /// Without this some keyboards' own keys and knobs stay dead.
    fn release(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.begun) {
            return Ok(());
        }
        self.send(&[0x01, 0x03, 0, 0x01]).map(|_| ())
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    fn device(pid: u16) -> (Fake, Box<dyn Driver>) {
        let w = Fake::default();
        // what a keyboard of the first generation says about itself
        let mut r = vec![0u8; 65];
        r[0x15] = 0xc0;
        w.0.borrow_mut().replies.push((vec![0, 0x0e, 0x01], r));
        let d = open(Box::new(w.clone()), &HidIface { pid, ..Default::default() }).unwrap();
        (w, d)
    }

    fn colors(n: usize) -> Vec<Rgb> {
        (0..n).map(|i| [1, 2, 3].map(|c: u8| c.wrapping_add((i as u8).wrapping_mul(3)))).collect()
    }

    fn leds(d: &dyn Driver) -> usize {
        d.zones().iter().map(|z| z.leds as usize).sum()
    }

    /// The reports of taking over and those of one frame.
    fn sent(pid: u16) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (w, mut d) = device(pid);
        d.take_control().unwrap();
        let start = std::mem::take(&mut w.0.borrow_mut().sent);
        d.write(&colors(leds(d.as_ref()))).unwrap();
        let frame = w.0.borrow().sent.clone();
        (start, frame)
    }

    #[test]
    fn every_model_can_be_driven() {
        for s in SPECS.iter().chain(corsair_models::SPECS) {
            let (w, mut d) = device(s.model.pid);
            d.resize(0, 204);
            let n = leds(d.as_ref());
            assert!(n > 0, "{}", s.model.name);
            d.take_control().unwrap();
            d.write(&colors(n)).unwrap();
            d.release().unwrap();
            let c = d.columns();
            assert!(c.is_empty() || c.len() == n && c.iter().all(|c| *c < 26), "{}", s.model.name);
            let most = w.0.borrow().sent.iter().map(Vec::len).max().unwrap();
            assert!(most <= usize::from(s.model.out), "{}: {most}", s.model.name);
        }
    }

    #[test]
    fn strips() {
        let (w, mut d) = device(0x0c0b);
        d.resize(1, 999);
        assert_eq!(d.zones()[1].leds, 204);
        d.resize(1, 51);
        d.write(&colors(51)).unwrap();
        let s = w.0.borrow().sent.clone();
        let heads: Vec<&[u8]> = s.iter().map(|r| &r[..r.len().min(7)]).collect();
        assert_eq!(heads[0], [0, 0x38, 1, 2]);
        assert_eq!(heads[1..4], [[0, 0x32, 1, 0, 50, 0, 1], [0, 0x32, 1, 0, 50, 1, 2], [0, 0x32, 1, 0, 50, 2, 3]]);
        assert_eq!(heads[4..7], [[0, 0x32, 1, 50, 1, 0, 151], [0, 0x32, 1, 50, 1, 1, 152], [0, 0x32, 1, 50, 1, 2, 153]]);
        assert_eq!((heads[7], heads.len(), s[1].len()), (&[0, 0x33, 0xff][..], 8, 56));
    }

    #[test]
    fn strips_are_kept_alive_only_while_ours() {
        let w = Fake::default();
        let mut d = Strips { w: Box::new(w.clone()), headers: [1, 0], sent: None, wait: ACK };
        let count = || w.0.borrow().sent.len();
        d.idle().unwrap();
        assert_eq!(count(), 0);
        d.write(&[[1, 2, 3]]).unwrap();
        d.idle().unwrap();
        assert_eq!(count(), 5);
        d.sent = Instant::now().checked_sub(KEEP_ALIVE);
        d.idle().unwrap();
        assert_eq!((count(), w.0.borrow().sent[5].clone()), (6, vec![0, 0x33, 0xff]));
        d.release().unwrap();
        d.idle().unwrap();
        assert_eq!(count(), 6);
    }

    #[test]
    fn headset() {
        let (w, mut d) = device(0x0a14);
        d.take_control().unwrap();
        d.release().unwrap();
        assert!(w.0.borrow().sent.is_empty()); // nothing was taken
        d.write(&colors(2)).unwrap();
        d.write(&colors(2)).unwrap();
        drop(d);
        let s = w.0.borrow().sent.clone();
        assert_eq!(s[0], [0xc8, 1, 0]);
        assert_eq!(s[1], [0xcb, 6, 0x1c, 1, 0x16, 2, 0x17, 3, 0x1d, 4, 0x18, 5, 0x19, 6, 0, 0, 0, 0, 0, 0]);
        assert_eq!((s.len(), &s[3]), (4, &vec![0xc8, 0, 0]));
    }

    #[test]
    fn first_generation_keys() {
        let (start, s) = sent(0x1b17);
        assert_eq!(start, [[0, 7, 5, 2, 0, 3]]); // no map, no question
        let heads: Vec<&[u8]> = s.iter().map(|r| &r[..5]).collect();
        assert_eq!(heads[..4], [[0, 0x7f, 1, 60, 0], [0, 0x7f, 2, 60, 0], [0, 0x7f, 3, 24, 0], [0, 7, 0x28, 1, 3]]);
        assert_eq!((s.len(), s[3][5], s[7][5], s[11][5]), (12, 1, 1, 2));
        // the first key has number 0, the second 1
        assert_eq!((&s[0][5..7], &s[4][5..7], &s[8][5..7]), (&[1, 4][..], &[2, 5][..], &[3, 6][..]));
        assert_eq!(sent(0x1b2d).1[2][3], 48);
    }

    #[test]
    fn the_key_map_depends_on_the_country() {
        let ansi = sent(0x1b49).0;
        assert_eq!(ansi[1..4], [vec![0, 7, 4, 2], vec![0, 7, 5, 2, 0, 3], vec![0, 7, 5, 8, 0, 1]]);
        assert_eq!((ansi.len(), &ansi[4][..9]), (8, &[0, 7, 0x40, 0x1e, 0, 0, 0xc0, 1, 0xc0][..]));
        let ids = |m: &[Vec<u8>]| m.iter().flat_map(|r| r[5..].iter().step_by(2).copied().collect::<Vec<_>>()).collect::<Vec<u8>>();
        let (a, i) = (ids(&ansi[4..]), ids(&key_map(GAPS_ISO_MK2)));
        assert_eq!((a.len(), a[0x31], a[119], i[0x31], i[119]), (120, 0x32, 0x83, 0x31, 0x88));

        let (w, mut d) = device(0x1b49);
        w.0.borrow_mut().replies.clear();
        assert!(d.take_control().is_err());
        drop(d);
        assert!(w.0.borrow().sent.iter().all(|r| r[1] == 0x0e)); // nothing was changed

        let (w, mut d) = device(0x1b49);
        w.0.borrow_mut().replies.clear();
        let mut r = vec![0u8; 65];
        (r[0x15], r[0x18]) = (0xc0, 1);
        w.0.borrow_mut().feature = Some(r);
        d.take_control().unwrap();
        assert_eq!(ids(&w.0.borrow().sent[5..]), i);
    }

    #[test]
    fn first_generation_rows() {
        let (start, s) = sent(0x1b34);
        assert_eq!(start, [vec![0, 7, 4, 2], vec![0, 7, 5, 2, 0, 1]]);
        assert_eq!((s[0].len(), &s[0][..13]), (65, &[0, 7, 0x22, 15, 0, 0, 1, 2, 3, 1, 4, 5, 6][..]));
        assert_eq!(sent(0x1b3b).1[0][..11], [0, 7, 0x22, 15, 0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(sent(0x1b3b).0[1][5], 4);
        assert_eq!(sent(0x0a34).1[0][17..20], [25, 26, 27]); // the last light is in the middle
        assert_eq!(sent(0x1b3d).1, [[0, 7, 0x25, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9]]);
    }

    #[test]
    fn k55_pro_xt() {
        let (start, s) = sent(0x1ba1);
        assert_eq!(start, [vec![0, 8, 1, 3, 0, 2], vec![0, 8, 2, 0x5f], vec![0, 8, 0x0d, 0, 1]]);
        assert_eq!((s.len(), s[0].len(), &s[0][..6], &s[1][..4], s[1].len()), (7, 65, &[0, 8, 6, 0, 0x9b, 1][..], &[0, 8, 7, 0][..], 65));
        let all = [&s[0][12..], &s[1..].iter().flat_map(|r| r[4..].to_vec()).collect::<Vec<_>>()[..]].concat();
        let Some(K55Xt(keys)) = corsair_models::SPECS.iter().find(|s| s.model.pid == 0x1ba1).map(|s| s.family) else { panic!() };
        let at = usize::from(keys[1].0);
        assert_eq!((all.len(), all[at], all[137 + at], all[274 + at]), (411, 4, 5, 6));
    }

    #[test]
    fn second_generation_asks_for_its_endpoint() {
        let start = |reply: Option<u8>| {
            let (w, mut d) = device(0x1b93);
            if let Some(code) = reply {
                w.0.borrow_mut().replies.push((vec![0, 8, 0x0d, 0, 0x22], vec![0, 8, 0x0d, code, 0]));
            }
            d.take_control().unwrap();
            d.write(&colors(2)).unwrap();
            drop(d);
            w.0.borrow().sent.clone()
        };
        let mode: [&[u8]; 2] = [&[0, 8, 1, 3, 0, 2], &[0, 8, 2, 0x5f]];
        let ok = start(Some(0));
        assert_eq!(ok[..2], [vec![0, 8, 0x0d, 0, 0x22], vec![0, 8, 5, 1, 0]]);
        assert_eq!(ok[2..4], mode);
        assert_eq!(ok[4], [0, 8, 0x0d, 1, 0x22]);
        assert_eq!(ok[5], [0, 8, 6, 1, 8, 0, 0, 0, 0x12, 0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(ok[6..], [vec![0, 8, 5, 1, 0], vec![0, 8, 1, 3, 0, 1]]);
        for refused in [start(Some(3)), start(None)] {
            assert_eq!(refused[..3], [vec![0, 8, 0x0d, 0, 0x22], vec![0, 8, 0x0d, 0, 1], vec![0, 8, 5, 1, 0]]);
            assert_eq!(refused[5], [0, 8, 0x0d, 1, 1]);
            assert_eq!(refused[6], [0, 8, 6, 1, 6, 0, 0, 0, 1, 4, 2, 5, 3, 6]);
        }
    }

    #[test]
    fn long_frames_are_split() {
        // K100: 193 places, always the second endpoint
        let (start, s) = sent(0x1bc5);
        assert_eq!((start.len(), &s[0][..]), (2, &[0, 8, 0x0d, 1, 0x22][..]));
        assert_eq!((&s[1][2..10], s[1].len()), (&[6, 1, 0x45, 2, 0, 0, 0x12, 0][..], 65));
        let all = [&s[1][8..], &s[2..s.len() - 1].iter().flat_map(|r| r[4..].to_vec()).collect::<Vec<_>>()[..]].concat();
        assert_eq!((s[2][..4].to_vec(), all.len()), (vec![0, 8, 7, 1], 2 + 3 * 193));
        assert_eq!(all[2 + 3 * 41..][..3], [1, 2, 3]); // Esc is the first key
        // the K57 on its cable has a command of its own and is not asked
        let (start, s) = sent(0x1b6e);
        assert_eq!((&start[0][..], &s[0][..]), (&[0, 0x80, 1, 3, 0, 2][..], &[0, 0x80, 0x0d, 1, 1][..]));
        assert_eq!(sent(0x1b7c).1.len(), 3); // one long report
    }
}
