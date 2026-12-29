//! The WeyrdRGB module in the Windows audio engine (rust/apo, embedded here): installing it on an output
//! device (elevated: `weyrdrgb.exe --apomod install|remove <endpoint GUID>`), its state, and the curves it
//! applies — written to a file in %ProgramData%\WeyrdRGB that the module reads (apo/src/shared.rs).
//!
//! The module works after the mix of any output device (never next to Equalizer APO). A device without
//! effects gets it in both post-mix slots (GFX and MFX: one of them runs); a device with effects of its
//! own keeps them: the module is added to a composite list, or takes the post-mix slot and runs the
//! effect that was there inside itself (wrap.txt). Removing puts everything back as it was.
//!
//! On a microphone it goes under a class of its own and processes the voice (mic.bin), in the endpoint slot:
//! the only one Windows also runs for programs that record raw, as browsers and apps made with them do. Where
//! nothing arrives there, the window offers another one ("other"): the stream slots, newer and legacy.

use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use windows::Win32::System::SystemInformation::GetTickCount;

#[path = "../apo/src/shared.rs"]
#[allow(dead_code)]
mod shared;

use crate::{apo, config::Config, logf, util};
use shared::{BANDS, ENTRIES, Entry};

/// The module, built from rust/apo before the app (see build.rs).
const DLL: &[u8] = include_bytes!("../apo/target/release/weyrdrgb_apo.dll");

/// The weights of DeepFilterNet inside the module: once in the program, not twice.
pub fn dfn_model() -> &'static [u8] {
    crate::dfnet::find_model(DLL).unwrap_or_default()
}
const CLSID: &str = "{3C864201-E762-405B-B2E1-1B120FD3CB83}";
/// the microphone effect of the same file
const CLSID_MIC: &str = "{3C864202-E762-405B-B2E1-1B120FD3CB83}";
/// IID_IAudioProcessingObject
const APO_IID: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";
const MMDEV: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
const FX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}";
/// The post-mix slots: GFX in the legacy model (a driver that reports no signal processing modes, the
/// engine then uses the LFX / GFX pair), MFX in the modern one, and the composite MFX list.
const GFX: &str = ",2";
/// the stream slots, legacy and newer: those of a microphone
const LFX: &str = ",1";
const SFX: &str = ",5";
const SFX_LIST: &str = ",13";
const MFX: &str = ",6";
/// the endpoint slot: for every stream, raw ones too
const EFX: &str = ",7";
const EFX_LIST: &str = ",15";
const MFX_LIST: &str = ",14";
/// slots of the modern model (SFX, MFX, EFX, the composite lists); ",1" and ",2" are the legacy one;
/// ",3" is only the "Enhancements" page of the device properties and ",0" the association
const MODERN: [&str; 6] = [",5", ",6", ",7", ",13", ",14", ",15"];
/// single slots the module may sit in
const OURS: [&str; 5] = [LFX, GFX, SFX, MFX, EFX];
/// composite lists the module may be in
const LISTS: [&str; 3] = [SFX_LIST, MFX_LIST, EFX_LIST];
/// Windows' audio engine loads only signed effects unless this value is 1 (Equalizer APO sets it too)
const AUDIO_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Audio";
const UNPROTECTED: &str = "DisableProtectedAudioDG";
/// what that value was before the installer set it (2 — absent); kept only while it is ours to restore
const OUR_KEY: &str = r"SOFTWARE\WeyrdRGB";
const UNPROTECTED_WAS: &str = "ProtectedAudioDGWas";

/// devices a takeover was not finished on, split by ','
const PENDING: &str = "TakeoverPending";

/// Whose module: its class and the key with its notes (`note_name`).
struct Owner {
    clsid: &'static str,
    notes: &'static str,
}

impl Owner {
    fn is(&self, clsid: &str) -> bool {
        let c = clsid.trim();
        c.eq_ignore_ascii_case(self.clsid) || (self.notes == OUR_KEY && c.eq_ignore_ascii_case(CLSID_MIC))
    }
}

const WEYRD: Owner = Owner { clsid: CLSID, notes: OUR_KEY };
/// The module of Arcmix, which this one comes from: it keeps the same notes, so it can be taken off the
/// same way (`takeover`).
const ARCMIX: Owner = Owner { clsid: "{A7C3E2F1-5B4D-4E8A-9C21-3F6D8B0A1E57}", notes: r"SOFTWARE\Arcmix" };

/// The values of a registry key (a map in the tests).
trait Vals {
    fn get(&self, name: &str) -> Option<String>;
    fn list(&self, name: &str) -> Vec<String>;
    fn set(&self, name: &str, v: &str) -> bool;
    fn set_list(&self, name: &str, v: &[&str]) -> bool;
    fn del(&self, name: &str);
}

impl Vals for util::RegKey {
    fn get(&self, name: &str) -> Option<String> {
        self.string(name)
    }
    /// REG_MULTI_SZ
    fn list(&self, name: &str) -> Vec<String> {
        let Some(b) = self.binary(name, 4096) else { return Vec::new() };
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&w).split('\0').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect()
    }
    fn set(&self, name: &str, v: &str) -> bool {
        self.set_string(name, v)
    }
    fn set_list(&self, name: &str, v: &[&str]) -> bool {
        self.set_multi_string(name, v)
    }
    fn del(&self, name: &str) {
        self.delete(name)
    }
}

fn guid_of(id: &str) -> Option<&str> {
    id.rsplit_once('.').map(|(_, g)| g).filter(|g| g.starts_with('{'))
}

fn fx_key(guid: &str) -> String {
    format!(r"{}\FxProperties", apo::dev_key(guid))
}

/// The module of `who` sits on this device: in a slot or in a composite list.
fn has_module_of(k: &impl Vals, who: &Owner) -> bool {
    let it = |c: &String| who.is(c);
    OURS.iter().any(|s| k.get(&format!("{FX}{s}")).as_ref().is_some_and(it)) || LISTS.iter().any(|l| k.list(&format!("{FX}{l}")).iter().any(it))
}

fn has_module(k: &util::RegKey) -> bool {
    has_module_of(k, &WEYRD)
}

/// Every output device and microphone Windows knows, unplugged ones too.
fn all_guids() -> Vec<String> {
    ["Render", "Capture"].iter().filter_map(|f| util::reg_open_hklm64(&format!(r"{MMDEV}\{f}"))).flat_map(|k| k.subkeys()).collect()
}

fn is_mic(guid: &str) -> bool {
    util::reg_open_hklm64(&format!(r"{MMDEV}\Capture\{guid}")).is_some()
}

/// The devices Arcmix's module is on, by itself or running inside ours, and those a takeover was not
/// finished on. Not the ones with Equalizer APO: it may run the modules inside itself, so their notes stay.
fn arcmix_guids() -> Vec<String> {
    let notes = util::reg_open_hklm64(OUR_KEY);
    let pending = notes.as_ref().and_then(|o| o.string(PENDING)).unwrap_or_default();
    let mut all = all_guids();
    all.retain(|g| {
        let Some(k) = util::reg_open_hklm64(&fx_key(g)) else { return false };
        (pending.split(',').any(|p| p.eq_ignore_ascii_case(g)) || has_arcmix(&k, notes.as_ref(), g)) && !apo::active_on(&format!("x.{g}"))
    });
    all
}

/// A note alone does not count: a driver update may have taken our module away with what it wrapped.
fn has_arcmix<V: Vals>(k: &V, notes: Option<&V>, guid: &str) -> bool {
    has_module_of(k, &ARCMIX) || has_module_of(k, &WEYRD) && notes.is_some_and(|o| wraps(o, guid, &ARCMIX))
}

/// Our module runs the one of `who` inside itself on this device.
fn wraps(notes: &impl Vals, guid: &str, who: &Owner) -> bool {
    notes.get(&note_name("Wrapped", guid)).as_deref().and_then(|v| v.split_once('|')).is_some_and(|(_, c)| c.eq_ignore_ascii_case(who.clsid))
}

/// How the module joins a device's effects.
#[derive(Debug, PartialEq)]
enum Place {
    /// slots of their own: nothing was there
    Fresh(Vec<&'static str>),
    /// the slot's effect runs inside the module; it goes back on removal
    Wrap(&'static str, String),
    /// added to the end of a composite list
    Append(&'static str),
}

fn slots_of(k: Option<&util::RegKey>) -> impl Fn(&str) -> Option<String> {
    move |s| k.and_then(|k| k.binary(&format!("{FX}{s}"), 4096)).map(|b| {
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&w).split('\0').next().unwrap_or_default().trim().to_string()
    })
}

/// The placement on a microphone. `want` — the slot to take where it can be chosen: EFX, SFX or LFX.
fn plan_mic(slot: impl Fn(&str) -> Option<String>, want: &'static str) -> Place {
    let has = |s: &str| slot(s).is_some();
    if want == EFX && has(EFX_LIST) {
        return Place::Append(EFX_LIST);
    }
    if has(SFX_LIST) {
        return Place::Append(SFX_LIST);
    }
    let modern = MODERN.iter().any(|s| has(s));
    let at = match want {
        // a driver with composite lists: Windows reads those, not the single slots
        EFX if modern && !has(MFX_LIST) => EFX,
        _ if modern => SFX,
        // a driver of the legacy model has only that pair
        _ if has(LFX) || has(GFX) => LFX,
        _ => want,
    };
    match slot(at).filter(|v| !v.is_empty()) {
        Some(c) => Place::Wrap(at, c),
        None => Place::Fresh(vec![at]),
    }
}

/// The slot to try after `now`, on a device without the module: the next one that leads somewhere else.
fn next_slot(slot: impl Fn(&str) -> Option<String>, now: &str) -> Option<&'static str> {
    let all = [EFX, SFX, LFX];
    let i = all.iter().position(|s| *s == now)?;
    (1..3).map(|n| all[(i + n) % 3]).find(|s| match plan_mic(&slot, s) {
        Place::Fresh(at) => at == [*s],
        Place::Wrap(at, _) => at == *s,
        Place::Append(_) => false,
    })
}

/// The slot the module has to itself on this microphone.
fn slot_now(k: &impl Vals) -> Option<&'static str> {
    [EFX, SFX, LFX].into_iter().find(|s| k.get(&format!("{FX}{s}")).is_some_and(|c| WEYRD.is(&c)))
}

