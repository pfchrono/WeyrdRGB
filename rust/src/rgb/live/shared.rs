//! Stands in for Razer's Chroma service towards games that use Razer's own library (native.rs): the marks the
//! library looks for, the leave to send, and the reading of what it sends. The memory itself is made by our
//! light service (service/room.rs). No game is opened for more than its name and whether it still runs.
//!
//! What has to be there and in which order is from neuron, as in native.rs.

use std::{
    fs::File,
    io::{ErrorKind, Read},
    os::windows::io::{AsRawHandle, FromRawHandle},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering, fence},
    },
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, E_ACCESSDENIED, ERROR_ALREADY_EXISTS, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, STILL_ACTIVE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND},
        System::{
            Memory::{FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile},
            Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_NOWAIT, PIPE_REJECT_REMOTE_CLIENTS},
            RemoteDesktop::ProcessIdToSessionId,
            SystemInformation::GetTickCount64,
            Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetExitCodeProcess, OpenEventW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, SetEvent},
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
    core::{HSTRING, Owned},
};

use super::{
    desk,
    native::{Client, LAYOUTS, clients, newest, record},
    title,
};
use crate::{
    logf,
    rgb::{
        helper, known,
        service::{Access, room},
    },
    server, util,
};

const MARKS: [&str; 4] = ["3DD569A2-BC96-425D-ABEF-A5EF21F4B681", "08B4F43A-DA51-4120-B388-CE0F8CE6F61A", "153ABAD2-474D-4DDF-A39A-A4DE0E66D1C0", "A114B7A2-5A4C-4DCD-9507-0E3FED86AC35"];
/// One more for each user, with the name behind it.
const USER_MARK: &str = "63D31EEC-008F-43C9-A58E-ED6949B25A6C";
/// Set all the time.
const READY: [&str; 4] = ["86E8A3B0-C718-4997-AF5D-C3677E71F5D8", "9138EDDD-890B-46E2-8B64-E0037E2B332D", "798D9FEC-789F-46FD-B3D9-359C8E81DD11", "841EB9A8-6DA7-479E-94DC-C23B95FFDF43"];
/// Set by the library after it wrote something; we look by ourselves.
const NEWS: [&str; 6] = [
    "60C824F3-B985-436A-BF6E-8FEBC076B2DA",
    "CB3C8DAE-6F34-4A92-8657-191C8FFDB156",
    "0DB0CEFA-C51E-4255-87FB-2D36A0159896",
    "45C97C2C-2D50-4F30-B50E-AFBB1CE22E93",
    "4D006319-9569-4E38-B0DF-811AA2DF115F",
    "DA5A60F0-A3C5-4335-A039-BCC6136C61A3",
];
/// The library's own, set by us.
const LOOK_AGAIN: &str = "B8B918C0-9790-47F2-AC7A-F36B8414140C";
const ONLINE: &str = "A84AF9C8-EFE0-430D-871C-10DA760C2CCD";
const OFFLINE: &str = "0F9297E6-E80C-47E4-9A8B-1237E50484B7";

/// The pipe on which games that open the library the newer way (InitSDK) say who they are; they do not sign the
/// book. As in OpenSynapse, tried out with Razer's library 4.0.1.
const CALLS: &str = "88756D22-EF7D-4755-8F3C-FAE2CFE2B34A";
/// What they send: 1, the number of the program, and what it calls itself.
const CALL: usize = 3600;
/// Games that can call at the same moment.
const LINES: usize = 2;
/// Nobody holds a line for longer.
const PATIENCE: Duration = Duration::from_secs(2);

/// Where the library signs in,
const BOOK: &str = "D41D8537-2D95-4AD2-8A77-51DC00946366";
/// where it looks up who may send: how many, and the number of the first,
const LEAVE: &str = "D4E1A960-872F-4BF8-B09A-9E54F646D7CE";
const LEAVE_PID: usize = 0x20C;
/// and what happened in the user's session.
const SESSION: &str = "821AA2A2-8215-4A16-BE9D-7CD8CEBDC398";
const UNLOCKED: u32 = 8;

