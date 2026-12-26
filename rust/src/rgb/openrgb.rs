//! Client of the OpenRGB SDK server (binary packets over TCP on this PC). It speaks protocol 3 of the
//! SDK, which every OpenRGB since 0.7 accepts. It serves the devices we have no driver for yet: see lights.rs.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError},
    time::{Duration, Instant},
};

use super::{Backend, Device, Poll, Rgb, Zone};

const ADDR: ([u8; 4], u16) = ([127, 0, 0, 1], 6742);
const PROTOCOL: u32 = 3;
/// A device description is a few KB; anything far larger is not one.
const MAX_PACKET: usize = 4 << 20;
const MAX_DEVICES: u32 = 256;
const TIMEOUT: Duration = Duration::from_secs(5);

const COUNT: u32 = 0;
const DATA: u32 = 1;
const VERSION: u32 = 40;
const CLIENT_NAME: u32 = 50;
const LIST_UPDATED: u32 = 100;
const RESIZE_ZONE: u32 = 1000;
const UPDATE_LEDS: u32 = 1050;
const CUSTOM_MODE: u32 = 1100;

struct Packet {
    dev: u32,
    id: u32,
    body: Vec<u8>,
}

pub struct OpenRgb {
    s: TcpStream,
    rx: Receiver<Packet>,
    /// the server reported another device list while an answer was waited for
    stale: bool,
}

impl OpenRgb {
    pub fn connect() -> Result<Self, String> {
        let e = |e: std::io::Error| e.to_string();
        let s = TcpStream::connect_timeout(&SocketAddr::from(ADDR), Duration::from_millis(700)).map_err(e)?;
        s.set_nodelay(true).map_err(e)?;
        s.set_write_timeout(Some(TIMEOUT)).map_err(e)?;
        let mut r = s.try_clone().map_err(e)?;
        let (tx, rx) = mpsc::sync_channel(64); // bounded: whatever answers on the port cannot fill the memory
        // ends when the connection closes (Drop shuts it down) or a packet makes no sense
        std::thread::Builder::new()
            .name("openrgb".into())
            .spawn(move || {
                while let Some(p) = read_packet(&mut r) {
                    if tx.send(p).is_err() {
                        return;
                    }
                }
            })
            .map_err(e)?;
        let mut c = OpenRgb { s, rx, stale: false };
        c.send(0, VERSION, &PROTOCOL.to_le_bytes())?;
        let server = c.wait(0, VERSION)?;
        let server = Reader::new(&server).u32().ok_or("bad protocol version")?;
        if server < PROTOCOL {
            return Err(format!("OpenRGB is too old (protocol {server})"));
        }
        c.send(0, CLIENT_NAME, b"WeyrdRGB\0")?;
        Ok(c)
    }

    fn send(&mut self, dev: u32, id: u32, body: &[u8]) -> Result<(), String> {
        self.s.write_all(&packet(dev, id, body)).map_err(|e| e.to_string())
    }

    fn wait(&mut self, dev: u32, id: u32) -> Result<Vec<u8>, String> {
        let end = Instant::now() + TIMEOUT;
        while Instant::now() < end {
            match self.rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(p) if p.id == id && p.dev == dev => return Ok(p.body),
                Ok(p) => self.stale |= p.id == LIST_UPDATED,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Err("OpenRGB closed the connection".into()),
            }
        }
        Err("OpenRGB does not answer".into())
    }
}

impl Drop for OpenRgb {
    fn drop(&mut self) {
        let _ = self.s.shutdown(std::net::Shutdown::Both); // the reader thread ends too
    }
}

impl Backend for OpenRgb {
    fn devices(&mut self) -> Result<Vec<Device>, String> {
        self.stale = false;
        self.send(0, COUNT, &[])?;
        let b = self.wait(0, COUNT)?;
        let n = Reader::new(&b).u32().filter(|n| *n <= MAX_DEVICES).ok_or("bad device count")?;
        let mut devs = Vec::new();
        for i in 0..n {
            self.send(i, DATA, &PROTOCOL.to_le_bytes())?;
            let b = self.wait(i, DATA)?;
            match parse_device(i, &b) {
                Some(d) => devs.push(d),
                None => crate::logf!("rgb: device {i} skipped: unreadable description"),
            }
        }
        Ok(devs)
    }

    fn take_control(&mut self, id: u32) -> Result<(), String> {
        self.send(id, CUSTOM_MODE, &[])
    }

    fn resize_zone(&mut self, id: u32, zone: u32, leds: u32) -> Result<(), String> {
        self.send(id, RESIZE_ZONE, &[zone.to_le_bytes(), leds.to_le_bytes()].concat())
    }

    fn write(&mut self, id: u32, colors: &[Rgb]) -> Result<(), String> {
        self.send(id, UPDATE_LEDS, &led_body(colors))
    }

    fn poll(&mut self) -> Poll {
        let mut changed = std::mem::take(&mut self.stale);
        for _ in 0..64 {
            match self.rx.try_recv() {
                Ok(p) => changed |= p.id == LIST_UPDATED,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Poll::Closed,
            }
        }
        if changed { Poll::Changed } else { Poll::Idle }
    }
}

fn packet(dev: u32, id: u32, body: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(16 + body.len());
    b.extend_from_slice(b"ORGB");
    for v in [dev, id, body.len() as u32] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(body);
    b
}