/// The slot a microphone gets when nobody chose another. Windows 11 may join the two sides of a Bluetooth
/// device into one, and its endpoint slot does not run then (Equalizer APO found that).
fn best_slot(joined: bool) -> &'static str {
    if joined { SFX } else { EFX }
}

/// The module sits where it does not hear raw recordings, and an update would put it where it does.
fn misses_raw(k: &impl Vals, notes: Option<&impl Vals>, guid: &str, joined: bool) -> bool {
    let noted = |what: &str| notes.is_some_and(|o| o.get(&note_name(what, guid)).is_some());
    let has = |s: &str| k.get(&format!("{FX}{s}")).is_some();
    if joined || noted(CHOSEN) || has(MFX_LIST) {
        return false;
    }
    match slot_now(k) {
        Some(SFX) => true,
        Some(LFX) => !noted("Wrapped") && !has(GFX),
        _ => false,
    }
}

/// Set in the Properties of a Bluetooth device whose two sides Windows joined.
const JOINED: &str = "{b3f8fa53-0004-438e-9003-51a46e139bfc},41";

fn joined(guid: &str) -> bool {
    util::reg_open_hklm64(&format!(r"{}\Properties", apo::dev_key(guid))).is_some_and(|k| k.has(JOINED))
}

/// The module can be tried in another slot of this microphone (`next_slot` finds one).
fn can_move(k: &impl Vals, notes: Option<&impl Vals>, guid: &str) -> bool {
    match slot_now(k) {
        Some(LFX) => !notes.is_some_and(|o| o.get(&note_name("Wrapped", guid)).is_some()) && k.get(&format!("{FX}{GFX}")).is_none(),
        Some(_) => [SFX_LIST, MFX_LIST].iter().all(|l| k.list(&format!("{FX}{l}")).is_empty()),
        None => false,
    }
}

/// The placement from the device's slots (`slot` — the first CLSID of a slot, if it has a value).
fn plan_by(slot: impl Fn(&str) -> Option<String>) -> Place {
    let has = |s: &str| slot(s).is_some();
    let slot = |s: &str| slot(s).filter(|v| !v.is_empty());
    let modern = MODERN.iter().any(|s| has(s));
    if !modern && !has(",1") && !has(GFX) {
        return Place::Fresh(vec![GFX, MFX]);
    }
    if modern {
        if has(MFX_LIST) {
            return Place::Append(MFX_LIST);
        }
        return match slot(MFX) {
            Some(c) => Place::Wrap(MFX, c),
            None => Place::Fresh(vec![MFX]),
        };
    }
    match slot(GFX) {
        Some(c) => Place::Wrap(GFX, c),
        None => Place::Fresh(vec![GFX]),
    }
}

/// The module sits in an effect slot of this device.
pub fn installed_on(id: &str) -> bool {
    guid_of(id).and_then(|g| util::reg_open_hklm64(&fx_key(g))).is_some_and(|k| has_module(&k))
}

/// The module can go on this device: on any, unless Equalizer APO is there.
pub fn free_on(id: &str) -> bool {
    guid_of(id).is_some() && !apo::active_on(id)
}

// ---------- the files the module reads and writes ----------

/// %ProgramData%\WeyrdRGB (made and opened to the audio engine by the installer).
fn data_dir() -> Option<PathBuf> {
    // not from the environment: whoever starts the elevated copy could point it elsewhere
    crate::rgb::service::setup::program_data().map(|p| p.join(shared::DIR))
}

/// The items of live.bin, read at most every 2 s. The module rewrites the file in place: an empty or
/// cut read keeps the last good items (their ticks still age out).
fn live_items() -> Vec<(u64, u32)> {
    static C: Mutex<Option<(Instant, Vec<(u64, u32)>)>> = Mutex::new(None);
    let mut c = C.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, v)) = c.as_ref()
        && t.elapsed() < Duration::from_secs(2)
    {
        return v.clone();
    }
    let v = match data_dir().and_then(|d| std::fs::read(d.join(shared::LIVE)).ok()) {
        Some(b) if !b.is_empty() && b.len() % shared::LIVE_ITEM == 0 => shared::decode_live(&b),
        _ => c.as_ref().map(|x| x.1.clone()).unwrap_or_default(),
    };
    *c = Some((Instant::now(), v.clone()));
    v
}

/// The module processed sound of this device within the last few seconds (it writes live.bin every
/// 2 s while it does).
pub fn live_on(id: &str) -> bool {
    let Some(g) = guid_of(id) else { return false };
    let key = shared::key_of(&shared::guid_field(g));
    let now = unsafe { GetTickCount() };
    live_items().iter().any(|(k, t)| *k == key && now.wrapping_sub(*t) < 5000)
}

/// The module works now on the output device and on the microphone in use. It starts and stops with the sound,
/// and nothing else tells about it: the open window asks (server::events).
pub fn live_now() -> (bool, bool) {
    (live_on(&crate::audio::out_state().id), mic_status().live)
}

/// The newest sync run that got to curves.bin (runs on threads may finish out of order).
static CURVES_RUN: AtomicU64 = AtomicU64::new(0);

/// Writes curves.bin when it changed.
/// `run` — the sync run: an older one than the last that got here writes nothing.
fn write_curves(entries: &[Entry], level: u32, run: u64) {
    static LAST: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    write_file(shared::CURVES, shared::encode_curves(entries, level), &LAST, &CURVES_RUN, run);
}

/// A temporary file renamed over the old one, so the module never reads half.
fn write_file(name: &str, b: Vec<u8>, last: &Mutex<Vec<u8>>, newest: &AtomicU64, run: u64) {
    let Ok(mut last) = last.lock() else { return };
    if newest.fetch_max(run, Ordering::AcqRel) > run || *last == b {
        return;
    }
    let Some(dir) = data_dir().filter(|d| d.is_dir()) else { return };
    let tmp = dir.join(name).with_extension("tmp");
    // a failure is logged once until writing works again
    static FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    match std::fs::write(&tmp, &b).and_then(|_| std::fs::rename(&tmp, dir.join(name))) {
        Ok(()) => {
            *last = b;
            FAILED.store(false, Ordering::Relaxed);
        }
        Err(e) => {
            if !FAILED.swap(true, Ordering::Relaxed) {
                logf!("apomod: {name} not written: {e}");
            }
            // made read-only by an earlier install: its access is mended (administrator
            // permission, once per run), then the curve goes again
            static MENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if e.kind() == std::io::ErrorKind::PermissionDenied && !MENDED.swap(true, Ordering::Relaxed) {
                if let Ok(exe) = std::env::current_exe() {
                    std::thread::spawn(move || {
                        let r = apo::run_elevated(&exe.to_string_lossy(), "--apomod access -");
                        logf!("apomod: access to the files mended: {r:?}");
                        sync(&crate::config::get());
                    });
                }
            }
        }
    }
}

/// For the window, about the current output device.
#[derive(serde::Serialize, Clone, Debug, Default, PartialEq)]
pub struct ModStatus {
    /// installed on this device
    pub inst: bool,
    /// it processes its sound now
    pub live: bool,
    /// a slot is free for it: the module can be installed
    pub free: bool,
    /// Windows' "Audio enhancements" are off for this device: no effect runs there
    pub sysfx: bool,
    /// a headset with its own equalizer: the curve of everything is added there only if asked (apoHs)
    pub hs: bool,
    /// "install" | "remove" while that runs ("" otherwise): the audio services restart meanwhile and
    /// the output device is gone for a few seconds, so the window keeps the module row
    #[serde(skip_serializing_if = "String::is_empty")]
    pub busy: String,
    /// the device it runs on
    #[serde(rename = "busyName", skip_serializing_if = "String::is_empty")]
    pub busy_name: String,
    /// the physical output devices present that can have it, and those that have it
    #[serde(rename = "allDevs")]
    pub all_devs: u32,
    #[serde(rename = "onDevs")]
    pub on_devs: u32,
    /// output devices with Arcmix's module still on them (`take_over`)
    pub arcmix: u32,
    /// the module registered in Windows is an older build than this app's: it lacks what came since
    /// (volume levelling) until it goes on again
    pub old: bool,
}