const FRAME: Duration = Duration::from_millis(20);
const IDLE: Duration = Duration::from_millis(100);
/// How often the service is asked to keep the memory: it lets go after 10 s.
const KEEP: Duration = Duration::from_secs(4);
/// A game that closed the library but still runs may open it again, as Warframe does within 6 s: what it showed
/// stays for so long.
const HOLD: Duration = Duration::from_secs(10);
/// The library needs a moment between "look again" and "online".
const BETWEEN: Duration = Duration::from_millis(60);

/// One page of the shared memory. Others write it at any time, so there is never a reference into it.
struct Page {
    at: MEMORY_MAPPED_VIEW_ADDRESS,
    size: usize,
    /// keeps the name: when the service lets go and makes the memory again, it is this one
    _handle: Owned<HANDLE>,
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.at) };
    }
}

impl Page {
    fn open(prefix: &str, id: &str) -> Result<Page, String> {
        let size = room::PAGES.iter().find(|p| p.0 == id).map(|p| p.1).ok_or("no such page")?;
        unsafe {
            let h = Owned::new(OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &room::name(prefix, id)).map_err(|e| e.to_string())?);
            // fails when the memory is smaller than that
            let at = MapViewOfFile(*h, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if at.Value.is_null() { Err(windows::core::Error::from_thread().to_string()) } else { Ok(Page { at, size, _handle: h }) }
        }
    }

    fn word(&self, at: usize) -> *mut u32 {
        assert!(at.is_multiple_of(4) && at + 4 <= self.size);
        // SAFETY: inside the page, which begins at a multiple of 64 KB
        unsafe { self.at.Value.cast::<u8>().add(at).cast() }
    }

    fn get(&self, at: usize) -> u32 {
        // SAFETY: word() checked the place
        unsafe { self.word(at).read_volatile() }
    }

    fn set(&self, at: usize, v: u32) {
        // SAFETY: word() checked the place
        unsafe { self.word(at).write_volatile(v) }
    }

    fn copy(&self, at: usize, len: usize) -> Vec<u8> {
        (at..at + len).step_by(4).flat_map(|i| self.get(i).to_le_bytes()).collect()
    }

    /// The newest record of a ring, unless it changes all the time.
    fn newest(&self, size: usize) -> Option<(u32, Vec<u8>)> {
        (0..3).find_map(|_| {
            let head = self.get(0);
            fence(Ordering::Acquire);
            let b = self.copy(newest(head, size), size);
            fence(Ordering::Acquire);
            (self.get(0) == head).then_some((head, b))
        })
    }
}

/// A program in the book. While its handle is open, Windows gives its number to no other.
struct Program {
    who: Client,
    handle: Option<Owned<HANDLE>>,
    over: bool,
}

impl Program {
    fn new(who: Client) -> Program {
        match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, who.0) } {
            Ok(h) => Program { who, handle: Some(unsafe { Owned::new(h) }), over: false },
            // some games let nobody near: they run
            Err(e) => Program { who, handle: None, over: e.code() != E_ACCESSDENIED },
        }
    }

    fn runs(&mut self) -> bool {
        if !self.over {
            self.over = match &self.handle {
                Some(h) => {
                    let mut code = 0;
                    unsafe { GetExitCodeProcess(**h, &mut code) }.is_err() || code != STILL_ACTIVE.0 as u32
                }
                None => Program::new(self.who).over,
            };
        }
        !self.over
    }
}

/// One end of the pipe. It never waits: `hear` is asked again and again.
struct Line {
    pipe: File,
    got: Vec<u8>,
    since: Option<Instant>,
}

