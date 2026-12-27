//! Cooler Master keyboards of the first two generations, and where their keys are. After OpenRGB's
//! CMKeyboardV1Controller, CMKeyboardV2Controller and CMKeyboardDevices; the authors are in coolermaster.

use super::{Driver, Link, Rgb, Zone, coolermaster::Talk, fixed};

/// The keyboard's number of each light, row by row with the keys of ANSI and ISO, then lights that are not keys.
pub struct Keys {
    leds: &'static [u8],
    cols: Cols,
}

enum Cols {
    Of(&'static [u8]),
    /// the numbers run down the columns, so many in each, the first ones less by the second number
    Every(u8, u8),
}

impl Keys {
    fn columns(&self) -> Vec<u8> {
        match self.cols {
            Cols::Of(c) => c.to_vec(),
            Cols::Every(n, shift) => self.leds.iter().map(|k| (k + shift) / n).collect(),
        }
    }

    /// The colours by the keyboard's numbers, black where there is no key.
    fn map(&self, colors: &[Rgb]) -> [u8; 3 * 256] {
        let mut b = [0; 3 * 256];
        for (k, c) in self.leds.iter().zip(colors) {
            b[3 * usize::from(*k)..][..3].copy_from_slice(c);
        }
        b
    }
}

/// What a keyboard of the second generation gets before the colours of every frame.
#[derive(Clone, Copy)]
pub enum Start {
    /// a long start and a layer
    Long(u8),
    Profile(u8),
    /// profile 5 and a layer
    Fifth(u8),
    /// its effects and layer 1
    Effects,
    /// layer 10 written shorter
    Short,
}

/// Milliseconds for an answer. OpenRGB waits for it without an end.
const ANSWER: u32 = 100;
/// So many missing answers, and it is let go for a while.
const MISSED: u32 = 5;

pub fn first(w: Link, keys: &'static Keys) -> Result<Box<dyn Driver>, String> {
    let w = Talk::strict(w, ANSWER, MISSED);
    w.ask(&[0x41])?;
    w.ask(&[0x01, 0x02])?; // the firmware
    Ok(Box::new(First { w, keys, begun: false }))
}

pub fn second(w: Link, keys: &'static Keys, start: Start) -> Result<Box<dyn Driver>, String> {
    let w = Talk::strict(w, ANSWER, MISSED);
    w.ask(&[0x41])?;
    w.ask(&[0x12, 0x20])?; // the firmware
    Ok(Box::new(Second { w, keys, start, own: None, begun: false }))
}

struct First {
    w: Talk,
    keys: &'static Keys,
    begun: bool,
}

impl Driver for First {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("Keyboard", self.keys.leds.len() as u32)]
    }

    fn columns(&self) -> Vec<u8> {
        self.keys.columns()
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        self.w.ask(&[0x41, 0x02]).map(|_| ())
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.w.ask(&[0x41, 0x02])?;
        for (i, part) in (0u8..8).zip(self.keys.map(colors).chunks(48)) {
            self.w.ask(&[&[0xc0, 0x02, 2 * i, 0], part].concat())?;
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.begun) { self.w.ask(&[0x41]).map(|_| ()) } else { Ok(()) }
    }
}

impl Drop for First {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

struct Second {
    w: Talk,
    keys: &'static Keys,
    start: Start,
    /// the profile it had before us
    own: Option<u8>,
    begun: bool,
}

impl Second {
    fn all(&self, reports: &[&[u8]]) -> Result<(), String> {
        reports.iter().try_for_each(|r| self.w.ask(r).map(|_| ()))
    }

    fn layer(&self, n: u8) -> Result<(), String> {
        self.all(&[&[0x56, 0x81, 0, 0, 0x01, 0, 0, 0, n, 0, 0, 0, 0xbb, 0xbb, 0xbb, 0xbb]])
    }

    fn start(&self) -> Result<(), String> {
        match self.start {
            Start::Long(n) => {
                self.all(&[&[0x12], &[0x12, 0x20], &[0x12, 0x01], &[0x12, 0x22], &[0x42, 0, 0, 0, 0x01, 0, 0, 0x01, 0x01], &[0x43, 0, 0, 0, 0x01]])?;
                self.layer(n)
            }
            Start::Profile(p) => self.all(&[&[0x51, 0, 0, 0, p]]),
            Start::Fifth(n) => {
                self.all(&[&[0x51, 0, 0, 0, 0x05]])?;
                self.layer(n)
            }
            Start::Effects => {
                self.all(&[&[0x41, 0x80]])?;
                self.layer(0x01)
            }
            Start::Short => self.all(&[&[0x56, 0x81, 0, 0, 0x01, 0, 0, 0, 0x0a, 0, 0, 0, 0xbb, 0xbb, 0xbb]]),
        }
    }
}

/// Shows what was sent.
const APPLY: &[u8] = &[0x51, 0x28, 0, 0, 0xff];

impl Driver for Second {
    fn zones(&self) -> Vec<Zone> {
        vec![fixed("Keyboard", self.keys.leds.len() as u32)]
    }