/// The registered module file differs from the one in this exe (checked at most every 30 s: the file is
/// read whole).
fn module_old() -> bool {
    static C: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
    let Ok(mut c) = C.lock() else { return false };
    if let Some((t, v)) = *c
        && t.elapsed() < std::time::Duration::from_secs(30)
    {
        return v;
    }
    let path = util::reg_open_hklm64(&format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32")).and_then(|k| k.string(""));
    let old = path.is_some_and(|p| std::fs::read(p.trim()).is_ok_and(|b| b != DLL));
    *c = Some((std::time::Instant::now(), old));
    old
}

/// The install or removal in progress: the operation and the device name.
static BUSY: Mutex<Option<(&'static str, String)>> = Mutex::new(None);

/// Grows when an install or removal ends (the registry changed).
static MOD_GEN: AtomicU64 = AtomicU64::new(0);

/// The registry part of the state: the output device, devices, settings and installs it was read for.
struct RegState {
    key: (String, u64, u64, u64),
    at: Instant,
    inst: bool,
    free: bool,
    sysfx: bool,
    all_devs: u32,
    on_devs: u32,
    arcmix: u32,
}

pub fn status(out_id: &str, out_name: &str) -> ModStatus {
    static CACHE: Mutex<Option<RegState>> = Mutex::new(None);
    let (busy, busy_name) = BUSY.lock().ok().and_then(|b| b.clone()).map(|(op, n)| (op.to_string(), n)).unwrap_or_default();
    // the registry is read again when devices, settings or installs change, and at least every 10 s
    let key = (out_id.to_string(), crate::audio::dev_generation(), crate::config::generation(), MOD_GEN.load(Ordering::Acquire));
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !c.as_ref().is_some_and(|r| r.key == key && r.at.elapsed() < Duration::from_secs(10)) {
        let (mut all_devs, mut on_devs) = (0, 0);
        for d in crate::audio::outs_state().iter().filter(|d| !d.is_virtual && (d.state == "on" || d.state == "hsoff")) {
            if installed_on(&d.id) {
                on_devs += 1;
                all_devs += 1;
            } else if free_on(&d.id) {
                all_devs += 1;
            }
        }
        *c = Some(RegState { key, at: Instant::now(), inst: installed_on(out_id), free: free_on(out_id), sysfx: apo::sysfx_off(out_id), all_devs, on_devs, arcmix: arcmix_guids().len() as u32 });
    }
    let Some(r) = c.as_ref() else { return ModStatus::default() };
    let (inst, free, sysfx, all_devs, on_devs, arcmix) = (r.inst, r.free, r.sysfx, r.all_devs, r.on_devs, r.arcmix);
    drop(c);
    let old = on_devs > 0 && module_old();
    ModStatus { inst, live: live_on(out_id), free, sysfx, hs: apo::is_hw_headset(out_name), busy, busy_name, all_devs, on_devs, arcmix, old }
}

/// The module applies the "everything" curve on this device.
pub fn applies_on(c: &Config, id: &str, name: &str) -> bool {
    installed_on(id) && !apo::skips(c, name)
}

/// The number of the last sync run.
static RUNS: AtomicU64 = AtomicU64::new(0);
/// The curves without the one of Game, while that one is applied: without the app nothing splits Chat and Media
/// off, and they would get it too.
static WITHOUT_GAME: Mutex<Option<(Vec<Entry>, u32)>> = Mutex::new(None);

/// (exit) Takes the curve of Game back.
pub fn shutdown() {
    let kept = WITHOUT_GAME.lock().ok().and_then(|mut w| w.take());
    if let Some((entries, level)) = kept {
        // later than any run still on its way
        write_curves(&entries, level, RUNS.fetch_add(1, Ordering::AcqRel) + 1);
    }
}

/// Turned down by as much as a curve lifts at most, dB.
pub fn eq_preamp(bands: &[f64]) -> f32 {
    -(bands.iter().cloned().fold(0.0f64, f64::max) as f32)
}

/// What the module applies on a device: these curves one after another.
fn curve_entry<'a>(guid: &str, curves: impl Iterator<Item = &'a crate::config::SoftEq>) -> Entry {
    let freqs = [32.0f32, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
    let mut e = Entry::EMPTY;
    e.guid = shared::guid_field(guid);
    for se in curves {
        e.on = 1;
        for (f, gain) in freqs.iter().zip(&se.bands) {
            let k = e.n as usize;
            (e.freq[k], e.gain_db[k], e.q[k]) = (*f, *gain as f32, 1.41);
            e.n += 1;
        }
        // the peaks stay below 0 dBFS
        e.preamp_db += eq_preamp(&se.bands);
    }
    e
}

const _: () = assert!(BANDS >= 20, "two curves of ten bands");

/// Writes the curves of the devices that have the module (on a thread: the device list comes from the
/// audio thread).
pub fn sync(c: &Config) {
    let run = RUNS.fetch_add(1, Ordering::AcqRel) + 1;
    let c = c.clone();
    std::thread::spawn(move || {
        let (outs, mics) = crate::audio::list_devices();
        sync_mics(&c, &mics, run);
        let devs: Vec<(String, String)> = outs.into_iter().filter(|d| installed_on(&d.id)).map(|d| (d.id, d.name)).collect();
        if devs.is_empty() {
            // an older run still on its way writes nothing after this one
            CURVES_RUN.fetch_max(run, Ordering::AcqRel);
            return;
        }
        let level = match c.loudness.as_str() {
            "quiet" => 1,
            "balanced" => 2,
            "loud" => 3,
            _ => shared::LEVEL_OFF,
        };
        let user = c.soft_eq.get("all").filter(|s| s.bands.len() == 10 && s.preset != "flat" && s.bands.iter().any(|b| *b != 0.0));
        let game = c.split_game_eq();
        let (mut entries, mut without) = (Vec::new(), Vec::new());
        for (id, name) in devs.iter().take(ENTRIES) {
            let Some(g) = guid_of(id) else { continue };
            let all = user.filter(|_| !apo::skips(&c, name));
            // the curve of Game was asked for by its own switch: also on a headset with its own equalizer
            entries.push(curve_entry(g, all.into_iter().chain(game)));
            without.push(curve_entry(g, all.into_iter()));
        }
        if let Ok(mut w) = WITHOUT_GAME.lock() {
            *w = game.map(|_| (without, level));
        }
        write_curves(&entries, level, run);
    });
}

// ---------- the microphone ----------

/// The microphone in use as of the last sync: its id and name.
static MIC: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));
/// and the number of that sync run: an older one still on its way changes nothing
static MIC_RUN: AtomicU64 = AtomicU64::new(0);

/// Writes mic.bin: the microphone in use is processed, any other passes its sound unchanged.
fn sync_mics(c: &Config, mics: &[crate::audio::AudioDev], run: u64) {
    let id = if c.mic_dev.is_empty() { crate::audio::com::auto_mic(mics).unwrap_or_default() } else { c.mic_dev.clone() };
    let now = mics.iter().find(|d| d.id == id).map(|d| (d.id.clone(), d.name.clone())).unwrap_or_default();
    if let Ok(mut m) = MIC.lock()
        && MIC_RUN.fetch_max(run, Ordering::AcqRel) <= run
        && *m != now
    {
        *m = now.clone();
        MOD_GEN.fetch_add(1, Ordering::AcqRel);
        crate::server::notify_subs();
    }
    static LAST: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    static NEWEST: AtomicU64 = AtomicU64::new(0);
    let entries: Vec<_> = guid_of(&now.0).filter(|_| installed_on(&now.0)).map(|g| mic_entry(c, g)).into_iter().collect();
    // nothing to say, and nothing said before that would have to be taken back
    if entries.is_empty() && !data_dir().is_some_and(|d| d.join(shared::MIC).is_file()) {
        return;
    }
    write_file(shared::MIC, shared::encode_mics(&entries, c.mic_fx.echo), &LAST, &NEWEST, run);
}

fn mic_entry(c: &Config, guid: &str) -> shared::MicEntry {
    let m = &c.mic_fx;
    shared::MicEntry {
        guid: shared::guid_field(guid),
        on: c.mic_in_windows() as u32,
        denoise: match m.denoise && c.on("denoise") {
            true if m.denoise_kind == "dfn" => shared::DEEP,
            on => on as u32,
        },
        order: crate::dsp::order_code(&m.order),
        gate: m.gate as f32,
        ceil: m.ceil as f32,
        comp_db: m.comp_db as f32,
        comp_ratio: if m.comp { m.comp_ratio as f32 } else { 1.0 },
        comp_gain: m.comp_gain as f32,
    }
}

/// For the window: the module on the microphone in use.
#[derive(serde::Serialize, Clone, Debug, Default, PartialEq)]
pub struct MicStatus {
    pub name: String,
    pub inst: bool,
    /// a program records from it now and the module processes that
    pub live: bool,
    /// it can go there: a microphone is present, without Equalizer APO on it
    pub free: bool,
    /// Windows' "Audio enhancements" are off for it
    pub sysfx: bool,
    pub busy: bool,
    /// it can be tried in another slot ("other")
    pub other: bool,
    /// the installed module is older than the app, or in a slot where raw recordings pass it by
    pub old: bool,
}

fn can_move_on(id: &str) -> bool {
    guid_of(id).is_some_and(|g| util::reg_open_hklm64(&fx_key(g)).is_some_and(|k| can_move(&k, util::reg_open_hklm64(OUR_KEY).as_ref(), g)))
}

fn misses_raw_on(id: &str) -> bool {
    guid_of(id).is_some_and(|g| util::reg_open_hklm64(&fx_key(g)).is_some_and(|k| misses_raw(&k, util::reg_open_hklm64(OUR_KEY).as_ref(), g, joined(g))))
}

pub fn mic_status() -> MicStatus {
    type Seen = (u64, Instant, MicStatus);
    static CACHE: Mutex<Option<Seen>> = Mutex::new(None);
    let (id, name) = MIC.lock().map(|m| m.clone()).unwrap_or_default();
    if id.is_empty() {
        return MicStatus::default();
    }
    let now = MOD_GEN.load(Ordering::Acquire);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !c.as_ref().is_some_and(|(g, t, _)| *g == now && t.elapsed() < Duration::from_secs(10)) {
        *c = Some((now, Instant::now(), MicStatus { name, inst: installed_on(&id), free: free_on(&id), sysfx: apo::sysfx_off(&id), other: can_move_on(&id), old: misses_raw_on(&id), ..Default::default() }));
    }
    let s = c.as_ref().map(|c| c.2.clone()).unwrap_or_default();
    MicStatus { old: s.inst && (s.old || module_old()), live: s.inst && live_on(&id), busy: BUSY.lock().is_ok_and(|b| b.is_some()), ..s }
}

/// The id of the microphone in use.
pub fn mic_id() -> String {
    MIC.lock().map(|m| m.0.clone()).unwrap_or_default()
}

/// The microphone in use as the module knows it; 0 — the module is not on it.
pub fn mic_key() -> u64 {
    let id = mic_id();
    guid_of(&id).filter(|_| mic_status().inst).map_or(0, |g| shared::key_of(&shared::guid_field(g)))
}

