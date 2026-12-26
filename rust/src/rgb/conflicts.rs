//! Other software that writes to the same lights. Only services seen to fight with ours are listed.

use windows::{
    Win32::System::Services::{
        CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP, SERVICE_STOPPED, StartServiceW,
    },
    core::{HSTRING, PCWSTR},
};

/// ASUS Aura: its service redraws the motherboard and its addressable header.
const AURA: &str = "LightingService";
pub const ELEVATED_ARG: &str = "--aura";

struct Service(SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn open(access: u32) -> Option<Service> {
    unsafe {
        let m = Service(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?);
        OpenServiceW(m.0, &HSTRING::from(AURA), access).ok().map(Service)
    }
}

fn state(s: &Service) -> Option<SERVICE_STATUS_CURRENT_STATE> {
    let mut st = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(s.0, &mut st) }.ok()?;
    Some(st.dwCurrentState)
}

/// "" — Aura is not installed, "running", "stopped".
pub fn aura() -> &'static str {
    match open(SERVICE_QUERY_STATUS).as_ref().and_then(state) {
        None => "",
        Some(SERVICE_STOPPED) => "stopped",
        Some(_) => "running",
    }
}

/// (background thread; Windows asks for administrator rights) Stops Aura until the next restart of the
/// PC, or starts it again.
pub fn set_aura(run: bool) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let r = crate::apo::run_elevated(&exe.to_string_lossy(), &format!("{ELEVATED_ARG} {}", if run { "start" } else { "stop" }));
    crate::logf!("rgb: aura {}: {r:?}", if run { "start" } else { "stop" });
    r == Some(0)
}

/// The elevated copy of the app: does that one thing and gives the exit code.
pub fn elevated(op: &str) -> i32 {
    let (access, want) = match op {
        "start" => (SERVICE_START, SERVICE_RUNNING),
        "stop" => (SERVICE_STOP, SERVICE_STOPPED),
        _ => return 2,
    };
    let Some(s) = open(access | SERVICE_QUERY_STATUS) else { return 3 };
    if state(&s) == Some(want) {
        return 0;
    }
    let r = unsafe {
        if op == "start" { StartServiceW(s.0, None) } else { ControlService(s.0, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default()) }
    };
    if r.is_err() {
        return 4;
    }
    for _ in 0..60 {
        if state(&s) == Some(want) {
            return 0;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    5
}
