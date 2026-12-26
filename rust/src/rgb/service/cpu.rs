//! The temperature of AMD Ryzen processors, asked from the processor itself through PawnIO's module
//! AMDFamily17. Register and offsets after LibreHardwareMonitor (MPL-2.0) and Linux's k10temp. Reads one
//! number, writes nothing.

use std::time::{Duration, Instant};

use windows::core::{s, w};

use super::{board::{Reading, Sensors}, pawnio::Module};

static MODULE: &[u8] = include_bytes!("AMDFamily17.bin");
/// THM_TCON_CUR_TMP
const TEMPERATURE: u64 = 0x59800;

/// Degrees from the register; `offset` is what this model adds for its fan curves.
fn degrees(raw: u32, offset: f32) -> f32 {
    // these bits say that the scale begins at -49
    let low = raw & 1 << 19 != 0 || raw >> 16 & 3 == 3;
    (raw >> 21) as f32 / 8.0 - if low { 49.0 } else { 0.0 } - offset
}

fn offset(name: &str) -> f32 {
    let has = |l: &[&str]| l.iter().any(|m| name.contains(m));
    if has(&["1600X", "1700X", "1800X"]) {
        20.0
    } else if has(&["Threadripper 19", "Threadripper 29"]) {
        27.0
    } else if has(&["2700X"]) {
        10.0
    } else {
        0.0
    }
}

fn name() -> String {
    use std::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return String::new();
    }
    let b: Vec<u8> = (0x8000_0002u32..=0x8000_0004)
        .flat_map(|l| {
            let r = __cpuid(l);
            [r.eax, r.ebx, r.ecx, r.edx]
        })
        .flat_map(u32::to_le_bytes)
        .collect();
    String::from_utf8_lossy(&b).trim_matches(['\0', ' ']).to_string()
}

#[derive(Default)]
pub struct Cpu {
    /// with the offset of this processor
    module: Option<(Module, f32)>,
    /// not loaded again before this
    again: Option<Instant>,
}

impl Cpu {
    fn read(&mut self) -> Option<f32> {
        if self.module.is_none() && self.again.is_none_or(|t| Instant::now() >= t) {
            self.again = Some(Instant::now() + Duration::from_secs(30));
            self.module = Module::load(MODULE, w!(r"Global\Access_PCI")).ok().map(|m| (m, offset(&name())));
        }
        let (m, offset) = self.module.as_ref()?;
        // Ok(None): PawnIO itself refuses, as after its update
        let Some(o) = m.in_turn(|| Ok(m.call(s!("ioctl_read_smn"), &[TEMPERATURE], 1).ok())).ok()? else {
            self.module = None;
            return None;
        };
        Some(degrees(o[0] as u32, *offset)).filter(|t| (1.0..=125.0).contains(t))
    }

    /// The processor's own word in place of what the motherboard heard of it.
    pub fn add_to(&mut self, s: &mut Sensors) {
        if let Some(value) = self.read() {
            put(s, value);
        }
    }
}

fn put(s: &mut Sensors, value: f32) {
    s.temps.retain(|t| t.name != "CPU");
    s.temps.insert(0, Reading { name: "CPU".into(), value });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_register() {
        assert_eq!(degrees(413 << 21, 0.0), 51.625);
        assert_eq!(degrees(800 << 21 | 1 << 19, 0.0), 51.0);
        assert_eq!(degrees(800 << 21 | 3 << 16, 0.0), 51.0);
        assert_eq!(degrees(500 << 21, offset("AMD Ryzen 7 2700X Eight-Core Processor")), 52.5);
        assert_eq!(offset("AMD Ryzen 5 5600 6-Core Processor"), 0.0);
        assert!(!name().is_empty());
    }

    #[test]
    fn it_replaces_the_boards_word() {
        let r = |n: &str, value| Reading { name: n.into(), value };
        let mut s = Sensors { temps: vec![r("CPU", 40.0), r("Motherboard", 33.0)], ..Default::default() };
        put(&mut s, 51.5);
        assert_eq!(s.temps, [r("CPU", 51.5), r("Motherboard", 33.0)]);
    }
}