    fn columns(&self) -> Vec<u8> {
        self.keys.columns()
    }

    fn take_control(&mut self) -> Result<(), String> {
        self.begun = true;
        self.all(&[&[0x41, 0x80]])?;
        // which profile is on; not one of the user's five: ours, left on by a program that crashed
        let now = self.w.ask(&[0x52])?.filter(|r| r.len() > 5 && r[1..3] == [0x52, 0]).map(|r| r[5]).filter(|p| (1..=5).contains(p));
        self.own = self.own.or(now);
        self.all(&[&[0x56, 0x81, 0, 0, 0x01, 0, 0, 0, 0x01, 0, 0, 0, 0x88, 0x88, 0x88, 0x88], &[0x41, 0x80], APPLY])
    }

    fn write(&mut self, colors: &[Rgb]) -> Result<(), String> {
        self.all(&[&[0x41, 0x05]])?;
        self.start()?;
        let map = self.keys.map(colors);
        let (head, rest) = map[..40 + 9 * 60].split_at(40);
        self.w.ask(&[&[0x56, 0x83, 0, 0, 0x01, 0, 0, 0, 0x80, 0x01, 0, 0xc1, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0], head].concat())?;
        for (i, part) in (1u8..).zip(rest.chunks(60)) {
            self.w.ask(&[&[0x56, 0x83, i, 0], part].concat())?;
        }
        self.all(&[APPLY])
    }