impl Line {
    fn open(name: &HSTRING, first: bool) -> windows::core::Result<Line> {
        let who = Access::new(room::WHO)?;
        let mode = if first { PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_INBOUND };
        // SAFETY: the handle is ours alone, and the file closes it
        unsafe {
            let h = CreateNamedPipeW(name, mode, PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS, LINES as u32, 0, 2 * CALL as u32, 0, Some(who.get()));
            if h.is_invalid() { Err(windows::core::Error::from_thread()) } else { Ok(Line { pipe: File::from_raw_handle(h.0), got: Vec::new(), since: None }) }
        }
    }

    /// The number of a program that has called.
    fn hear(&mut self, now: Instant) -> Option<u32> {
        let h = HANDLE(self.pipe.as_raw_handle());
        if self.since.is_none() {
            let e = unsafe { ConnectNamedPipe(h, None) }.err()?.code();
            // "no data": it wrote and left already
            if e != ERROR_PIPE_CONNECTED.to_hresult() && e != ERROR_NO_DATA.to_hresult() {
                return None;
            }
            self.since = Some(now);
        }
        let mut b = [0; CALL];
        let over = loop {
            match self.pipe.read(&mut b[self.got.len()..]) {
                Ok(0) => break true,
                Ok(n) => self.got.extend_from_slice(&b[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                // nothing more yet
                Err(e) => break e.raw_os_error() != Some(ERROR_NO_DATA.0 as i32),
            }
        };
        if !over && self.since.is_some_and(|t| now - t < PATIENCE) {
            return None;
        }
        // and listens again at once
        unsafe {
            let _ = DisconnectNamedPipe(h);
            let _ = ConnectNamedPipe(h, None);
        }
        self.since = None;
        let got = std::mem::take(&mut self.got);
        (got.len() == CALL).then(|| u32::from_le_bytes([got[4], got[5], got[6], got[7]])).filter(|pid| *pid != 0)
    }
}

/// The pipe's name; tests have one of their own.
fn line_name(prefix: &str) -> HSTRING {
    let own = if prefix == room::PREFIX { String::new() } else { prefix.replace('\\', "-") };
    format!(r"\\.\pipe\{own}{CALLS}").into()
}

pub enum Refused {
    /// Razer's own service runs, or another program in its place
    Taken,
    Failed(String),
}

impl From<String> for Refused {
    fn from(e: String) -> Self {
        Refused::Failed(e)
    }
}

struct Desk {
    prefix: &'static str,
    /// kept open: they are the marks
    _marks: Vec<Owned<HANDLE>>,
    book: Page,
    leave: Page,
    session: Page,
    /// by LAYOUTS, with the number of the last record seen
    rings: [(Page, u32); 6],
    lines: Vec<Line>,
    /// who called and is not gone
    calls: Vec<Client>,
    programs: Vec<Program>,
    /// who may send now
    guest: Option<Client>,
    /// its library heard so
    online: bool,
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.dismiss();
    }
}

impl Desk {
    fn open(prefix: &'static str) -> Result<Desk, Refused> {
        let text = |e: windows::core::Error| Refused::Failed(e.to_string());
        let who = Access::new(room::WHO).map_err(text)?;
        let mark = |name: &HSTRING| unsafe { CreateMutexW(Some(who.get()), false, name).map(|h| Owned::new(h)) };
        let first = unsafe { CreateMutexW(Some(who.get()), false, &room::name(prefix, room::LEADER)) };
        let there = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let mut marks = match first {
            Ok(h) => vec![unsafe { Owned::new(h) }],
            Err(e) if e.code() == E_ACCESSDENIED => return Err(Refused::Taken),
            Err(e) => return Err(text(e)),
        };
        if there {
            return Err(Refused::Taken);
        }
        let page = |id: &str| Page::open(prefix, id);
        let ring = |i: usize| page(LAYOUTS[i].page).map(|p| (p, 0));
        let rings = [ring(0)?, ring(1)?, ring(2)?, ring(3)?, ring(4)?, ring(5)?];
        let (book, leave, session) = (page(BOOK)?, page(LEAVE)?, page(SESSION)?);
        for id in MARKS {
            marks.push(mark(&room::name(prefix, id)).map_err(text)?);
        }
        let user = std::env::var("USERNAME").unwrap_or_default();
        marks.push(mark(&HSTRING::from(format!("{prefix}{{{USER_MARK}}}{user}"))).map_err(text)?);
        for (id, set) in READY.iter().map(|id| (id, true)).chain(NEWS.iter().map(|id| (id, false))) {
            marks.push(unsafe { CreateEventW(Some(who.get()), true, set, &room::name(prefix, id)).map(|h| Owned::new(h)) }.map_err(text)?);
        }
        let pipe = line_name(prefix);
        let lines = (0..LINES).map(|i| Line::open(&pipe, i == 0)).collect::<Result<_, _>>().unwrap_or_else(|e| {
            logf!("rgb: games that open Razer's library the newer way are not heard: {e}");
            Vec::new()
        });
        Ok(Desk { prefix, _marks: marks, book, leave, session, rings, lines, calls: Vec::new(), programs: Vec::new(), guest: None, online: false })
    }

