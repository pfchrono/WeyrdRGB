//! Where keys sit in the 6 × 22 picture of a keyboard.

/// Rows of HID key codes, 0 — no key there.
const MAP: [[u8; 22]; 6] = [
    [0, 41, 0, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 0, 0, 0, 0],
    [0, 53, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 45, 46, 42, 73, 74, 75, 83, 84, 85, 86],
    [0, 43, 20, 26, 8, 21, 23, 28, 24, 12, 18, 19, 47, 48, 49, 76, 77, 78, 95, 96, 97, 87],
    [0, 57, 4, 22, 7, 9, 10, 11, 13, 14, 15, 51, 52, 50, 40, 0, 0, 0, 92, 93, 94, 0],
    [0, 225, 100, 29, 27, 6, 25, 5, 17, 16, 54, 55, 56, 0, 229, 0, 82, 0, 89, 90, 91, 88],
    [0, 224, 227, 226, 0, 0, 0, 44, 0, 0, 0, 230, 0, 101, 228, 80, 81, 79, 0, 98, 99, 0],
];

/// Row and column of a key.
pub fn place(hid: u8) -> Option<(usize, usize)> {
    (hid != 0).then(|| MAP.iter().enumerate().find_map(|(y, r)| Some((y, r.iter().position(|k| *k == hid)?))))?
}

/// The keys of a named zone, in the order they light up in.
pub fn zone(name: &str) -> Vec<u8> {
    let rows = |x: std::ops::Range<usize>| MAP[1..].iter().flat_map(|r| r[x.clone()].to_vec()).filter(|k| *k != 0).collect();
    match name {
        "function-keys" => (58..=69).collect(),
        "number-keys" => (30..=39).collect(),
        "main-keyboard" => rows(0..15),
        "keypad" => rows(18..22),
        "nav-cluster" => vec![73, 74, 75, 76, 77, 78],
        "arrows" => vec![80, 81, 82, 79],
        "all" => MAP.iter().flatten().copied().filter(|k| *k != 0).collect(),
        "keypad-nums" => (89..=98).collect(),
        "q-row" => MAP[2][1..15].to_vec(),
        "a-row" => MAP[3][1..15].to_vec(),
        "z-row" => MAP[4][1..15].iter().copied().filter(|k| *k != 0).collect(),
        "esc" => vec![41],
        "logo" | "macro-keys" | "all-macro-keys" => Vec::new(),
        // single keys: "a", "7", "f5", ...
        _ => match (name.as_bytes(), name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok())) {
            ([c @ b'a'..=b'z'], _) => vec![c - b'a' + 4],
            ([b'0'], _) => vec![39],
            ([c @ b'1'..=b'9'], _) => vec![c - b'1' + 30],
            (_, Some(n @ 1..=12)) => vec![57 + n],
            _ => Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places() {
        assert_eq!((place(41), place(26), place(44), place(0), place(200)), (Some((0, 1)), Some((2, 3)), Some((5, 7)), None, None));
        let mut all = zone("all");
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!((n, all.len()), (105, 105));
        assert_eq!((zone("w"), zone("0"), zone("f12"), zone("f13"), zone("wheel")), (vec![26], vec![39], vec![69], vec![], vec![]));
        assert!(zone("keypad").contains(&98) && !zone("main-keyboard").contains(&98));
    }
}