fn led_body(colors: &[Rgb]) -> Vec<u8> {
    let n = colors.len().min(u16::MAX as usize);
    let size = 6 + 4 * n;
    let mut b = Vec::with_capacity(size);
    b.extend_from_slice(&(size as u32).to_le_bytes());
    b.extend_from_slice(&(n as u16).to_le_bytes());
    for c in &colors[..n] {
        b.extend_from_slice(&[c[0], c[1], c[2], 0]);
    }
    b
}

fn read_packet(r: &mut impl Read) -> Option<Packet> {
    let mut h = [0u8; 16];
    r.read_exact(&mut h).ok()?;
    if &h[..4] != b"ORGB" {
        return None;
    }
    let f = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    let len = f(12) as usize;
    if len > MAX_PACKET {
        return None;
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some(Packet { dev: f(4), id: f(8), body })
}

/// Reads little-endian fields; None past the end, so a cut or odd packet never panics.
struct Reader<'a> {
    b: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, rest) = self.b.split_at_checked(n)?;
        self.b = rest;
        Some(a)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn string(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        let b = self.take(n)?;
        Some(String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(b)).trim().to_string())
    }
}

/// A device description as protocol 3 sends it.
fn parse_device(id: u32, b: &[u8]) -> Option<Device> {
    let mut r = Reader::new(b);
    r.u32()?; // size of the block
    let kind = r.u32()?;
    let name = r.string()?;
    for _ in 0..4 {
        r.string()?; // vendor, description, version, serial
    }
    let at = r.string()?;
    let at = at.strip_prefix("HID: ").unwrap_or(&at).to_string();
    let modes = r.u16()?;
    r.u32()?; // active mode
    for _ in 0..modes {
        r.string()?;
        r.take(12 * 4)?; // value, flags, speed, brightness, colours: limits and values
        let n = r.u16()? as usize;
        r.take(4 * n)?;
    }
    let mut zones = Vec::new();
    for _ in 0..r.u16()? {
        let name = r.string()?;
        r.u32()?; // type
        let (min, max, leds) = (r.u32()?, r.u32()?, r.u32()?);
        let matrix = r.u16()? as usize;
        r.take(matrix)?;
        zones.push(Zone { name, min, max, leds });
    }
    for _ in 0..r.u16()? {
        r.string()?;
        r.u32()?;
    }
    let leds = r.u16()? as usize;
    Some(Device { id, kind, name, at, leds, zones, cols: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(b: &mut Vec<u8>, s: &str) {
        b.extend_from_slice(&(s.len() as u16 + 1).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
        b.push(0);
    }

    fn nums(b: &mut Vec<u8>, v: &[u32]) {
        v.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
    }

    fn sample() -> Vec<u8> {
        let mut b = Vec::new();
        nums(&mut b, &[0, 0]);
        for s in ["ASUS PRIME", "ASUS", "Aura", "1", "", "HID: x"] {
            text(&mut b, s);
        }
        b.extend_from_slice(&1u16.to_le_bytes());
        nums(&mut b, &[0]);
        text(&mut b, "Direct");
        nums(&mut b, &[0; 12]);
        b.extend_from_slice(&2u16.to_le_bytes());
        nums(&mut b, &[1, 2]);
        b.extend_from_slice(&2u16.to_le_bytes());
        for (n, z) in [("Board", [0, 2, 2, 2]), ("Header", [1, 0, 500, 0])] {
            text(&mut b, n);
            nums(&mut b, &z);
            b.extend_from_slice(&0u16.to_le_bytes());
        }
        b.extend_from_slice(&2u16.to_le_bytes());
        for s in ["LED 0", "LED 1"] {
            text(&mut b, s);
            nums(&mut b, &[0]);
        }
        b.extend_from_slice(&2u16.to_le_bytes());
        nums(&mut b, &[0, 0]);
        b
    }

    #[test]
    fn device_description() {
        let d = parse_device(3, &sample()).unwrap();
        assert_eq!((d.id, d.name.as_str(), d.at.as_str(), d.leds), (3, "ASUS PRIME", "x", 2));
        assert_eq!(d.zones.len(), 2);
        assert!(d.zones[1].resizable() && !d.zones[0].resizable());
        assert_eq!(d.zones[1].max, 500);
    }

    #[test]
    fn cut_description_is_refused() {
        let b = sample();
        // the last 8 bytes are the colours, which are not read
        for n in 0..b.len() - 8 {
            assert!(parse_device(0, &b[..n]).is_none(), "cut at {n}");
        }
    }

    #[test]
    fn packets() {
        let b = packet(2, UPDATE_LEDS, &led_body(&[[1, 2, 3], [4, 5, 6]]));
        assert_eq!(&b[..4], b"ORGB");
        let p = read_packet(&mut &b[..]).unwrap();
        assert_eq!((p.dev, p.id), (2, UPDATE_LEDS));
        assert_eq!(p.body, [14, 0, 0, 0, 2, 0, 1, 2, 3, 0, 4, 5, 6, 0]);
        assert!(read_packet(&mut &b"HTTP/1.1 200 OK\r\n"[..]).is_none());
        let huge = [b"ORGB".as_slice(), &[0; 8], &u32::MAX.to_le_bytes()].concat();
        assert!(read_packet(&mut &huge[..]).is_none());
    }
}
