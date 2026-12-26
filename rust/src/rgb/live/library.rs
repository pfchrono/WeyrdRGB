//! Razer's own library for games, which many of them look for in Windows' folder. It is not ours to give away:
//! when the user asks for it, Razer's installer comes from Razer's server and is run as it is. It brings
//! Razer's services too; conflicts.rs can pause them.

use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

use super::super::{conflicts, service::setup::program_files};
use crate::{logf, update};

const NAME: &str = "RzChromaSDK64.dll";
const HOST: &str = "app-assets.razer.com";
const PATH: &str = "/files/synapse/Razer_Chroma_SDK_Core_v4.1.0.10151444.exe";
/// The installer, signed by Razer: its size and SHA-256. Anything else is not run.
const INSTALLER: (usize, &str) = (4_772_592, "1ec04e88d90086973cb70050603dc716c1255df42814459ea554671173959689");

/// What went wrong, for the window.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// not there, or not the file we know
    Download,
    /// the installer did not finish, or the user said no to Windows
    Install,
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

fn known(data: &[u8]) -> bool {
    data.len() == INSTALLER.0 && update::sha256(data).is_ok_and(|h| h == INSTALLER.1)
}

/// The installer from that file, or nothing if it is any other one.
fn read(path: &Path) -> Option<Vec<u8>> {
    let mut b = Vec::with_capacity(INSTALLER.0);
    File::open(path).ok()?.take(INSTALLER.0 as u64 + 1).read_to_end(&mut b).ok()?;
    known(&b).then_some(b)
}

/// (the elevated copy) Runs the installer from a new folder where only administrators can write: programs also
/// load what lies next to them. Gives its exit code, or 3 — not the installer we know, or no place for it.
pub fn run(from: &Path) -> i32 {
    let (Some(installer), Some(all)) = (read(from), program_files()) else { return 3 };
    let dir = all.join(format!("WeyrdRGB-{:x}", std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos()));
    if fs::create_dir(&dir).is_err() {
        return 3;
    }
    let exe = dir.join("Razer_Chroma_SDK_Core.exe");
    let code = fs::write(&exe, installer).and_then(|_| Command::new(&exe).current_dir(&dir).status()).map_or(3, |s| s.code().unwrap_or(1));
    let _ = fs::remove_file(&exe).and_then(|_| fs::remove_dir(&dir));
    code
}

/// (background thread) Fetches Razer's installer and runs it; Windows asks for administrator rights. The
/// user has seen where it comes from, what it adds and under which terms (the window).
pub fn install() -> Result<(), Failed> {
    if there() {
        return Ok(());
    }
    let installer = update::get_bytes(HOST, PATH, INSTALLER.0).and_then(|b| if known(&b) { Ok(b) } else { Err("not the installer we know".into()) }).map_err(|e| {
        logf!("rgb: Razer's installer was not fetched: {e}");
        Failed::Download
    })?;
    let path = std::env::temp_dir().join(format!("weyrdrgb-razer-{}.tmp", std::process::id()));
    let done = fs::write(&path, installer).is_ok() && conflicts::run_razer_installer(&path);
    let _ = fs::remove_file(&path);
    if !done {
        logf!("rgb: Razer's installer did not finish");
    }
    if there() { Ok(()) } else { Err(Failed::Install) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_else_is_run() {
        let path = std::env::temp_dir().join(format!("weyrdrgb-installer-{}", std::process::id()));
        assert!(read(&path).is_none());
        for n in [0, INSTALLER.0, INSTALLER.0 + 1] {
            fs::write(&path, vec![0; n]).unwrap();
            assert!(read(&path).is_none());
        }
        fs::remove_file(&path).unwrap();
    }

    /// Fetches 5 MB from Razer's server; runs nothing.
    #[test]
    #[ignore]
    fn real_download() {
        let b = update::get_bytes(HOST, PATH, INSTALLER.0).unwrap();
        let path = std::env::temp_dir().join(format!("weyrdrgb-real-installer-{}", std::process::id()));
        fs::write(&path, b).unwrap();
        assert!(read(&path).is_some());
        fs::remove_file(&path).unwrap();
    }
}