/// The ring of an app's sound for the microphone.
pub fn map_app_ring() -> Result<&'static crate::appmix::Ring, String> {
    // SAFETY: a Ring is valid with any content
    unsafe { map_file(shared::APP, crate::appmix::Ring::head()) }
}

/// The timeline of what the PC plays.
pub fn map_far() -> Result<&'static crate::aec::Far, String> {
    // SAFETY: a Far is valid with any content
    unsafe { map_file(shared::FAR, crate::aec::Far::head()) }
}

/// Maps a file for writing, made when it is not there; the module maps the same file. Kept for good.
///
/// # Safety
/// T must be valid with any content and be changed through atomics only.
unsafe fn map_file<T>(name: &str, start: [u8; 8]) -> Result<&'static T, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE},
    };
    let size = std::mem::size_of::<T>();
    let path = data_dir().filter(|d| d.is_dir()).ok_or("the module's folder is not there")?.join(name);
    let e = |e: std::io::Error| format!("{name}: {e}");
    let head = |p: &std::path::Path| {
        let mut b = [0u8; 8];
        let f = std::fs::File::open(p).ok()?;
        std::io::Read::read_exact(&mut &f, &mut b).ok()?;
        (f.metadata().ok()?.len() == size as u64).then_some(b)
    };
    if head(&path) != Some(start) {
        // whole under its name at once: the module looks at it as soon as it appears
        let mut b = start.to_vec();
        b.resize(size, 0);
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, &path)).map_err(e)?;
    }
    let f = std::fs::OpenOptions::new().read(true).write(true).open(&path).map_err(e)?;
    // SAFETY: a mapping of the checked size that is never unmapped
    unsafe {
        let map = CreateFileMappingW(HANDLE(f.as_raw_handle()), None, PAGE_READWRITE, 0, size as u32, None).map_err(|e| format!("{name}: {e}"))?;
        let view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, size);
        let _ = CloseHandle(map);
        (view.Value as *const T).as_ref().ok_or_else(|| format!("{name}: not mapped"))
    }
}

/// (background thread) "install", "remove" or "other" on the microphone in use.
pub fn run_mic(op: &'static str) {
    let dev = MIC.lock().map(|m| m.clone()).unwrap_or_default();
    if !dev.0.is_empty() {
        run_on(op, vec![dev]);
    }
}

// ---------- installing (the elevated copy) ----------

use crate::rgb::service::setup::program_files;

fn dll_path() -> Result<PathBuf, String> {
    let dir = program_files().ok_or("no Program Files")?.join("WeyrdRGB");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let main = dir.join("WeyrdRGBApo.dll");
    if std::fs::read(&main).is_ok_and(|b| b == DLL) {
        return Ok(main);
    }
    match std::fs::write(&main, DLL) {
        Ok(()) => Ok(main),
        // loaded by the audio engine: a new build goes next to it under its own name
        Err(_) => {
            let h = DLL.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3));
            let alt = dir.join(format!("WeyrdRGBApo-{h:016x}.dll"));
            std::fs::write(&alt, DLL).map_err(|e| e.to_string())?;
            Ok(alt)
        }
    }
}

fn register(path: &std::path::Path) -> Result<(), String> {
    register_class(path, CLSID).and_then(|_| register_class(path, CLSID_MIC))
}

fn register_class(path: &std::path::Path, clsid: &str) -> Result<(), String> {
    let p = path.to_string_lossy();
    let k = util::reg_create_hklm64(&format!(r"SOFTWARE\Classes\CLSID\{clsid}")).ok_or("CLSID key")?;
    k.set_string("", "WeyrdRGB APO");
    let k = util::reg_create_hklm64(&format!(r"SOFTWARE\Classes\CLSID\{clsid}\InprocServer32")).ok_or("InprocServer32 key")?;
    if !(k.set_string("", &p) && k.set_string("ThreadingModel", "Both")) {
        return Err("InprocServer32 values".into());
    }
    let k = util::reg_create_hklm64(&format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{clsid}")).ok_or("APO key")?;
    let ok = k.set_string("FriendlyName", "WeyrdRGB")
        && k.set_string("Copyright", "Fenderenko, GPL-3.0")
        && k.set_dword("MajorVersion", 1)
        && k.set_dword("MinorVersion", 0)
        && k.set_dword("Flags", 12) // as FLAGS in the module: not in place
        && k.set_dword("MinInputConnections", 1)
        && k.set_dword("MaxInputConnections", 1)
        && k.set_dword("MinOutputConnections", 1)
        && k.set_dword("MaxOutputConnections", 1)
        && k.set_dword("MaxInstances", u32::MAX)
        && k.set_dword("NumAPOInterfaces", 1)
        && k.set_string("APOInterface0", APO_IID);
    if ok { Ok(()) } else { Err("APO values".into()) }
}

/// Lets the audio engine load unsigned effects; the previous value is noted when it was not set.
fn allow_unsigned() -> bool {
    let Some(k) = util::reg_create_hklm64(AUDIO_KEY) else { return false };
    let cur = k.dword(UNPROTECTED);
    if cur == Some(1) {
        return true;
    }
    if let Some(o) = util::reg_create_hklm64(OUR_KEY) {
        if o.dword(UNPROTECTED_WAS).is_none() {
            o.set_dword(UNPROTECTED_WAS, cur.unwrap_or(2));
        }
    }
    k.set_dword(UNPROTECTED, 1)
}

/// Puts the protection back as it was before the installer, once no device has the module and
/// Equalizer APO is on none (it needs the same value).
fn restore_protection() {
    let Some(o) = util::reg_create_hklm64(OUR_KEY) else { return };
    let Some(was) = o.dword(UNPROTECTED_WAS) else { return };
    let guids = all_guids();
    let used = guids.iter().any(|g| util::reg_open_hklm64(&fx_key(g)).is_some_and(|k| has_module(&k)) || apo::active_on(&format!("x.{g}")));
    if used {
        return;
    }
    if let Some(k) = util::reg_create_hklm64(AUDIO_KEY) {
        if was == 2 {
            k.delete(UNPROTECTED);
        } else {
            k.set_dword(UNPROTECTED, was);
        }
    }
    o.delete(UNPROTECTED_WAS);
}

/// %ProgramData%\WeyrdRGB, open to the audio engine: LocalService, write-restricted tokens and its sandbox
/// (all application packages, all restricted ones); users read it and create their own files there (the
/// app's curves.bin), as ProgramData allows.
fn open_data_dir() {
    let Some(dir) = data_dir() else { return };
    // anyone may make folders in ProgramData: a link there would lead the permissions somewhere else
    let link = |p: &std::path::Path| std::fs::symlink_metadata(p).is_ok_and(|m| std::os::windows::fs::MetadataExt::file_attributes(&m) & 0x400 != 0);
    let files = [shared::CURVES, shared::MIC].map(|f| dir.join(f));
    if std::fs::create_dir_all(&dir).is_err() || link(&dir) || files.iter().any(|f| link(f)) {
        return;
    }
    // a folder made by someone else before the installer: theirs no more, with the access ProgramData gives
    let _ = std::process::Command::new("icacls").arg(&dir).args(["/setowner", "*S-1-5-32-544"]).creation_flags_no_window().status();
    let _ = std::process::Command::new("icacls").arg(&dir).arg("/reset").creation_flags_no_window().status();
    let grants = ["*S-1-5-19:(OI)(CI)M", "*S-1-5-33:(OI)(CI)M", "*S-1-15-2-1:(OI)(CI)M", "*S-1-15-2-2:(OI)(CI)M", "*S-1-5-32-545:(OI)(CI)RX"];
    let _ = std::process::Command::new("icacls").arg(&dir).arg("/grant").args(grants).creation_flags_no_window().status();
    // the sandbox runs at low integrity: without a low label it may read the folder but not write there
    let _ = std::process::Command::new("icacls").arg(&dir).args(["/setintegritylevel", "(OI)(CI)L"]).creation_flags_no_window().status();
    // made here (by this elevated copy) they would be read-only for the app, which replaces them with every
    // change: users may change these two files
    for f in files {
        // a new file with what the app wrote: the one there may be a hard link to a file of the system,
        // which must get neither read out nor opened to users
        let b = std::fs::read(&f).ok().filter(|b| shared::decode_curves(b).is_some() || shared::decode_mics(b).is_some());
        if !write_new(&f, &b.unwrap_or_default()) {
            continue;
        }
        let _ = std::process::Command::new("icacls").arg(&f).args(["/grant", "*S-1-5-32-545:M"]).creation_flags_no_window().status();
    }
}

/// (the elevated copy) Writes a file anew, never into one that is there: that may be someone else's.
fn write_new(path: &std::path::Path, b: &[u8]) -> bool {
    let _ = std::fs::remove_file(path);
    let r = std::fs::File::create_new(path).and_then(|mut f| std::io::Write::write_all(&mut f, b));
    if let Err(e) = &r {
        logf!("apomod: {} not written: {e}", path.display());
    }
    r.is_ok()
}

/// PKEY_FX_Association: the kind of pin the effects belong to; KSNODETYPE_ANY. A device whose driver
/// brings no effects of its own (a pro-audio interface, a virtual cable) has none, and without it the
/// engine builds no effect chain there at all.
const FX_ASSOC: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},0";
const KSNODETYPE_ANY: &str = "{00000000-0000-0000-0000-000000000000}";
/// PKEY_MFX_ProcessingModes_Supported_For_Streaming: the mode effect runs in the default mode
const MFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},6";
const MODE_DEFAULT: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";
/// the same for the stream effect; programs for calls record in a mode of their own
const SFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},5";
const MODE_CALLS: &str = "{98951333-B9CD-48B1-A0A3-FF40682D73F7}";

