//! Other software around the lights: services that write to them too (only those seen to fight with ours
//! are listed), the driver for memory, and the elevated copy that installs our light service.

use windows::{
    Win32::System::Services::{
        ChangeServiceConfigW, CloseServiceHandle, ControlService, ENUM_SERVICE_TYPE, OpenSCManagerW, OpenServiceW, QueryServiceStatus, QueryServiceStatusEx, SC_HANDLE, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONTROL_STOP, SERVICE_DEMAND_START, SERVICE_ERROR, SERVICE_NO_CHANGE, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED, StartServiceW,
    },
    core::{HSTRING, PCWSTR},
};

/// ASUS Aura: its service redraws the motherboard and its addressable header.
const AURA: &str = "LightingService";
/// Razer's Chroma SDK, in the order to stop them: while they run, games with Razer's library speak to them.
const RAZER: [&str; 3] = ["Razer Chroma SDK Service", "Razer Chroma SDK Server", "Razer Chroma SDK Diagnostic Service"];
/// PawnIO, a signed driver by namazso: the way to the SMBus, where memory lights are.
const PAWNIO: &str = "PawnIO";
pub const ELEVATED_ARG: &str = "--service";

pub(super) struct Service(pub(super) SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

pub(super) fn open(name: &str, access: u32) -> Option<Service> {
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
    run_state(AURA)
}

/// The same of our light service.
pub fn light_service_state() -> &'static str {
    run_state(super::service::NAME)
}

/// The process of our light service while it runs: only that one is trusted on its pipe.
pub fn light_service_pid() -> Option<u32> {
    let s = open(super::service::NAME, SERVICE_QUERY_STATUS)?;
    let mut st = SERVICE_STATUS_PROCESS::default();
    let buf = unsafe { std::slice::from_raw_parts_mut((&raw mut st).cast::<u8>(), size_of_val(&st)) };
    unsafe { QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, Some(buf), &mut 0) }.ok()?;
    (st.dwProcessId != 0).then_some(st.dwProcessId)
}

fn run_state(name: &str) -> &'static str {
    match open(name, SERVICE_QUERY_STATUS).as_ref().and_then(state) {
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

/// Razer's Chroma services: "" — not installed, "running" (any of them), "stopped".
pub fn razer() -> &'static str {
    let all = RAZER.map(run_state);
    ["running", "stopped"].into_iter().find(|s| all.contains(s)).unwrap_or("")
}

/// (background thread; Windows asks for administrator rights) Stops Razer's Chroma services and keeps them
/// from starting with Windows, or has them run again.
pub fn set_razer(run: bool) -> bool {
    ask(if run { "razer-start" } else { "razer-stop" })
}

/// (background thread; Windows asks for administrator rights) Runs Razer's installer, the one in that file.
pub fn run_razer_installer(from: &std::path::Path) -> bool {
    ask(&format!("razer-install \"{}\"", from.display()))
}

/// (the elevated copy)
fn turn_razer(run: bool) -> i32 {
    let mut names = RAZER;
    if run {
        names.reverse();
    }
    names.into_iter().filter(|n| !run_state(n).is_empty()).map(|n| start_by_itself(n, run).max(turn(n, run))).max().unwrap_or(3)
}

/// Whether a service starts with Windows, or only when something asks for it.
fn start_by_itself(name: &str, yes: bool) -> i32 {
    let Some(s) = open(name, SERVICE_CHANGE_CONFIG) else { return 3 };
    let (same, start) = (SERVICE_NO_CHANGE, if yes { SERVICE_AUTO_START } else { SERVICE_DEMAND_START });
    let r = unsafe { ChangeServiceConfigW(s.0, ENUM_SERVICE_TYPE(same), start, SERVICE_ERROR(same), None, None, None, None, None, None, None) };
    if r.is_ok() { 0 } else { 4 }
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

/// Our light service is installed.
pub fn light_service() -> bool {
    open(super::service::NAME, SERVICE_QUERY_STATUS).is_some()
}

/// (background thread; Windows asks for administrator rights) Installs or replaces our light service, or
/// removes it.
pub fn set_light_service(install: bool) -> bool {
    ask(if install { "lights-install" } else { "lights-remove" })
}

/// The elevated copy of the app: does that one thing and gives the exit code.
pub fn elevated(op: &str, arg: &str) -> i32 {
    match op {
        "aura-start" => turn(AURA, true),
        "aura-stop" => turn(AURA, false),
        "lights-install" => super::service::setup::install(),
        "lights-remove" => super::service::setup::remove(),
        "razer-install" => super::live::library::run(arg.as_ref()),
        "razer-start" => turn_razer(true),
        "razer-stop" => turn_razer(false),
        _ => 2,
    }
}

/// Starts or stops a service and waits until it is so.
pub(super) fn turn(name: &str, run: bool) -> i32 {
    let (access, want) = if run { (SERVICE_START, SERVICE_RUNNING) } else { (SERVICE_STOP, SERVICE_STOPPED) };
    let Some(s) = open(name, access | SERVICE_QUERY_STATUS) else { return 3 };
    if state(&s) == Some(want) {
        return 0;
    }
    let r = unsafe { if run { StartServiceW(s.0, None) } else { ControlService(s.0, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default()) } };
    // a service that ends quickly can be gone before its answer to "stop" is: then the call fails, but it stops
    if r.is_err() && (run || !matches!(state(&s), Some(SERVICE_STOP_PENDING | SERVICE_STOPPED))) {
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
