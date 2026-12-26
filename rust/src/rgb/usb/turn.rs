//! Taking turns with other programs that talk to the same devices, by the mutexes the makers' own ones use.

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject},
    },
    core::{PCWSTR, w},
};

pub struct Turn(HANDLE);

impl Turn {
    pub fn razer() -> Option<Turn> {
        Self::take(w!(r"Global\RazerLinkReadWriteGuardMutex"))
    }

    pub fn corsair() -> Option<Turn> {
        Self::take(w!(r"Global\CorsairLinkReadWriteGuardMutex"))
    }

    /// None — nobody made the mutex, or it stays taken: then we go ahead without it.
    fn take(name: PCWSTR) -> Option<Turn> {
        let m = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, name) }.ok()?;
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
