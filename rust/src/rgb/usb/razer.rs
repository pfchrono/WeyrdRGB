//! Razer devices. Protocol after OpenRGB's RazerController and RazerKrakenController by Adam Honse,
//! RazerKrakenV3Controller by Greg Sandstrom, RazerKrakenV4Controller by Adam Honse, and contributors
//! (GPL-2.0-or-later); it builds on OpenRazer.

use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject},
    },
    core::w,
};

use super::{Driver, HidIface, LAPTOP, KEYBOARD, KEYPAD, Link, Model, Rgb, Zone, fixed, model, put, razer_models::SPECS};

/// How a device takes its colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Matrix {
    Extended,
    Standard,
    /// one row
    Linear,
    /// each light by its number
    Single(&'static [u8]),
    /// four rows of five keys, spread over a larger matrix
    Orbweaver,
    /// older headsets: the address of their light mode
    Kraken(u16),
    KrakenV3,
    /// the wireless flag
    KrakenV4(u8),
}

/// A line of razer_models.rs.
pub struct Spec {
    pub model: Model,
    matrix: Matrix,
    transaction: u8,
    /// the light the brightness is for
    led: u8,
    rows: u8,
    cols: u8,
}

type Place = (Option<i32>, Option<(u16, u16)>);

pub const fn at(mi: i32, usage: Option<(u16, u16)>) -> Place {
    (Some(mi), usage)
}

pub const fn usage(page: u16, usage: u16) -> Place {
    (None, Some((page, usage)))
}

#[allow(clippy::too_many_arguments)]
pub const fn spec(pid: u16, kind: u32, name: &'static str, (mi, usage): Place, matrix: Matrix, transaction: u8, led: u8, rows: u8, cols: u8) -> Spec {
    let (out, feat) = match matrix {
        Matrix::Kraken(_) => (8, 0),
        Matrix::KrakenV3 => (3 + 3 * cols as u16, 0),
        Matrix::KrakenV4(_) => (64, 0),
        _ => (0, 91),
    };
    Spec { model: Model { mi, usage, out, feat, ..model(0x1532, pid, kind, name, open) }, matrix, transaction, led, rows, cols }
}

/// These show software colours only after they are told that software is there.
const SOFTWARE_MODE: [u16; 3] = [0x0f26, 0x0f07, 0x0068];
/// Their lights go out when nothing is sent for some seconds.
const KEEP_AWAKE: [u16; 2] = [0x0270, 0x028c];
const DEATHADDER_ESSENTIAL_V2: u16 = 0x0098;

struct Razer {
    w: Link,
    spec: &'static Spec,
    /// when something was sent last; None while the lights are not ours
    sent: Option<Instant>,
}

fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    let spec = SPECS.iter().find(|s| s.model.pid == h.pid).ok_or("not in the list")?;
    Ok(Box::new(Razer { w, spec, sent: None }))
}

impl Razer {
    fn send(&mut self, class: u8, command: u8, size: u8, args: &[u8]) -> Result<(), String> {
        let _turn = Turn::take();
        self.sent = Some(Instant::now());
        self.w.feature(&report(self.id(), self.spec.transaction, class, command, size, args))
    }

    /// The report's number: the Leviathan V2 sound bars have another one.
    fn id(&self) -> u8 {
        if matches!(self.spec.model.pid, 0x0532 | 0x054a) { 7 } else { 0 }
    }

    /// A row of colours, from column `from` on.
    fn row(&mut self, row: u8, from: u8, colors: &[Rgb]) -> Result<(), String> {
        let last = from + colors.len() as u8 - 1;
        let (command, mut a) = match self.spec.matrix {
            Matrix::Extended => ((0x0f, 0x03), vec![0, 0, row, from, last]),
            Matrix::Linear => ((0x03, 0x0c), vec![from, last]),
            _ => ((0x03, 0x0b), vec![0xff, row, from, last]),
        };
        let head = a.len();
        a.resize(head + 3 * colors.len(), 0);
        put(&mut a[head..], colors);
        let size = if self.spec.matrix == Matrix::Linear { 0x32 } else { a.len() as u8 };
        self.send(command.0, command.1, size, &a)
    }

    fn kraken(&self, address: u16, data: &[u8]) -> Result<(), String> {
        let [high, low] = address.to_be_bytes();
        self.w.write(&[&[0x04, 0x40, data.len() as u8, high, low], data].concat())
    }

    fn kraken_v4(&self, class: u8, command: u8, size: u8, args: &[u8]) -> Result<(), String> {
        let Matrix::KrakenV4(wireless) = self.spec.matrix else { return Ok(()) };
        let mut r = [0u8; 64];
        (r[0], r[2], r[6], r[7], r[8], r[9]) = (0x02, self.spec.transaction, size, class, command, wireless);
        r[10..10 + args.len()].copy_from_slice(args);
        self.w.write(&r)
    }
}

