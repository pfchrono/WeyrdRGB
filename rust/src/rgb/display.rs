//! Whether Windows has switched the screens off to save power.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::{
    Win32::{
        Foundation::HANDLE,
        System::Power::{DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWERBROADCAST_SETTING, PowerSettingRegisterNotification},
        UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE},
    },
    core::GUID,
};

use crate::logf;

/// GUID_CONSOLE_DISPLAY_STATE
const DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

static OFF: AtomicBool = AtomicBool::new(false);

pub fn off() -> bool {
    OFF.load(Ordering::Acquire)
}

unsafe extern "system" fn changed(_: *const core::ffi::c_void, kind: u32, setting: *const core::ffi::c_void) -> u32 {
    if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() {
        let s = unsafe { &*(setting as *const POWERBROADCAST_SETTING) };
        if s.PowerSetting == DISPLAY_STATE && s.DataLength >= 1 {
            OFF.store(s.Data[0] == 0, Ordering::Release); // 0 off, 1 on, 2 dimmed
        }
    }
    0
}

/// (once) Windows says how it is now at once, then every change.
pub fn watch() {
    // both live as long as the app
    let to = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(changed), Context: std::ptr::null_mut() }));
    let mut reg = std::ptr::null_mut();
    let r = unsafe { PowerSettingRegisterNotification(&DISPLAY_STATE, DEVICE_NOTIFY_CALLBACK, HANDLE(to as *mut _ as *mut _), &mut reg) };
    if r.0 != 0 {
        logf!("rgb: Windows does not tell when the screens go off: {}", r.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows says at once that the screens are on: `cargo test the_screens_are_on -- --ignored`.
    #[test]
    #[ignore]
    fn the_screens_are_on() {
        let tell = |state: u8| {
            let s = POWERBROADCAST_SETTING { PowerSetting: DISPLAY_STATE, DataLength: 4, Data: [state] };
            unsafe { changed(std::ptr::null(), PBT_POWERSETTINGCHANGE, &s as *const _ as *const _) };
            off()
        };
        assert_eq!([tell(0), tell(2), tell(1), tell(0)], [true, false, false, true]);
        watch();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!off());
    }
}
