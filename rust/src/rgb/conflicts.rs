//! Other software around the lights: services that write to them too (only those seen to fight with ours
//! are listed), and the driver OpenRGB needs for memory.

use windows::{
    Win32::System::Services::{
        CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP, SERVICE_STOPPED, StartServiceW,
    },
    core::{HSTRING, PCWSTR},
};

/// ASUS Aura: its service redraws the motherboard and its addressable header.
const AURA: &str = "LightingService";
/// PawnIO, a signed driver by namazso: OpenRGB reaches the SMBus, where memory lights are, through it.
const PAWNIO: &str = "PawnIO";
/// OpenRGB, when it is installed as a service.
const OPENRGB: &str = "OpenRGB";
pub const ELEVATED_ARG: &str = "--service";

struct Service(SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn open(name: &str, access: u32) -> Option<Service> {
    unsafe {
        let m = Service(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?);
        OpenServiceW(m.0, &HSTRING::from(name), access).ok().map(Service)
    }
}

fn state(s: &Service) -> Option<SERVICE_STATUS_CURRENT_STATE> {
    let mut st = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(s.0, &mut st) }.ok()?;
    Some(st.dwCurrentState)
}

/// "" — Aura is not installed, "running", "stopped".
pub fn aura() -> &'static str {
    match open(AURA, SERVICE_QUERY_STATUS).as_ref().and_then(state) {
        None => "",
        Some(SERVICE_STOPPED) => "stopped",
        Some(_) => "running",
    }
}

/// (background thread; Windows asks for administrator rights) Stops Aura until the next restart of the
/// PC, or starts it again.
pub fn set_aura(run: bool) -> bool {
    ask(if run { "aura-start" } else { "aura-stop" })
}

fn ask(op: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let r = crate::apo::run_elevated(&exe.to_string_lossy(), &format!("{ELEVATED_ARG} {op}"));
    crate::logf!("rgb: {op}: {r:?}");
    r == Some(0)
}

/// The driver for memory lights is installed.
pub fn memory_driver() -> bool {
    open(PAWNIO, SERVICE_QUERY_STATUS).is_some()
}

/// (background thread) Installs PawnIO from its author's release through winget, which checks the file's
/// hash; the installer asks for administrator rights itself. The user has seen what it is (the window).
pub fn install_memory_driver() -> bool {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let args = ["install", "--id", "namazso.PawnIO", "--exact", "--source", "winget", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"];
    let r = std::process::Command::new("winget").args(args).creation_flags(NO_WINDOW).output();
    crate::logf!("rgb: PawnIO install: {:?}", r.map(|o| o.status.code()));
    memory_driver()
}

/// (background thread) OpenRGB looks for devices when it starts. False: it is no service, or it did not
/// restart, so the user has to do it.
pub fn restart_openrgb() -> bool {
    open(OPENRGB, SERVICE_QUERY_STATUS).is_some() && ask("openrgb-restart")
}

/// The elevated copy of the app: does that one thing and gives the exit code.
pub fn elevated(op: &str) -> i32 {
    match op {
        "aura-start" => turn(AURA, true),
        "aura-stop" => turn(AURA, false),
        "openrgb-restart" => match turn(OPENRGB, false) {
            0 => turn(OPENRGB, true),
            e => e,
        },
        _ => 2,
    }
}

/// Starts or stops a service and waits until it is so.
fn turn(name: &str, run: bool) -> i32 {
    let (access, want) = if run { (SERVICE_START, SERVICE_RUNNING) } else { (SERVICE_STOP, SERVICE_STOPPED) };
    let Some(s) = open(name, access | SERVICE_QUERY_STATUS) else { return 3 };
    if state(&s) == Some(want) {
        return 0;
    }
    let r = unsafe { if run { StartServiceW(s.0, None) } else { ControlService(s.0, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default()) } };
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
