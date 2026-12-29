//! The WeyrdRGB module for the Windows audio engine (an APO, loaded by audiodg.exe): the equalizer of
//! everything that plays on an output device — no cables, no delay. Installed by the app (elevated) as
//! a system effect of chosen devices; the curves come from the app through files (shared.rs).
//! Under a class of its own it is the effect of a microphone: the app's own processing (dsp.rs), so every
//! program that records from it gets the processed voice.
//!
//! Real-time rules: APOProcess never allocates, locks or waits; the curve is copied under a seqlock and
//! the filter coefficients are recomputed only when it changes. Panics abort (Cargo.toml): nothing
//! unwinds into the audio engine.
//!
//! The engine counts every failed CoCreateInstance, IsInputFormatSupported, IsOutputFormatSupported
//! and LockForProcess and, after 10, switches the device's effects off: the module accepts every
//! uncompressed format and processes 32-bit float only, passing anything else unchanged.

#[allow(dead_code, unreachable_code)] // the app uses the rest
#[path = "../../src/dsp.rs"]
mod dsp;
#[allow(dead_code)]
#[path = "../../src/dfnet.rs"]
mod dfnet;
#[allow(dead_code)]
#[path = "../../src/rnnoise.rs"]
mod rnnoise;
#[allow(dead_code)]
#[path = "../../src/appmix.rs"]
mod appmix;
#[path = "../../src/aec.rs"]
mod aec;
#[path = "../../src/voice.rs"]
mod voice;
mod shared;

/// The weights of DeepFilterNet; the app takes them from the module it carries.
pub(crate) fn dfn_model() -> &'static [u8] {
    include_bytes!("../../../assets/dfn3.bin")
}

/// NVIDIA's effects stay in the app: CUDA does not belong into the audio engine.
mod nvafx {
    pub enum NvDenoiser {}
    pub enum Loaded {}
    impl NvDenoiser {
        pub fn new(m: Loaded, _fs: u32) -> Self {
            match m {}
        }
        pub fn stale(&self) -> bool {
            match *self {}
        }
        pub fn process(&mut self, _buf: &mut [f32], _ch: usize) {
            match *self {}
        }
    }
    pub fn take() -> Option<Loaded> {
        None
    }
    pub fn discard(d: Box<NvDenoiser>) -> Option<Box<NvDenoiser>> {
        match *d {}
    }
}

use std::{
    cell::UnsafeCell,
    ffi::c_void,
    io::Write,
    path::PathBuf,
    sync::{
        Once,
        atomic::{AtomicIsize, AtomicPtr, AtomicU32, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use shared::{BANDS, ENTRIES, Entry, GUID_LEN, MicEntry, Shared};
use windows::{
    Win32::{
        Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, CloseHandle, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, HANDLE, S_FALSE, S_OK, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Media::Audio::{
            Apo::{
                APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG, APO_REG_PROPERTIES, APOERR_FORMAT_NOT_SUPPORTED, APOInitSystemEffects, BUFFER_SILENT, BUFFER_VALID, IAudioMediaType,
                IAudioProcessingObject, IAudioProcessingObject_Vtbl, IAudioProcessingObjectConfiguration, IAudioProcessingObjectConfiguration_Vtbl, IAudioProcessingObjectRT,
                IAudioProcessingObjectRT_Vtbl, IAudioSystemEffects, IAudioSystemEffects_Vtbl, UNCOMPRESSEDAUDIOFORMAT,
            },
            PKEY_AudioEndpoint_GUID,
        },
        Storage::FileSystem::{FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW, FindNextChangeNotification},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemAlloc, CoTaskMemFree, IClassFactory, IClassFactory_Impl, StructuredStorage::PropVariantToStringAlloc},
            Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY, UnmapViewOfFile, VirtualLock},
            SystemInformation::GetTickCount,
            Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
        },
    },
    core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, Ref, Result, implement},
};

/// The class of the module (registered by the app's installer under this CLSID).
pub const CLSID_WEYRDRGB_APO: GUID = GUID::from_u128(0x3c864201_e762_405b_b2e1_1b120fd3cb83);
/// The class of the microphone effect, in the same file.
pub const CLSID_WEYRDRGB_MIC: GUID = GUID::from_u128(0x3c864202_e762_405b_b2e1_1b120fd3cb83);
/// Channels processed (more are passed unchanged).
const MAXCH: usize = 8;
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
/// APO_FLAG_FRAMESPERSECOND_MUST_MATCH | APO_FLAG_BITSPERSAMPLE_MUST_MATCH; not in place: a hosted effect may
/// not support it, separate buffers every effect does
const FLAGS: i32 = 0x4 | 0x8;

// ---------- files and errors ----------

/// %ProgramData%\WeyrdRGB: the curves, the liveness and the log.
fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into())).join(shared::DIR)
}

/// Errors only, into %ProgramData%\WeyrdRGB\apo.log (the installer opens that folder to the audio
/// engine). Never written from APOProcess; stops growing at 64 KB.
fn log(msg: std::fmt::Arguments) {
    let path = data_dir().join("apo.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 65536) {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} pid {}: {msg}", unsafe { GetTickCount() }, std::process::id());
    }
}

macro_rules! logm {
    ($($a:tt)*) => { log(format_args!($($a)*)) };
}
/// the name dsp.rs knows
macro_rules! logf {
    ($($a:tt)*) => { $crate::log(format_args!($($a)*)) };
}
pub(crate) use logf;

// ---------- the curves and the liveness ----------

static SHARED: AtomicPtr<Shared> = AtomicPtr::new(std::ptr::null_mut());
/// instances between LockForProcess and UnlockForProcess
static LOCKED: AtomicUsize = AtomicUsize::new(0);
/// wakes the file thread (an auto-reset event): processing started
static WAKE: AtomicIsize = AtomicIsize::new(0);
static START: Once = Once::new();
/// app.bin and far.bin mapped to read, for the life of the process
static APP: AtomicPtr<appmix::Ring> = AtomicPtr::new(std::ptr::null_mut());
static FAR: AtomicPtr<aec::Far> = AtomicPtr::new(std::ptr::null_mut());

/// The module's copy, once made (for the processing thread: it never makes it).
fn shared_now() -> Option<&'static Shared> {
    let p = SHARED.load(Ordering::Acquire);
    (!p.is_null()).then(|| unsafe { &*p })
}

/// Makes the module's copy (zeroed: no curves, no instances) and starts the file thread, once per
/// process; kept for the life of the process.
fn shared() -> Option<&'static Shared> {
    START.call_once(|| {
        // SAFETY: all-zero bytes are a valid Shared (atomics and plain numbers)
        let p = unsafe { std::alloc::alloc_zeroed(std::alloc::Layout::new::<Shared>()) } as *mut Shared;
        if p.is_null() {
            return;
        }
        SHARED.store(p, Ordering::Release);
        if let Ok(ev) = unsafe { CreateEventW(None, false, false, None) } {
            WAKE.store(ev.0 as isize, Ordering::Release);
        }
        let sh = unsafe { &*p };
        if std::thread::Builder::new().name("weyrdrgb-apo-files".into()).spawn(move || files(sh)).is_err() {
            logm!("files: no thread");
        }
    });
    shared_now()
}

/// Maps such a file once it is there. Windows lets nobody cut a file short while it is mapped.
/// T: valid with any content, atomics only.
fn take_map<T>(path: &std::path::Path, slot: &AtomicPtr<T>, ours: fn(&T) -> bool) {
    use std::os::windows::io::AsRawHandle;
    let size = std::mem::size_of::<T>();
    if !slot.load(Ordering::Acquire).is_null() {
        return;
    }
    let Ok(f) = std::fs::File::open(path) else { return };
    if f.metadata().map_or(0, |m| m.len()) < size as u64 {
        return;
    }
    unsafe {
        let Ok(map) = CreateFileMappingW(HANDLE(f.as_raw_handle()), None, PAGE_READONLY, 0, size as u32, None) else { return };
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, size);
        let _ = CloseHandle(map); // the view keeps it
        let Some(t) = (view.Value as *const T).as_ref() else { return };
        if !ours(t) {
            let _ = UnmapViewOfFile(view);
            return;
        }
        let _ = VirtualLock(view.Value, size); // the audio thread should not wait for the disk
        slot.store(view.Value as *mut T, Ordering::Release);
    }
}

