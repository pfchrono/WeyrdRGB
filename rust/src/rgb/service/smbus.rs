//! The SMBus of AMD chipsets through PawnIO, a signed driver by namazso, and its module SmbusPIIX4
//! (LGPL-2.1-or-later, https://github.com/namazso/PawnIO.Modules).

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0},
        Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES},
        System::{
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
        },
    },
    core::{HRESULT, HSTRING, PCSTR, s, w},
};

static MODULE: &[u8] = include_bytes!("SmbusPIIX4.bin");

/// Single registers of the chips at the addresses in `ALLOWED`.
pub trait Bus {
    fn read(&self, chip: u8, reg: u8) -> Result<u8, String>;
    fn write(&self, chip: u8, reg: u8, v: u8) -> Result<(), String>;
    /// At most 32 bytes.
    fn block(&self, chip: u8, reg: u8, data: &[u8]) -> Result<(), String>;
}

/// Where light chips of memory sit. The same bus has the chips that describe the memory to the BIOS
/// (0x50..=0x57): a write there can keep the PC from starting, so nothing else is ever addressed.
pub const ALLOWED: std::ops::RangeInclusive<u8> = 0x58..=0x5f;

type Execute = unsafe extern "system" fn(HANDLE, PCSTR, *const u64, usize, *mut u64, usize, *mut usize) -> HRESULT;
type Close = unsafe extern "system" fn(HANDLE) -> HRESULT;

pub struct Smbus {
    execute: Execute,
    close: Close,
    h: HANDLE,
    /// taken by every program that uses this bus (hardware monitors, OpenRGB)
    turn: HANDLE,
}

impl Drop for Smbus {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.close)(self.h);
            let _ = CloseHandle(self.turn);
        }
    }
}

fn shared_mutex() -> Result<HANDLE, String> {
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:(A;;GA;;;SY)(A;;GA;;;BA)"), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.message())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let m = CreateMutexW(Some(&sa), false, w!(r"Global\Access_SMBUS.HTP.Method")).map_err(|e| e.message());
        LocalFree(Some(HLOCAL(sd.0)));
        m
    }
}

impl Smbus {
    /// Err when PawnIO is not installed or the chipset is another one.
    pub fn open() -> Result<Smbus, String> {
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
            let turn = shared_mutex()?;
            let mut h = HANDLE::default();
            if let Err(e) = open(&mut h).ok() {
                let _ = CloseHandle(turn);
                return Err(format!("PawnIO does not open: {}", e.message()));
            }
            let bus = Smbus { execute, close, h, turn };
            load(h, MODULE.as_ptr(), MODULE.len()).ok().map_err(|e| format!("no AMD memory bus here: {}", e.message()))?;
            let _ = execute(h, s!("ioctl_set_sleep_mode"), [2u64].as_ptr(), 1, std::ptr::null_mut(), 0, &mut 0); // no busy waiting; older modules lack it
            Ok(bus)
        }
    }

    /// (in our turn on the bus) Runs a function of the module.
    fn call(&self, name: PCSTR, input: &[u64], out: usize) -> Result<[u64; 5], String> {
        let mut o = [0u64; 5];
        unsafe { (self.execute)(self.h, name, input.as_ptr(), input.len(), o.as_mut_ptr(), out.min(5), &mut 0) }.ok().map_err(|e| format!("memory bus: 0x{:08x}", e.code().0))?;
        Ok(o)
    }

    /// A transfer on the first port, where the memory is. The port is the whole chipset's: another program
    /// may have left it elsewhere, and gets it back that way.
    fn on_memory(&self, input: &[u64]) -> Result<[u64; 5], String> {
        const PORT: PCSTR = s!("ioctl_piix4_port_sel");
        unsafe {
            let w = WaitForSingleObject(self.turn, 1000);
            if w != WAIT_OBJECT_0 && w != WAIT_ABANDONED {
                return Err("another program holds the memory bus".into());
            }
            let r = self.call(PORT, &[0], 1).and_then(|was| {
                let r = self.call(s!("ioctl_smbus_xfer"), input, 5);
                if was[0] != 0 {
                    let _ = self.call(PORT, &was[..1], 1);
                }
                r
            });
            let _ = ReleaseMutex(self.turn);
            r
        }
    }

    fn transfer(&self, chip: u8, read: bool, reg: u8, size: u64, data: [u64; 5]) -> Result<u8, String> {
        if !ALLOWED.contains(&chip) {
            return Err("not a light".into());
        }
        let i = [chip as u64, read as u64, reg as u64, size, data[0], data[1], data[2], data[3], data[4]];
        self.on_memory(&i).map(|o| o[0] as u8)
    }
}

const BYTE: u64 = 2;
const BLOCK: u64 = 5;

/// The length and the bytes, packed as the module takes them.
fn packed(data: &[u8]) -> [u64; 5] {
    let mut b = [0u8; 40];
    b[0] = data.len() as u8;
    b[1..=data.len()].copy_from_slice(data);
    std::array::from_fn(|i| u64::from_le_bytes(b[i * 8..][..8].try_into().unwrap_or_default()))
}

impl Bus for Smbus {
    fn read(&self, chip: u8, reg: u8) -> Result<u8, String> {
        self.transfer(chip, true, reg, BYTE, [0; 5])
    }

    fn write(&self, chip: u8, reg: u8, v: u8) -> Result<(), String> {
        self.transfer(chip, false, reg, BYTE, [v as u64, 0, 0, 0, 0]).map(|_| ())
    }

    fn block(&self, chip: u8, reg: u8, data: &[u8]) -> Result<(), String> {
        if data.is_empty() || data.len() > 32 {
            return Err("block length".into());
        }
        self.transfer(chip, false, reg, BLOCK, packed(data)).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_packed_after_its_length() {
        let p = packed(&(1..=32).collect::<Vec<u8>>());
        assert_eq!(p[0].to_le_bytes(), [32, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(p[4].to_le_bytes(), [32, 0, 0, 0, 0, 0, 0, 0]);
    }
}