    fn release(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.begun) {
            return Ok(());
        }
        if let (Some(p), Start::Profile(_) | Start::Fifth(_)) = (self.own, self.start) {
            self.all(&[&[0x51, 0, 0, 0, p]])?;
        }
        self.all(&[&[0x41]])
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// The white Pro L too, as in OpenRGB.
#[rustfmt::skip]
pub static PRO_S: Keys = Keys { leds: &[
    96, 97, 98, 99, 104, 105, 106, 112, 113, 114, 67, 68, 69, 102, 103, 107,
    0, 1, 8, 9, 16, 17, 24, 25, 32, 33, 40, 41, 48, 49, 56, 57, 64,
    2, 3, 10, 11, 18, 19, 26, 27, 34, 35, 42, 43, 50, 51, 58, 59, 66,
    4, 5, 12, 13, 20, 21, 28, 29, 36, 37, 44, 45, 89, 52,
    6, 100, 7, 14, 15, 22, 23, 30, 31, 38, 39, 46, 47, 61,
    91, 90, 92, 93, 94, 60, 95, 54, 63, 62, 70,
], cols: Cols::Of(&[
    0, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 17,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 17,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 16,
    0, 1, 2, 6, 10, 11, 12, 13, 15, 16, 17,
]) };

/// The last row is P1 to P4.
#[rustfmt::skip]
pub static PRO_L: Keys = Keys { leds: &[
    11, 22, 30, 25, 27, 7, 51, 57, 62, 86, 87, 83, 85, 79, 72, 0,
    14, 15, 23, 31, 39, 38, 46, 47, 55, 63, 71, 70, 54, 81, 3, 1, 2, 100, 108, 116, 118,
    9, 8, 16, 24, 32, 33, 41, 40, 48, 56, 64, 65, 49, 82, 94, 92, 88, 96, 104, 112, 110,
    17, 10, 18, 26, 34, 35, 43, 42, 50, 58, 66, 67, 68, 84, 97, 105, 113,
    73, 19, 12, 20, 28, 36, 37, 45, 44, 52, 60, 69, 74, 80, 98, 106, 114, 111,
    6, 90, 75, 91, 77, 78, 61, 4, 95, 93, 5, 107, 115,
    101, 109, 117, 119,
], cols: Cols::Of(&[
    0, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 17, 18, 19, 20, 21,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 17, 18, 19, 20, 21,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 18, 19, 20,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 16, 18, 19, 20, 21,
    0, 1, 2, 6, 10, 11, 12, 13, 15, 16, 17, 18, 20,
    18, 19, 20, 21,
]) };

/// Cooler Master SK622, with its lights around the edge.
#[rustfmt::skip]
pub static SK622: Keys = Keys { leds: &[
    8, 15, 22, 29, 36, 43, 50, 57, 64, 71, 78, 85, 92, 106,
    9, 23, 30, 37, 44, 51, 58, 65, 72, 79, 86, 93, 100,
    10, 24, 31, 38, 45, 52, 59, 66, 73, 80, 87, 94, 101, 108,
    11, 18, 25, 32, 39, 46, 53, 60, 67, 74, 81, 88, 95, 102, 109,
    12, 19, 26, 54, 82, 89, 96, 103, 110,
    7, 14, 21, 28, 35, 42, 49, 56, 63, 70, 77, 84, 91, 98, 105, 0, 1, 2, 3, 4, 112, 113, 114, 115, 116, 6, 20, 27, 34, 41, 48, 55, 62, 69, 76, 83, 90, 97, 104, 111, 118,
], cols: Cols::Every(7, 0) };

#[rustfmt::skip]
pub static SK630: Keys = Keys { leds: &[
    9, 33, 41, 49, 57, 73, 81, 89, 97, 105, 113, 121, 129, 137, 145, 153,
    10, 26, 34, 42, 50, 58, 66, 74, 82, 90, 98, 106, 114, 130, 138, 146, 154,
    11, 27, 35, 43, 51, 59, 67, 75, 83, 91, 99, 107, 115, 131, 139, 147, 155,
    12, 28, 36, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 132,
    13, 21, 29, 37, 45, 53, 61, 69, 77, 85, 93, 101, 133, 149,
    14, 22, 30, 62, 94, 102, 110, 134, 142, 150, 158,
], cols: Cols::Every(8, 0) };

#[rustfmt::skip]
pub static SK650: Keys = Keys { leds: &[
    0, 24, 32, 40, 48, 64, 72, 80, 88, 96, 104, 112, 120, 128, 136, 144,
    1, 17, 25, 33, 41, 49, 57, 65, 73, 81, 89, 97, 105, 121, 129, 137, 145, 153, 161, 169, 177,
    2, 18, 26, 34, 42, 50, 58, 66, 74, 82, 90, 98, 106, 122, 130, 138, 146, 154, 162, 170, 178,
    3, 19, 27, 35, 43, 51, 59, 67, 75, 83, 91, 99, 107, 123, 155, 163, 171,
    4, 20, 28, 36, 44, 52, 60, 68, 76, 84, 92, 100, 124, 140, 156, 164, 172, 180,
    5, 13, 21, 53, 85, 93, 101, 125, 133, 141, 149, 165, 173,
], cols: Cols::Every(8, 0) };

/// The SK653 too: OpenRGB gives it this map, one of its own is there but not used.
#[rustfmt::skip]
pub static SK652: Keys = Keys { leds: &[
    9, 33, 41, 49, 57, 73, 81, 89, 97, 105, 113, 121, 129, 137, 145, 153,
    10, 26, 34, 42, 50, 58, 66, 74, 82, 90, 98, 106, 114, 130, 138, 146, 154, 162, 170, 178, 186,
    11, 27, 35, 43, 51, 59, 67, 75, 83, 91, 99, 107, 115, 131, 139, 147, 155, 163, 171, 179, 187,
    12, 28, 36, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 132, 164, 172, 180,
    13, 21, 29, 37, 45, 53, 61, 69, 77, 85, 93, 101, 133, 149, 165, 173, 181, 189,
    14, 22, 30, 62, 94, 102, 110, 134, 142, 150, 158, 174, 182,
], cols: Cols::Every(8, 0) };

#[rustfmt::skip]
pub static MK730: Keys = Keys { leds: &[
    7, 28, 35, 42, 49, 63, 70, 77, 84, 91, 98, 105, 112, 119, 126, 133,
    8, 22, 29, 36, 43, 50, 57, 64, 71, 78, 85, 92, 99, 113, 120, 127, 134,
    9, 23, 30, 37, 44, 51, 58, 65, 72, 79, 86, 93, 100, 114, 121, 128, 135,
    10, 24, 31, 38, 45, 52, 59, 66, 73, 80, 87, 94, 108, 115,
    11, 18, 25, 32, 39, 46, 53, 60, 67, 74, 81, 88, 116, 130,
    12, 19, 26, 54, 82, 89, 96, 117, 124, 131, 138,
    1, 2, 3, 4, 141, 142, 143, 144, 13, 20, 27, 34, 41, 55, 62, 69, 76, 90, 104, 111, 118, 125,
], cols: Cols::Every(7, 0) };

/// Without Num Lock: its number is not known.
#[rustfmt::skip]
pub static MK750: Keys = Keys { leds: &[
    7, 28, 35, 42, 49, 63, 70, 77, 84, 91, 98, 105, 112, 119, 136, 133,
    8, 22, 29, 36, 43, 50, 57, 64, 71, 78, 85, 92, 99, 113, 120, 127, 134, 148, 155, 162,
    9, 23, 30, 37, 44, 51, 58, 65, 72, 79, 86, 93, 100, 114, 121, 128, 135, 142, 149, 156, 163,
    10, 24, 31, 38, 45, 52, 59, 66, 73, 80, 87, 94, 108, 115, 143, 150, 157,
    11, 18, 25, 32, 39, 46, 53, 60, 67, 74, 81, 88, 116, 130, 144, 151, 158, 165,
    12, 19, 26, 54, 82, 89, 96, 117, 124, 131, 138, 152, 159,
    140, 147, 154, 161, 1, 2, 3, 4, 170, 171, 172, 173, 20, 27, 34, 41, 55, 62, 69, 76, 83, 90, 104, 111, 118, 125, 132, 146, 153, 160,
], cols: Cols::Every(7, 0) };

#[rustfmt::skip]
pub static CK530: Keys = Keys { leds: &[
    6, 21, 27, 34, 41, 55, 62, 69, 76, 83, 90, 97, 104, 111, 118, 125,
    7, 15, 22, 28, 35, 42, 49, 56, 63, 70, 77, 84, 91, 105, 112, 119, 126,
    8, 16, 23, 29, 36, 43, 50, 57, 64, 71, 78, 85, 92, 106, 113, 120, 127,
    9, 17, 24, 30, 37, 44, 51, 58, 65, 72, 79, 86, 93, 107,
    10, 18, 25, 31, 38, 45, 52, 59, 66, 73, 80, 87, 108, 122,
    11, 12, 19, 46, 74, 81, 88, 109, 116, 123, 130,
], cols: Cols::Every(7, 1) };

#[rustfmt::skip]
pub static CK530_V2: Keys = Keys { leds: &[
    7, 28, 35, 42, 49, 63, 70, 77, 84, 91, 98, 105, 112, 119, 126, 133,
    8, 22, 29, 36, 43, 50, 57, 64, 71, 78, 85, 92, 99, 113, 120, 127, 134,
    9, 23, 30, 37, 44, 51, 58, 65, 72, 79, 86, 93, 100, 114, 121, 128, 135,
    10, 24, 31, 38, 45, 52, 59, 66, 73, 80, 87, 94, 108, 115,
    11, 18, 25, 32, 39, 46, 53, 60, 67, 74, 88, 81, 116, 130,
    12, 19, 26, 54, 82, 89, 96, 117, 124, 131, 138,
], cols: Cols::Every(7, 0) };

#[rustfmt::skip]
pub static CK550_V2: Keys = Keys { leds: &[
    0, 18, 24, 30, 36, 48, 54, 60, 66, 72, 78, 84, 90, 96, 102, 108,
    1, 13, 19, 25, 31, 37, 43, 49, 55, 61, 67, 73, 79, 91, 97, 103, 109, 115, 121, 127, 133,
    2, 14, 20, 26, 32, 38, 44, 50, 56, 62, 68, 74, 80, 92, 98, 104, 110, 116, 122, 128, 134,
    3, 15, 21, 27, 33, 39, 45, 51, 57, 63, 69, 75, 87, 93, 117, 123, 129,
    4, 10, 16, 22, 28, 34, 40, 46, 52, 58, 64, 70, 94, 106, 118, 124, 130, 136,
    5, 11, 17, 41, 65, 71, 77, 95, 101, 107, 113, 125, 131,
    120, 126, 132,
], cols: Cols::Every(6, 0) };

#[rustfmt::skip]
pub static CK552: Keys = Keys { leds: &[
    0, 18, 24, 30, 36, 48, 54, 60, 66, 72, 78, 84, 90, 96, 102, 108,
    1, 13, 19, 25, 31, 37, 43, 49, 55, 61, 67, 73, 79, 91, 97, 103, 109, 115, 121, 127, 133,
    2, 14, 20, 26, 32, 38, 44, 50, 56, 62, 68, 74, 80, 92, 98, 104, 110, 116, 122, 128, 134,
    3, 15, 21, 27, 33, 39, 45, 51, 57, 63, 69, 75, 81, 93, 117, 123, 129,
    4, 10, 16, 22, 28, 34, 40, 46, 52, 58, 64, 70, 94, 106, 118, 124, 130, 136,
    5, 11, 17, 41, 65, 71, 77, 95, 101, 107, 113, 125, 131,
], cols: Cols::Every(6, 0) };

#[cfg(test)]
mod tests {
    use super::{super::tests::Fake, *};