/// and for the endpoint effect
const EFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},7";
/// What the installer did on a device, in HKLM\SOFTWARE\WeyrdRGB, so that removing undoes it: values it
/// added ("Added {guid}": names split by '|'), the slot it wrapped ("Wrapped {guid}": slot|CLSID), the
/// composite list it joined ("Appended {guid}": slot); and the slot of a microphone the user moved it to
/// ("Chosen {guid}"), which updates keep.
const CHOSEN: &str = "Chosen";

fn note_name(what: &str, guid: &str) -> String {
    format!("{what} {guid}")
}

/// Writes what the engine needs to run the module: the association on a device without effects of its
/// own, the streaming mode of a mode slot it adds; returns what it added.
fn add_chain_values(k: &util::RegKey, slots: &[&str], bare: bool) -> Vec<&'static str> {
    let mut added = Vec::new();
    // a device with effects of its own has its association from the driver
    if bare && !k.has(FX_ASSOC) && k.set_string(FX_ASSOC, KSNODETYPE_ANY) {
        added.push(FX_ASSOC);
    }
    if slots.contains(&MFX) && !k.has(MFX_MODES) && k.set_multi_string(MFX_MODES, &[MODE_DEFAULT]) {
        added.push(MFX_MODES);
    }
    if slots.contains(&SFX) && !k.has(SFX_MODES) && k.set_multi_string(SFX_MODES, &[MODE_DEFAULT, MODE_CALLS]) {
        added.push(SFX_MODES);
    }
    if slots.contains(&EFX) && !k.has(EFX_MODES) && k.set_multi_string(EFX_MODES, &[MODE_DEFAULT]) {
        added.push(EFX_MODES);
    }
    added
}

/// wrap.txt for the module: every wrapped device and its effect. The installer always writes it, so the
/// file belongs to the administrators and users cannot put another effect there.
fn write_wrap_file() {
    let Some(dir) = data_dir() else { return };
    let o = util::reg_open_hklm64(OUR_KEY);
    let guids = all_guids();
    let mut text = String::new();
    for g in guids {
        if let Some((_, clsid)) = o.as_ref().and_then(|o| o.string(&note_name("Wrapped", &g))).as_deref().and_then(|v| v.split_once('|')) {
            text.push_str(&format!("{} {clsid}\r\n", g.to_uppercase()));
        }
    }
    write_new(&dir.join(shared::WRAP), text.as_bytes());
}

/// Takes the module off a device and puts back what it changed (no restart).
fn take_off(guid: &str) {
    if let Some(k) = fx_for_writing(guid) {
        undo(&k, existing(OUR_KEY).as_ref(), guid, &WEYRD);
    }
}

/// Only an existing key: nothing is created for an unknown GUID or another app.
fn existing(path: &str) -> Option<util::RegKey> {
    util::reg_open_hklm64(path).and_then(|_| util::reg_create_hklm64(path))
}

fn fx_for_writing(guid: &str) -> Option<util::RegKey> {
    existing(&fx_key(guid))
}

/// Both modules off one device, the one on top first: it knows the other as what it wrapped, and only the
/// one below knows the device's own effect.
fn undo_both<V: Vals>(k: &V, ours: Option<&V>, arc: Option<&V>, guid: &str) {
    if has_module_of(k, &ARCMIX) && arc.is_some_and(|a| wraps(a, guid, &WEYRD)) {
        undo(k, arc, guid, &ARCMIX);
        undo(k, ours, guid, &WEYRD);
    } else {
        undo(k, ours, guid, &WEYRD);
        undo(k, arc, guid, &ARCMIX);
    }
}

/// The slots of a device without the module of `who`, as its notes say they were.
fn undo<V: Vals>(k: &V, notes: Option<&V>, guid: &str, who: &Owner) {
    let it = |c: &str| who.is(c);
    let note = |what: &str| notes.and_then(|o| o.get(&note_name(what, guid)));
    let forget = |what: &str| {
        if let Some(o) = notes {
            o.del(&note_name(what, guid));
        }
    };
    // the wrapped effect goes back into its slot
    if let Some((slot, clsid)) = note("Wrapped").as_deref().and_then(|v| v.split_once('|')) {
        let name = format!("{FX}{slot}");
        if k.get(&name).is_some_and(|v| it(&v)) {
            k.set(&name, clsid);
        }
    }
    forget("Wrapped");
    for s in OURS {
        let name = format!("{FX}{s}");
        if k.get(&name).is_some_and(|v| it(&v)) {
            k.del(&name);
        }
    }
    for l in LISTS {
        let name = format!("{FX}{l}");
        let list = k.list(&name);
        if list.iter().any(|c| it(c)) {
            let rest: Vec<&str> = list.iter().map(String::as_str).filter(|c| !it(c)).collect();
            if rest.is_empty() {
                k.del(&name);
            } else {
                k.set_list(&name, &rest);
            }
        }
    }
    forget("Appended");
    if let Some(list) = note("Added") {
        for name in list.split('|').filter(|x| !x.is_empty()) {
            k.del(name);
        }
    }
    forget("Added");
    forget(CHOSEN);
}

/// The keys `takeover` changes, exported as .reg files into a new folder under
/// %ProgramFiles%\WeyrdRGB\backup (only administrators write there). For mending by hand: importing one
/// brings the old values back but does not delete the new ones, and the audio services have to restart.
fn backup(guids: &[String]) -> bool {
    let Some(pf) = program_files() else { return false };
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let dir = pf.join("WeyrdRGB").join("backup").join(t.to_string());
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut keys: Vec<(String, String)> = guids.iter().flat_map(|g| [(fx_key(g), format!("{g}.reg")), (format!(r"{}\Properties", apo::dev_key(g)), format!("{g}-properties.reg"))]).collect();
    keys.extend([WEYRD, ARCMIX].iter().filter(|w| util::reg_open_hklm64(w.notes).is_some()).map(|w| (w.notes.to_string(), format!("{}.reg", w.notes.replace('\\', "-")))));
    keys.iter().all(|(key, file)| {
        let mut c = std::process::Command::new("reg");
        c.args(["export", &format!(r"HKLM\{key}")]).arg(dir.join(file)).args(["/y", "/reg:64"]);
        c.creation_flags_no_window().status().is_ok_and(|s| s.success())
    })
}

/// (the elevated copy) Ours instead of Arcmix's module, wherever Arcmix's is: both come off, which leaves the device's own effects, and ours goes on again. Arcmix's files and its
/// class stay: nothing uses them any more. Exit codes as `elevated`; 7 — no backup, nothing changed.
fn takeover() -> i32 {
    let guids = arcmix_guids();
    if guids.is_empty() {
        return 0;
    }
    if !backup(&guids) {
        return 7;
    }
    let Ok(path) = dll_path() else { return 3 };
    if register(&path).is_err() {
        return 4;
    }
    open_data_dir();
    if !allow_unsigned() {
        return 6;
    }
    // Arcmix noted how the protection was before it: that is ours to restore now
    if let (Some(o), Some(a)) = (util::reg_create_hklm64(OUR_KEY), existing(ARCMIX.notes))
        && let Some(was) = a.dword(UNPROTECTED_WAS)
        && (o.dword(UNPROTECTED_WAS).is_some() || o.set_dword(UNPROTECTED_WAS, was))
    {
        a.delete(UNPROTECTED_WAS);
    }
    // a run cut short is finished by the next one
    let Some(notes) = util::reg_create_hklm64(OUR_KEY).filter(|o| o.set_string(PENDING, &guids.join(","))) else { return 5 };
    let mut code = 0;
    let mut done = Vec::new();
    let mut left = Vec::new();
    for g in &guids {
        if let Some(k) = fx_for_writing(g) {
            // the slot chosen for a microphone outlives it
            let chosen = notes.string(&note_name(CHOSEN, g));
            undo_both(&k, Some(&notes), existing(ARCMIX.notes).as_ref(), g);
            if let Some(s) = chosen {
                notes.set_string(&note_name(CHOSEN, g), &s);
            }
        }
        match install_on(g, false) {
            Ok(place) => done.push((g.as_str(), place)),
            Err(c) => {
                left.push(g.as_str());
                code = c;
            }
        }
    }
    if left.is_empty() {
        notes.delete(PENDING);
    } else {
        notes.set_string(PENDING, &left.join(","));
    }
    write_wrap_file();
    restart_audio();
    clean_old_dlls();
    write_diag(&done);
    if code == 0 && !arcmix_guids().is_empty() { 5 } else { code }
}

/// (after installing) What the engine did: whether audiodg has the module loaded and the effect values of
/// each device, into %ProgramData%\WeyrdRGB\diag.txt for the app's log. Read-only.
fn write_diag(done: &[(&str, String)]) {
    let Some(dir) = data_dir() else { return };
    std::thread::sleep(std::time::Duration::from_secs(6)); // a stream starts again after the restart
    let run = |cmd: &str, args: &[&str]| std::process::Command::new(cmd).args(args).creation_flags_no_window().output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let modules = run("tasklist", &["/m", "/fi", "imagename eq audiodg.exe", "/fo", "list"]);
    let ours: Vec<&str> = modules.lines().filter(|l| l.to_ascii_lowercase().contains("weyrdrgb")).collect();
    let mut text = format!("audiodg modules with \"weyrdrgb\": {}\r\n", if ours.is_empty() { "none".to_string() } else { ours.join(", ") });
    for (guid, place) in done {
        text.push_str(&format!("{guid} placement: {place}\r\n"));
    }
    text.push_str(&format!("\r\n{modules}\r\n"));
    for (guid, _) in done {
        text.push_str(&run("reg", &["query", &format!(r"HKLM\{}", fx_key(guid))]));
        text.push_str("\r\n");
    }
    write_new(&dir.join("diag.txt"), text.as_bytes());
}

/// PKEY_AudioEndpoint_Disable_SysFx: Windows sets it after 10 failed effect loads (the earlier builds of
/// the module failed in the protected engine); installing means effects are wanted there again.
const SYSFX_OFF: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";