    /// Whether the library is there to hear it.
    fn ring_bell(&self, id: &str) -> bool {
        unsafe {
            let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, &room::name(self.prefix, id)) else { return false };
            let ok = SetEvent(h).is_ok();
            let _ = CloseHandle(h);
            ok
        }
    }

    /// The program that came last and still runs.
    fn newest_guest(&mut self) -> Option<Client> {
        let now = Instant::now();
        for pid in self.lines.iter_mut().filter_map(|l| l.hear(now)) {
            self.calls.push((pid, unsafe { GetTickCount64() }));
        }
        let mut book = clients(&self.book.copy(0, self.book.size), &self.calls);
        book.retain(|c| c.0 != std::process::id());
        self.programs.retain(|p| book.contains(&p.who));
        for c in &book {
            if !self.programs.iter().any(|p| p.who == *c) {
                self.programs.push(Program::new(*c));
            }
        }
        let programs = &mut self.programs;
        let mut runs = |c: &Client| programs.iter_mut().any(|p| p.who == *c && p.runs());
        self.calls.retain(&mut runs);
        book.into_iter().find(runs)
    }

    /// Gives one program leave to send; again while its library is not ready to hear it. What the others left in the rings is not shown.
    fn admit(&mut self, who: Client) {
        for (p, seen) in &mut self.rings {
            *seen = p.get(0);
        }
        let mut session = 1;
        let _ = unsafe { ProcessIdToSessionId(who.0, &mut session) };
        self.leave.set(LEAVE_PID, who.0);
        self.session.set(4, UNLOCKED);
        self.session.set(8, session);
        fence(Ordering::Release);
        self.leave.set(0, 1);
        self.session.set(0, 0);
        self.ring_bell(LOOK_AGAIN);
        std::thread::sleep(BETWEEN);
        self.guest = Some(who);
        self.online = self.ring_bell(ONLINE);
    }

    fn dismiss(&mut self) {
        self.online = false;
        if self.guest.take().is_some() {
            self.leave.set(0, 0);
            self.leave.set(LEAVE_PID, 0);
            self.ring_bell(OFFLINE);
        }
    }

    /// New records, by LAYOUTS.
    fn news(&mut self) -> Vec<(usize, super::native::Shown)> {
        let one = |(i, (p, seen)): (usize, &mut (Page, u32))| {
            if p.get(0) == *seen {
                return None;
            }
            let (head, b) = p.newest(LAYOUTS[i].size)?;
            *seen = head;
            record(&b, &LAYOUTS[i]).map(|s| (i, s))
        };
        self.rings.iter_mut().enumerate().filter_map(one).collect()
    }
}

/// Changes what the window and the lights see, unless it was switched off meanwhile.
fn tell(stop: &AtomicBool, f: impl FnOnce(&mut super::Desk)) {
    let mut d = desk();
    if !stop.load(Ordering::Acquire) {
        f(&mut d);
    }
}

fn in_front() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid
}

