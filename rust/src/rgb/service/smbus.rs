//! The SMBus of AMD chipsets through PawnIO, a signed driver by namazso, and its module SmbusPIIX4
//! (LGPL-2.1-or-later, https://github.com/namazso/PawnIO.Modules).

use windows::core::{PCSTR, s, w};

use super::pawnio::Module;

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

pub struct Smbus(Module);

impl Smbus {
    /// Err when PawnIO is not installed or the chipset is another one.
    pub fn open() -> Result<Smbus, String> {
        let m = Module::load(MODULE, w!(r"Global\Access_SMBUS.HTP.Method"))?;
        let _ = m.call(s!("ioctl_set_sleep_mode"), &[2], 0); // no busy waiting; older modules lack it
        Ok(Smbus(m))
    }

    /// A transfer on the first port, where the memory is. The port is the whole chipset's: another program
    /// may have left it elsewhere, and gets it back that way.
    fn on_memory(&self, input: &[u64]) -> Result<[u64; 5], String> {
        const PORT: PCSTR = s!("ioctl_piix4_port_sel");
        self.0.in_turn(|| {
            let was = self.0.call(PORT, &[0], 1)?;
            let r = self.0.call(s!("ioctl_smbus_xfer"), input, 5);
            if was[0] != 0 {
                let _ = self.0.call(PORT, &was[..1], 1);
            }
            r
        })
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