fn enable_effects(guid: &str) {
    for sub in ["FxProperties", "Properties"] {
        if let Some(k) = util::reg_create_hklm64(&format!(r"{}\{sub}", apo::dev_key(guid))) {
            if k.dword(SYSFX_OFF) == Some(1) {
                k.delete(SYSFX_OFF);
            }
        }
    }
}

/// Deletes the copies of the module left by earlier builds (a new build goes under its own name while the
/// engine holds the old file); the registered one stays, one still loaded fails and waits for next time.
fn clean_old_dlls() {
    let Some(cur) = util::reg_open_hklm64(&format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32")).and_then(|k| k.string("")).map(PathBuf::from) else { return };
    let Some(dir) = cur.parent() else { return };
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("weyrdrgbapo") && name.ends_with(".dll") && !e.path().as_os_str().eq_ignore_ascii_case(cur.as_os_str()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Restarts the Windows audio services so the device picks the change up (sound stops for a second).
/// The endpoint builder caches the effect properties of devices: it restarts as well.
/// Services that depend on them and were running ("/y" stops them too) start again afterwards.
fn restart_audio() {
    let deps = running_dependents();
    let steps: [&[&str]; 4] = [&["stop", "audiosrv", "/y"], &["stop", "AudioEndpointBuilder", "/y"], &["start", "AudioEndpointBuilder"], &["start", "audiosrv"]];
    for args in steps {
        let _ = std::process::Command::new("net").args(args).creation_flags_no_window().status();
    }
    // the list is in reverse start order
    for d in deps.iter().rev() {
        let _ = std::process::Command::new("sc").args(["start", d.as_str()]).creation_flags_no_window().status();
    }
}

/// The running services that depend (directly or not) on the audio services, besides those two;
/// from `sc enumdepend` (its field names are not localised; state 4 — running).
fn running_dependents() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for svc in ["AudioEndpointBuilder", "audiosrv"] {
        let Ok(o) = std::process::Command::new("sc").args(["enumdepend", svc, "65536"]).creation_flags_no_window().output() else { continue };
        let text = String::from_utf8_lossy(&o.stdout);
        let mut name: Option<String> = None;
        for l in text.lines() {
            let l = l.trim();
            if let Some(n) = l.strip_prefix("SERVICE_NAME:") {
                name = Some(n.trim().to_string());
            } else if let Some(s) = l.strip_prefix("STATE")
                && let Some(n) = name.take()
                && s.trim_start().trim_start_matches(':').trim_start().starts_with('4')
                && !n.eq_ignore_ascii_case("audiosrv")
                && !n.eq_ignore_ascii_case("AudioEndpointBuilder")
                && !out.iter().any(|x| x.eq_ignore_ascii_case(&n))
            {
                out.push(n);
            }
        }
    }
    out
}

trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

impl NoWindow for std::process::Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
    }
}

/// (the elevated copy) Exit codes: 0 — done, 2 — bad request, 3 — files, 4 — registration,
/// 5 — the device's effect keys, 6 — unsigned effects could not be allowed, 10 — Equalizer APO is on the
/// device (not touched). `guids` — one or several devices, comma-separated (one prompt, one restart of
/// the audio services); with several, the first failure is returned and the rest still go on.
pub fn elevated(op: &str, guids: &str) -> i32 {
    // the data folder only: curves.bin left read-only by an earlier install (before 1.3.0)
    if op == "access" {
        open_data_dir();
        return 0;
    }
    if op == "takeover" {
        return takeover();
    }
    if op == "clean" {
        let (lights, module) = (crate::rgb::service::setup::remove(), clean());
        return if module == 0 { lights } else { module };
    }
    let gs: Vec<&str> = guids.split(',').collect();
    if !gs.iter().all(|g| valid_guid(g)) {
        return 2;
    }
    match op {
        "install" | "other" => {
            let path = match dll_path() {
                Ok(p) => p,
                Err(_) => return 3,
            };
            if register(&path).is_err() {
                return 4;
            }
            open_data_dir();
            if !allow_unsigned() {
                return 6;
            }
            let mut code = 0;
            let mut done = Vec::new();
            for g in gs {
                match install_on(g, op == "other") {
                    Ok(place) => done.push((g, place)),
                    Err(c) if code == 0 => code = c,
                    Err(_) => {}
                }
            }
            if done.is_empty() {
                // nothing went on: the protection goes back unless the module or Equalizer APO is elsewhere
                restore_protection();
            } else {
                // the module logs errors only: what the test builds wrote before goes
                if let Some(d) = data_dir() {
                    let _ = std::fs::remove_file(d.join("apo.log"));
                }
                restart_audio();
                clean_old_dlls();
                write_diag(&done);
            }
            code
        }
        "remove" => {
            for g in gs {
                take_off(g);
            }
            write_wrap_file();
            restore_protection();
            restart_audio();
            clean_old_dlls();
            0
        }
        _ => 2,
    }
}

/// (the uninstaller) Takes the module and the light service out of Windows; asks for permission only when
/// there is something to take away. 0 — done or nothing to do.
pub fn uninstall() -> i32 {
    let there = |p: &str| util::reg_open_hklm64(p).is_some();
    if !crate::rgb::conflicts::light_service() && !there(OUR_KEY) && !there(&format!(r"SOFTWARE\Classes\CLSID\{CLSID}")) {
        return 0;
    }
    let Ok(exe) = std::env::current_exe() else { return 1 };
    apo::run_elevated(&exe.to_string_lossy(), "--apomod clean -").map_or(1, |c| c as i32)
}