fn report(id: u8, transaction: u8, class: u8, command: u8, size: u8, args: &[u8]) -> [u8; 91] {
    let mut r = [0u8; 91];
    (r[0], r[2], r[6], r[7], r[8]) = (id, transaction, size, class, command);
    r[9..9 + args.len()].copy_from_slice(args);
    r[89] = r[3..89].iter().fold(0, |a, b| a ^ b);
    r
}

fn pause() {
    std::thread::sleep(Duration::from_millis(1));
}

impl Driver for Razer {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("LEDs", u32::from(self.spec.rows) * u32::from(self.spec.cols))]
    }

    fn columns(&self) -> Vec<u8> {
        if self.spec.rows < 2 || !matches!(self.spec.model.kind, KEYBOARD | KEYPAD | LAPTOP) {
            return Vec::new();
        }
        (0..self.spec.rows).flat_map(|_| 0..self.spec.cols).collect()
    }

    /// Full brightness, not stored in the device.
    fn take_control(&mut self) -> Result<(), String> {
        let pid = self.spec.model.pid;
        if SOFTWARE_MODE.contains(&pid) {
            self.send(0x00, 0x04, 2, &[3, 0])?;
        }
        let full = if pid == DEATHADDER_ESSENTIAL_V2 { 100 } else { 255 };
        match self.spec.matrix {
            Matrix::Extended => self.send(0x0f, 0x04, 3, &[0, self.spec.led, full]),
            Matrix::Standard | Matrix::Linear | Matrix::Orbweaver => self.send(0x03, 0x03, 3, &[0, self.spec.led, full]),
            Matrix::Single(_) | Matrix::Kraken(_) | Matrix::KrakenV4(_) => Ok(()),
            Matrix::KrakenV3 => {
                self.w.write(&[0x40, 0x01, 0, 0x0f, 0x08])?;
                self.w.write(&[0x40, 0x02, 0, 0, full])
            }
        }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let n = usize::from(self.spec.cols);
        let colors = &colors[..colors.len().min(n * usize::from(self.spec.rows))];
        match self.spec.matrix {
            Matrix::Single(leds) => {
                for (led, c) in leds.iter().zip(colors) {
                    self.send(0x03, 0x01, 5, &[0, *led, c[0], c[1], c[2]])?;
                    pause();
                }
                for led in leds {
                    self.send(0x03, 0x02, 3, &[0, *led, 0])?; // steady light
                    pause();
                }
                return Ok(());
            }
            Matrix::Kraken(mode) => {
                self.kraken(0x1189, &colors.concat())?;
                return self.kraken(mode, &[1]); // steady light
            }
            Matrix::KrakenV3 => return self.w.write(&[&[0x40, 0x03, 0][..], &colors.concat()].concat()),
            Matrix::KrakenV4(_) => return self.kraken_v4(0x0f, 0x03, 5 + 3 * n as u8, &[&[0, 0, 0, 0, n as u8 - 1][..], &colors.concat()].concat()),
            _ => {}
        }
        for (i, row) in (0u8..).zip(colors.chunks(n)) {
            pause();
            match (self.spec.matrix, row) {
                // its last row has a gap after the first key
                (Matrix::Orbweaver, [first, rest @ ..]) if i == 3 => self.row(4, 1, &[&[*first, [0; 3]], rest].concat())?,
                (Matrix::Orbweaver, _) => self.row(i + 1, 1, row)?,
                _ => self.row(i, 0, row)?,
            }
        }
        pause();
        // shows the rows sent
        if self.spec.matrix == Matrix::Extended { self.send(0x0f, 0x02, 0x0c, &[0, 0, 0x08]) } else { self.send(0x03, 0x0a, 2, &[5, 0]) }
    }

    fn idle(&mut self) -> Result<(), String> {
        if !KEEP_AWAKE.contains(&self.spec.model.pid) || self.sent.is_none_or(|t| t.elapsed() < Duration::from_millis(2500)) {
            return Ok(());
        }
        self.send(0x00, 0x84, 2, &[]) // any question will do
    }

    fn release(&mut self) -> Result<(), String> {
        self.sent = None;
        Ok(())
    }
}

/// The turn-taking of programs that talk to Razer devices: Razer's own and OpenRGB hold this mutex.
struct Turn(HANDLE);

