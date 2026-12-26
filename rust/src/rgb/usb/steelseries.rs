//! SteelSeries Apex 3 keyboards. Protocol after OpenRGB's SteelSeriesApexTZoneController and
//! SteelSeriesApex8ZoneController by Edbgon, Chris M, Paul K. Gerke and others (GPL-2.0-or-later).

use super::{Driver, HidIface, Link, Rgb, Zone, fixed, put};

struct Apex3 {
    w: Link,
    /// 10 in the full-size keyboard, 8 in the TKL
    leds: u32,
}

pub fn open_10(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(Apex3 { w, leds: 10 }))
}

pub fn open_8(w: Link, _: &HidIface) -> Result<Box<dyn Driver>, String> {
    Ok(Box::new(Apex3 { w, leds: 8 }))
}

impl Driver for Apex3 {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("Keyboard", self.leds)]
    }

    /// Full brightness; the keyboard's own keys can lower it afterwards.
    fn take_control(&mut self) -> Result<(), String> {
        self.w.write(if self.leds == 10 { &[0, 0x0a, 0, 0x64] } else { &[0, 0x23, 0x10] })
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut r = [0u8; 33];
        (r[1], r[2]) = if self.leds == 10 { (0x0b, 0) } else { (0x21, 0xff) };
        put(&mut r[3..], &colors[..colors.len().min(self.leds as usize)]);
        self.w.write(&r)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    #[test]
    fn reports() {
        let w = Fake::default();
        let mut d = open_10(Box::new(w.clone()), &HidIface::default()).unwrap();
        d.take_control().unwrap();
        d.write(&[[1, 2, 3]; 10]).unwrap();
        let s = &w.0.borrow().sent;
        assert_eq!(s[0], [0, 0x0a, 0, 0x64]);
        assert_eq!(s[1][..6], [0, 0x0b, 0, 1, 2, 3]);
        assert_eq!((s[1].len(), s[1][32]), (33, 3));
    }
}
