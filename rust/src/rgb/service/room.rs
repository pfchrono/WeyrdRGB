//! The shared memory in which games leave their Chroma lights for Razer's service. Only a service may make
//! it, so this one does, while the app asks for it. It never looks inside: what is in there is read and
//! written by the app and the games alone.

use std::{
    io,
    sync::Mutex,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Memory::{CreateFileMappingW, PAGE_READWRITE},
            Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
        },
    },
    core::{HSTRING, Owned},
};

use super::Access;
use crate::util;

/// Whoever is logged on at this PC: Razer's library asks for every right there is.
pub const WHO: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;IU)";
pub const PREFIX: &str = r"Global\";

/// Whoever made it is the Chroma service of this PC.
pub const LEADER: &str = "B1570C3F-8B14-45B0-BCEB-C57ED1F5C589";

/// Names and exact sizes, from neuron (THIRD_PARTY.md): the library trusts them.
pub const PAGES: [(&str, usize); 14] = [
    ("96264859-7FDE-4DA1-A433-BB5109D17DB2", 130_804),
    ("735A64EB-02D2-498D-954E-23FC11A050A9", 1_637_048),
    ("74164FAD-E73C-4FA1-A9AA-70813315ED9C", 40_088),
    ("E26206E3-F6C2-4E07-BA5C-6C214FD726D9", 38_808),
    ("D4E1A960-872F-4BF8-B09A-9E54F646D7CE", 26_932),
    ("0DBE78AC-AC93-408F-A27E-8F61EA067B05", 14_888),
    ("9B7B099A-F7F3-44CE-AB88-28F79D6D273A", 14_488),
    ("8AE08F8C-BE3E-4248-AB01-0B595960EC3E", 12_808),
    ("17EFA16B-E476-4E43-A98A-3AA837681741", 12_328),
    ("0FFE5A62-387E-4360-95A3-5D8D4075780D", 11_848),
    ("CDB274E2-C50A-4425-8076-1E71550CBE8A", 11_048),
    ("D42A3EF5-1B8D-4055-B42F-C5D34A9CA4E4", 10_568),
    ("D41D8537-2D95-4AD2-8A77-51DC00946366", 168),
    ("821AA2A2-8215-4A16-BE9D-7CD8CEBDC398", 84),
];

pub fn name(prefix: &str, id: &str) -> HSTRING {
    format!("{prefix}{{{id}}}").into()
}

/// The memory is there as long as this or a game holds it.
pub struct Room(#[allow(dead_code)] Vec<Owned<HANDLE>>);

// SAFETY: handles belong to the process, not to a thread
unsafe impl Send for Room {}

impl Room {
    pub fn new(prefix: &str) -> windows::core::Result<Room> {
        let who = Access::new(WHO)?;
        let one = |(id, size): &(&str, usize)| unsafe {
            CreateFileMappingW(INVALID_HANDLE_VALUE, Some(who.get()), PAGE_READWRITE, 0, *size as u32, &name(prefix, id)).map(|h| Owned::new(h))
        };
        PAGES.iter().map(one).collect::<Result<_, _>>().map(Room)
    }
}

/// Razer's library sends nothing unless this says 1; Razer's own installer sets it. "Let games set the lights"
/// is the user's word for it. What stands there for single programs stays as it is, and all of it while
/// Razer's own service runs.
fn allow() -> bool {
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name(PREFIX, LEADER)) } {
        Ok(h) => {
            drop(unsafe { Owned::new(h) });
            return true;
        }
        Err(e) if e.code() == E_ACCESSDENIED => return true,
        Err(_) => {}
    }
    let Some(k) = util::reg_create_hklm64(r"SOFTWARE\WOW6432Node\Razer Chroma SDK\Apps") else { return false };
    k.dword("Enable") == Some(1) || k.set_dword("Enable", 1)
}

static ROOM: Mutex<Option<(Room, Instant)>> = Mutex::new(None);

/// The app wants the memory for a while longer, or no more. Empty — all well.
pub fn want(on: bool) -> String {
    let mut r = ROOM.lock().unwrap_or_else(|p| p.into_inner());
    if !on {
        *r = None;
    } else if let Some((_, t)) = r.as_mut() {
        *t = Instant::now();
    } else {
        if !allow() {
            return "could not allow Razer's library to send".into();
        }
        match Room::new(PREFIX) {
            Ok(x) => *r = Some((x, Instant::now())),
            Err(e) => return io::Error::from(e).to_string(),
        }
    }
    String::new()
}

/// Nobody asked for so long: the app is gone.
pub fn tidy(silence: Duration) {
    ROOM.lock().unwrap_or_else(|p| p.into_inner()).take_if(|(_, t)| t.elapsed() > silence);
}