impl Turn {
    /// None — nobody made the mutex, or it stays taken: then we go ahead without it.
    fn take() -> Option<Turn> {
        let m = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!(r"Global\RazerLinkReadWriteGuardMutex")) }.ok()?;
        let got = unsafe { WaitForSingleObject(m, 100) };
        if got == WAIT_OBJECT_0 || got == WAIT_ABANDONED {
            return Some(Turn(m));
        }
        let _ = unsafe { CloseHandle(m) };
        None
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    fn device(pid: u16) -> (Fake, Box<dyn Driver>) {
        let w = Fake::default();
        let d = open(Box::new(w.clone()), &HidIface { pid, ..Default::default() }).unwrap();
        (w, d)
    }

    fn count(d: &dyn Driver) -> usize {
        d.zones().iter().map(|z| z.leds as usize).sum()
    }

    #[test]
    fn a_frame_is_two_rows_and_a_switch() {
        let (w, mut d) = device(0x0517);
        d.write(&[vec![[1, 2, 3]; 24], vec![[4, 5, 6]; 24]].concat()).unwrap();
        let s = &w.0.borrow().sent;
        assert_eq!(s.len(), 3);
        assert_eq!(s[0][..17], [0, 0, 0x3f, 0, 0, 0, 77, 0x0f, 0x03, 0, 0, 0, 0, 23, 1, 2, 3]);
        assert_eq!((s[1][11], &s[1][14..17]), (1, &[4u8, 5, 6][..]));
        assert_eq!(s[2][6..12], [0x0c, 0x0f, 0x02, 0, 0, 0x08]);
        assert!(s.iter().all(|r| r.len() == 91 && r[89] == r[3..89].iter().fold(0, |a, b| a ^ b)));
    }

    /// Whatever the table says fits the reports.
    #[test]
    fn every_model_can_be_driven() {
        for s in SPECS {
            let (w, mut d) = device(s.model.pid);
            let n = count(&*d);
            d.take_control().unwrap();
            d.write(&vec![[1, 2, 3]; n]).unwrap();
            d.idle().unwrap();
            assert!(n > 0 && (d.columns().is_empty() || d.columns().len() == n), "{}", s.model.name);
            let log = w.0.borrow();
            let most = log.sent.iter().map(Vec::len).max().unwrap();
            assert!(most <= usize::from(s.model.out.max(s.model.feat)), "{}: {most}", s.model.name);
        }
    }

    #[test]
    fn standard_and_linear_rows() {
        let (w, mut d) = device(0x0203); // BlackWidow Chroma, 6 x 22
        d.take_control().unwrap();
        d.write(&[[7, 8, 9]; 132]).unwrap();
        assert_eq!(d.columns()[21..24], [21, 0, 1]);
        {
            let s = &w.0.borrow().sent;
            assert_eq!(s.len(), 8);
            assert_eq!(s[0][6..12], [3, 0x03, 0x03, 0, 5, 255]);
            assert_eq!(s[6][6..16], [70, 0x03, 0x0b, 0xff, 5, 0, 21, 7, 8, 9]);
            assert_eq!(s[7][6..11], [2, 0x03, 0x0a, 5, 0]);
        }
        let (w, mut d) = device(0x0c00); // Firefly, 15 in a row
        d.write(&[[7, 8, 9]; 15]).unwrap();
        assert_eq!(w.0.borrow().sent[0][6..14], [0x32, 0x03, 0x0c, 0, 14, 7, 8, 9]);
    }

    #[test]
    fn odd_ones() {
        let (w, mut d) = device(0x0207); // Orbweaver
        let c: Vec<Rgb> = (0..20).map(|i| [i, 0, 0]).collect();
        d.write(&c).unwrap();
        {
            let s = &w.0.borrow().sent;
            assert_eq!(s[0][9..14], [0xff, 1, 1, 5, 0]);
            assert_eq!(s[3][9..20], [0xff, 4, 1, 6, 15, 0, 0, 0, 0, 0, 16]);
        }
        let (w, mut d) = device(0x0043); // DeathAdder Chroma: wheel and logo
        d.write(&[[1, 2, 3], [4, 5, 6]]).unwrap();
        let s = &w.0.borrow().sent;
        assert_eq!(s[1][6..14], [5, 0x03, 0x01, 0, 4, 4, 5, 6]);
        assert_eq!(s[3][6..12], [3, 0x03, 0x02, 0, 4, 0]);
    }

    #[test]
    fn headsets() {
        let (w, mut d) = device(0x0510);
        d.write(&[[1, 2, 3]]).unwrap();
        assert_eq!(w.0.borrow().sent[..], [vec![4, 0x40, 3, 0x11, 0x89, 1, 2, 3], vec![4, 0x40, 1, 0x17, 0x2d, 1]]);
        let (w, mut d) = device(0x0549);
        d.write(&[[1, 2, 3]]).unwrap();
        assert_eq!(w.0.borrow().sent[0], [0x40, 3, 0, 1, 2, 3]);
        let (w, mut d) = device(0x056c);
        d.write(&[[1, 2, 3]; 9]).unwrap();
        assert_eq!(w.0.borrow().sent[0][..18], [2, 0, 0x60, 0, 0, 0, 32, 0x0f, 3, 0x80, 0, 0, 0, 0, 8, 1, 2, 3]);
    }

    /// The pids written out in this file are what they are meant to be.
    #[test]
    fn special_ones_are_in_the_table() {
        let name = |pid| SPECS.iter().find(|s| s.model.pid == pid).map_or("none", |s| s.model.name);
        assert!(name(0x0532).contains("Leviathan V2") && name(0x054a).contains("Leviathan V2 X"));
        assert!(KEEP_AWAKE.iter().all(|p| name(*p).contains("Blade 14")));
        assert!(name(DEATHADDER_ESSENTIAL_V2).contains("Essential V2"));
        assert_eq!(SOFTWARE_MODE.map(name), ["Razer Charging Pad Chroma", "Razer Chroma Mug Holder", "Razer Firefly Hyperflux"]);
    }
}