fn app_ring() -> Option<&'static appmix::Ring> {
    // SAFETY: null or the mapping, which stays
    unsafe { APP.load(Ordering::Acquire).as_ref() }
}

fn far_now() -> Option<&'static aec::Far> {
    // SAFETY: null or the mapping, which stays
    unsafe { FAR.load(Ordering::Acquire).as_ref() }
}

fn wake_files() {
    let ev = WAKE.load(Ordering::Acquire);
    if ev != 0 {
        let _ = unsafe { SetEvent(HANDLE(ev as *mut c_void)) };
    }
}

/// The file thread: takes curves.bin whenever it changes (a change notification on the folder) and,
/// while sound is processed, writes live.bin every 2 s; with nothing to process it sleeps.
fn files(sh: &'static Shared) {
    let dir = data_dir();
    let (curves, live) = (dir.join(shared::CURVES), dir.join(shared::LIVE));
    let (mics, app, far) = (dir.join(shared::MIC), dir.join(shared::APP), dir.join(shared::FAR));
    let (mut stamp, mut mic_stamp): (Option<SystemTime>, Option<SystemTime>) = (None, None);
    let mut take = || {
        take_curves(sh, &curves, &mut stamp);
        take_mics(sh, &mics, &mut mic_stamp);
        take_map(&app, &APP, appmix::Ring::ours);
        take_map(&far, &FAR, aec::Far::ours);
    };
    take();
    let note = unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME) };
    if let Err(e) = &note {
        logm!("files: no change notification ({e}), reading the curves every 2 s");
    }
    let mut handles = Vec::new();
    let wake = WAKE.load(Ordering::Acquire);
    if wake != 0 {
        handles.push(HANDLE(wake as *mut c_void));
    }
    let note_at = note.as_ref().ok().map(|n| {
        handles.push(*n);
        handles.len() - 1
    });
    loop {
        let busy = LOCKED.load(Ordering::Acquire) > 0;
        let timeout = if busy || note_at.is_none() || wake == 0 { 2000 } else { INFINITE };
        let r = if handles.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(2000));
            WAIT_TIMEOUT.0
        } else {
            unsafe { WaitForMultipleObjects(&handles, false, timeout) }.0
        };
        if r == WAIT_FAILED.0 {
            // never spin
            std::thread::sleep(std::time::Duration::from_millis(2000));
        }
        if note_at.is_some_and(|i| r == WAIT_OBJECT_0.0 + i as u32) {
            // the folder changed: our own live.bin as well, so only the curves are looked at
            if let Ok(n) = &note {
                let _ = unsafe { FindNextChangeNotification(*n) };
            }
            take();
            continue;
        }
        if note_at.is_none() {
            take();
        }
        if LOCKED.load(Ordering::Acquire) > 0 {
            let items: Vec<(u64, u32)> = sh.seen.iter().map(|s| (s.key.load(Ordering::Acquire), s.tick.load(Ordering::Acquire))).filter(|(k, _)| *k != 0).collect();
            let _ = std::fs::write(&live, shared::encode_live(&items));
        }
    }
}

/// A file of the app, which any program of the user can replace: never more than its real size is read.
fn read_small(path: &std::path::Path, size: usize) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(path).ok()?, size as u64 + 1), &mut b).ok()?;
    (b.len() <= size).then_some(b)
}

/// Reads curves.bin if it changed since the last time and publishes it under the seqlock.
fn take_curves(sh: &Shared, path: &std::path::Path, stamp: &mut Option<SystemTime>) {
    let Ok(m) = std::fs::metadata(path).and_then(|m| m.modified()) else { return };
    if *stamp == Some(m) {
        return;
    }
    let Some(b) = read_small(path, shared::CURVES_SIZE) else { return };
    let Some(entries) = shared::decode_curves(&b) else { return };
    *stamp = Some(m);
    sh.level.store(shared::decode_level(&b), Ordering::Release);
    let seq = sh.seq.load(Ordering::Acquire);
    sh.seq.store(seq.wrapping_add(1) | 1, Ordering::Release); // odd: being written
    let base = sh.entries.as_ptr() as *mut Entry;
    for (i, e) in entries.iter().enumerate() {
        unsafe { std::ptr::write_volatile(base.add(i), *e) };
    }
    sh.count.store(entries.len() as u32, Ordering::Release);
    sh.seq.store((seq.wrapping_add(1) | 1).wrapping_add(1), Ordering::Release); // even: done
}

/// The same for mic.bin and its own seqlock.
fn take_mics(sh: &Shared, path: &std::path::Path, stamp: &mut Option<SystemTime>) {
    let Ok(m) = std::fs::metadata(path).and_then(|m| m.modified()) else { return };
    if *stamp == Some(m) {
        return;
    }
    let Some(b) = read_small(path, shared::MIC_SIZE) else { return };
    let Some(entries) = shared::decode_mics(&b) else { return };
    *stamp = Some(m);
    publish_mics(sh, &entries, shared::decode_echo(&b));
}

fn publish_mics(sh: &Shared, entries: &[MicEntry], echo: bool) {
    let odd = sh.mic_seq.load(Ordering::Acquire).wrapping_add(1) | 1;
    sh.mic_seq.store(odd, Ordering::Release);
    std::sync::atomic::fence(Ordering::SeqCst);
    let base = sh.mics.as_ptr() as *mut MicEntry;
    for (i, e) in entries.iter().take(ENTRIES).enumerate() {
        unsafe { std::ptr::write_volatile(base.add(i), *e) };
    }
    sh.mic_echo.store(echo as u32, Ordering::Release);
    sh.mic_count.store(entries.len().min(ENTRIES) as u32, Ordering::Release);
    sh.mic_seq.store(odd.wrapping_add(1), Ordering::Release);
}

// ---------- the filters ----------

