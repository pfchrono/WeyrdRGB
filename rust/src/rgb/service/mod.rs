//! The light service. Memory and drive lights answer to administrators only, and the app runs without such
//! rights: this small Windows service (LocalSystem, a copy of the exe in Program Files started with --lights)
//! has them. All it takes from the app is "list the lights", "show these colours on light N", "what do the
//! motherboard's sensors say" and "keep the memory for games' lights" (room.rs); which chip or drive gets which command is decided here.

pub mod board;
mod cpu;
mod drives;
mod memory;
mod pawnio;
pub mod room;
pub mod setup;
mod smbus;
mod watch;

use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree},
        Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::{
            IO::CancelSynchronousIo,
            Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT},
            Services::{
                RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS,
                SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus,
                StartServiceCtrlDispatcherW,
            },
        },
    },
    core::{HSTRING, PWSTR},
};

use super::Rgb;

pub const NAME: &str = "WeyrdRGBLights";
/// The argument the service starts the exe with.
pub const ARG: &str = "--lights";
pub const PIPE: &str = r"\\.\pipe\WeyrdRGBLights";
/// Raise it with any change in this folder: the app then offers to replace the installed service.
pub const REV: u32 = 5;

// ---------- between the app and the service ----------

/// One light the service can paint.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub id: u32,
    /// OpenRGB's device type
    pub kind: u32,
    /// OpenRGB's name, so settings made with it stay
    pub name: String,
    pub zone: String,
    pub leds: u32,
    /// OpenRGB's words for where it is: the same light is not driven twice
    pub at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Hello {
    pub rev: u32,
    #[serde(default)]
    pub lights: Vec<Info>,
    /// what happened lately, for the app's log
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Longest message in either direction.
const MAX: usize = 64 * 1024;
const LIST: u8 = b'L';
const PAINT: u8 = b'P';
const SENSE: u8 = b'S';
const GAMES: u8 = b'G';

pub fn send(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let mut m = (body.len() as u32).to_le_bytes().to_vec();
    m.extend_from_slice(body);
    w.write_all(&m)
}

pub fn receive(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut n = [0; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > MAX {
        return Err(io::Error::other("message too long"));
    }
    let mut body = vec![0; n];
    r.read_exact(&mut body)?;
    Ok(body)
}

pub fn list_request() -> Vec<u8> {
    vec![LIST]
}

pub fn sensors_request() -> Vec<u8> {
    vec![SENSE]
}

/// The answer is what went wrong, empty when nothing did. To be asked again before SILENCE is over.
pub fn games_request(on: bool) -> Vec<u8> {
    vec![GAMES, on.into()]
}

pub fn paint_request(id: u32, colors: &[Rgb]) -> Vec<u8> {
    let mut m = vec![PAINT];
    m.extend_from_slice(&id.to_le_bytes());
    m.extend(colors.iter().flatten());
    m
}

// ---------- the lights ----------

trait Light {
    /// `id` is given by the worker.
    fn info(&self) -> Info;
    /// As many colours as `info` has LEDs.
    fn write(&mut self, colors: &[Rgb]) -> Result<(), String>;
    /// Nothing to show for about a second.
    fn rest(&mut self) {}
}

/// Finds the lights of one kind.
trait Finder {
    /// Where there are lights now.
    fn places(&mut self) -> Vec<String>;
    fn open(&mut self, at: &str) -> Result<Box<dyn Light>, String>;
}

struct Slot {
    info: Info,
    /// the newest colours not shown yet: a slow light skips the ones between
    frame: Option<Vec<Rgb>>,
}

struct State {
    slots: BTreeMap<u32, Slot>,
    next: u32,
    /// the app has been here: until then no hardware is touched
    active: bool,
    notes: Vec<String>,
}

static STATE: Mutex<State> = Mutex::new(State { slots: BTreeMap::new(), next: 0, active: false, notes: Vec::new() });
static WAKE: Condvar = Condvar::new();
/// Read by a worker while it talks to the hardware, written for stopping: no command is cut in half.
static HARDWARE: RwLock<()> = RwLock::new(());

const LOOK: Duration = Duration::from_secs(3);
/// A light that does not open is tried again after this,
const RETRY: Duration = Duration::from_secs(30);
/// one that worked before, first after this.
const AGAIN: Duration = Duration::from_secs(5);
/// Between frames: the memory bus is shared with the sensors, the drive has data to carry.
const PAUSE: Duration = Duration::from_millis(25);

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

fn note(text: String) {
    let mut s = lock();
    if !s.notes.contains(&text) {
        if s.notes.len() >= 20 {
            s.notes.remove(0);
        }
        s.notes.push(text);
    }
}

struct Lit {
    id: u32,
    at: String,
    /// None — it failed; it keeps its place in the list until it is opened again or gone
    light: Option<Box<dyn Light>>,
    again: Instant,
}

struct Worker<F> {
    find: F,
    lit: Vec<Lit>,
    /// places that never opened, and when to try again
    failed: HashMap<String, Instant>,
}

/// A crash leaves no lights nobody paints.
impl<F> Drop for Worker<F> {
    fn drop(&mut self) {
        let mut s = lock();
        self.lit.iter().for_each(|l| {
            s.slots.remove(&l.id);
        });
    }
}

impl<F: Finder> Worker<F> {
    fn new(find: F) -> Self {
        Worker { find, lit: Vec::new(), failed: HashMap::new() }
    }

    fn look(&mut self, now: Instant) {
        let _hw = HARDWARE.read();
        let places = self.find.places();
        self.lit.retain(|l| {
            let here = places.contains(&l.at);
            if !here {
                lock().slots.remove(&l.id);
            }
            here
        });
        for l in self.lit.iter_mut().filter(|l| l.light.is_none() && now >= l.again) {
            match self.find.open(&l.at) {
                Ok(x) => l.light = Some(x),
                Err(_) => l.again = now + RETRY,
            }
        }
        for at in places {
            if self.lit.iter().any(|l| l.at == at) || self.failed.get(&at).is_some_and(|t| now < *t) {
                continue;
            }
            match self.find.open(&at) {
                Ok(l) => {
                    let mut s = lock();
                    let id = s.next;
                    s.next += 1;
                    s.slots.insert(id, Slot { info: Info { id, ..l.info() }, frame: None });
                    self.lit.push(Lit { id, at, light: Some(l), again: now });
                }
                Err(e) => {
                    note(format!("{at}: {e}"));
                    self.failed.insert(at, now + RETRY);
                }
            }
        }
    }

    /// The newest colours of the lights that can show them.
    fn take(&self, s: &mut State) -> Vec<(u32, Vec<Rgb>)> {
        self.lit.iter().filter(|l| l.light.is_some()).filter_map(|l| Some((l.id, s.slots.get_mut(&l.id)?.frame.take()?))).collect()
    }

    /// Shows the newest colours; waits a moment when there are none.
    fn paint(&mut self) {
        let frames = {
            let mut s = lock();
            let f = self.take(&mut s);
            if f.is_empty() { self.take(&mut WAKE.wait_timeout(s, Duration::from_secs(1)).unwrap_or_else(|p| p.into_inner()).0) } else { f }
        };
        if frames.is_empty() {
            self.lit.iter_mut().filter_map(|l| l.light.as_mut()).for_each(|l| l.rest());
            return;
        }
        for (id, f) in frames {
            let Some(l) = self.lit.iter_mut().find(|l| l.id == id) else { continue };
            let _hw = HARDWARE.read();
            if let Some(Err(e)) = l.light.as_mut().map(|x| x.write(&f)) {
                (l.light, l.again) = (None, Instant::now() + AGAIN);
                note(format!("{}: {e}", l.at));
                // shown once it is back, unless newer colours come
                if let Some(x) = lock().slots.get_mut(&id) {
                    x.frame.get_or_insert(f);
                }
            }
        }
        std::thread::sleep(PAUSE);
    }

    fn run(mut self) {
        let mut look = Instant::now();
        loop {
            let now = Instant::now();
            if now >= look && lock().active {
                self.look(now);
                look = Instant::now() + LOOK;
            }
            self.paint();
        }
    }
}

fn start_worker<F: Finder + 'static>(name: &'static str, find: fn() -> F) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        loop {
            if std::panic::catch_unwind(|| Worker::new(find()).run()).is_err() {
                note(format!("{name}: a crash, starting over"));
                std::thread::sleep(RETRY);
            }
        }
    });
}