/// (the elevated copy) Everything of the module but its backups. A device with Equalizer APO is left alone:
/// it may run the module inside itself, and then the class and the file stay for it. 5 — it would not come off
/// some device: everything stays, the notes for undoing it above all.
fn clean() -> i32 {
    let all = all_guids();
    let (busy, free): (Vec<&String>, Vec<&String>) = all.iter().partition(|g| apo::active_on(&format!("x.{g}")));
    let ours = |g: &str| util::reg_open_hklm64(&fx_key(g)).is_some_and(|k| has_module(&k));
    let on: Vec<&&String> = free.iter().filter(|g| ours(g)).collect();
    on.iter().for_each(|g| take_off(g));
    write_wrap_file();
    restore_protection();
    if !on.is_empty() {
        restart_audio();
    }
    let noted = |g: &str| util::reg_open_hklm64(OUR_KEY).is_some_and(|o| ["Added", "Wrapped", "Appended"].iter().any(|w| o.has(&note_name(w, g))));
    if free.iter().any(|g| ours(g)) {
        return 5;
    }
    if busy.iter().any(|g| ours(g) || noted(g)) {
        return 0;
    }
    let mut keys: Vec<String> = [CLSID, CLSID_MIC].iter().flat_map(|c| [format!(r"SOFTWARE\Classes\CLSID\{c}"), format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{c}")]).collect();
    // the protection could not go back yet (Equalizer APO needs it off): its old value stays noted
    if util::reg_open_hklm64(OUR_KEY).is_some_and(|o| o.dword(UNPROTECTED_WAS).is_none()) {
        keys.push(OUR_KEY.to_string());
    }
    for k in keys {
        let _ = std::process::Command::new("reg").args(["delete", &format!(r"HKLM\{k}"), "/f", "/reg:64"]).creation_flags_no_window().status();
    }
    let Some(dir) = program_files().map(|p| p.join("WeyrdRGB")) else { return 0 };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("weyrdrgbapo") && name.ends_with(".dll") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    0
}

/// "{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}": the only form of a device argument of the elevated copy.
fn valid_guid(g: &str) -> bool {
    g.len() == 38 && g.is_ascii() && g.starts_with('{') && g.ends_with('}') && g[1..37].bytes().all(|b| b == b'-' || b.is_ascii_hexdigit()) && windows::core::GUID::try_from(&g[1..37]).is_ok()
}

/// Writes the class of the module, `ours`, where the plan says.
fn put(k: &impl Vals, place: &Place, ours: &str) -> bool {
    match place {
        Place::Fresh(slots) => slots.iter().all(|s| k.set(&format!("{FX}{s}"), ours)),
        Place::Wrap(slot, _) => k.set(&format!("{FX}{slot}"), ours),
        Place::Append(slot) => {
            let name = format!("{FX}{slot}");
            let list = k.list(&name);
            k.set_list(&name, &list.iter().map(String::as_str).chain([ours]).collect::<Vec<_>>())
        }
    }
}

/// (the elevated copy) Puts the module into one device's effect keys; the placement for the diagnostics.
/// `other` — a microphone's other slot than now.
fn install_on(guid: &str, other: bool) -> Result<String, i32> {
    if apo::active_on(&format!("x.{guid}")) {
        return Err(10);
    }
    // only a device Windows knows: no keys are made for another GUID
    if util::reg_open_hklm64(&apo::dev_key(guid)).is_none() {
        return Err(5);
    }
    let mic = is_mic(guid);
    let ours = if mic { CLSID_MIC } else { CLSID };
    // an update keeps the slot that was found to work
    let mut chosen = util::reg_open_hklm64(OUR_KEY).and_then(|o| o.string(&note_name(CHOSEN, guid))).and_then(|v| [EFX, SFX, LFX].into_iter().find(|s| *s == v));
    let now = util::reg_open_hklm64(&fx_key(guid)).and_then(|k| slot_now(&k)).filter(|_| other);
    // an earlier placement (another build, another model) is undone first
    take_off(guid);
    let Some(k) = util::reg_create_hklm64(&fx_key(guid)) else { return Err(5) };
    let slots = slots_of(Some(&k));
    chosen = now.and_then(|n| next_slot(&slots, n)).or(chosen);
    let want = chosen.unwrap_or_else(|| best_slot(joined(guid)));
    let place = if mic { plan_mic(&slots, want) } else { plan_by(&slots) };
    let bare = mic && !MODERN.iter().chain(&[LFX, GFX]).any(|s| slots(s).is_some());
    drop(slots);
    let o = util::reg_create_hklm64(OUR_KEY);
    let note = |what: &str, v: &str| {
        if let Some(o) = &o {
            o.set_string(&note_name(what, guid), v);
        }
    };
    if let Some(s) = chosen.filter(|_| mic) {
        note(CHOSEN, s);
    }
    match &place {
        Place::Fresh(slots) => {
            let added = add_chain_values(&k, slots, bare || slots.len() == 2);
            if !added.is_empty() {
                note("Added", &added.join("|"));
            }
        }
        Place::Wrap(slot, theirs) => note("Wrapped", &format!("{slot}|{theirs}")),
        Place::Append(slot) => note("Appended", slot),
    }
    let ok = put(&k, &place, ours);
    write_wrap_file();
    if !ok {
        take_off(guid);
        write_wrap_file();
        return Err(5);
    }
    enable_effects(guid);
    Ok(format!("{place:?}"))
}

/// The output devices the module can still go on: physical, present, without it and without Equalizer APO.
fn missing_on(outs: &[(String, String)]) -> Vec<(String, String)> {
    outs.iter().filter(|(id, name)| !crate::audio::com::is_virtual_id(id, name) && guid_of(id).is_some() && !installed_on(id) && free_on(id)).cloned().collect()
}

/// (audio thread, with every device list) EQ Windows works everywhere by itself: the module goes on the
/// output devices that do not have it yet, all of them with one administrator prompt (config apoAuto,
/// chosen in the introduction; not before it is passed). A device asked about once is not asked again —
/// "Install" in the window stays for it.
pub fn auto_install(outs: &[(String, String)]) {
    // the settings are read without a copy, and devices asked about are left out before any registry read
    let fresh: Option<Vec<(String, String)>> = crate::config::with(|c| (c.apo_auto && c.onboarded).then(|| outs.iter().filter(|(id, _)| !c.apo_asked.contains(id)).cloned().collect()));
    let Some(fresh) = fresh.filter(|f| !f.is_empty()) else { return };
    if BUSY.lock().is_ok_and(|b| b.is_some()) {
        return;
    }
    let want = missing_on(&fresh);
    if want.is_empty() {
        return;
    }
    let ids: Vec<String> = want.iter().map(|(id, _)| id.clone()).collect();
    crate::config::set(|c| c.apo_asked.extend(ids));
    logf!("apomod: installing on {} device(s) by itself", want.len());
    std::thread::spawn(move || run_on("install", want));
}

/// (from the introduction) EQ Windows on: the module on every output device now, with one prompt (also
/// those asked about before), and on new ones by itself later.
pub fn install_all() {
    crate::config::set(|c| c.apo_auto = true);
    let outs: Vec<(String, String)> = crate::audio::list_devices().0.into_iter().map(|d| (d.id, d.name)).collect();
    let want = missing_on(&outs);
    if !want.is_empty() {
        run_on("install", want);
    }
}

/// (from the window) The module goes on again where it is, with one prompt: the newer build from this exe
/// takes the place of the registered one.
pub fn update_all() {
    let (outs, mics) = crate::audio::list_devices();
    let devs: Vec<(String, String)> = outs.into_iter().chain(mics).filter(|d| installed_on(&d.id)).map(|d| (d.id, d.name)).collect();
    if !devs.is_empty() {
        logf!("apomod: updating the module on {} device(s)", devs.len());
        run_on("install", devs);
    }
}

/// (background thread) Installs or removes the module on the current output device, elevated; the window
/// follows through the state.
pub fn run(op: &'static str, id: String) {
    if op == "remove" {
        // taken off by hand: not put back by itself (auto_install)
        let k = id.clone();
        crate::config::set(|c| {
            if !c.apo_asked.contains(&k) {
                c.apo_asked.push(k);
            }
        });
    }
    let o = crate::audio::out_state();
    let name = if o.id == id { if o.short.is_empty() { o.name } else { o.short } } else { String::new() };
    run_on(op, vec![(id, name)]);
}

/// (background thread) The same on several devices with one prompt.
fn run_on(op: &'static str, devs: Vec<(String, String)>) {
    let gs: Vec<String> = devs.iter().filter_map(|(id, _)| guid_of(id).map(String::from)).collect();
    if gs.is_empty() {
        return;
    }
    let names: Vec<&str> = devs.iter().map(|(_, n)| n.as_str()).filter(|n| !n.is_empty()).collect();
    elevate(op, &gs.join(","), names.join(", "));
}

/// (background thread, from the window) Arcmix's module comes off every device, ours takes its place.
pub fn take_over() {
    if crate::autostart::arcmix_running() {
        return; // it would write to its module meanwhile; the window says to quit it
    }
    match elevate("takeover", "-", "all outputs".into()) {
        Some(Some(0)) | None => {}
        Some(None) => logf!("apomod: takeover cancelled"),
        Some(Some(7)) => crate::tray::balloon("Nothing was changed", "The backup of the audio settings could not be written.", true),
        Some(Some(c)) => crate::tray::balloon("Arcmix's module is not fully replaced", &format!("Some devices could not be changed (code {c}). Try again, or see the log."), true),
    }
}

/// Runs the elevated copy, one at a time: a second click while it runs does nothing (None).
fn elevate(op: &'static str, arg: &str, names: String) -> Option<Option<u32>> {
    let exe = std::env::current_exe().ok()?;
    {
        let mut b = BUSY.lock().ok()?;
        if b.is_some() {
            return None;
        }
        *b = Some((op, names));
    }
    crate::server::notify_subs();
    let r = apo::run_elevated(&exe.to_string_lossy(), &format!("--apomod {op} {arg}"));
    logf!("apomod: {op} on {arg}: {r:?}");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    MOD_GEN.fetch_add(1, Ordering::AcqRel);
    sync(&crate::config::get());
    if let Ok(mut b) = BUSY.lock() {
        *b = None;
    }
    crate::server::notify_subs();
    Some(r)
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::BTreeMap};

    use super::*;

    /// A registry key: a single value is a list of one.
    #[derive(Default, Clone, PartialEq, Debug)]
    struct Key(RefCell<BTreeMap<String, Vec<String>>>);

    impl Vals for Key {
        fn get(&self, name: &str) -> Option<String> {
            self.0.borrow().get(name).and_then(|v| v.first().cloned())
        }
        fn list(&self, name: &str) -> Vec<String> {
            self.0.borrow().get(name).cloned().unwrap_or_default()
        }
        fn set(&self, name: &str, v: &str) -> bool {
            self.set_list(name, &[v])
        }
        fn set_list(&self, name: &str, v: &[&str]) -> bool {
            self.0.borrow_mut().insert(name.into(), v.iter().map(|x| x.to_string()).collect());
            true
        }
        fn del(&self, name: &str) {
            self.0.borrow_mut().remove(name);
        }
    }

    fn key(vals: &[(&str, &[&str])]) -> Key {
        let k = Key::default();
        for (n, v) in vals {
            k.set_list(&if n.starts_with(',') { format!("{FX}{n}") } else { n.to_string() }, v);
        }
        k
    }

    const WIN: &str = "{13AB3EBD-137E-4903-9D89-60BE8277FD17}";

    /// Both modules come off; the device's own values and no notes are left.
    fn both_off(dev: &Key, ours: &Key, arc: &Key) {
        undo_both(dev, Some(ours), Some(arc), "{g}");
        assert!(!has_module_of(dev, &WEYRD) && !has_module_of(dev, &ARCMIX));
        assert_eq!((ours, arc), (&Key::default(), &Key::default()));
    }

    #[test]
    fn the_curve_of_game_comes_after_the_one_of_everything() {
        let eq = |g: f64| crate::config::SoftEq { bands: vec![g; 10], preset: "custom".into(), custom: vec![] };
        let (all, game) = (eq(3.0), eq(-2.0));
        let e = curve_entry("{x}", [&all, &game].into_iter());
        assert_eq!((e.on, e.n, e.preamp_db), (1, 20, -3.0));
        assert_eq!((e.freq[0], e.gain_db[9], e.freq[10], e.gain_db[10]), (32.0, 3.0, 32.0, -2.0));
        assert_eq!(curve_entry("{x}", [].into_iter()).on, 0);
        // Game has a curve of its own only while the other groups are split off
        let mut c = Config::default();
        c.soft_eq.insert("game".into(), game);
        assert!(c.split_game_eq().is_none());
        c.split = true;
        assert!(c.split_game_eq().is_some());
        (c.route.on, c.cables) = (true, true);
        assert!(c.split_game_eq().is_none());
    }

    #[test]
    fn arcmix_inside_ours_gives_back_the_windows_effect() {
        let dev = key(&[(",5", &["{S}"]), (",6", &[CLSID])]);
        let ours = key(&[("Wrapped {g}", &[&format!(",6|{}", ARCMIX.clsid)])]);
        assert!(wraps(&ours, "{g}", &ARCMIX) && !wraps(&ours, "{other}", &ARCMIX));
        both_off(&dev, &ours, &key(&[("Wrapped {g}", &[&format!(",6|{WIN}")])]));
        assert_eq!(dev, key(&[(",5", &["{S}"]), (",6", &[WIN])]));
    }

    #[test]
    fn ours_inside_arcmix_gives_back_the_windows_effect() {
        let dev = key(&[(",6", &[ARCMIX.clsid])]);
        both_off(&dev, &key(&[("Wrapped {g}", &[&format!(",6|{WIN}")])]), &key(&[("Wrapped {g}", &[&format!(",6|{CLSID}")])]));
        assert_eq!(dev, key(&[(",6", &[WIN])]));
    }

    #[test]
    fn a_stale_note_is_not_arcmix() {
        let note = key(&[("Wrapped {g}", &[&format!(",6|{}", ARCMIX.clsid)])]);
        assert!(!has_arcmix(&key(&[(",6", &[WIN])]), Some(&note), "{g}"));
        assert!(has_arcmix(&key(&[(",6", &[CLSID])]), Some(&note), "{g}"));
        assert!(has_arcmix(&key(&[(",6", &[ARCMIX.clsid])]), None, "{g}"));
    }

    #[test]
    fn a_shared_list_keeps_the_drivers_effect() {
        let dev = key(&[(",14", &["{D}", ARCMIX.clsid, CLSID])]);
        both_off(&dev, &key(&[("Appended {g}", &[",14"])]), &key(&[("Appended {g}", &[",14"])]));
        assert_eq!(dev, key(&[(",14", &["{D}"])]));
    }

    #[test]
    fn a_device_without_effects_is_bare_again() {
        // Arcmix took both slots and added two values, ours then wrapped one of the slots
        let dev = key(&[(",2", &[ARCMIX.clsid]), (",6", &[CLSID]), (FX_ASSOC, &[KSNODETYPE_ANY]), (MFX_MODES, &[MODE_DEFAULT])]);
        both_off(&dev, &key(&[("Wrapped {g}", &[&format!(",6|{}", ARCMIX.clsid)])]), &key(&[("Added {g}", &[&format!("{FX_ASSOC}|{MFX_MODES}")])]));
        assert_eq!(dev, Key::default());
    }

    #[test]
    fn arcmix_alone_on_an_unplugged_device() {
        let dev = key(&[(",6", &[ARCMIX.clsid])]);
        assert!(has_module_of(&dev, &ARCMIX));
        both_off(&dev, &Key::default(), &key(&[("Wrapped {g}", &[&format!(",6|{WIN}")])]));
        assert_eq!(dev, key(&[(",6", &[WIN])]));
    }

    fn place(slots: &[(&str, &str)]) -> Place {
        plan_by(|s| slots.iter().find(|(k, _)| *k == s).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn our_class_goes_into_the_slot() {
        for ours in [CLSID, CLSID_MIC] {
            for (before, place) in [
                (key(&[]), Place::Fresh(vec![GFX, MFX])),
                (key(&[(MFX, &["{A}"])]), Place::Wrap(MFX, "{A}".into())),
                (key(&[(SFX_LIST, &["{A}", "{B}"])]), Place::Append(SFX_LIST)),
            ] {
                assert!(put(&before, &place, ours));
                assert!(has_module_of(&before, &WEYRD), "{place:?}");
                if let Place::Append(s) = place {
                    assert_eq!(before.list(&format!("{FX}{s}")), ["{A}", "{B}", ours]);
                }
            }
        }
    }

    #[test]
    fn placement_on_a_microphone() {
        let place = |slots: &[(&str, &str)], want| plan_mic(|s| slots.iter().find(|(k, _)| *k == s).map(|(_, v)| v.to_string()), want);
        // no effects at all: the slot asked for
        for s in [EFX, SFX, LFX] {
            assert_eq!(place(&[], s), Place::Fresh(vec![s]));
        }
        // the driver's own effects stay, inside ours or beside it
        assert_eq!(place(&[(LFX, "{A}")], EFX), Place::Wrap(LFX, "{A}".into()));
        assert_eq!(place(&[(GFX, "{A}")], EFX), Place::Fresh(vec![LFX]));
        assert_eq!(place(&[(SFX, "{A}"), (MFX, "{B}")], EFX), Place::Fresh(vec![EFX]));
        assert_eq!(place(&[(SFX, "{A}"), (EFX, "{B}")], EFX), Place::Wrap(EFX, "{B}".into()));
        assert_eq!(place(&[(SFX, "{A}"), (MFX, "{B}")], SFX), Place::Wrap(SFX, "{A}".into()));
        assert_eq!(place(&[(MFX, "{B}")], SFX), Place::Fresh(vec![SFX]));
        // composite lists: no single slot beside them
        assert_eq!(place(&[(SFX_LIST, "{A}")], EFX), Place::Append(SFX_LIST));
        assert_eq!(place(&[(SFX_LIST, "{A}"), (EFX_LIST, "{B}")], EFX), Place::Append(EFX_LIST));
        assert_eq!(place(&[(SFX_LIST, "{A}"), (EFX_LIST, "{B}")], SFX), Place::Append(SFX_LIST));
        assert_eq!(place(&[(MFX_LIST, "{A}")], EFX), Place::Fresh(vec![SFX]));
    }

    /// Before 0.20.1 the module sat in a stream slot: such a microphone asks for an update, unless the user put
    /// it there or an update would leave it there.
    #[test]
    fn raw_recordings_ask_for_an_update() {
        let ours: &[&str] = &[CLSID_MIC];
        let none = key(&[]);
        for (dev, notes, old) in [
            (key(&[(SFX, ours)]), &none, true),
            (key(&[(SFX, ours), (MFX, &["{B}"])]), &none, true),
            (key(&[(LFX, ours)]), &none, true),
            (key(&[(EFX, ours)]), &none, false),
            (key(&[(LFX, ours), (GFX, &["{B}"])]), &none, false),
            (key(&[(LFX, ours)]), &key(&[("Wrapped {g}", &[",1|{A}"])]), false),
            (key(&[(SFX, ours)]), &key(&[("Chosen {g}", &[SFX])]), false),
            (key(&[(SFX_LIST, &["{A}", CLSID_MIC])]), &none, false),
            (key(&[]), &none, false),
        ] {
            assert_eq!(misses_raw(&dev, Some(notes), "{g}", false), old, "{dev:?}");
            assert!(!misses_raw(&dev, Some(notes), "{g}", true));
        }
    }

    /// From any slot there is a way on and back, whatever effects the driver has; offered exactly when it exists.
    #[test]
    fn the_other_slot_is_offered_only_when_there_is_one() {
        let (a, b): (&[&str], &[&str]) = (&["{A}"], &["{B}"]);
        for (dev, tour) in [
            (key(&[]), vec![EFX, SFX, LFX, EFX]),
            (key(&[(SFX, a)]), vec![EFX, SFX, EFX]),
            (key(&[(MFX, b)]), vec![EFX, SFX, EFX]),
            (key(&[(SFX, a), (EFX, b)]), vec![EFX, SFX, EFX]),
            (key(&[(LFX, a), (GFX, b)]), vec![LFX]),
            (key(&[(GFX, b)]), vec![LFX]),
            (key(&[(MFX_LIST, b)]), vec![SFX]),
        ] {
            for (i, at) in tour.iter().enumerate() {
                let (with, notes) = (key(&[]), key(&[]));
                with.0.replace(dev.0.borrow().clone());
                let place = plan_mic(|s| dev.get(&format!("{FX}{s}")), at);
                if let Place::Wrap(s, c) = &place {
                    notes.set("Wrapped {g}", &format!("{s}|{c}"));
                }
                assert!(put(&with, &place, CLSID_MIC));
                assert_eq!(slot_now(&with), Some(*at), "{dev:?}");
                let next = next_slot(|s| dev.get(&format!("{FX}{s}")), at);
                assert_eq!(can_move(&with, Some(&notes), "{g}"), next.is_some(), "{dev:?} {at}");
                assert!(i + 1 == tour.len() || next == Some(tour[i + 1]), "{dev:?} {at}: {next:?}");
                undo(&with, Some(&notes), "{g}", &WEYRD);
                assert_eq!(with, dev);
            }
        }
        let list = key(&[(SFX_LIST, &["{A}", CLSID_MIC])]);
        assert!(!can_move(&list, Some(&key(&[])), "{g}") && !can_move(&key(&[]), Some(&key(&[])), "{g}"));
    }

    #[test]
    fn a_microphone_is_bare_again() {
        for (slot, modes) in [(LFX, SFX_MODES), (SFX, SFX_MODES), (EFX, EFX_MODES)] {
            let dev = key(&[(slot, &[CLSID_MIC]), (modes, &[MODE_DEFAULT, MODE_CALLS]), (FX_ASSOC, &[KSNODETYPE_ANY]), ("pack", &["Voice Clarity"])]);
            assert!(has_module_of(&dev, &WEYRD) && !has_module_of(&dev, &ARCMIX));
            let notes = key(&[("Added {g}", &[&format!("{FX_ASSOC}|{modes}")]), ("Chosen {g}", &[slot])]);
            undo(&dev, Some(&notes), "{g}", &WEYRD);
            assert_eq!(notes, key(&[]));
            assert_eq!(dev, key(&[("pack", &["Voice Clarity"])]));
        }
    }

    #[test]
    fn placement_per_device() {
        // Focusrite: no effects at all
        assert_eq!(place(&[]), Place::Fresh(vec![GFX, MFX]));
        // LinkBuds, Arctis 7+: Windows' stream and mode effects
        let wm = [(",3", "{5860E1C5-F95C-4a7a-8EC8-8AEF24F379A1}"), (",5", "{C9453E73-8C5C-4463-9984-AF8BAB2F5447}"), (",6", "{13AB3EBD-137E-4903-9D89-60BE8277FD17}")];
        assert_eq!(place(&wm), Place::Wrap(MFX, "{13AB3EBD-137E-4903-9D89-60BE8277FD17}".into()));
        // a driver with a composite mode list
        assert_eq!(place(&[(",13", "{A}"), (",14", "{B}")]), Place::Append(MFX_LIST));
        // a stream effect only
        assert_eq!(place(&[(",5", "{A}")]), Place::Fresh(vec![MFX]));
        // the legacy pair
        assert_eq!(place(&[(",1", "{A}"), (",2", "{B}")]), Place::Wrap(GFX, "{B}".into()));
        assert_eq!(place(&[(",1", "{A}")]), Place::Fresh(vec![GFX]));
        // the Enhancements page alone is no effect
        assert_eq!(place(&[(",3", "{5860E1C5-F95C-4a7a-8EC8-8AEF24F379A1}")]), Place::Fresh(vec![GFX, MFX]));
    }
}