    fn awake() -> Fake {
        let w = Fake::default();
        w.0.borrow_mut().awake = true;
        w
    }

    #[test]
    fn a_silent_keyboard_is_let_go() {
        let w = awake();
        let mut d = second(Box::new(w.clone()), &SK622, Start::Long(9)).unwrap();
        d.take_control().unwrap();
        w.0.borrow_mut().awake = false;
        assert!(d.write(&[]).is_err());
    }

    #[test]
    fn the_users_profile_comes_back() {
        for (was, back) in [(2, Some(2)), (0x0c, None)] {
            let w = awake();
            let mut d = second(Box::new(w.clone()), &SK630, Start::Profile(0x0c)).unwrap();
            w.0.borrow_mut().replies.push((vec![0, 0x52], vec![0, 0x52, 0, 0, 0, was]));
            d.take_control().unwrap();
            d.write(&[]).unwrap();
            sent(&w);
            d.release().unwrap();
            let want = back.map(|p| vec![0, 0x51, 0, 0, 0, p]).into_iter().chain([vec![0, 0x41]]).collect::<Vec<_>>();
            assert_eq!(sent(&w), want);
        }
    }

    fn sent(w: &Fake) -> Vec<Vec<u8>> {
        std::mem::take(&mut w.0.borrow_mut().sent)
    }

