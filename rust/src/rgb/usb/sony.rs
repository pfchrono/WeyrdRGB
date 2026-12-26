//! DualSense: the light bar and the five player lights. Report layout after OpenRGB's
//! SonyDualSenseController by Flora Aubry and contributors (GPL-2.0-or-later). Unlike there, only the light
//! fields are marked valid, so the rumble and trigger effects of a game stay as they are.

use super::{Driver, HidIface, Link, Rgb, Zone, fixed};

const PLAYER_LIGHTS: u32 = 5;

struct DualSense {
    w: Link,
    bluetooth: bool,
}

pub fn open(w: Link, h: &HidIface) -> Result<Box<dyn Driver>, String> {
    // over USB the pad is one of several interfaces
    Ok(Box::new(DualSense { w, bluetooth: !h.path.to_lowercase().contains("&mi_") }))
}

impl DualSense {
    /// `body`: the 47 bytes both connections share.
    fn send(&self, body: [u8; 47]) -> Result<(), String> {
        if self.bluetooth { self.w.write(&over_bluetooth(&body)) } else { self.w.write(&[&[0x02], &body[..]].concat()) }
    }
}

fn over_bluetooth(body: &[u8; 47]) -> [u8; 78] {
    let mut r = [0u8; 78];
    (r[0], r[1]) = (0x31, 0x02);
    r[2..49].copy_from_slice(body);
    let sum = crc32(&[&[0xa2], &r[..74]].concat()); // the pad counts the Bluetooth header in
    r[74..].copy_from_slice(&sum.to_le_bytes());
    r
}

fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, x| (0..8).fold(c ^ *x as u32, |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

impl Driver for DualSense {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("Lightbar", 1), fixed("Player LEDs", PLAYER_LIGHTS)]
    }

    fn take_control(&mut self) -> Result<(), String> {
        let mut b = [0u8; 47];
        b[38] = 0x02; // the setup byte below is valid
        b[41] = 0x02; // ends the pad's own blue
        self.send(b)
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let mut b = [0u8; 47];
        b[1] = 0x04 | 0x10; // light bar and player lights are valid
        b[38] = 0x01; // so is the brightness of the player lights: 0, the strongest
        b[43] = 0x20; // no fading in
        for i in 0..PLAYER_LIGHTS as usize {
            b[43] |= u8::from(colors.get(i + 1).is_some_and(|c| *c != [0; 3])) << i;
        }
        b[44..].copy_from_slice(colors.first().unwrap_or(&[0; 3]));
        self.send(b)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    #[test]
    fn crc() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn only_lights_are_touched() {
        let w = Fake::default();
        let mut d = DualSense { w: Box::new(w.clone()), bluetooth: false };
        d.write(&[[1, 2, 3], [9, 0, 0], [0; 3], [0; 3], [0; 3], [0, 0, 1]]).unwrap();
        let r = &w.0.borrow().sent[0];
        assert_eq!(r.len(), 48);
        assert_eq!((r[0], r[1], r[2]), (0x02, 0, 0x14));
        assert!(r[3..39].iter().all(|b| *b == 0));
        assert_eq!(r[44..], [0x31, 1, 2, 3]);
    }

    #[test]
    fn bluetooth_reports_are_signed() {
        let w = Fake::default();
        let mut d = DualSense { w: Box::new(w.clone()), bluetooth: true };
        d.write(&[[1, 2, 3]]).unwrap();
        let r = &w.0.borrow().sent[0];
        assert_eq!((r.len(), r[0], r[3], &r[46..49]), (78, 0x31, 0x14, &[1u8, 2, 3][..]));
        assert_eq!(r[74..], crc32(&[&[0xa2], &r[..74]].concat()).to_le_bytes());
    }
}