fn name(who: Client) -> String {
    name_of(std::path::Path::new(&util::exe_path_of(who.0)))
}

/// The game's name if we know it, or else that of its file.
fn name_of(exe: &std::path::Path) -> String {
    let file = exe.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if let Some(k) = known::of(&file) {
        return k.name.into();
    }
    let stem = exe.file_stem().map(|s| title(&s.to_string_lossy())).unwrap_or_default();
    if stem.is_empty() { "A game".into() } else { stem }
}

#[derive(Debug, PartialEq)]
enum Next {
    /// what is shown stays
    Same,
    /// a game that showed nothing yet
    Enter,
    Nothing,
}

/// What a game showed before it closed the library, until when at most.
#[derive(Default)]
struct Held(Option<(Program, Instant)>);

impl Held {
    /// Who had leave to send, and who is to have it now.
    fn next(&mut self, was: Option<Client>, guest: Option<Client>, now: Instant) -> Next {
        let fresh = if guest.is_some() { Next::Enter } else { Next::Nothing };
        let before = self.0.as_ref().map(|h| h.0.who).or(was);
        match before {
            _ if guest == was && self.0.is_none() => return Next::Same,
            Some(b) if guest.is_none_or(|g| g.0 == b.0) => {
                let (p, until) = self.0.get_or_insert_with(|| (Program::new(b), now + HOLD));
                if now < *until && p.runs() {
                    return Next::Same;
                }
            }
            _ => {}
        }
        self.0 = None;
        fresh
    }
}

/// Lets games in until `stop` or something goes wrong.
fn host(mut d: Desk, stop: &AtomicBool, mut keep: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    let mut held = Held::default();
    let (mut look, mut ask, mut failed) = (Instant::now(), Instant::now() + KEEP, false);
    while !stop.load(Ordering::Acquire) {
        let now = Instant::now();
        if now >= ask {
            // once is no reason to send a game away: the service may be busy
            match keep() {
                Err(e) if failed => return Err(e),
                r => failed = r.is_err(),
            }
            ask = now + if failed { KEEP / 2 } else { KEEP };
        }
        if now >= look {
            look = now + IDLE;
            let guest = d.newest_guest();
            match held.next(d.guest, guest, now) {
                Next::Same => {}
                Next::Enter => {
                    if let Some(who) = guest {
                        tell(stop, |x| x.native.enter(who, name(who), now));
                    }
                }
                Next::Nothing => tell(stop, |x| x.native = super::native::Native::NEW),
            }
            if guest != d.guest {
                match (guest, d.guest) {
                    (Some(who), was) => {
                        if was.is_none_or(|w| w.0 != who.0) {
                            logf!("rgb: “{}” opened Razer's library", name(who));
                        }
                        d.online = false;
                    }
                    (None, was) => {
                        // does a game do so when it is not in front?
                        if let Some(w) = was {
                            let how = if !Program::new(w).runs() { "ended" } else if in_front() == w.0 { "closed Razer's library while in front" } else { "closed Razer's library while in the background" };
                            logf!("rgb: “{}” {how}", name(w));
                        }
                        d.dismiss();
                    }
                }
            }
            if let Some(who) = guest.filter(|_| !d.online) {
                d.admit(who);
            }
        }
        if d.guest.is_some() {
            let news = d.news();
            if !news.is_empty() {
                let back = std::mem::take(&mut held).0.is_some();
                tell(stop, |x| {
                    if back {
                        x.native.wipe();
                    }
                    news.into_iter().for_each(|(i, s)| x.native.show(i, s, now));
                });
            }
        }
        std::thread::sleep(if d.guest.is_some() { FRAME } else { IDLE });
    }
    Ok(())
}

// ---------- for the window ----------

static STATE: AtomicU8 = AtomicU8::new(0);
const WAITING: u8 = 0;
const SERVING: u8 = 1;
const TAKEN: u8 = 2;
const NO_SERVICE: u8 = 3;

fn set_state(s: u8) {
    if STATE.swap(s, Ordering::Relaxed) != s {
        server::notify_subs();
    }
}

