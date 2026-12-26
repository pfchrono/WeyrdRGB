//! What the installer leaves to the app, run as the user it is for (the installer itself may run under an
//! administrator's account): autostart, and taking away a copy installed before 0.4.0, which went into the
//! user's own folder. That copy's uninstaller is not run: it would take the sound module off too.

use std::{
    fs,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        System::{
            Com::CoTaskMemFree,
            Registry::{HKEY_CURRENT_USER, RegDeleteTreeW},
        },
        UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{GUID, HSTRING},
};

use crate::{APP_DIR_NAME, autostart, rgb::service::setup, util};

pub const ARG: &str = "--installed";
/// The installer's entry in the list of installed apps, the same under the user's and the PC's keys.
pub const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WeyrdRGB_is1";
/// All that the old installer and "Update" put there; anything else stays.
const FILES: [&str; 10] =
    ["WeyrdRGB.exe", "WeyrdRGB.exe.old", "WeyrdRGB.exe.new", "LICENSE.txt", "THIRD_PARTY.md", "LGPL-2.1.txt", "OFL-Onest.txt", "unins000.exe", "unins000.dat", "unins000.msg"];

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}

/// False — the program is still there (it runs), and so is all the rest.
fn clear(dir: &Path) -> bool {
    let exe = dir.join(FILES[0]);
    if exe.exists() && fs::remove_file(&exe).is_err() {
        return false;
    }
    for f in FILES {
        let _ = fs::remove_file(dir.join(f));
    }
    let _ = fs::remove_dir(dir); // only when nothing else is in it
    true
}

/// The exit code: 0 — done, 2 — this is not the installed copy, 3 — the old one could not be removed, 4 — its
/// settings could not be brought over.
pub fn run(autostart: bool) -> i32 {
    if !setup::installed() {
        return 2;
    }
    if autostart {
        autostart::set(true);
    }
    let Some(dir) = util::reg_open(ENTRY).and_then(|k| k.string("InstallLocation")).filter(|d| !d.is_empty()) else { return 0 };
    let dir = PathBuf::from(dir.trim_end_matches('\\'));
    if util::exe_dir().is_some_and(|d| d == dir) {
        return 0;
    }
    if !util::bring_settings(&dir, &util::appdata_base().join(APP_DIR_NAME)) {
        return 4;
    }
    if !clear(&dir) {
        return 3;
    }
    if !autostart {
        autostart::set(false); // or the path of the old copy would be mended, not dropped
    }
    for d in [&FOLDERID_Programs, &FOLDERID_Desktop] {
        if let Some(d) = known(d) {
            let _ = fs::remove_file(d.join("WeyrdRGB.lnk"));
        }
    }
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(ENTRY)) };
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_files_go() {
        let dir = std::env::temp_dir().join(format!("weyrdrgb-old-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for f in ["WeyrdRGB.exe", "unins000.dat", "config.json"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        assert!(clear(&dir));
        assert_eq!(fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>(), ["config.json"]);
        fs::remove_file(dir.join("config.json")).unwrap();
        assert!(clear(&dir) && !dir.exists());
    }

    #[test]
    fn settings_beside_the_old_exe_come_along() {
        let top = std::env::temp_dir().join(format!("weyrdrgb-bring-{}", std::process::id()));
        let (from, to) = (top.join("from"), top.join("to"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("config.json"), "stale").unwrap();
        let read = |n: &str| fs::read_to_string(to.join(n)).unwrap_or_default();
        assert!(util::bring_settings(&from, &to) && read("config.json") == "stale");
        fs::write(from.join("config.json"), "used").unwrap();
        assert!(util::bring_settings(&from, &to));
        assert_eq!((read("config.json"), read("config.json.old"), from.join("config.json").exists()), ("used".into(), "stale".into(), false));
        fs::remove_dir_all(&top).unwrap();
    }
}