// ---------- the pipe ----------

/// The answer to a message; None — none is due. Err — not one of ours.
fn answer(m: &[u8]) -> Result<Option<Vec<u8>>, ()> {
    match m {
        [LIST] => {
            let mut s = lock();
            s.active = true;
            let mut lights: Vec<Info> = s.slots.values().map(|x| x.info.clone()).collect();
            lights.sort_by(|a, b| a.at.cmp(&b.at)); // the same order each time: twins are told apart by it
            let h = Hello { rev: REV, lights, notes: s.notes.clone() };
            serde_json::to_vec(&h).map(Some).map_err(|_| ())
        }
        [SENSE] => serde_json::to_vec(&watch::latest()).map(Some).map_err(|_| ()),
        [GAMES, on @ (0 | 1)] => serde_json::to_vec(&room::want(*on == 1)).map(Some).map_err(|_| ()),
        [PAINT, a, b, c, d, rest @ ..] if rest.len() % 3 == 0 => {
            // a light that is gone meanwhile, or another number of LEDs: nothing to show
            if let Some(x) = lock().slots.get_mut(&u32::from_le_bytes([*a, *b, *c, *d]))
                && rest.len() == x.info.leds as usize * 3
            {
                x.frame = Some(rest.as_chunks::<3>().0.to_vec());
                WAKE.notify_all();
            }
            Ok(None)
        }
        _ => Err(()),
    }
}