/// What keeps games with Razer's library from being heard; empty — nothing.
pub fn missing() -> &'static str {
    match STATE.load(Ordering::Relaxed) {
        TAKEN => "taken",
        NO_SERVICE => "service",
        _ if !super::library::there() => "library",
        _ => "",
    }
}

/// (a thread of its own) Until `stop`.
pub fn run(stop: &AtomicBool) {
    // switched off and on: the one before first says goodbye
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let mut said = String::new();
    while !stop.load(Ordering::Acquire) {
        let kept = helper::games(true);
        let e = match kept.map(|_| Desk::open(room::PREFIX)) {
            Ok(Ok(d)) => {
                set_state(SERVING);
                logf!("rgb: listening for games in place of Razer's Chroma service");
                said.clear();
                let r = host(d, stop, || helper::games(true));
                tell(stop, |x| x.native = super::native::Native::NEW);
                r.err().unwrap_or_default()
            }
            Ok(Err(Refused::Taken)) => {
                set_state(TAKEN);
                let _ = helper::games(false);
                "another Chroma service runs".into()
            }
            Ok(Err(Refused::Failed(e))) => {
                set_state(WAITING);
                e
            }
            Err(e) => {
                set_state(NO_SERVICE);
                e
            }
        };
        if !e.is_empty() && e != said {
            logf!("rgb: games with Razer's library are not heard: {e}");
            said = e;
        }
        let from = Instant::now();
        while !stop.load(Ordering::Acquire) && from.elapsed() < super::LOOK {
            std::thread::sleep(IDLE);
        }
    }
    let _ = helper::games(false);
}

#[cfg(test)]
mod tests {
    use super::{
        super::native::{
            FIRST, Shown,
            tests::{KEYBOARD, sign},
        },
        *,
    };

    impl Page {
        fn fill(&self, at: usize, b: &[u8]) {
            b.as_chunks::<4>().0.iter().enumerate().for_each(|(i, w)| self.set(at + 4 * i, u32::from_le_bytes(*w)));
        }
    }

    #[test]
    fn names() {
        let n = |p: &str| name_of(p.as_ref());
        assert_eq!([n(r"C:\Games\Warframe.x64.exe"), n(r"C:\Games\Other Game.exe"), n("")], ["Warframe", "Other Game", "A game"]);
    }

    #[test]
    fn what_a_game_showed_is_held() {
        let mut game = std::process::Command::new("cmd").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (t, s) = (Instant::now(), Duration::from_secs(1));
        let (a, again, other) = (Some((game.id(), 5)), Some((game.id(), 9)), Some((std::process::id(), 7)));
        let mut h = Held::default();
        assert_eq!((h.next(None, None, t), h.next(None, a, t), h.next(a, a, t)), (Next::Same, Next::Enter, Next::Same));
        // closed, and back after 6 s
        assert_eq!((h.next(a, None, t), h.next(None, None, t + 6 * s), h.next(None, again, t + 6 * s)), (Next::Same, Next::Same, Next::Same));
        // it shows nothing more: over once, and then as any other
        assert_eq!((h.next(again, again, t + 9 * s), h.next(again, again, t + 10 * s), h.next(again, again, t + 11 * s)), (Next::Same, Next::Enter, Next::Same));
        // closed and gone for good
        assert_eq!((h.next(a, None, t), h.next(None, None, t + 10 * s), h.next(None, None, t + 11 * s)), (Next::Same, Next::Nothing, Next::Same));
        // opened again between two looks; another game does not wait
        assert_eq!((h.next(a, again, t), h.next(again, other, t)), (Next::Same, Next::Enter));
        assert_eq!((h.next(a, None, t), h.next(None, other, t)), (Next::Same, Next::Enter));
        // nothing is held for a game that ended
        assert_eq!(h.next(a, None, t), Next::Same);
        drop(game.stdin.take());
        game.wait().unwrap();
        assert_eq!((h.next(None, None, t + s), h.next(a, None, t)), (Next::Nothing, Next::Nothing));
    }

