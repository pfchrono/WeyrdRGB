//! Start with Windows (HKCU Run), and whether the original Arcmix runs.

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ACCESS_DENIED},
        System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    },
    core::w,
};

use crate::{APP_NAME, APP_VER, appinfo, logf, util};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "WeyrdRGB";

static CACHE: AtomicBool = AtomicBool::new(false);

pub fn enabled() -> bool {
    util::reg_open(RUN_KEY).map(|k| k.has(RUN_VALUE)).unwrap_or(false)
}

/// For the window state (the registry is not read on every update).
pub fn cached() -> bool {
    CACHE.load(Ordering::Relaxed)
}

pub fn refresh_cache() {
    CACHE.store(enabled(), Ordering::Relaxed);
}

/// The start command written in the registry ("" — autostart is off).
fn value() -> String {
    util::reg_open(RUN_KEY).and_then(|k| k.string(RUN_VALUE)).unwrap_or_default()
}

pub fn set(on: bool) {
    let Some(k) = util::reg_create(RUN_KEY) else {
        logf!("autostart: RegCreateKeyEx failed");
        return;
    };
    if !on {
        k.delete(RUN_VALUE);
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        k.set_string(RUN_VALUE, &format!("\"{}\"", exe.display()));
    }
}

/// When autostart points to another copy of the app (the exe was moved or a new version was
/// downloaded elsewhere), the path is moved to this exe.
pub fn sync_path() {
    let v = value();
    if v.is_empty() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let reg = v.trim_matches(|c| c == '"' || c == ' ').to_string();
    if reg.eq_ignore_ascii_case(&exe) {
        return;
    }
    if !Path::new(&reg).exists() {
        logf!("autostart pointed to missing {v}, updating to {exe}");
        set(true);
        return;
    }
    // A pre-release build (version with "-") never takes autostart over from an existing copy:
    // trying an alpha must not make it start with Windows.
    if APP_VER.contains('-') {
        return;
    }
    // the version is in the file name, so a new version is another file: autostart moves to the
    // newer copy of the same app (an older one started for a while does not take it)
    if appinfo::file_string_info(&reg, "ProductName") == APP_NAME && crate::version::newer(APP_VER, &appinfo::file_string_info(&reg, "ProductVersion")) {
        logf!("autostart: {reg} is an older version, switching to {exe}");
        set(true);
    }
}

/// Arcmix, which this app comes from, runs right now: both would set the same app volumes and talk to
/// the same headset.
pub fn arcmix_running() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!(r"Local\ArcmixSingleton")) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            // run as administrator, it does not let us open its mutex, but it is there
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}
