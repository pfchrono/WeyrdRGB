//! Games that use Razer's own library, RzChromaSDK64.dll: it leaves their lights in shared memory, a ring of
//! ten records for each kind of device. This knows what a record means; shared.rs does the reading. Colours
//! in a record are mixed with a fixed table, at a place that comes from the time of writing.
//!
//! The layouts, the table and the captured records in data/ are from neuron (worflor/neuron,
//! crates/neuron-host/src/adapters/chroma_shm.rs, GPL-3.0-or-later, (c) 2026 Woflo Labs), ported and
//! shortened in 2026; see THIRD_PARTY.md.

use std::time::{Duration, Instant};

use super::{COLS, Grid, Live, ROWS, brightest, strip};
use crate::rgb::Rgb;

static KEYS: &[u8; 512] = include_bytes!("data/keystream.bin");

pub const RING: usize = 10;
/// The first record; before it is the number of the next one to be written.
pub const FIRST: usize = 8;

/// Where the records of one kind of device keep what. 0 — they do not have it.
pub struct Layout {
    pub page: &'static str,
    class: u8,
    pub size: usize,
    effect: usize,
    fixed: usize,
    /// place, rows, columns
    grid: (usize, usize, usize),
    /// the effect that means a picture
    picture: u32,
    wave: usize,
    /// one colour, two, or random; the colours follow it
    breath: usize,
    blink: usize,
}

/// In the order of chroma::DEVICES. The time is always in the last 8 bytes.
pub static LAYOUTS: [Layout; 6] = [
    Layout { page: "74164FAD-E73C-4FA1-A9AA-70813315ED9C", class: 0x01, size: 0xB98, effect: 4, fixed: 0x48, grid: (0x4C, 6, 22), picture: 7, wave: 0x0C, breath: 0x18, blink: 0 },
    Layout { page: "8AE08F8C-BE3E-4248-AB01-0B595960EC3E", class: 0x80, size: 0xF0, effect: 4, fixed: 0xE4, grid: (0x18, 1, 5), picture: 7, wave: 0, breath: 0, blink: 0 },
    Layout { page: "0DBE78AC-AC93-408F-A27E-8F61EA067B05", class: 0x02, size: 0x1C0, effect: 8, fixed: 0x1A8, grid: (0x9C, 9, 7), picture: 8, wave: 0x1B0, breath: 0x10, blink: 0x20 },
    Layout { page: "17EFA16B-E476-4E43-A98A-3AA837681741", class: 0x08, size: 0xC0, effect: 4, fixed: 0x28, grid: (0x2C, 1, 15), picture: 7, wave: 0x1C, breath: 0x0C, blink: 0 },
    Layout { page: "CDB274E2-C50A-4425-8076-1E71550CBE8A", class: 0x04, size: 0x40, effect: 4, fixed: 0x30, grid: (0x18, 1, 5), picture: 7, wave: 0, breath: 0, blink: 0 },
    Layout { page: "0FFE5A62-387E-4360-95A3-5D8D4075780D", class: 0x10, size: 0x90, effect: 4, fixed: 0x78, grid: (0x18, 4, 5), picture: 7, wave: 0x80, breath: 0x0C, blink: 0 },
];
/// A keyboard's picture with single keys over it: the effect, the picture, the keys.
const SINGLE: (u32, usize, usize) = (8, 0x25C, 0x46C);

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// nothing, or something only Razer's own service could draw, such as keys that glow when pressed
    Off,
    Still(Box<Grid>),
    /// true — to the left
    Wave(bool),
    Spectrum,
    /// None — random colours
    Breath(Option<[Rgb; 2]>),
    Blink(Rgb),
}