    fn colors(n: usize) -> Vec<Rgb> {
        (0..n).map(|i| [i as u8 + 1, 100, 255 - i as u8]).collect()
    }

    /// Every key's colour is in the frame at its number and nothing else is.
    fn check(keys: &Keys, c: &[Rgb], frame: &[u8]) {
        for (i, got) in frame.chunks(3).enumerate() {
            let want = keys.leds.iter().position(|k| usize::from(*k) == i).map_or([0; 3], |k| c[k]);
            assert_eq!(got, &want[..got.len()], "number {i}");
        }
        assert!(keys.leds.iter().all(|k| 3 * usize::from(*k) + 3 <= frame.len()));
    }

    #[test]
    fn first_generation() {
        for keys in [&PRO_S, &PRO_L] {
            let w = awake();
            let mut d = first(Box::new(w.clone()), keys).unwrap();
            assert_eq!(sent(&w), [vec![0, 0x41], vec![0, 0x01, 0x02]]);
            d.take_control().unwrap();
            assert_eq!(sent(&w), [[0, 0x41, 0x02]]);
            let c = colors(keys.leds.len());
            d.write(&c).unwrap();
            let s = sent(&w);
            assert_eq!((s.len(), &s[0][..]), (9, &[0, 0x41, 0x02][..]));
            for (i, r) in s[1..].iter().enumerate() {
                assert_eq!((r.len(), &r[..5]), (53, &[0, 0xc0, 0x02, 2 * i as u8, 0][..]));
            }
            check(keys, &c, &s[1..].iter().flat_map(|r| r[5..].to_vec()).collect::<Vec<_>>());
            d.release().unwrap();
            d.release().unwrap();
            assert_eq!(sent(&w), [[0, 0x41]]);
        }
    }

