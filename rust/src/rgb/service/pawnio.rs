//! PawnIO, a signed driver by namazso that runs signed modules: each gives access to one kind of hardware.
//! The modules here are from https://github.com/namazso/PawnIO.Modules (LGPL-2.1-or-later).

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0},
        Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES},
        System::{
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
        },
    },
    core::{HRESULT, HSTRING, PCSTR, PCWSTR, s, w},
};

type Execute = unsafe extern "system" fn(HANDLE, PCSTR, *const u64, usize, *mut u64, usize, *mut usize) -> HRESULT;
type Close = unsafe extern "system" fn(HANDLE) -> HRESULT;

/// A loaded module with the mutex that every program using its hardware takes (sensor tools, OpenRGB).
pub struct Module {
    execute: Execute,
    close: Close,
    h: HANDLE,
    turn: HANDLE,
}

// SAFETY: both handles may be used from any thread; the mutex is taken and given back within one call
unsafe impl Send for Module {}

impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.close)(self.h);
            let _ = CloseHandle(self.turn);
        }
    }
}

fn shared_mutex(name: PCWSTR) -> Result<HANDLE, String> {
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:(A;;GA;;;SY)(A;;GA;;;BA)"), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.message())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let m = CreateMutexW(Some(&sa), false, name).map_err(|e| e.message());
        LocalFree(Some(HLOCAL(sd.0)));
        m
    }
}

/// Gives the mutex back, also when `f` panics.
struct Back(HANDLE);

impl Drop for Back {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.0) };
    }
}

impl Module {
    /// Err when PawnIO is not installed or the module does not fit this PC.
    pub fn load(blob: &[u8], mutex: PCWSTR) -> Result<Module, String> {
        let dll = super::setup::program_files().ok_or("no Program Files")?.join(r"PawnIO\PawnIOLib.dll");
        unsafe {
            let lib = LoadLibraryExW(&HSTRING::from(dll.as_os_str()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|_| "PawnIO is not installed")?;
            let f = |n: PCSTR| GetProcAddress(lib, n).ok_or("not the PawnIO library we know");
            type Open = unsafe extern "system" fn(*mut HANDLE) -> HRESULT;
            type Load = unsafe extern "system" fn(HANDLE, *const u8, usize) -> HRESULT;
            let open: Open = std::mem::transmute(f(s!("pawnio_open"))?);
            let load: Load = std::mem::transmute(f(s!("pawnio_load"))?);
            let execute: Execute = std::mem::transmute(f(s!("pawnio_execute"))?);
            let close: Close = std::mem::transmute(f(s!("pawnio_close"))?);
            let turn = shared_mutex(mutex)?;
            let mut h = HANDLE::default();
            if let Err(e) = open(&mut h).ok() {
                let _ = CloseHandle(turn);
                return Err(format!("PawnIO does not open: {}", e.message()));
            }
            let m = Module { execute, close, h, turn };
            load(h, blob.as_ptr(), blob.len()).ok().map_err(|e| format!("its PawnIO module does not fit this PC: {}", e.message()))?;
            Ok(m)
        }
    }

    /// (in our turn) Runs a function of the module that gives `out` numbers.
    pub fn call(&self, name: PCSTR, input: &[u64], out: usize) -> Result<[u64; 5], String> {
        let mut o = [0u64; 5];
        unsafe { (self.execute)(self.h, name, input.as_ptr(), input.len(), o.as_mut_ptr(), out.min(5), &mut 0) }.ok().map_err(|e| format!("PawnIO: 0x{:08x}", e.code().0))?;
        Ok(o)
    }

    /// Runs `f` while no other program uses this hardware.
    pub fn in_turn<T>(&self, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        unsafe {
            let w = WaitForSingleObject(self.turn, 1000);
            if w != WAIT_OBJECT_0 && w != WAIT_ABANDONED {
                return Err("another program holds this hardware".into());
            }
        }
        let _back = Back(self.turn);
        f()
    }
}
