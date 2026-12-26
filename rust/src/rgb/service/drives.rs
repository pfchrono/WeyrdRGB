//! Seagate FireCuda external drives. Protocol after OpenRGB's SeagateController by Adam Honse
//! (GPL-2.0-or-later): a vendor SCSI command that carries the lights' colours and no disk data.

use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::{CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW, CR_SUCCESS},
        Foundation::HANDLE,
        System::IO::DeviceIoControl,
    },
    core::{GUID, PCWSTR},
};

use super::{Finder, Info, Light, Rgb, STOP, note};

const DISKS: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
/// How the path of a drive we know starts, whatever the case.
const FIRECUDA: &str = r"\\?\scsi#disk&ven_seagate&prod_firecuda_hdd#";
const LEDS: usize = 6;
const STORAGE: u32 = 14;

#[derive(Default)]
pub struct Drives;

fn disks() -> Vec<String> {
    let mut n = 0;
    let mut buf;
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut n, &DISKS, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        buf = vec![0u16; n as usize];
        if CM_Get_Device_Interface_ListW(&DISKS, PCWSTR::null(), &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
    }
    buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

fn known(path: &str) -> bool {
    path.to_ascii_lowercase().starts_with(FIRECUDA)
}

impl Finder for Drives {
    fn places(&mut self) -> Vec<String> {
        disks().into_iter().filter(|p| known(p)).collect()
    }

    fn open(&mut self, at: &str) -> Result<Box<dyn Light>, String> {
        open(at)?;
        Ok(Box::new(FireCuda { f: None, at: at.into(), used: Instant::now() }))
    }
}

/// The disk's data stays usable by everyone else.
fn open(at: &str) -> Result<File, String> {
    OpenOptions::new().read(true).write(true).share_mode(3).open(at).map_err(|e| e.to_string())
}

struct FireCuda {
    /// open only while colours come: an open drive cannot be removed safely
    f: Option<File>,
    at: String,
    used: Instant,
}

impl Light for FireCuda {
    fn info(&self) -> Info {
        Info { id: 0, kind: STORAGE, name: "Seagate Device".into(), zone: "LED Strip".into(), leds: LEDS as u32, at: format!("SCSI: {}", self.at) }
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.used = Instant::now();
        let f = match &mut self.f {
            Some(f) => f,
            none => none.insert(open(&self.at)?),
        };
        for (i, c) in colors.iter().take(LEDS).enumerate() {
            if STOP.load(Ordering::Acquire) {
                break;
            }
            command(f, &still(i as u8, *c))?;
        }
        Ok(())
    }

    fn rest(&mut self) {
        if self.used.elapsed() > Duration::from_secs(1) {
            self.f = None;
        }
    }
}

/// One LED in a still colour, not saved in the drive (byte 8 would be 3 for that).
fn still(led: u8, [r, g, b]: Rgb) -> [u8; 14] {
    [14, 0, 1, 9, 1, 6, led, 1, 0, r, g, b, 0xff, 0xff]
}

fn cdb(len: u8) -> [u8; 16] {
    let mut c = [0; 16];
    c[..12].copy_from_slice(&[0xd2, b'S', b'e', b't', b'L', b'e', b'd', 0, 0, 0x30, len, 0]);
    c
}

/// SCSI_PASS_THROUGH_DIRECT with room for the sense data.
#[repr(C)]
struct Pass {
    length: u16,
    status: u8,
    path: u8,
    target: u8,
    lun: u8,
    cdb_len: u8,
    sense_len: u8,
    data_in: u8,
    data_len: u32,
    timeout: u32,
    data: *const c_void,
    sense_at: u32,
    cdb: [u8; 16],
    /// Windows refuses sense data inside the struct's own size, padding included
    filler: u32,
    sense: [u8; 32],
}

const IOCTL_SCSI_PASS_THROUGH_DIRECT: u32 = 0x4d014;
/// The size of the struct without the sense data after it.
const PASS: usize = 56;

fn command(f: &File, packet: &[u8; 14]) -> Result<(), String> {
    /// the adapter may want the data aligned
    #[repr(C, align(64))]
    struct Data([u8; 14]);
    let data = Data(*packet);
    let mut p = Pass {
        length: PASS as u16,
        status: 0,
        path: 0,
        target: 0,
        lun: 0,
        cdb_len: 12,
        sense_len: 32,
        data_in: 0, // to the drive
        data_len: packet.len() as u32,
        timeout: 5,
        data: data.0.as_ptr().cast(),
        sense_at: std::mem::offset_of!(Pass, sense) as u32,
        cdb: cdb(packet.len() as u8),
        filler: 0,
        sense: [0; 32],
    };
    let at = (&raw mut p).cast::<c_void>();
    let mut n = 0;
    unsafe { DeviceIoControl(HANDLE(f.as_raw_handle()), IOCTL_SCSI_PASS_THROUGH_DIRECT, Some(at), size_of::<Pass>() as u32, Some(at), size_of::<Pass>() as u32, Some(&mut n), None) }.map_err(|e| e.message())?;
    if p.status != 0 {
        note(format!("FireCuda: the drive answered a colour with SCSI status {}", p.status));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_drive() {
        assert!(known(r"\\?\SCSI#Disk&Ven_Seagate&Prod_FireCuda_HDD#9&36e90e30&1&000000#{53f56307-b6bf-11d0-94f2-00a0c91efb8b}"));
        assert!(!known(r"\\?\SCSI#Disk&Ven_Seagate&Prod_FireCuda_530#5&0#{53f56307-b6bf-11d0-94f2-00a0c91efb8b}"));
        assert!(!known(r"\\?\SCSI#Disk&Ven_&Prod_ST3000DM007-1WY1#7&1eedc5b6&0&000000#{53f56307-b6bf-11d0-94f2-00a0c91efb8b}"));
    }

    #[test]
    fn command_layout() {
        assert_eq!(still(2, [10, 20, 30]), [0x0e, 0, 1, 9, 1, 6, 2, 1, 0, 10, 20, 30, 0xff, 0xff]);
        assert_eq!(cdb(14)[..12], [0xd2, 0x53, 0x65, 0x74, 0x4c, 0x65, 0x64, 0, 0, 0x30, 14, 0]);
        // as in ntddscsi.h for 64 bits
        use std::mem::offset_of;
        assert_eq!((offset_of!(Pass, data_len), offset_of!(Pass, data), offset_of!(Pass, sense_at), offset_of!(Pass, cdb)), (12, 24, 32, 36));
        assert_eq!(offset_of!(Pass, sense), PASS);
    }

    /// The drives of this PC: `cargo test real_drives -- --ignored --nocapture`. Changes no light.
    #[test]
    #[ignore]
    fn real_drives() {
        println!("{:#?}\nours: {:#?}", disks(), Drives.places());
    }
}