pub fn number(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn plain(b: &[u8], at: usize) -> Option<Rgb> {
    number(b, at).map(|n| [n as u8, (n >> 8) as u8, (n >> 16) as u8])
}

/// The place of the newest complete record, from the number at the start.
pub fn newest(head: u32, size: usize) -> usize {
    FIRST + (head as usize % RING + RING - 1) % RING * size
}

/// None — not a record of this kind.
pub fn record(b: &[u8], l: &Layout) -> Option<Shown> {
    let b = b.get(..l.size)?;
    if (number(b, 0)? >> 16) as u8 != l.class {
        return None;
    }
    let time = usize::from(b[l.size - 8] & 0x7f);
    let from = if time > 0x7c { time - 3 } else { time };
    let mixed = |at: usize| -> Option<[u8; 4]> { number(b, at).map(|n| std::array::from_fn(|i| n.to_le_bytes()[i] ^ KEYS[from + i * 0x81])) };
    let color = |at: usize| mixed(at).map(|c| [c[0], c[1], c[2]]);
    let picture = |one: &dyn Fn(usize) -> Option<Rgb>| -> Option<Shown> {
        let (_, rows, cols) = l.grid;
        let all = (0..rows * cols).map(one).collect::<Option<Vec<_>>>()?;
        Some(Shown::Still(Box::new(std::array::from_fn(|y| std::array::from_fn(|x| all[y * rows / ROWS * cols + x * cols / COLS])))))
    };
    match number(b, l.effect)? {
        e if e == l.picture => picture(&|i| color(l.grid.0 + 4 * i)),
        e if e == SINGLE.0 && l.class == 1 => picture(&|i| {
            let k = mixed(SINGLE.2 + 4 * i)?;
            if k[3] & 1 != 0 { Some([k[0], k[1], k[2]]) } else { color(SINGLE.1 + 4 * i) }
        }),
        6 => color(l.fixed).map(|c| Shown::Still(Box::new([[c; COLS]; ROWS]))),
        1 if l.wave > 0 => Some(Shown::Wave(matches!(number(b, l.wave)?, 2 | 4))),
        2 => Some(Shown::Spectrum),
        3 if l.breath > 0 => {
            let (a, c) = (plain(b, l.breath + 4)?, plain(b, l.breath + 8)?);
            Some(Shown::Breath(match number(b, l.breath)? {
                3 => None,
                2 => Some([a, c]),
                _ => Some([a, a]),
            }))
        }
        // a headset has one colour and no word for how
        3 if l.class == 4 => plain(b, 0x10).map(|c| Shown::Breath(Some([c, c]))),
        4 if l.blink > 0 => plain(b, l.blink).map(Shown::Blink),
        _ => Some(Shown::Off),
    }
}

/// A full colour; once around is 1.
fn hue(h: f32) -> Rgb {
    [0.0, 2.0 / 3.0, 1.0 / 3.0].map(|o| ((((h + o).rem_euclid(1.0) * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0) as u8)
}

impl Shown {
    /// The picture this long after it was sent.
    fn at(&self, t: Duration) -> Option<Grid> {
        let s = t.as_secs_f32();
        let all = |c: Rgb| Some([[c; COLS]; ROWS]);
        match self {
            Shown::Off => None,
            Shown::Still(g) => Some(**g),
            Shown::Spectrum => all(hue(s / 6.0)),
            Shown::Wave(left) => Some([std::array::from_fn(|x| hue(x as f32 / COLS as f32 + if *left { s / 2.0 } else { -s / 2.0 })); ROWS]),
            Shown::Breath(c) => {
                let turn = (s / 4.0) as usize;
                let k = 0.5 - 0.5 * (std::f32::consts::TAU * s / 4.0).cos();
                all(c.map_or_else(|| hue(turn as f32 * 0.37), |c| c[turn % 2]).map(|v| (f32::from(v) * k) as u8))
            }
            Shown::Blink(c) => all(if t.as_millis() / 500 % 2 == 0 { *c } else { [0; 3] }),
        }
    }
}

// ---------- who is there ----------

/// A program and when it came, by the clock of the library.
pub type Client = (u32, u64);

/// The programs that opened the library and did not close it, the newest first. They sign a ring: number,
/// 1 for opened, time. `calls` — those that said by the pipe that they opened it.
pub fn clients(book: &[u8], calls: &[Client]) -> Vec<Client> {
    let mut last: Vec<(u64, u32, bool)> = calls.iter().map(|c| (c.1, c.0, true)).collect();
    for s in book.get(FIRST..).unwrap_or_default().chunks_exact(16) {
        let (Some(pid), Some(open), Some(lo), Some(hi)) = (number(s, 0), number(s, 4), number(s, 8), number(s, 12)) else { continue };
        last.push((u64::from(hi) << 32 | u64::from(lo), pid, open == 1));
    }
    last.sort_by(|a, b| b.cmp(a));
    let mut seen = vec![0];
    last.retain(|x| {
        let new = !seen.contains(&x.1);
        seen.push(x.1);
        new
    });
    last.into_iter().filter(|x| x.2).map(|x| (x.1, x.0)).collect()
}

/// The game whose lights are let in, and what it shows.
pub struct Native {
    game: Option<(Client, String, Instant)>,
    /// by LAYOUTS
    shown: [Option<(Shown, Instant)>; 6],
}

impl Native {
    pub const NEW: Native = Native { game: None, shown: [const { None }; 6] };

    pub fn enter(&mut self, who: Client, name: String, now: Instant) {
        *self = Native { game: Some((who, name, now)), ..Self::NEW };
    }

    /// The game is back: what it showed before is over, on every device.
    pub fn wipe(&mut self) {
        self.shown = Self::NEW.shown;
    }

    pub fn show(&mut self, device: usize, s: Shown, now: Instant) {
        // the same again: a wave goes on
        if self.shown[device].as_ref().is_none_or(|x| x.0 != s) {
            self.shown[device] = Some((s, now));
        }
    }

    fn key(who: &Client) -> String {
        format!("native:{}:{}", who.0, who.1)
    }

    pub fn there(&self) -> Vec<(Instant, String)> {
        self.game.iter().map(|(who, _, start)| (*start, Self::key(who))).collect()
    }

    pub fn picture(&self, key: &str, now: Instant) -> Option<Live> {
        let (_, name, _) = self.game.as_ref().filter(|g| Self::key(&g.0) == key)?;
        let all: Vec<Grid> = self.shown.iter().flatten().filter_map(|(s, t)| s.at(now.saturating_duration_since(*t))).collect();
        Some(Live { name: name.clone(), strip: strip(brightest(&all)?, [0; 3]) })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const KEYBOARD: &[u8] = include_bytes!("data/live-keyboard.bin");
    const OTHERS: [&[u8]; 4] = [include_bytes!("data/live-chroma-link.bin"), include_bytes!("data/live-mouse.bin"), include_bytes!("data/live-mousepad.bin"), include_bytes!("data/live-headset.bin")];

    fn read(ring: &[u8], l: &Layout) -> Option<Shown> {
        record(&ring[newest(number(ring, 0).unwrap(), l.size)..], l)
    }

    /// Records Overwatch wrote during a match.
    #[test]
    fn a_real_game() {
        let Some(Shown::Still(g)) = read(KEYBOARD, &LAYOUTS[0]) else { panic!() };
        // W, A, S, D and the background
        assert_eq!([g[2][3], g[3][2], g[3][3], g[3][4], g[0][0]], [[222, 153, 0], [222, 153, 0], [222, 153, 0], [222, 153, 0], [30, 24, 19]]);
        for (ring, l) in OTHERS.iter().zip(&LAYOUTS[1..]) {
            let Some(Shown::Still(g)) = read(ring, l) else { panic!("{}", l.page) };
            // the last lights of Chroma Link are at half strength
            assert_eq!((g[0][0], g[5][21]), ([121, 97, 78], if l.class == 0x80 { [60, 48, 39] } else { [121, 97, 78] }), "{}", l.page);
        }
        assert!(read(OTHERS[1], &LAYOUTS[2]).is_some() && record(&OTHERS[1][FIRST..], &LAYOUTS[4]).is_none());
        assert!(record(&KEYBOARD[FIRST..100], &LAYOUTS[0]).is_none());
    }

    fn made(l: &Layout, effect: u32, fields: &[(usize, u32)]) -> Vec<u8> {
        let mut b = vec![0; l.size];
        for (at, v) in [(0, u32::from(l.class) << 16 | 0xffff), (l.effect, effect)].iter().chain(fields) {
            b[*at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn effects_with_a_name() {
        let k = &LAYOUTS[0];
        assert_eq!(record(&made(k, 1, &[(0x0C, 2)]), k), Some(Shown::Wave(true)));
        assert_eq!(record(&made(k, 3, &[(0x18, 2), (0x1C, 255), (0x20, 0xff0000)]), k), Some(Shown::Breath(Some([[255, 0, 0], [0, 0, 255]]))));
        assert_eq!(record(&made(k, 3, &[(0x18, 3)]), k), Some(Shown::Breath(None)));
        let m = &LAYOUTS[2];
        assert_eq!(record(&made(m, 4, &[(0x20, 0x00ff00)]), m), Some(Shown::Blink([0, 255, 0])));
        let h = &LAYOUTS[4];
        assert_eq!(record(&made(h, 3, &[(0x10, 255)]), h), Some(Shown::Breath(Some([[255, 0, 0]; 2]))));
        for (e, l) in [(0, k), (5, k), (13, k), (99, k), (3, &LAYOUTS[1]), (1, &LAYOUTS[4])] {
            assert_eq!(record(&made(l, e, &[]), l), Some(Shown::Off));
        }
        // every time of writing stays inside the table
        for t in 0..=255 {
            let mut b = made(k, 8, &[]);
            b[k.size - 8] = t;
            assert!(record(&b, k).is_some());
        }
        let ms = Duration::from_millis;
        assert_eq!([hue(0.0), hue(1.0 / 3.0), hue(2.0 / 3.0)], [[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
        assert_eq!(Shown::Blink([9; 3]).at(ms(600)).unwrap()[0][0], [0; 3]);
        assert_eq!(Shown::Breath(Some([[200; 3], [100; 3]])).at(ms(6000)).unwrap()[0][0], [100; 3]);
        assert!(Shown::Off.at(ms(1)).is_none());
    }

    pub fn sign(slots: &[(u32, u32, u64)]) -> Vec<u8> {
        let mut b = vec![0; 168];
        for (s, (pid, open, t)) in b[FIRST..].chunks_exact_mut(16).zip(slots) {
            s[..4].copy_from_slice(&pid.to_le_bytes());
            s[4..8].copy_from_slice(&open.to_le_bytes());
            s[8..].copy_from_slice(&t.to_le_bytes());
        }
        b
    }

    #[test]
    fn who_signed() {
        assert_eq!(clients(&include_bytes!("data/session-table.bin")[..168], &[]), [(0x1310, 0x0cb7_b3f6)]);
        // 7 closed the library, 5 opened it again
        assert_eq!(clients(&sign(&[(7, 1, 10), (5, 1, 20), (7, 0, 30), (5, 0, 40), (5, 1, 50), (6, 1, 45)]), &[]), [(5, 50), (6, 45)]);
        // 8 called and closed the library later, 9 called after it
        assert_eq!(clients(&sign(&[(8, 0, 30), (9, 0, 30)]), &[(8, 20), (9, 40)]), [(9, 40)]);
        assert!(clients(&[], &[]).is_empty() && clients(&[0; 168], &[]).is_empty());
    }

    #[test]
    fn what_is_shown() {
        let (mut n, t) = (Native::NEW, Instant::now());
        n.enter((5, 1), "Game".into(), t);
        let key = n.there()[0].1.clone();
        assert!(n.picture(&key, t).is_none());
        n.show(0, Shown::Still(Box::new([[[0; 3]; COLS]; ROWS])), t);
        n.show(2, Shown::Blink([255, 0, 0]), t);
        assert_eq!(n.picture(&key, t).unwrap().strip[0], [1.0, 0.0, 0.0], "a dark keyboard does not hide the mouse");
        n.show(2, Shown::Blink([255, 0, 0]), t + Duration::from_millis(600)); // no new start
        assert_eq!(n.picture(&key, t + Duration::from_millis(600)).unwrap().strip[0], [0.0; 3]);
        n.enter((6, 2), "Other".into(), t);
        assert!(n.picture(&key, t).is_none());
    }

    #[test]
    fn a_game_that_is_back() {
        let (mut n, now) = (Native::NEW, Instant::now());
        n.enter((7, 5), "Game".into(), now);
        let key = n.there()[0].1.clone();
        let one = |c| Shown::Still(Box::new([[c; COLS]; ROWS]));
        n.show(0, one([200; 3]), now);
        assert!(n.picture(&key, now).is_some());
        n.wipe();
        assert!(n.picture(&key, now).is_none());
        // the dark one on another device counts now
        n.show(2, one([9; 3]), now);
        assert_eq!(n.picture(&key, now).unwrap().strip, strip(&[[[9; 3]; COLS]; ROWS], [0; 3]));
    }
}