    /// The game's side as well, under names that belong to this session only.
    #[test]
    fn a_game_comes_and_goes() {
        const P: &str = r"Local\WeyrdRGB-test-";
        assert!(matches!(Desk::open(P), Err(Refused::Failed(_))), "no memory yet");
        let room = room::Room::new(P).unwrap();
        let mut d = Desk::open(P).ok().unwrap();
        assert!(matches!(Desk::open(P), Err(Refused::Taken)));
        let bell = |id| unsafe { Owned::new(CreateEventW(None, true, false, &room::name(P, id)).unwrap()) };
        assert!(d.newest_guest().is_none());
        let mut game = std::process::Command::new("cmd").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let theirs = Page::open(P, BOOK).unwrap();
        // number 1 is nobody's: Windows gives out multiples of 4
        theirs.fill(0, &sign(&[(game.id(), 1, 70), (1, 1, 80), (std::process::id(), 1, 90)]));
        assert_eq!(d.newest_guest(), Some((game.id(), 70)));

        // not ready: it is told once it is
        d.admit((game.id(), 70));
        assert!(!d.online);
        let bells = [LOOK_AGAIN, ONLINE, OFFLINE].map(bell);
        let rung = |i: usize| unsafe { windows::Win32::System::Threading::WaitForSingleObject(*bells[i], 0) }.0 == 0;
        // the service was away for a while: the memory it makes then is still ours
        drop(room);
        let _room = room::Room::new(P).unwrap();

        let board = Page::open(P, LAYOUTS[0].page).unwrap();
        board.fill(0, KEYBOARD);
        d.admit((game.id(), 70));
        assert!(d.online && rung(0) && rung(1) && !rung(2));
        let leave = Page::open(P, LEAVE).unwrap();
        assert_eq!((leave.get(0), leave.get(LEAVE_PID)), (1, game.id()));
        assert!(d.news().is_empty(), "left by someone before");
        // the next record: a copy of the last one
        let (size, head) = (LAYOUTS[0].size, board.get(0));
        board.fill(FIRST + head as usize % 10 * size, &KEYBOARD[newest(head, size)..][..size]);
        board.set(0, (head + 1) % 10);
        assert!(matches!(d.news().as_slice(), [(0, Shown::Still(g))] if g[2][3] == [222, 153, 0]));
        assert!(d.news().is_empty());

        // closed, and opened again the newer way; one that says nothing is in nobody's way
        let call = || std::fs::OpenOptions::new().write(true).open(line_name(P).to_string()).unwrap();
        theirs.fill(0, &sign(&[(game.id(), 0, 75)]));
        assert!(d.newest_guest().is_none());
        let _silent = call();
        assert!(d.newest_guest().is_none());
        let mut said = vec![0; CALL];
        said[4..8].copy_from_slice(&game.id().to_le_bytes());
        std::io::Write::write_all(&mut call(), &said).unwrap();
        let who = d.newest_guest().expect("heard");
        assert!(who.0 == game.id() && who.1 > 75 && d.newest_guest() == Some(who));
        theirs.fill(0, &sign(&[(game.id(), 0, who.1 + 1)]));
        assert!(d.newest_guest().is_none() && d.calls.is_empty());
        // half of it is none; the line is free again after that
        for part in [&said[..CALL / 2], &said[..]] {
            assert!(d.newest_guest().is_none());
            std::io::Write::write_all(&mut call(), part).unwrap();
        }
        theirs.fill(0, &sign(&[]));
        assert_eq!(d.newest_guest().map(|c| c.0), Some(game.id()));

        drop(game.stdin.take());
        game.wait().unwrap();
        assert!(d.newest_guest().is_none() && d.calls.is_empty());
        d.dismiss();
        assert!(rung(2) && leave.get(0) == 0);
        drop(d);
        assert!(Desk::open(P).is_ok(), "free again");
    }
}
