//! Razer's own library for games, which many of them look for in Windows' folder. It is not ours to give away:
//! when the user asks for it, it comes from Razer's server, out of the installer Razer signed. That installer
//! is not run, as it would bring Razer's services back. Both files are known by their hash: anything else is
//! thrown away.

use std::{
    fs,
    path::{Path, PathBuf},
};

use lzma_rs::decompress::{Options, UnpackedSize};

use crate::{logf, rgb::conflicts, update};

const NAME: &str = "RzChromaSDK64.dll";
const HOST: &str = "app-assets.razer.com";
const PATH: &str = "/files/synapse/Razer_Chroma_SDK_Core_v4.1.0.10151444.exe";
/// The installer: its size and SHA-256,
const BOX: (usize, &str) = (4_772_592, "1ec04e88d90086973cb70050603dc716c1255df42814459ea554671173959689");
/// where the library is in it (LZMA, without the size in front),
const PLACE: std::ops::Range<usize> = 0x46_B661..0x46_B661 + 78_761;
/// and the library's own size and SHA-256.
const FILE: (usize, &str) = (273_096, "7ab56ea40c67450f81772cd35c3dae8e36fc2ca43110a2d8294dcac4b2e364e7");

/// What went wrong, for the window.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// not there, or not the file we know
    Download,
    /// not put in place, or the user said no to Windows
    Place,
}

fn system() -> Option<PathBuf> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut b = [0; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut b)) } as usize;
    (1..b.len()).contains(&n).then(|| PathBuf::from(String::from_utf16_lossy(&b[..n])))
}

/// It is where games look for it.
pub fn there() -> bool {
    system().is_some_and(|d| d.join(NAME).exists())
}

fn is(data: &[u8], what: (usize, &str)) -> bool {
    data.len() == what.0 && update::sha256(data).is_ok_and(|h| h == what.1)
}

/// The library out of the installer.
fn unpack(installer: &[u8]) -> Result<Vec<u8>, String> {
    if !is(installer, BOX) {
        return Err("not the installer we know".into());
    }
    let o = Options { unpacked_size: UnpackedSize::UseProvided(Some(FILE.0 as u64)), ..Default::default() };
    let mut out = Vec::with_capacity(FILE.0);
    lzma_rs::lzma_decompress_with_options(&mut &installer[PLACE], &mut out, &o).map_err(|e| format!("{e:?}"))?;
    if is(&out, FILE) { Ok(out) } else { Err("not the library we know".into()) }
}

/// (background thread) Fetches the library and has it put in place; Windows asks for administrator rights.
/// The user has seen where it comes from and under which terms (the window).
pub fn fetch() -> Result<(), Failed> {
    if there() {
        return Ok(());
    }
    let dll = update::get_bytes(HOST, PATH, BOX.0).and_then(|b| unpack(&b)).map_err(|e| {
        logf!("rgb: Razer's library was not fetched: {e}");
        Failed::Download
    })?;
    let from = std::env::temp_dir().join(format!("WeyrdRGB-{}.tmp", std::process::id()));
    let done = fs::write(&from, dll).is_ok() && conflicts::place_library(&from);
    let _ = fs::remove_file(&from);
    if done && there() { Ok(()) } else { Err(Failed::Place) }
}

/// (the elevated copy) Puts the library in place, checked here once more: the file could have been changed
/// on the way. One that is there already stays. 0 — it is there, 3 — files, 7 — not the library we know.
pub fn place(from: &Path) -> i32 {
    system().map_or(3, |d| place_in(from, &d))
}

fn place_in(from: &Path, dir: &Path) -> i32 {
    let to = dir.join(NAME);
    if to.exists() {
        return 0;
    }
    let Ok(dll) = fs::read(from) else { return 3 };
    if !is(&dll, FILE) {
        return 7;
    }
    // first beside it, so that no game finds half of it; the second name is refused if one came meanwhile
    let half = dir.join(format!("{NAME}.new"));
    let done = fs::write(&half, dll).and_then(|_| fs::hard_link(&half, &to));
    let _ = fs::remove_file(&half);
    if done.is_ok() || to.exists() { 0 } else { 3 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_else_gets_in() {
        assert!(unpack(&[]).is_err() && unpack(&vec![0; BOX.0]).is_err());
        assert!(PLACE.end < BOX.0);
        let dir = std::env::temp_dir().join(format!("weyrdrgb-library-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let from = dir.join("other");
        assert_eq!(place_in(&from, &dir), 3);
        fs::write(&from, vec![0; FILE.0]).unwrap();
        assert_eq!(place_in(&from, &dir), 7);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        // one that is there is not touched
        fs::write(dir.join(NAME), "theirs").unwrap();
        assert_eq!(place_in(&from, &dir), 0);
        assert_eq!(fs::read(dir.join(NAME)).unwrap(), b"theirs");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Fetches 5 MB from Razer's server; puts nothing in Windows' folder.
    #[test]
    #[ignore]
    fn real_download() {
        let b = update::get_bytes(HOST, PATH, BOX.0).unwrap();
        let dll = unpack(&b).unwrap();
        let dir = std::env::temp_dir().join(format!("weyrdrgb-real-library-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let from = dir.join("fetched");
        fs::write(&from, &dll).unwrap();
        assert_eq!(place_in(&from, &dir), 0);
        assert!(is(&fs::read(dir.join(NAME)).unwrap(), FILE));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }
}