/// Everything for the system and administrators; reading and writing, without making more pipes of the
/// name, for whoever is logged on at this PC (not over the network).
const WHO: &str = "D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019b;;;IU)";

/// The app asks every 3 s: a connection silent for longer is closed, so that nobody can hold the pipe.
pub const SILENCE: Duration = Duration::from_secs(10);
/// Connections at a time.
const PIPES: usize = 4;

/// Who may do what with a thing made with it.
pub struct Access(SECURITY_ATTRIBUTES);

impl Access {
    pub fn new(sddl: &str) -> windows::core::Result<Access> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl), SDDL_REVISION_1, &mut sd, None)? };
        Ok(Access(SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() }))
    }

    pub fn get(&self) -> *const SECURITY_ATTRIBUTES {
        &self.0
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        unsafe { LocalFree(Some(HLOCAL(self.0.lpSecurityDescriptor))) };
    }
}

/// One end of the pipe. `first` — nobody else may have made the name before.
fn make_pipe(name: &str, first: bool) -> windows::core::Result<File> {
    let who = Access::new(WHO)?;
    unsafe {
        let h = CreateNamedPipeW(
            &HSTRING::from(name),
            if first { PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_DUPLEX },
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPES as u32,
            MAX as u32,
            MAX as u32,
            0,
            Some(who.get()),
        );
        if h.is_invalid() { Err(windows::core::Error::from_thread()) } else { Ok(File::from_raw_handle(h.0)) }
    }
}

/// When the client of a pipe was heard last; None — there is none.
type Heard = Arc<Mutex<Option<Instant>>>;

fn hear(h: &Heard, t: Option<Instant>) {
    *h.lock().unwrap_or_else(|p| p.into_inner()) = t;
}

/// Serves one client after another.
fn converse(pipe: File, heard: &Heard) {
    let h = HANDLE(pipe.as_raw_handle());
    loop {
        if let Err(e) = unsafe { ConnectNamedPipe(h, None) }
            && e.code() != ERROR_PIPE_CONNECTED.to_hresult()
        {
            std::thread::sleep(Duration::from_millis(200));
        } else {
            let mut p = &pipe;
            hear(heard, Some(Instant::now()));
            while let Ok(m) = receive(&mut p) {
                match answer(&m) {
                    Ok(None) => {}
                    Ok(Some(a)) if send(&mut p, &a).is_ok() => {}
                    _ => break,
                }
                hear(heard, Some(Instant::now()));
            }
            hear(heard, None);
        }
        let _ = unsafe { DisconnectNamedPipe(h) };
    }
}

/// Serves the app and sees to it that no connection hangs. Returns only when the name is taken.
fn serve(name: &str) -> windows::core::Result<()> {
    let mut pipes = vec![make_pipe(name, true)?];
    pipes.extend((1..PIPES).map_while(|_| make_pipe(name, false).ok()));
    let threads: Vec<(std::thread::JoinHandle<()>, Heard)> = pipes
        .into_iter()
        .filter_map(|p| {
            let heard = Heard::default();
            let mine = heard.clone();
            Some((std::thread::Builder::new().name("pipe".into()).spawn(move || converse(p, &mine)).ok()?, heard))
        })
        .collect();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        room::tidy(SILENCE);
        for (t, heard) in &threads {
            if heard.lock().unwrap_or_else(|p| p.into_inner()).is_some_and(|t| t.elapsed() > SILENCE) {
                let _ = unsafe { CancelSynchronousIo(HANDLE(t.as_raw_handle())) };
            }
        }
    }
}

