//! Installing and removing the light service (the elevated copy of the app).

use std::{path::PathBuf, time::Duration};

use windows::{
    Win32::{
        System::{
            Com::CoTaskMemFree,
            Services::{
                ChangeServiceConfig2W, ChangeServiceConfigW, CreateServiceW, DeleteService, OpenSCManagerW, SC_ACTION, SC_ACTION_RESTART, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SERVICE_ALL_ACCESS, SERVICE_AUTO_START,
                SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW, SERVICE_REQUIRED_PRIVILEGES_INFOW, SERVICE_WIN32_OWN_PROCESS,
            },
        },
        UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

use super::{super::conflicts::{Service, light_service, open, turn}, ARG, NAME};

const DELETE: u32 = 0x0001_0000;

/// From Windows, not from the environment: that one is the user's to change.
pub fn program_files() -> Option<PathBuf> {
    known_folder(&FOLDERID_ProgramFiles)
}

pub fn program_data() -> Option<PathBuf> {
    known_folder(&FOLDERID_ProgramData)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}

/// Where the installer puts the app; only administrators can write there.
fn folder() -> Option<PathBuf> {
    Some(program_files()?.join("WeyrdRGB"))
}

/// This is the installed copy, not one from a folder that any program of the user can write to.
pub fn installed() -> bool {
    let here = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf()));
    matches!((here, folder()), (Some(h), Some(f)) if h.as_os_str().eq_ignore_ascii_case(&f))
}

fn exe() -> Option<PathBuf> {
    Some(folder()?.join("WeyrdRGBLights.exe"))
}

/// The old process may take a moment to let its file go.
fn patiently<T>(mut f: impl FnMut() -> std::io::Result<T>) -> bool {
    (0..20).any(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        f().is_ok()
    })
}

/// Installs the service, or puts this version in place of the installed one, and starts it.
/// 0 — done, 3 — files, 4 and 5 — the service, 6 — not from the installed copy: what runs as the system must
/// not come from where any program could have changed it.
pub fn install() -> i32 {
    if !installed() {
        return 6;
    }
    let (Some(to), Ok(from)) = (exe(), std::env::current_exe()) else { return 3 };
    if light_service() && turn(NAME, false) != 0 {
        turn(NAME, true); // stopped after all, only late: the old one goes on
        return 5;
    }
    if to.parent().is_none_or(|d| std::fs::create_dir_all(d).is_err()) || !patiently(|| std::fs::copy(&from, &to)) {
        turn(NAME, true); // the old one goes on, if there is any
        return 3;
    }
    let cmd = HSTRING::from(format!("\"{}\" {ARG}", to.display()));
    let made = unsafe {
        let Ok(m) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE) else { return 4 };
        let m = Service(m);
        let s = match open(NAME, SERVICE_ALL_ACCESS) {
            Some(s) => ChangeServiceConfigW(s.0, SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL, &cmd, None, None, None, None, None, None).map(|_| s),
            None => CreateServiceW(m.0, &HSTRING::from(NAME), w!("WeyrdRGB Lights"), SERVICE_ALL_ACCESS, SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL, &cmd, None, None, None, None, None).map(Service),
        };
        s.map(|s| {
            let mut text: Vec<u16> = "Paints the lights of memory and drives for WeyrdRGB, which only administrators can reach.".encode_utf16().chain([0]).collect();
            let d = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(text.as_mut_ptr()) };
            let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, Some((&raw const d).cast()));
            // after a crash it starts again
            let mut again = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5000 }; 3];
            let f = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 86400, cActions: again.len() as u32, lpsaActions: again.as_mut_ptr(), ..Default::default() };
            let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_FAILURE_ACTIONS, Some((&raw const f).cast()));
            // none of the system's special rights but these two, which every program has or a service needs
            let mut rights: Vec<u16> = "SeChangeNotifyPrivilege\0SeCreateGlobalPrivilege\0\0".encode_utf16().collect();
            let r = SERVICE_REQUIRED_PRIVILEGES_INFOW { pmszRequiredPrivileges: PWSTR(rights.as_mut_ptr()) };
            let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, Some((&raw const r).cast()));
        })
    };
    if made.is_err() { 4 } else { turn(NAME, true) }
}

/// Stops and deletes the service and its file. 0 — gone.
pub fn remove() -> i32 {
    if light_service() {
        if turn(NAME, false) != 0 {
            return 5;
        }
        if open(NAME, DELETE).is_none_or(|s| unsafe { DeleteService(s.0) }.is_err()) {
            return 4;
        }
    }
    if exe().is_none_or(|e| !e.exists() || patiently(|| std::fs::remove_file(&e))) { 0 } else { 3 }
}