#[derive(Clone, Copy, Default)]
struct Coef {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// RBJ peaking filter (Audio EQ Cookbook), normalised; None where it would do nothing.
fn peaking(fs: f64, f0: f64, gain_db: f64, q: f64) -> Option<Coef> {
    // the values come from a file: anything not finite or beyond ±30 dB is left out
    if !gain_db.is_finite() || gain_db.abs() > 30.0 || gain_db.abs() < 0.01 || !(f0 > 10.0 && f0 < fs * 0.49) || !(q > 0.05 && q < 50.0) {
        return None;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w0 = std::f64::consts::TAU * f0 / fs;
    let (s, c) = w0.sin_cos();
    let alpha = s / (2.0 * q);
    let a0 = 1.0 + alpha / a;
    Some(Coef { b0: (1.0 + alpha * a) / a0, b1: -2.0 * c / a0, b2: (1.0 - alpha * a) / a0, a1: -2.0 * c / a0, a2: (1.0 - alpha / a) / a0 })
}

struct St {
    guid: [u16; GUID_LEN],
    key: u64,
    ch: usize,
    rate: f64,
    locked: bool,
    /// 32-bit float: processed; anything else passes unchanged
    float: bool,
    /// bytes of one output frame and of one input frame (for copying between separate buffers)
    frame_bytes: usize,
    in_bytes: usize,
    /// the seqlock value of the curve in use (odd: none yet)
    seq: u32,
    on: bool,
    pre: f32,
    n: usize,
    co: [Coef; BANDS],
    /// transposed direct form II state per channel and filter
    z: [[[f64; 2]; BANDS]; MAXCH],
    slot: usize,
    stamp: u32,
    /// the effect the module took the slot from: it runs first, the curve after it
    inner: Option<Inner>,
    /// the effect of a microphone: its processing, made when the engine locks the format
    mic: bool,
    mp: Option<Box<dsp::MicProc>>,
    /// an app's sound for this microphone goes in here
    mix: Option<appmix::Mixer>,
    /// levelling: the mode its settings are for, the level detector (linear peak) and their factors
    lev: u32,
    env: f64,
    lv: Leveller,
    /// the levelling gain reached at the end of the last step (< 0: none yet)
    g: f64,
}

/// Frames per step of the levelling gain: worked out once per step, ramped linearly within it.
const LEV_STEP: usize = 32;

/// A loudness target of the levelling (a compressor with a soft knee, then a soft ceiling below 0 dBFS).
#[derive(Clone, Copy, Default)]
struct Leveller {
    thr: f64,
    slope: f64,
    knee: f64,
    makeup: f64,
    att: f64,
    rel: f64,
}

impl Leveller {
    /// quiet, balanced, loud: the threshold is the loudness target, the rest keeps 0 dBFS in sight
    fn of(mode: u32, fs: f64) -> Leveller {
        let (thr, ratio, makeup, att_ms, rel_ms, knee) = match mode {
            1 => (-27.0, 3.5, 2.0, 5.0, 200.0, 8.0),
            2 => (-18.0, 2.5, 4.0, 10.0, 200.0, 6.0),
            _ => (-9.0, 2.0, 6.0, 15.0, 300.0, 4.0),
        };
        let k = |ms: f64| 1.0 - (-1.0 / (ms / 1000.0 * fs)).exp();
        Leveller { thr, slope: 1.0 / ratio - 1.0, knee, makeup, att: k(att_ms), rel: k(rel_ms) }
    }

    /// The gain (dB) for a detected level (dB): a soft knee around the threshold, the make-up on top.
    fn gain_db(&self, lvl: f64) -> f64 {
        let over = lvl - self.thr;
        let gr = if 2.0 * over < -self.knee {
            0.0
        } else if 2.0 * over.abs() <= self.knee {
            self.slope * (over + self.knee / 2.0).powi(2) / (2.0 * self.knee)
        } else {
            self.slope * over
        };
        gr + self.makeup
    }
}

/// Above 0.85 the sample bends softly towards 0.95 (about −0.5 dBFS) instead of clipping.
fn soft_ceiling(x: f64) -> f64 {
    let a = x.abs();
    if a <= 0.85 { x } else { x.signum() * (0.85 + 0.1 * ((a - 0.85) / 0.1).tanh()) }
}

/// The effect a driver (or Windows) had in the slot, hosted by the module.
struct Inner {
    apo: IAudioProcessingObject,
    rt: IAudioProcessingObjectRT,
    cfg: IAudioProcessingObjectConfiguration,
}

impl Inner {
    /// The effect wrapped on this endpoint (wrap.txt), created and initialised with the engine's data.
    fn open(endpoint: &str, size: u32, data: *const u8) -> Option<Inner> {
        let text = std::fs::read_to_string(data_dir().join(shared::WRAP)).ok()?;
        let s = shared::wrap_lookup(&text, endpoint)?;
        let clsid = GUID::try_from(s.trim_matches(|c| c == '{' || c == '}')).ok()?;
        if clsid == CLSID_WEYRDRGB_APO || clsid == CLSID_WEYRDRGB_MIC {
            return None;
        }
        let made = (|| -> Result<Inner> {
            let apo: IAudioProcessingObject = unsafe { CoCreateInstance(&clsid, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }?;
            let inner = Inner { rt: apo.cast()?, cfg: apo.cast()?, apo };
            // the raw call: the engine's block goes on as it is (null with size 0 included)
            unsafe { (inner.apo.vtable().Initialize)(inner.apo.as_raw(), size, data) }.ok()?;
            Ok(inner)
        })();
        made.inspect_err(|e| logm!("wrap: {s} failed ({e}), the curve works alone")).ok()
    }
}

impl St {
    fn new(mic: bool) -> St {
        St { mic, mp: None, mix: None, guid: [0; GUID_LEN], key: 0, ch: 2, rate: 48000.0, locked: false, float: false, frame_bytes: 0, in_bytes: 0, seq: 1, on: false, pre: 1.0, n: 0, co: [Coef::default(); BANDS], z: [[[0.0; 2]; BANDS]; MAXCH], slot: ENTRIES, stamp: 0, inner: None, lev: 0, env: 0.0, lv: Leveller::default(), g: -1.0 }
    }

    /// Takes a new curve from the app when there is one (seqlock).
    fn refresh(&mut self, sh: &Shared) {
        let s1 = sh.seq.load(Ordering::Acquire);
        if s1 & 1 == 1 || s1 == self.seq || self.key == 0 {
            return;
        }
        let count = (sh.count.load(Ordering::Acquire) as usize).min(ENTRIES);
        let mut found: Option<Entry> = None;
        for i in 0..count {
            // a volatile copy: the app may be writing (the seqlock tells)
            let e = unsafe { std::ptr::read_volatile(&sh.entries[i] as *const Entry) };
            if shared::key_of(&e.guid) == self.key {
                found = Some(e);
                break;
            }
        }
        if sh.seq.load(Ordering::Acquire) != s1 {
            return; // written meanwhile: next buffer
        }
        self.seq = s1;
        let Some(e) = found.filter(|e| e.on != 0) else {
            self.on = false;
            return;
        };
        let mut n = 0;
        for i in 0..(e.n as usize).min(BANDS) {
            if let Some(c) = peaking(self.rate, e.freq[i] as f64, e.gain_db[i] as f64, e.q[i] as f64) {
                self.co[n] = c;
                n += 1;
            }
        }
        // a changed set of filters starts from rest; the same set keeps its state (no click while dragging)
        if n != self.n {
            self.z = [[[0.0; 2]; BANDS]; MAXCH];
        }
        self.n = n;
        let pre = if e.preamp_db.is_finite() { e.preamp_db.clamp(-30.0, 0.0) } else { 0.0 };
        self.pre = 10f32.powf(pre / 20.0);
        self.on = true;
    }

    /// Takes new settings of this microphone when there are any (its seqlock).
    fn refresh_mic(&mut self, sh: &Shared) {
        let s1 = sh.mic_seq.load(Ordering::Acquire);
        if s1 & 1 == 1 || s1 == self.seq || self.key == 0 {
            return;
        }
        let count = (sh.mic_count.load(Ordering::Acquire) as usize).min(ENTRIES);
        // a volatile copy: the file thread may be writing (the seqlock tells)
        let found = (0..count).map(|i| unsafe { std::ptr::read_volatile(&sh.mics[i] as *const MicEntry) }).find(|e| shared::key_of(&e.guid) == self.key);
        let echo = sh.mic_echo.load(Ordering::Acquire) != 0;
        std::sync::atomic::fence(Ordering::Acquire);
        if sh.mic_seq.load(Ordering::Acquire) != s1 {
            return; // written meanwhile: next buffer
        }
        self.seq = s1;
        self.on = found.is_some_and(|e| e.on != 0);
        if let (Some(e), Some(p)) = (found, &self.mp) {
            let num = |v: f32, lo: f64, hi: f64, bad: f64| if v.is_finite() { (v as f64).clamp(lo, hi) } else { bad };
            p.ctl.set_gate(num(e.gate, -100.0, 0.0, -100.0));
            p.ctl.set_ceil(num(e.ceil, -40.0, 0.0, 0.0));
            p.ctl.set_comp(num(e.comp_db, -60.0, 0.0, 0.0), num(e.comp_ratio, 1.0, 20.0, 1.0), num(e.comp_gain, 0.0, 24.0, 0.0));
            p.ctl.set_denoise(e.denoise != 0);
            p.ctl.set_deep(e.denoise == shared::DEEP);
            p.ctl.set_echo(echo);
            p.ctl.set_order(if dsp::order_ok(e.order) { e.order } else { dsp::order_code(&[]) });
        }
    }

    /// far — what the PC plays
    fn process_mic(&mut self, buf: &mut [f32], far: Option<&aec::Far>) {
        let Some(p) = self.mp.as_mut() else { return };
        if !self.on {
            return p.paused();
        }
        // one broken sample would stay in the filters for good
        for s in buf.iter_mut() {
            if !s.is_finite() {
                *s = 0.0;
            }
        }
        p.process(buf, far);
    }

    /// The app's sound into the voice, when there is some for this microphone.
    fn mix_app(&mut self, ring: Option<&appmix::Ring>, buf: &mut [f32]) {
        if let (Some(m), Some(r)) = (&mut self.mix, ring)
            && self.key != 0
            && r.key.load(Ordering::Relaxed) == self.key
        {
            m.add(r, buf, self.ch);
        }
    }

    /// Marks this endpoint as processed (about twice a second).
    fn alive(&mut self, sh: &Shared) {
        let now = unsafe { GetTickCount() };
        if now.wrapping_sub(self.stamp) < 500 || self.key == 0 {
            return;
        }
        self.stamp = now;
        if self.slot >= ENTRIES {
            for (i, s) in sh.seen.iter().enumerate() {
                let k = s.key.load(Ordering::Acquire);
                if k == self.key || (k == 0 && s.key.compare_exchange(0, self.key, Ordering::AcqRel, Ordering::Acquire).is_ok()) {
                    self.slot = i;
                    break;
                }
            }
        }
        if let Some(s) = sh.seen.get(self.slot) {
            s.tick.store(now, Ordering::Release);
        }
    }

    /// The curve (when on), then the levelling (mode > 0) with one gain for all channels.
    fn process(&mut self, buf: &mut [f32], mode: u32) {
        let ch = self.ch.max(1);
        let pch = ch.min(MAXCH);
        if self.on {
            let (pre, n) = (self.pre, self.n);
            for frame in buf.chunks_exact_mut(ch) {
                for (c, s) in frame.iter_mut().take(pch).enumerate() {
                    let mut x = (*s * pre) as f64;
                    for (co, z) in self.co[..n].iter().zip(self.z[c][..n].iter_mut()) {
                        let y = co.b0 * x + z[0];
                        z[0] = co.b1 * x - co.a1 * y + z[1];
                        z[1] = co.b2 * x - co.a2 * y;
                        x = y;
                    }
                    // denormals in a tail of silence cost much CPU
                    *s = if x.abs() < 1e-20 { 0.0 } else { x as f32 };
                }
            }
            // the filter state decays towards denormals in silence too: flushed once per buffer
            for zc in self.z[..pch].iter_mut() {
                for v in zc[..n].iter_mut().flatten() {
                    if v.abs() < 1e-20 {
                        *v = 0.0;
                    }
                }
            }
        }
        if mode == 0 {
            return;
        }
        if mode != self.lev {
            self.lev = mode;
            self.lv = Leveller::of(mode, self.rate);
            self.g = -1.0;
        }
        let lv = self.lv;
        for block in buf.chunks_mut(ch * LEV_STEP) {
            let frames = block.len() / ch;
            if frames == 0 {
                break;
            }
            for frame in block.chunks_exact(ch) {
                let peak = frame.iter().take(pch).fold(0f64, |m, s| m.max((*s as f64).abs()));
                let k = if peak > self.env { lv.att } else { lv.rel };
                self.env += (peak - self.env) * k;
                if self.env < 1e-9 {
                    self.env = 0.0;
                }
            }
            let target = 10f64.powf(lv.gain_db(20.0 * (self.env + 1e-9).log10()) / 20.0);
            let g0 = if self.g < 0.0 { target } else { self.g };
            let step = (target - g0) / frames as f64;
            for (i, frame) in block.chunks_exact_mut(ch).enumerate() {
                let g = g0 + step * (i + 1) as f64;
                for s in frame.iter_mut() {
                    *s = soft_ceiling(*s as f64 * g) as f32;
                }
            }
            self.g = target;
        }
    }
}

// ---------- formats ----------

/// A format for the log: subtype, container bytes, channels, rate.
fn describe(t: &IAudioMediaType) -> String {
    let mut f = UNCOMPRESSEDAUDIOFORMAT::default();
    match unsafe { t.GetUncompressedAudioFormat(&mut f) } {
        Ok(()) => format!("subtype {:08x}, {} bytes, {} ch, {} Hz", f.guidFormatType.data1, f.dwBytesPerSampleContainer, f.dwSamplesPerFrame, f.fFramesPerSecond),
        Err(e) => format!("not uncompressed ({e})"),
    }
}

/// An uncompressed format with at least one channel: accepted (processed only when float, see is_float).
fn plain_format(t: &IAudioMediaType) -> Option<UNCOMPRESSEDAUDIOFORMAT> {
    let mut f = UNCOMPRESSEDAUDIOFORMAT::default();
    unsafe { t.GetUncompressedAudioFormat(&mut f) }.ok()?;
    (f.dwSamplesPerFrame >= 1 && f.dwBytesPerSampleContainer >= 1).then_some(f)
}

/// 32-bit float PCM: the only format the module processes.
fn is_float(f: &UNCOMPRESSEDAUDIOFORMAT) -> bool {
    f.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && f.dwBytesPerSampleContainer == 4
}

// ---------- the APO: a COM object written out by hand ----------

/// The audio engine creates a system effect inside its own wrapper (COM aggregation): the effect's
/// interfaces pass QueryInterface, AddRef and Release to the controlling unknown — the wrapper, or the
/// object's own inner unknown when it is created alone. `#[implement]` cannot be aggregated, and an
/// effect that refuses is a failed CoCreateInstance for the engine.
#[repr(C)]
struct Obj {
    apo: &'static IAudioProcessingObject_Vtbl,
    rt: &'static IAudioProcessingObjectRT_Vtbl,
    cfg: &'static IAudioProcessingObjectConfiguration_Vtbl,
    sfx: &'static IAudioSystemEffects_Vtbl,
    /// the non-delegating unknown: it alone owns the object
    inner: &'static IUnknown_Vtbl,
    /// the controlling unknown, not referenced (it owns this object)
    outer: *mut c_void,
    refs: AtomicU32,
    st: UnsafeCell<St>,
}

const OFF_APO: usize = std::mem::offset_of!(Obj, apo);
const OFF_RT: usize = std::mem::offset_of!(Obj, rt);
const OFF_CFG: usize = std::mem::offset_of!(Obj, cfg);
const OFF_SFX: usize = std::mem::offset_of!(Obj, sfx);
const OFF_INNER: usize = std::mem::offset_of!(Obj, inner);

impl Obj {
    /// The object behind an interface pointer at that field offset.
    unsafe fn of<'a>(this: *mut c_void, off: usize) -> &'a Obj {
        unsafe { &*((this as *const u8).sub(off) as *const Obj) }
    }

    #[allow(clippy::mut_from_ref)]
    fn st(&self) -> &mut St {
        // SAFETY: the engine calls configuration and processing of one instance from one thread at a time
        unsafe { &mut *self.st.get() }
    }

    fn at(&self, off: usize) -> *mut c_void {
        unsafe { (self as *const Obj as *const u8).add(off) as *mut c_void }
    }
}

impl Drop for Obj {
    // released while still locked: the file thread must not count it as processing
    fn drop(&mut self) {
        if self.st.get_mut().locked {
            LOCKED.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

unsafe fn unknown_vtbl<'a>(p: *mut c_void) -> &'a IUnknown_Vtbl {
    unsafe { &**(p as *const *const IUnknown_Vtbl) }
}

unsafe fn add_ref(p: *mut c_void) -> u32 {
    unsafe { (unknown_vtbl(p).AddRef)(p) }
}

// the delegating unknown of every interface

unsafe extern "system" fn d_query<const OFF: usize>(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let outer = unsafe { Obj::of(this, OFF) }.outer;
    unsafe { (unknown_vtbl(outer).QueryInterface)(outer, iid, out) }
}

unsafe extern "system" fn d_add_ref<const OFF: usize>(this: *mut c_void) -> u32 {
    let outer = unsafe { Obj::of(this, OFF) }.outer;
    unsafe { add_ref(outer) }
}

unsafe extern "system" fn d_release<const OFF: usize>(this: *mut c_void) -> u32 {
    let outer = unsafe { Obj::of(this, OFF) }.outer;
    unsafe { (unknown_vtbl(outer).Release)(outer) }
}

const fn delegating<const OFF: usize>() -> IUnknown_Vtbl {
    IUnknown_Vtbl { QueryInterface: d_query::<OFF>, AddRef: d_add_ref::<OFF>, Release: d_release::<OFF> }
}

// the inner (non-delegating) unknown

unsafe extern "system" fn i_query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    let o = unsafe { Obj::of(this, OFF_INNER) };
    let iid = unsafe { *iid };
    let off = if iid == IUnknown::IID {
        OFF_INNER
    } else if iid == IAudioProcessingObject::IID {
        OFF_APO
    } else if iid == IAudioProcessingObjectRT::IID {
        OFF_RT
    } else if iid == IAudioProcessingObjectConfiguration::IID {
        OFF_CFG
    } else if iid == IAudioSystemEffects::IID {
        OFF_SFX
    } else {
        unsafe { *out = std::ptr::null_mut() };
        return E_NOINTERFACE;
    };
    let p = o.at(off);
    unsafe {
        *out = p;
        // counted where the interface counts: the inner itself for IUnknown, else the controlling unknown
        add_ref(p);
    }
    S_OK
}

unsafe extern "system" fn i_add_ref(this: *mut c_void) -> u32 {
    unsafe { Obj::of(this, OFF_INNER) }.refs.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn i_release(this: *mut c_void) -> u32 {
    let o = unsafe { Obj::of(this, OFF_INNER) };
    let n = o.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(unsafe { Box::from_raw(o as *const Obj as *mut Obj) });
    }
    n
}

static INNER_VTBL: IUnknown_Vtbl = IUnknown_Vtbl { QueryInterface: i_query, AddRef: i_add_ref, Release: i_release };

// IAudioProcessingObject

unsafe extern "system" fn apo_reset(this: *mut c_void) -> HRESULT {
    let st = unsafe { Obj::of(this, OFF_APO) }.st();
    if let Some(i) = &st.inner {
        let _ = unsafe { i.apo.Reset() };
    }
    if let Some(p) = &mut st.mp {
        p.paused();
    }
    st.z = [[[0.0; 2]; BANDS]; MAXCH];
    S_OK
}

unsafe extern "system" fn apo_latency(this: *mut c_void, out: *mut i64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // the curve adds none, the denoiser of a microphone 20 ms (DeepFilterNet 40, but it may be chosen later); the hosted effect may add its own
    let st = unsafe { Obj::of(this, OFF_APO) }.st();
    let own = if st.mic && (!st.locked || st.mp.is_some()) { 200_000 } else { 0 };
    unsafe { *out = st.inner.as_ref().and_then(|i| i.apo.GetLatency().ok()).unwrap_or(0) + own };
    S_OK
}

unsafe extern "system" fn apo_registration(this: *mut c_void, out: *mut *mut APO_REG_PROPERTIES) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe {
        let p = CoTaskMemAlloc(std::mem::size_of::<APO_REG_PROPERTIES>()) as *mut APO_REG_PROPERTIES;
        if p.is_null() {
            return E_OUTOFMEMORY;
        }
        let mut r = APO_REG_PROPERTIES { clsid: if Obj::of(this, OFF_APO).st().mic { CLSID_WEYRDRGB_MIC } else { CLSID_WEYRDRGB_APO }, Flags: APO_FLAG(FLAGS), u32MajorVersion: 1, u32MinorVersion: 0, u32MinInputConnections: 1, u32MaxInputConnections: 1, u32MinOutputConnections: 1, u32MaxOutputConnections: 1, u32MaxInstances: u32::MAX, u32NumAPOInterfaces: 1, iidAPOInterfaceList: [IAudioProcessingObject::IID], ..Default::default() };
        for (d, c) in r.szFriendlyName.iter_mut().zip("WeyrdRGB".encode_utf16()) {
            *d = c;
        }
        for (d, c) in r.szCopyrightInfo.iter_mut().zip("Fenderenko, GPL-3.0".encode_utf16()) {
            *d = c;
        }
        p.write(r);
        *out = p;
    }
    S_OK
}

unsafe extern "system" fn apo_initialize(this: *mut c_void, size: u32, data: *const u8) -> HRESULT {
    let st = unsafe { Obj::of(this, OFF_APO) }.st();
    // the system-effects form names the endpoint: its GUID picks this device's curve
    if !data.is_null() && size as usize >= std::mem::size_of::<APOInitSystemEffects>() {
        let init = unsafe { &*(data as *const APOInitSystemEffects) };
        if let Some(props) = init.pAPOEndpointProperties.as_ref() {
            if let Ok(v) = unsafe { props.GetValue(&PKEY_AudioEndpoint_GUID) } {
                if let Ok(p) = unsafe { PropVariantToStringAlloc(&v) } {
                    let s = unsafe { p.to_string() }.unwrap_or_default();
                    unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
                    st.guid = shared::guid_field(&s);
                    st.key = shared::key_of(&st.guid);
                }
            }
        }
    }
    let endpoint = String::from_utf16_lossy(&st.guid).trim_end_matches('\0').to_string();
    if st.inner.is_none() && !endpoint.is_empty() {
        st.inner = Inner::open(&endpoint, size, data);
    }
    let _ = shared();
    S_OK
}

/// Any uncompressed format is accepted as it is (the requested one, referenced, goes back). With a
/// hosted effect its answer goes back as it is, a suggested format (S_FALSE) included.
unsafe fn format_answer(this: *mut c_void, output: bool, opposite: *mut c_void, requested: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || requested.is_null() {
        return E_POINTER;
    }
    let Some(r) = (unsafe { IAudioMediaType::from_raw_borrowed(&requested) }) else { return E_POINTER };
    if let Some(i) = &unsafe { Obj::of(this, OFF_APO) }.st().inner {
        let vt = i.apo.vtable();
        let f = if output { vt.IsOutputFormatSupported } else { vt.IsInputFormatSupported };
        return unsafe { f(i.apo.as_raw(), opposite, requested, out) };
    }
    if plain_format(r).is_some() {
        unsafe {
            add_ref(requested);
            *out = requested;
        }
        S_OK
    } else {
        unsafe { *out = std::ptr::null_mut() };
        APOERR_FORMAT_NOT_SUPPORTED
    }
}

unsafe extern "system" fn apo_input_format(this: *mut c_void, opposite: *mut c_void, requested: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    unsafe { format_answer(this, false, opposite, requested, out) }
}

unsafe extern "system" fn apo_output_format(this: *mut c_void, opposite: *mut c_void, requested: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    unsafe { format_answer(this, true, opposite, requested, out) }
}

unsafe extern "system" fn apo_channels(this: *mut c_void, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let st = unsafe { Obj::of(this, OFF_APO) }.st();
    unsafe { *out = st.inner.as_ref().and_then(|i| i.apo.GetInputChannelCount().ok()).unwrap_or(st.ch as u32) };
    S_OK
}

static APO_VTBL: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: delegating::<OFF_APO>(),
    Reset: apo_reset,
    GetLatency: apo_latency,
    GetRegistrationProperties: apo_registration,
    Initialize: apo_initialize,
    IsInputFormatSupported: apo_input_format,
    IsOutputFormatSupported: apo_output_format,
    GetInputChannelCount: apo_channels,
};

// IAudioProcessingObjectConfiguration

unsafe extern "system" fn cfg_lock(this: *mut c_void, nin: u32, pin: *const *const APO_CONNECTION_DESCRIPTOR, nout: u32, pout: *const *const APO_CONNECTION_DESCRIPTOR) -> HRESULT {
    if nin < 1 || nout < 1 || pin.is_null() || unsafe { (*pin).is_null() } {
        return E_POINTER;
    }
    let st = unsafe { Obj::of(this, OFF_CFG) }.st();
    if let Some(i) = &st.inner {
        let hr = unsafe { (i.cfg.vtable().LockForProcess)(i.cfg.as_raw(), nin, pin, nout, pout) };
        if hr.is_err() {
            // the curve keeps the sound going rather than failing the whole chain
            logm!("wrap: LockForProcess of the hosted effect failed ({hr:?}), the curve works alone");
            st.inner = None;
        }
    }
    // the curve works on the output: with a hosted effect that is its output
    let d = if !pout.is_null() && unsafe { !(*pout).is_null() } { unsafe { &**pout } } else { unsafe { &**pin } };
    let Some(f) = d.pFormat.as_ref().and_then(plain_format) else {
        logm!("LockForProcess: refused, {}", d.pFormat.as_ref().map_or("no format".into(), describe));
        return APOERR_FORMAT_NOT_SUPPORTED;
    };
    let _ = shared();
    st.ch = f.dwSamplesPerFrame as usize;
    st.rate = f.fFramesPerSecond as f64;
    st.float = is_float(&f);
    st.frame_bytes = f.dwSamplesPerFrame as usize * f.dwBytesPerSampleContainer as usize;
    // the input frame for copying without a hosted effect (an unreadable one is taken as the output's)
    let fi = unsafe { &**pin }.pFormat.as_ref().and_then(plain_format);
    st.in_bytes = fi.map_or(st.frame_bytes, |fi| fi.dwSamplesPerFrame as usize * fi.dwBytesPerSampleContainer as usize);
    st.z = [[[0.0; 2]; BANDS]; MAXCH];
    st.seq = 1; // the curve is read again for this rate
    st.lev = 0; // the levelling is set up again for this rate
    st.on = false;
    st.mp = (st.mic && st.float && st.ch > 0).then(|| Box::new(dsp::MicProc::new(st.rate, st.ch).steady((d.u32MaxFrameCount as usize).min(1 << 18))));
    st.mix = st.mp.as_ref().map(|_| appmix::Mixer::new(st.rate));
    if !st.locked {
        st.locked = true;
        LOCKED.fetch_add(1, Ordering::AcqRel);
    }
    wake_files();
    S_OK
}

unsafe extern "system" fn cfg_unlock(this: *mut c_void) -> HRESULT {
    let st = unsafe { Obj::of(this, OFF_CFG) }.st();
    if let Some(i) = &st.inner {
        let _ = unsafe { i.cfg.UnlockForProcess() };
    }
    if st.locked {
        st.locked = false;
        LOCKED.fetch_sub(1, Ordering::AcqRel);
    }
    S_OK
}

static CFG_VTBL: IAudioProcessingObjectConfiguration_Vtbl = IAudioProcessingObjectConfiguration_Vtbl { base__: delegating::<OFF_CFG>(), LockForProcess: cfg_lock, UnlockForProcess: cfg_unlock };

// IAudioProcessingObjectRT

unsafe extern "system" fn rt_process(this: *mut c_void, nin: u32, pin: *const *const APO_CONNECTION_PROPERTY, nout: u32, pout: *mut *mut APO_CONNECTION_PROPERTY) {
    if nin < 1 || nout < 1 || pin.is_null() || pout.is_null() {
        return;
    }
    let st = unsafe { Obj::of(this, OFF_RT) }.st();
    if let Some(inner) = &st.inner {
        // the hosted effect writes the output (frames, flags and samples)
        let (f, raw) = (inner.rt.vtable().APOProcess, inner.rt.as_raw());
        unsafe { f(raw, nin, pin, nout, pout) };
    } else {
        let (i, o) = unsafe { (&**pin, &mut **pout) };
        o.u32ValidFrameCount = i.u32ValidFrameCount;
        o.u32BufferFlags = i.u32BufferFlags;
        if st.locked && i.pBuffer != 0 && o.pBuffer != 0 && i.pBuffer != o.pBuffer {
            let n = i.u32ValidFrameCount as usize;
            let (ib, ob) = (st.in_bytes, st.frame_bytes);
            if ib == ob {
                unsafe { std::ptr::copy_nonoverlapping(i.pBuffer as *const u8, o.pBuffer as *mut u8, n * ob) };
            } else {
                // frames of different sizes: what fits of each input frame, the rest of the output frame silent
                let c = ib.min(ob);
                for k in 0..n {
                    unsafe {
                        let d = (o.pBuffer as *mut u8).add(k * ob);
                        std::ptr::copy_nonoverlapping((i.pBuffer as *const u8).add(k * ib), d, c);
                        std::ptr::write_bytes(d.add(c), 0, ob - c);
                    }
                }
            }
        }
    }
    let o = unsafe { &mut **pout };
    if !st.locked || o.pBuffer == 0 {
        return;
    }
    if let Some(sh) = shared_now() {
        if st.mic { st.refresh_mic(sh) } else { st.refresh(sh) }
        st.alive(sh);
    }
    if st.mic {
        if st.float && o.u32BufferFlags == BUFFER_SILENT && st.mix.is_some() && app_ring().is_some_and(|r| st.key != 0 && r.key.load(Ordering::Relaxed) == st.key) {
            // a silent voice (its samples may be anything), but the app goes on
            let buf = unsafe { std::slice::from_raw_parts_mut(o.pBuffer as *mut f32, o.u32ValidFrameCount as usize * st.ch) };
            buf.fill(0.0);
            if let Some(p) = &mut st.mp {
                p.paused();
            }
            st.mix_app(app_ring(), buf);
            o.u32BufferFlags = BUFFER_VALID;
        } else if st.float && o.u32BufferFlags != BUFFER_SILENT {
            let buf = unsafe { std::slice::from_raw_parts_mut(o.pBuffer as *mut f32, o.u32ValidFrameCount as usize * st.ch) };
            st.process_mic(buf, far_now());
            st.mix_app(app_ring(), buf);
        } else if let Some(p) = &mut st.mp {
            p.paused();
        }
        return;
    }
    let mode = shared_now().map_or(0, |sh| sh.level.load(Ordering::Acquire).min(shared::LEVEL_MAX));
    if !st.float || (!st.on && mode == 0) || o.u32BufferFlags == BUFFER_SILENT {
        return;
    }
    let buf = unsafe { std::slice::from_raw_parts_mut(o.pBuffer as *mut f32, o.u32ValidFrameCount as usize * st.ch) };
    st.process(buf, mode);
}

unsafe extern "system" fn rt_input_frames(this: *mut c_void, n: u32) -> u32 {
    match &unsafe { Obj::of(this, OFF_RT) }.st().inner {
        Some(i) => unsafe { i.rt.CalcInputFrames(n) },
        None => n,
    }
}

unsafe extern "system" fn rt_output_frames(this: *mut c_void, n: u32) -> u32 {
    match &unsafe { Obj::of(this, OFF_RT) }.st().inner {
        Some(i) => unsafe { i.rt.CalcOutputFrames(n) },
        None => n,
    }
}

static RT_VTBL: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl { base__: delegating::<OFF_RT>(), APOProcess: rt_process, CalcInputFrames: rt_input_frames, CalcOutputFrames: rt_output_frames };

// IAudioSystemEffects: a mark, no methods

static SFX_VTBL: IAudioSystemEffects_Vtbl = IAudioSystemEffects_Vtbl { base__: delegating::<OFF_SFX>() };

/// A new instance answering `riid`; `outer` — the aggregating object, or null; `mic` — the microphone effect.
unsafe fn create(mic: bool, outer: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || riid.is_null() {
        return E_POINTER;
    }
    unsafe { *out = std::ptr::null_mut() };
    // COM: an aggregated object is asked for its inner unknown only
    if !outer.is_null() && unsafe { *riid } != IUnknown::IID {
        return CLASS_E_NOAGGREGATION;
    }
    let o = Box::into_raw(Box::new(Obj { apo: &APO_VTBL, rt: &RT_VTBL, cfg: &CFG_VTBL, sfx: &SFX_VTBL, inner: &INNER_VTBL, outer: std::ptr::null_mut(), refs: AtomicU32::new(1), st: UnsafeCell::new(St::new(mic)) }));
    let inner = unsafe { (*o).at(OFF_INNER) };
    unsafe { (*o).outer = if outer.is_null() { inner } else { outer } };
    let hr = unsafe { i_query(inner, riid, out) };
    unsafe { i_release(inner) }; // the reference of creation: the answer holds its own (none on failure)
    hr
}

// ---------- the COM server ----------

#[implement(IClassFactory)]
struct Factory {
    mic: bool,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, riid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        let outer = outer.ok().map_or(std::ptr::null_mut(), |u| u.as_raw());
        let hr = unsafe { create(self.mic, outer, riid, out) };
        if hr.is_err() {
            logm!("CreateInstance: aggregated {}, {:?} -> {hr:?}", !outer.is_null(), if riid.is_null() { GUID::zeroed() } else { unsafe { *riid } });
        }
        hr.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || clsid.is_null() || riid.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = std::ptr::null_mut();
        let mic = *clsid == CLSID_WEYRDRGB_MIC;
        if !mic && *clsid != CLSID_WEYRDRGB_APO {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let f: IClassFactory = Factory { mic }.into();
        f.query(riid, out)
    }
}

/// The module stays loaded while the audio engine runs.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boost_boosts_and_flat_passes() {
        let mut st = St::new(false);
        st.ch = 1;
        st.rate = 48000.0;
        st.co[0] = peaking(48000.0, 1000.0, 6.0, 1.41).unwrap();
        st.n = 1;
        st.pre = 1.0;
        st.on = true;
        let mut buf: Vec<f32> = (0..48000).map(|i| (i as f32 * std::f32::consts::TAU * 1000.0 / 48000.0).sin() * 0.25).collect();
        st.process(&mut buf, 0);
        let peak = buf[24000..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((peak / 0.25 - 2.0).abs() < 0.05, "+6 dB at the centre: {peak}");
        assert!(peaking(48000.0, 1000.0, 0.0, 1.41).is_none());
    }

    /// Levelling: a quiet passage comes up, a loud one goes down, nothing goes past 0 dBFS (the curve off).
    #[test]
    fn levelling_evens_out_and_never_clips() {
        let tone = |amp: f32, n: usize| -> Vec<f32> { (0..n).flat_map(|i| { let v = (i as f32 * std::f32::consts::TAU * 440.0 / 48000.0).sin() * amp; [v, v] }).collect() };
        let peak = |b: &[f32]| b[b.len() / 2..].iter().fold(0f32, |m, v| m.max(v.abs()));
        for mode in 1..=shared::LEVEL_MAX {
            let mut st = St::new(false);
            st.ch = 2;
            let mut quiet = tone(0.02, 48000);
            st.process(&mut quiet, mode);
            let mut loud = tone(1.0, 48000);
            st.process(&mut loud, mode);
            let (q, l) = (peak(&quiet) / 0.02, peak(&loud));
            assert!(q > 1.1, "mode {mode}: the quiet one comes up ({q:.2}x)");
            assert!(l <= 1.0 && l < 0.999, "mode {mode}: the loud one stays below 0 dBFS ({l:.3})");
            assert!(loud.iter().all(|v| v.is_finite()));
        }
        let mut st = St::new(false);
        let mut buf = tone(0.5, 4800);
        let before = buf.clone();
        st.process(&mut buf, 0);
        assert_eq!(buf, before, "off and no curve: unchanged");
    }

    #[test]
    fn bad_values_are_left_out() {
        assert!(peaking(48000.0, 1000.0, f64::NAN, 1.41).is_none());
        assert!(peaking(48000.0, f64::INFINITY, 6.0, 1.41).is_none());
        assert!(peaking(48000.0, 1000.0, 6.0, f64::NAN).is_none());
        assert!(peaking(48000.0, 1000.0, 90.0, 1.41).is_none());
    }

    /// Sound from before a pause does not come out after it.
    #[test]
    fn a_pause_forgets_the_voice() {
        for (rate, deep) in [(48000.0, false), (44100.0, false), (48000.0, true), (44100.0, true)] {
            let mut p = dsp::MicProc::new(rate, 1).steady(4800);
            p.ctl.set_denoise(true);
            p.ctl.set_deep(deep);
            let mut x = 1u32;
            let mut loud: Vec<f32> = (0..4800)
                .map(|_| {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    x as f32 / u32::MAX as f32 - 0.5
                })
                .collect();
            p.process(&mut loud, None);
            p.paused();
            let mut quiet = vec![0f32; 300];
            p.ctl.set_denoise(true);
            p.process(&mut quiet, None);
            assert!(quiet.iter().all(|v| v.abs() < 1e-3), "{rate} {deep}");
        }
    }

    #[test]
    fn a_microphone_follows_its_settings() {
        // SAFETY: as in shared()
        let sh = unsafe { &*(std::alloc::alloc_zeroed(std::alloc::Layout::new::<Shared>()) as *const Shared) };
        let guid = shared::guid_field("{cc4586e0-7f68-4abc-9b19-a03d82b004f6}");
        let mut e = MicEntry { guid, on: 1, denoise: 0, order: 0, gate: -30.0, ceil: -6.0, comp_db: 0.0, comp_ratio: 1.0, comp_gain: 0.0 };
        let d = shared::decode_mics(&shared::encode_mics(&[e], false)).unwrap();
        assert_eq!(d, [e]);
        assert!(shared::decode_mics(&[0; 40]).is_none());
        assert_eq!(shared::encode_curves(&[Entry::EMPTY], 2).len(), shared::CURVES_SIZE);
        assert!(dsp::order_ok(dsp::order_code(&[])) && dsp::order_ok(0));
        assert!([0x1111, 0x4444, 0x5, 0x1_4321].iter().all(|c| !dsp::order_ok(*c)));
        for ch in [1usize, 2] {
            let mut st = St::new(true);
            (st.ch, st.float, st.guid, st.key) = (ch, true, guid, shared::key_of(&guid));
            st.mp = Some(Box::new(dsp::MicProc::new(st.rate, ch).steady(480)));
            let tone = |amp: f32| -> Vec<f32> { (0..48000 * ch).map(|i| ((i / ch) as f32 * std::f32::consts::TAU * 440.0 / 48000.0).sin() * amp).collect() };
            let run = |amp: f32, st: &mut St| {
                let mut b = tone(amp);
                for part in b.chunks_mut(480 * ch) {
                    st.refresh_mic(sh);
                    st.process_mic(part, None);
                }
                b[b.len() / 2..].iter().fold(0f32, |m, v| m.max(v.abs()))
            };
            (e.on, e.denoise) = (1, 0);
            publish_mics(sh, &[e], false);
            assert!((run(1.0, &mut st) - 0.501).abs() < 0.01, "the limit holds a loud voice");
            run(0.003, &mut st); // the level falls, the gate waits a moment
            assert!(run(0.003, &mut st) < 0.0005, "the gate shuts on a whisper");
            e.on = 0;
            publish_mics(sh, &[e], false);
            assert_eq!(run(1.0, &mut st), tone(1.0).iter().fold(0f32, |m, v| m.max(v.abs())), "off: unchanged");
            for kind in [1, shared::DEEP, 1] {
                (e.on, e.denoise) = (1, kind);
                publish_mics(sh, &[e], false);
                let mut bad = vec![f32::NAN; 480 * ch];
                st.refresh_mic(sh);
                st.process_mic(&mut bad, None);
                assert!(run(0.5, &mut st).is_finite() && bad.iter().all(|v| v.is_finite()));
            }
        }
    }

    /// The echo flag travels in mic.bin, and with it what the PC plays goes out of the microphone.
    #[test]
    fn what_the_pc_plays_leaves_the_microphone() {
        // SAFETY: as in shared()
        let sh = unsafe { &*(std::alloc::alloc_zeroed(std::alloc::Layout::new::<Shared>()) as *const Shared) };
        let guid = shared::guid_field("{cc4586e0-7f68-4abc-9b19-a03d82b004f6}");
        let e = MicEntry { guid, on: 1, denoise: 0, order: 0, gate: -100.0, ceil: 0.0, comp_db: 0.0, comp_ratio: 1.0, comp_gain: 0.0 };
        let run = |echo: bool| {
            let b = shared::encode_mics(&[e], echo);
            assert_eq!((b.len(), shared::decode_mics(&b).unwrap(), shared::decode_echo(&b)), (shared::MIC_SIZE, vec![e], echo));
            publish_mics(sh, &[e], shared::decode_echo(&b));
            let mut st = St::new(true);
            (st.ch, st.float, st.guid, st.key) = (2, true, guid, shared::key_of(&guid));
            st.mp = Some(Box::new(dsp::MicProc::new(st.rate, 2).steady(480)));
            // in real time, as the module runs: 3 s of noise, heard 60 ms later
            let (far, mut feed, t0) = (aec::Far::boxed(), aec::Feed::new(48000), aec::now());
            let noise = |i: i64| if i < 0 { 0.0 } else { let x = (i as u32 + 1).wrapping_mul(2_654_435_761); let x = (x ^ x >> 15).wrapping_mul(0x85eb_ca6b); (x ^ x >> 13) as f32 / u32::MAX as f32 * 0.4 - 0.2 };
            let mut left = 0.0;
            for k in 0..300i64 {
                feed.push(&far, (0..480).map(|i| noise(k * 480 + i)), t0 + (k * 480) as f64);
                let due = ((k + 1) * 480) as f64;
                while aec::now() - t0 < due {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let mut buf: Vec<f32> = (0..960).map(|i| noise(k * 480 + i / 2 - 2880) * 0.5).collect();
                st.refresh_mic(sh);
                st.process_mic(&mut buf, Some(&far));
                if k >= 200 {
                    left += buf.iter().map(|v| v * v).sum::<f32>() / 960.0 / 100.0;
                }
            }
            left.sqrt()
        };
        let (with, without) = (run(true), run(false));
        assert!(without > 0.04 && with < without * 0.1, "{with} of {without}");
    }

    /// Only the microphone it is meant for gets the app's sound, processing on or off; the file is mapped once ours.
    #[test]
    fn an_app_reaches_its_microphone() {
        let path = std::env::temp_dir().join(format!("weyrdrgb-app-{}.bin", std::process::id()));
        std::fs::write(&path, [0; 64]).unwrap();
        take_map(&path, &APP, appmix::Ring::ours);
        assert!(app_ring().is_none(), "cut short");
        let mut b = appmix::Ring::head().to_vec();
        b.resize(std::mem::size_of::<appmix::Ring>(), 0);
        std::fs::write(&path, b).unwrap();
        take_map(&path, &APP, appmix::Ring::ours);
        assert!(app_ring().is_some_and(|r| r.ours()));
        let ring = appmix::Ring::boxed();
        ring.level.store(1f32.to_bits(), Ordering::Relaxed);
        ring.key.store(7, Ordering::Relaxed);
        for (key, heard) in [(7, true), (8, false), (0, false)] {
            let mut st = St::new(true);
            (st.ch, st.float, st.key) = (2, true, key);
            st.mix = Some(appmix::Mixer::new(48000.0));
            let mut top = 0f32;
            for _ in 0..50 {
                ring.push(std::iter::repeat_n(0.5, 480));
                let mut buf = [0f32; 960];
                st.mix_app(Some(&ring), &mut buf);
                top = buf.iter().fold(top, |m, v| m.max(v.abs()));
            }
            assert_eq!(top > 0.45, heard, "{key}");
        }
    }

    #[test]
    fn files_round_trip() {
        let mut e = Entry::EMPTY;
        e.guid = shared::guid_field("{b9dd9f19-5dfb-4cba-afc6-8279613240c4}");
        e.on = 1;
        e.n = 2;
        e.gain_db[1] = -3.5;
        let b = shared::encode_curves(&[e, Entry::EMPTY], 2);
        let d = shared::decode_curves(&b).unwrap();
        assert_eq!(shared::decode_level(&b), 2);
        assert_eq!(shared::decode_level(&b[..100]), shared::LEVEL_OFF);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].on, d[0].n, d[0].gain_db[1]), (1, 2, -3.5));
        assert_eq!(shared::key_of(&d[0].guid), shared::key_of(&e.guid));
        assert!(shared::decode_curves(&b[..100]).is_none(), "cut short");
        let l = shared::encode_live(&[(7, 1000), (9, 2000)]);
        assert_eq!(shared::decode_live(&l), vec![(7, 1000), (9, 2000)]);
    }