    #[test]
    fn second_generation() {
        let long: &[&[u8]] = &[&[0x12], &[0x12, 0x20], &[0x12, 1], &[0x12, 0x22], &[0x42, 0, 0, 0, 1, 0, 0, 1, 1], &[0x43, 0, 0, 0, 1]];
        let layer = |n| vec![0x56, 0x81, 0, 0, 1, 0, 0, 0, n, 0, 0, 0, 0xbb, 0xbb, 0xbb, 0xbb];
        let after = |a: &[&[u8]], n| a.iter().map(|r| r.to_vec()).chain([layer(n)]).collect::<Vec<_>>();
        let cases: [(&'static Keys, Start, Vec<Vec<u8>>); 10] = [
            (&SK622, Start::Long(9), after(long, 9)),
            (&SK652, Start::Long(0x0c), after(long, 0x0c)),
            (&SK630, Start::Profile(0x0c), vec![vec![0x51, 0, 0, 0, 0x0c]]),
            (&SK650, Start::Profile(0x0c), vec![vec![0x51, 0, 0, 0, 0x0c]]),
            (&MK730, Start::Fifth(0x0a), after(&[&[0x51, 0, 0, 0, 5]], 0x0a)),
            (&CK530, Start::Fifth(0x0a), after(&[&[0x51, 0, 0, 0, 5]], 0x0a)),
            (&CK530_V2, Start::Fifth(0x0a), after(&[&[0x51, 0, 0, 0, 5]], 0x0a)),
            (&CK550_V2, Start::Fifth(9), after(&[&[0x51, 0, 0, 0, 5]], 9)),
            (&CK552, Start::Effects, after(&[&[0x41, 0x80]], 1)),
            (&MK750, Start::Short, vec![layer(0x0a)[..15].to_vec()]),
        ];
        for (keys, start, want) in cases {
            let w = awake();
            let mut d = second(Box::new(w.clone()), keys, start).unwrap();
            assert_eq!(sent(&w), [vec![0, 0x41], vec![0, 0x12, 0x20]]);
            d.take_control().unwrap();
            let mode = vec![0, 0x56, 0x81, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0x88, 0x88, 0x88, 0x88];
            assert_eq!(sent(&w), [vec![0, 0x41, 0x80], vec![0, 0x52], mode, vec![0, 0x41, 0x80], vec![0, 0x51, 0x28, 0, 0, 0xff]]);
            let c = colors(keys.leds.len());
            d.write(&c).unwrap();
            let mut s = sent(&w);
            assert_eq!(s.remove(0), [0, 0x41, 0x05]);
            assert_eq!(s.pop().unwrap(), [0, 0x51, 0x28, 0, 0, 0xff]);
            let data = s.split_off(want.len());
            assert_eq!(s.iter().map(|r| r[1..].to_vec()).collect::<Vec<_>>(), want);
            assert_eq!(data.len(), 10);
            assert_eq!(data[0][..25], [0, 0x56, 0x83, 0, 0, 1, 0, 0, 0, 0x80, 1, 0, 0xc1, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
            for (i, r) in data.iter().enumerate() {
                assert_eq!((r.len(), &r[..4]), (65, &[0, 0x56, 0x83, i as u8][..]));
            }
            let frame = [&data[0][25..], &data[1..].iter().flat_map(|r| r[5..].to_vec()).collect::<Vec<_>>()].concat();
            check(keys, &c, &frame);
            d.release().unwrap();
            assert_eq!(sent(&w), [[0, 0x41]]);
        }
    }

    #[test]
    fn keys_are_told_apart_and_run_to_the_right() {
        for (name, k, rows, wide) in [
            ("Pro S", &PRO_S, &[16, 17, 17, 14, 14, 11][..], 18),
            ("Pro L", &PRO_L, &[16, 21, 21, 17, 18, 13], 22),
            ("SK622", &SK622, &[14, 13, 14, 15, 9], 17),
            ("SK630", &SK630, &[16, 17, 17, 14, 14, 11], 20),
            ("SK650", &SK650, &[16, 21, 21, 17, 18, 13], 23),
            ("SK652", &SK652, &[16, 21, 21, 17, 18, 13], 24),
            ("MK730", &MK730, &[16, 17, 17, 14, 14, 11], 21),
            ("MK750", &MK750, &[16, 20, 21, 17, 18, 13], 25),
            ("CK530", &CK530, &[16, 17, 17, 14, 14, 11], 19),
            ("CK530 V2", &CK530_V2, &[16, 17, 17, 14, 14, 11], 20),
            ("CK550 V2", &CK550_V2, &[16, 21, 21, 17, 18, 13], 23),
            ("CK552", &CK552, &[16, 21, 21, 17, 18, 13], 23),
        ] {
            let mut seen = k.leds.to_vec();
            seen.sort();
            seen.dedup();
            assert_eq!(seen.len(), k.leds.len(), "{name}");
            let c = k.columns();
            assert_eq!((c.len(), c.iter().max()), (k.leds.len(), Some(&(wide - 1))), "{name}");
            let mut at = 0;
            for (row, n) in rows.iter().enumerate() {
                // OpenRGB's map of the CK530 V2 has the numbers of "." and "/" the other way round
                assert!(c[at..at + n].is_sorted() || (name, row) == ("CK530 V2", 4), "{name}: {:?}", &c[at..at + n]);
                at += n;
            }
        }
    }
}
