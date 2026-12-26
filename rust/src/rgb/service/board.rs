//! Temperatures and fan speeds from the motherboard's sensor chip (Nuvoton NCT6798D and NCT6799D) on ASUS
//! boards. Registers after LibreHardwareMonitor (MPL-2.0) and Linux's nct6775 driver.
//!
//! The chip that measures the fans also drives them, and to read it directly one must first write which bank
//! of registers is meant: with ASUS's own fan service at the same ports, that write could land in a fan's
//! setting. So the board's firmware is asked instead, as Linux does on these boards: it has one call that
//! reads a register, start to end. Its calls that write are not used anywhere here.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::System::{
        Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE},
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::VARIANT,
        Wmi::{IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WbemLocator},
    },
    core::{BSTR, PCWSTR, w},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub name: String,
    /// °C or turns per minute
    pub value: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sensors {
    pub temps: Vec<Reading>,
    pub fans: Vec<Reading>,
    /// why there is nothing from the motherboard
    pub err: String,
}

/// A register of the chip's hardware monitor: bank in the high byte.
trait Registers {
    fn read(&self, reg: u16) -> Result<u8, String>;
}

/// ASUS's firmware through WMI: the class ASUSHW.
struct Firmware {
    wmi: IWbemServices,
    class: IWbemClassObject,
    /// the path of its only object
    at: BSTR,
}

/// Reads a register of the hardware monitor (RHWM): Bank, Index -> Data.
const READ_MONITOR: PCWSTR = w!("asio_hw_fun21");
/// Reads a register that describes the chip (RSIO): LDN, Index -> Data.
const READ_CHIP: PCWSTR = w!("asio_hw_fun19");