// ---------- the Windows service ----------

static STOP: AtomicBool = AtomicBool::new(false);
static STATUS: AtomicIsize = AtomicIsize::new(0);
static MAIN: OnceLock<std::thread::Thread> = OnceLock::new();

fn report(state: SERVICE_STATUS_CURRENT_STATE) {
    let st = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN } else { 0 },
        dwWaitHint: 10_000,
        ..Default::default()
    };
    let _ = unsafe { SetServiceStatus(SERVICE_STATUS_HANDLE(STATUS.load(Ordering::Acquire) as _), &st) };
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    if matches!(code, SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN) {
        report(SERVICE_STOP_PENDING);
        STOP.store(true, Ordering::Release);
        if let Some(t) = MAIN.get() {
            t.unpark();
        }
    }
    0
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let _ = MAIN.set(std::thread::current());
    let Ok(h) = (unsafe { RegisterServiceCtrlHandlerExW(&HSTRING::from(NAME), Some(control), None) }) else { return };
    STATUS.store(h.0 as isize, Ordering::Release);
    start_worker("drives", drives::Drives::default);
    start_worker("memory", memory::Memory::default);
    watch::start();
    let _ = std::thread::Builder::new().name("pipe".into()).spawn(|| {
        while serve(PIPE).is_err() {
            std::thread::sleep(LOOK);
        }
    });
    report(SERVICE_RUNNING);
    while !STOP.load(Ordering::Acquire) {
        std::thread::park();
    }
    let _hw = HARDWARE.write();
    report(SERVICE_STOPPED);
    // whoever asked for the stop gets the answer of `control` first
    std::thread::sleep(Duration::from_millis(100));
    // the process ends here, with the lock held: nothing more goes to the hardware
    std::process::exit(0);
}

/// The process started by Windows with ARG. The exit code.
pub fn main() -> i32 {
    let mut name: Vec<u16> = NAME.encode_utf16().chain([0]).collect();
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_mut_ptr()), lpServiceProc: Some(service_main) }, SERVICE_TABLE_ENTRYW::default()];
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.is_err() as i32
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub static SHOWN: Mutex<Vec<Vec<Rgb>>> = Mutex::new(Vec::new());

    #[derive(Default)]
    struct Fakes;
    struct Fake;

    impl Finder for Fakes {
        fn places(&mut self) -> Vec<String> {
            vec!["here".into(), "broken".into()]
        }
        fn open(&mut self, at: &str) -> Result<Box<dyn Light>, String> {
            if at == "here" { Ok(Box::new(Fake)) } else { Err("does not open".into()) }
        }
    }

    impl Light for Fake {
        fn info(&self) -> Info {
            Info { id: 0, kind: 1, name: "Fake".into(), zone: "Z".into(), leds: 2, at: "here".into() }
        }
        fn write(&mut self, c: &[Rgb]) -> Result<(), String> {
            SHOWN.lock().unwrap().push(c.to_vec());
            if c[0] == [6; 3] && SHOWN.lock().unwrap().iter().filter(|f| f[0] == [6; 3]).count() == 1 { Err("dead".into()) } else { Ok(()) }
        }
    }

    /// A service with one light of two LEDs that fails once at the colour 6, 6, 6.
    pub fn start(pipe: &str) {
        start_worker("fakes", Fakes::default);
        let pipe = pipe.to_string();
        std::thread::spawn(move || serve(&pipe));
    }

    #[test]
    fn messages() {
        let mut b = Vec::new();
        send(&mut b, &paint_request(7, &[[1, 2, 3]])).unwrap();
        assert_eq!(b, [8, 0, 0, 0, b'P', 7, 0, 0, 0, 1, 2, 3]);
        assert_eq!(receive(&mut &b[..]).unwrap(), &b[4..]);
        assert!(receive(&mut &[0xff, 0xff, 0xff, 0xff, 1][..]).is_err());
        assert!(answer(b"").is_err() && answer(b"X").is_err() && answer(&[PAINT, 0, 0]).is_err() && answer(&[PAINT, 0, 0, 0, 0, 1]).is_err() && answer(&[GAMES, 2]).is_err());
        assert_eq!(answer(&paint_request(u32::MAX, &[[0; 3]])), Ok(None));
    }
}
