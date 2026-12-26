//! Razer devices with the "extended matrix" commands. Protocol after OpenRGB's RazerController by Adam
//! Honse and contributors (GPL-2.0-or-later), which builds on OpenRazer.

use std::time::Duration;

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject},
    },
    core::w,
};

use super::{Driver, HidIface, Link, Rgb, Zone, fixed, put};

struct Razer {
    w: Link,
    transaction: u8,
    /// the light the brightness is for
    led: u8,
    /// one matrix row each, all of the same length
    rows: &'static [&'static str],
    cols: u32,
}

pub fn open_nommo(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(Razer { w, transaction: 0x3f, led: 0x05, rows: &["Right Speaker", "Left Speaker"], cols: 24 }))
}

impl Razer {
    fn send(&self, class: u8, command: u8, size: u8, args: &[u8]) -> Result<(), String> {
        let _turn = Turn::take();
        self.w.feature(&report(self.transaction, class, command, size, args))
    }
}

fn report(transaction: u8, class: u8, command: u8, size: u8, args: &[u8]) -> [u8; 91] {
    let mut r = [0u8; 91];
    (r[2], r[6], r[7], r[8]) = (transaction, size, class, command);
    r[9..9 + args.len()].copy_from_slice(args);
    r[89] = r[3..89].iter().fold(0, |a, b| a ^ b);
    r
}

impl Driver for Razer {
    fn zones(&self) -> Vec<Zone> {
        self.rows.iter().map(|n| fixed(n, self.cols)).collect()
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.send(0x0f, 0x04, 3, &[0, self.led, 255]) // 0: not stored in the device
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let n = self.cols as usize;
        for (i, row) in colors.chunks(n).take(self.rows.len()).enumerate() {
            let mut a = vec![0u8; 5 + 3 * n];
            (a[2], a[4]) = (i as u8, n as u8 - 1);
            put(&mut a[5..], row);
            self.send(0x0f, 0x03, a.len() as u8, &a)?;
            std::thread::sleep(Duration::from_millis(1));
        }
        self.send(0x0f, 0x02, 0x0c, &[0, 0, 0x08]) // shows the rows sent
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

    #[test]
    fn a_frame_is_two_rows_and_a_switch() {
        let w = Fake::default();
        let mut d = open_nommo(Box::new(w.clone()), &HidIface::default()).unwrap();
        d.write(&[vec![[1, 2, 3]; 24], vec![[4, 5, 6]; 24]].concat()).unwrap();
        let s = &w.0.borrow().sent;
        assert_eq!(s.len(), 3);
        assert_eq!(s[0][..17], [0, 0, 0x3f, 0, 0, 0, 77, 0x0f, 0x03, 0, 0, 0, 0, 23, 1, 2, 3]);
        assert_eq!((s[1][11], &s[1][14..17]), (1, &[4u8, 5, 6][..]));
        assert_eq!(s[2][6..12], [0x0c, 0x0f, 0x02, 0, 0, 0x08]);
        assert!(s.iter().all(|r| r.len() == 91 && r[89] == r[3..89].iter().fold(0, |a, b| a ^ b)));
    }
}