    /// A stand-in for the engine's wrapper: it hands every interface but IUnknown to the inner object.
    #[repr(C)]
    struct Outer {
        vtbl: &'static IUnknown_Vtbl,
        refs: AtomicU32,
        inner: *mut c_void,
    }

    unsafe extern "system" fn o_query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        let o = unsafe { &*(this as *const Outer) };
        if unsafe { *iid } == IUnknown::IID {
            unsafe { *out = this };
            o.refs.fetch_add(1, Ordering::AcqRel);
            return S_OK;
        }
        unsafe { (unknown_vtbl(o.inner).QueryInterface)(o.inner, iid, out) }
    }
    unsafe extern "system" fn o_add_ref(this: *mut c_void) -> u32 {
        unsafe { &*(this as *const Outer) }.refs.fetch_add(1, Ordering::AcqRel) + 1
    }
    unsafe extern "system" fn o_release(this: *mut c_void) -> u32 {
        unsafe { &*(this as *const Outer) }.refs.fetch_sub(1, Ordering::AcqRel) - 1
    }
    static OUTER_VTBL: IUnknown_Vtbl = IUnknown_Vtbl { QueryInterface: o_query, AddRef: o_add_ref, Release: o_release };

    #[test]
    fn works_alone() {
        let mut p = std::ptr::null_mut();
        assert_eq!(unsafe { create(false, std::ptr::null_mut(), &IAudioProcessingObject::IID, &mut p) }, S_OK);
        let apo = unsafe { IAudioProcessingObject::from_raw(p) };
        assert_eq!(unsafe { apo.GetLatency() }.unwrap(), 0);
        let rt: IAudioProcessingObjectRT = apo.cast().unwrap();
        assert_eq!(unsafe { rt.CalcInputFrames(480) }, 480);
        let _: IAudioSystemEffects = rt.cast().unwrap();
        let _: IAudioProcessingObjectConfiguration = apo.cast().unwrap();
        assert!(apo.cast::<windows::Win32::System::Com::IClassFactory>().is_err());
    }

    #[test]
    fn works_aggregated() {
        let outer = Box::into_raw(Box::new(Outer { vtbl: &OUTER_VTBL, refs: AtomicU32::new(1), inner: std::ptr::null_mut() }));
        let mut inner = std::ptr::null_mut();
        let op = outer as *mut c_void;
        assert_eq!(unsafe { create(false, op, &IAudioProcessingObject::IID, &mut inner) }, CLASS_E_NOAGGREGATION, "only IUnknown when aggregated");
        assert_eq!(unsafe { create(false, op, &IUnknown::IID, &mut inner) }, S_OK);
        unsafe { (*outer).inner = inner };
        {
            // the engine's view: everything through the wrapper, the wrapper counts
            let unk = unsafe { IUnknown::from_raw_borrowed(&op) }.unwrap();
            let apo: IAudioProcessingObject = unk.cast().unwrap();
            assert_eq!(unsafe { (*outer).refs.load(Ordering::Acquire) }, 2);
            let back: IUnknown = apo.cast().unwrap();
            assert_eq!(back.as_raw(), op, "IUnknown of an interface is the wrapper");
            let cfg: IAudioProcessingObjectConfiguration = apo.cast().unwrap();
            drop((back, cfg));
            assert_eq!(unsafe { apo.GetLatency() }.unwrap(), 0);
        }
        assert_eq!(unsafe { (*outer).refs.load(Ordering::Acquire) }, 1);
        let o = unsafe { Obj::of(inner, OFF_INNER) };
        assert_eq!(o.refs.load(Ordering::Acquire), 1, "the wrapper holds the inner once");
        assert_eq!(unsafe { i_release(inner) }, 0);
        drop(unsafe { Box::from_raw(outer) });
    }

    #[test]
    fn wrap_lines() {
        let t = "{B9DD9F19-5DFB-4CBA-AFC6-8279613240C4} {13AB3EBD-137E-4903-9D89-60BE8277FD17}\r\n{F43B33F8-1C84-4023-BE3C-2F9C34AF1E09} {11111111-1111-1111-1111-111111111111}\r\n";
        assert_eq!(shared::wrap_lookup(t, "{f43b33f8-1c84-4023-be3c-2f9c34af1e09}").as_deref(), Some("{11111111-1111-1111-1111-111111111111}"));
        assert_eq!(shared::wrap_lookup(t, "{00000000-0000-0000-0000-000000000000}"), None);
        assert!(GUID::try_from("13AB3EBD-137E-4903-9D89-60BE8277FD17").is_ok());
    }

    #[test]
    fn keys_ignore_case() {
        let a = shared::guid_field("{b9dd9f19-5dfb-4cba-afc6-8279613240c4}");
        let b = shared::guid_field("{B9DD9F19-5DFB-4CBA-AFC6-8279613240C4}");
        assert_eq!(shared::key_of(&a), shared::key_of(&b));
    }
}