impl Firmware {
    fn open() -> windows::core::Result<Firmware> {
        unsafe {
            // threads of this process that did not ask for COM belong to that apartment from here on
            static COM: std::sync::Once = std::sync::Once::new();
            COM.call_once(|| {
                let _ = CoIncrementMTAUsage();
            });
            let none = BSTR::new();
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let wmi = locator.ConnectServer(&BSTR::from(r"ROOT\WMI"), &none, &none, &none, 0, &none, None)?;
            CoSetProxyBlanket(&wmi, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            let mut class = None;
            wmi.GetObject(&BSTR::from("ASUSHW"), Default::default(), None, Some(&mut class), None)?;
            let list = wmi.ExecQuery(&BSTR::from("WQL"), &BSTR::from("SELECT * FROM ASUSHW"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
            CoSetProxyBlanket(&list, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            let (mut one, mut n) = ([None], 0);
            list.Next(5000, &mut one, &mut n).ok()?;
            let object = one[0].take().ok_or_else(windows::core::Error::empty)?;
            let mut path = VARIANT::default();
            object.Get(w!("__RELPATH"), 0, &mut path, None, None)?;
            Ok(Firmware { wmi, class: class.ok_or_else(windows::core::Error::empty)?, at: BSTR::try_from(&path)? })
        }
    }

    fn ask(&self, method: PCWSTR, input: [(PCWSTR, u8); 2]) -> Result<u8, String> {
        let go = || unsafe {
            let mut takes = None;
            self.class.GetMethod(method, 0, &mut takes, &mut None)?;
            let takes = takes.ok_or_else(windows::core::Error::empty)?.SpawnInstance(0)?;
            for (name, v) in input {
                takes.Put(name, 0, &VARIANT::from(v), 0)?;
            }
            let mut gives = None;
            self.wmi.ExecMethod(&self.at, &BSTR::from_wide(method.as_wide()), Default::default(), None, &takes, Some(&mut gives), None)?;
            let mut data = VARIANT::default();
            gives.ok_or_else(windows::core::Error::empty)?.Get(w!("Data"), 0, &mut data, None, None)?;
            u32::try_from(&data)
        };
        let v = go().map_err(|e: windows::core::Error| format!("the board's firmware does not answer: 0x{:08x}", e.code().0))?;
        // it says 0xfffffffe to a question it does not know
        u8::try_from(v).map_err(|_| "the board's firmware does not know its sensors".into())
    }

    fn chip(&self) -> Result<u16, String> {
        let r = |reg| self.ask(READ_CHIP, [(w!("LDN"), 0), (w!("Index"), reg)]);
        Ok(u16::from_be_bytes([r(0x20)?, r(0x21)?]))
    }
}

impl Registers for Firmware {
    fn read(&self, reg: u16) -> Result<u8, String> {
        let [bank, index] = reg.to_be_bytes();
        self.ask(READ_MONITOR, [(w!("Bank"), bank), (w!("Index"), index)])
    }
}

/// What a temperature register shows is chosen by the board's BIOS: value, half degree and its bit, source.
const TEMPS: [(u16, u16, u8, u16); 10] = [
    (0x073, 0x074, 7, 0x100),
    (0x075, 0x076, 7, 0x200),
    (0x077, 0x078, 7, 0x300),
    (0x079, 0x07a, 7, 0x800),
    (0x07b, 0x07c, 7, 0x900),
    (0x07d, 0x07e, 7, 0xa00),
    (0x4a0, 0x49e, 6, 0xb00),
    (0x027, 0, 0, 0x621),
    (0x150, 0x151, 7, 0x622),
    (0x670, 0, 0, 0xc26),
];
/// The processor's own word (AMD's TSI), in eighths of a degree.
const TSI: u16 = 0x409;
const FANS: [u16; 7] = [0x4b0, 0x4b2, 0x4b4, 0x4b6, 0x4b8, 0x4ba, 0x4cc];

fn source(n: u8) -> Option<&'static str> {
    Some(match n {
        1 => "Motherboard",
        2 => "CPU socket",
        3 => "Board sensor 1",
        4 => "Board sensor 2",
        5 => "Board sensor 3",
        6 => "Board sensor 4",
        7 => "Board sensor 5",
        8 | 16 => "CPU",
        _ => return None,
    })
}

/// Unconnected inputs show values out of this world.
fn believable(t: f32) -> bool {
    (5.0..=115.0).contains(&t)
}

/// Turns per minute from the 13 bits of a fan counter. None — an impossible one.
fn rpm(high: u8, low: u8) -> Option<f32> {
    match (high as u32) << 5 | (low & 0x1f) as u32 {
        0x1fff => Some(0.0),
        n if n < 0x15 => None,
        n => Some((1.35e6 / n as f32).round()),
    }
}

fn read_all(r: &dyn Registers) -> Result<Sensors, String> {
    let mut s = Sensors::default();
    let mut add = |name: &str, value: f32| {
        if believable(value) && !s.temps.iter().any(|t| t.name == name) {
            s.temps.push(Reading { name: name.into(), value });
        }
    };
    let tsi = u16::from_be_bytes([r.read(TSI)?, r.read(TSI + 1)?]);
    add("CPU", (tsi >> 5) as f32 / 8.0);
    for (value, half, bit, from) in TEMPS {
        let Some(name) = source(r.read(from)? & 0x1f) else { continue };
        let half = if half != 0 && r.read(half)? >> bit & 1 != 0 { 0.5 } else { 0.0 };
        add(name, r.read(value)? as i8 as f32 + half);
    }
    s.temps.sort_by_key(|t| ["CPU", "CPU socket", "Motherboard"].iter().position(|n| *n == t.name).unwrap_or(9));
    for (i, reg) in FANS.iter().enumerate() {
        if let Some(value) = rpm(r.read(*reg)?, r.read(reg + 1)?) {
            s.fans.push(Reading { name: format!("Fan {}", i + 1), value });
        }
    }
    Ok(s)
}

fn open() -> Result<Firmware, String> {
    let f = Firmware::open().map_err(|_| "only ASUS boards are read so far")?;
    if known(f.chip()?) { Ok(f) } else { Err("no sensor chip we know".into()) }
}

/// NCT6798D and NCT6799D: only these have the registers above in these places.
fn known(id: u16) -> bool {
    matches!(id, 0xd42b | 0xd802)
}

#[derive(Default)]
pub struct Watch {
    board: Option<Firmware>,
    /// why the board is not read, and since when
    failed: Option<(Instant, String)>,
}

impl Watch {
    /// After a failure the board is left alone for a minute, then found anew.
    pub fn read(&mut self) -> Sensors {
        const REST: Duration = Duration::from_secs(60);
        if let Some((_, e)) = self.failed.as_ref().filter(|(t, _)| t.elapsed() < REST) {
            return Sensors { err: e.clone(), ..Default::default() };
        }
        self.failed = None;
        self.ask().unwrap_or_else(|e| {
            self.board = None;
            self.failed = Some((Instant::now(), e.clone()));
            Sensors { err: e, ..Default::default() }
        })
    }

    fn ask(&mut self) -> Result<Sensors, String> {
        let board = match self.board.take() {
            Some(b) => b,
            None => open()?,
        };
        read_all(self.board.insert(board))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct Fake(HashMap<u16, u8>);

    impl Registers for Fake {
        fn read(&self, reg: u16) -> Result<u8, String> {
            Ok(self.0.get(&reg).copied().unwrap_or(0))
        }
    }

    #[test]
    fn readings() {
        // CPU 51.625, socket 40.5, motherboard 33, an open input at -61, fan 1 stands, fan 2 turns
        let tsi = (413u16 << 5).to_be_bytes();
        let regs = [
            (0x409, tsi[0]), (0x40a, tsi[1]), (0x075, 40), (0x076, 0x80), (0x200, 2), (0x077, 33), (0x300, 1), (0x079, 195), (0x800, 3),
            (0x4b0, 0xff), (0x4b1, 0x1f), (0x4b2, 1350u16.to_be_bytes()[0] << 3 | 1350u16.to_be_bytes()[1] >> 5), (0x4b3, 1350u16.to_be_bytes()[1] & 0x1f),
        ];
        let s = read_all(&Fake(regs.into())).unwrap();
        let t: Vec<_> = s.temps.iter().map(|t| (t.name.as_str(), t.value)).collect();
        assert_eq!(t, [("CPU", 51.625), ("CPU socket", 40.5), ("Motherboard", 33.0)]);
        let f: Vec<_> = s.fans.iter().map(|t| (t.name.as_str(), t.value)).collect();
        assert_eq!(f, [("Fan 1", 0.0), ("Fan 2", 1000.0)]); // the others gave impossible counts
    }

    #[test]
    fn only_known_chips() {
        assert!(known(0xd42b) && !known(0xffff) && !known(0xd592) && !known(0));
    }

    /// This PC: `cargo test real_board -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_board() {
        let f = Firmware::open().unwrap();
        println!("chip {:04x?}", f.chip());
        let t = Instant::now();
        println!("{:#?} in {:?}", read_all(&f), t.elapsed());
    }
}
