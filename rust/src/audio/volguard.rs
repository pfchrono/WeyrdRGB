//! The volumes of programs changed right now (ChatMix, ducking, the split of a program's sound), kept on disk
//! so that no program stays quiet when the app dies: written before a volume is changed, put back by the app
//! at exit, by a small watcher process (this exe with ARG) when the app is gone, and at the next start.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx},
            Threading::{CREATE_NO_WINDOW, CreateMutexW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, ReleaseMutex, WaitForSingleObject},
        },
    },
    core::w,
};

use super::com;
use crate::logf;

/// `weyrdrgb.exe --volume-guard <pid of the app> <journal>`
pub const ARG: &str = "--volume-guard";
const FILE: &str = "volumes.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Entry {
    exe: String,
    /// the user's level
    vol: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Journal {
    /// the app that wrote it
    pid: u32,
    /// session instance id → what to put back
    sess: BTreeMap<String, Entry>,
    /// exe → the level of a program that ended while turned down and could not be put back: Windows starts
    /// it turned down, so its next session gets this level
    owed: BTreeMap<String, f32>,
}

impl Journal {
    fn read(path: &Path) -> Journal {
        let Ok(b) = fs::read(path) else { return Journal::default() };
        let mut j: Journal = serde_json::from_slice(&b).unwrap_or_default();
        let ok = |v: f32| (0.0..=1.0).contains(&v);
        j.sess.retain(|_, e| ok(e.vol));
        j.owed.retain(|_, v| ok(*v));
        j
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        if self.sess.is_empty() && self.owed.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let tmp = path.with_extension("json.new");
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.sync_data()?; // it must survive a crash of Windows too
        drop(f);
        fs::rename(&tmp, path)
    }

    /// After the sessions in `done` were put back: the others are owed to the next session of their program.
    fn settle(&mut self, done: &HashSet<String>) {
        let sess = std::mem::take(&mut self.sess);
        // a program restored in one session has its level: Windows keeps one for all of them
        let had: HashSet<String> = sess.iter().filter(|(k, _)| done.contains(*k)).map(|(_, e)| e.exe.clone()).collect();
        for (_, e) in sess {
            if !had.contains(&e.exe) {
                self.owed.insert(e.exe, e.vol);
            }
        }
        self.pid = 0;
    }
}

/// Held while a journal left behind is worked off: the watcher of the old app and a new app never do it at once.
struct Lock(HANDLE);

impl Lock {
    fn take() -> Option<Lock> {
        unsafe {
            let h = CreateMutexW(None, false, w!(r"Local\WeyrdRGBVolumes")).ok()?;
            let r = WaitForSingleObject(h, 5000);
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                return Some(Lock(h));
            }
            let _ = CloseHandle(h);
            None
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Puts the volumes of a journal left behind back; returns how many, and what is still owed.
fn recover(path: &Path, j: &mut Journal) -> usize {
    let mut done = HashSet::new();
    if !j.sess.is_empty() {
        let mut en = com::Enum::default();
        let all = en.get().cloned().and_then(|en| com::sessions(&en, &mut Default::default(), 0)).unwrap_or_default();
        for s in all {
            if let Some(e) = j.sess.get(&s.key)
                && com::set_vol(&s.sav, e.vol)
            {
                done.insert(s.key);
            }
        }
    }
    j.settle(&done);
    if let Err(e) = j.write(path) {
        logf!("volumes: the journal cannot be written: {e}");
    }
    done.len()
}

/// (the watcher process) Waits for the app to end; when it left volumes changed, puts them back.
pub fn watch(pid: u32, path: &Path) -> i32 {
    unsafe {
        // no such process — it is gone already
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Some(_lock) = Lock::take() else { return 1 };
    let mut j = Journal::read(path);
    if j.pid != pid || j.sess.is_empty() {
        return 0; // a normal exit, or a new copy of the app has taken over
    }
    let (n, all) = (j.sess.len(), recover(path, &mut j));
    // the log of the app that died: the watcher has none of its own
    if let Ok(mut f) = fs::OpenOptions::new().append(true).open(path.with_file_name("log.txt")) {
        let _ = writeln!(f, "volumes: the app ended without putting them back, the watcher did: {all} of {n}");
    }
    0
}

/// The journal of this run; lives on the audio engine thread. Without a path (tests) it does nothing.
#[derive(Default)]
pub struct Guard {
    path: Option<PathBuf>,
    /// the watcher's exe (None — this one)
    exe: Option<PathBuf>,
    j: Journal,
    watcher: Option<Child>,
    /// when starting it failed: not again at once
    no_watcher: Option<Instant>,
    /// sessions at the user's level again, since when: they stay in the file for a while, so that ducking,
    /// which comes and goes, does not write it every time
    done: HashMap<String, Instant>,
    failed: bool,
}

const LINGER: Duration = Duration::from_secs(60);

impl Guard {
    /// Puts back what an app that died left behind, and starts the journal of this run.
    pub fn open(dir: &Path) -> Guard {
        let path = dir.join(FILE);
        let _lock = Lock::take();
        let mut j = Journal::read(&path);
        let n = j.sess.len();
        if n > 0 {
            let done = recover(&path, &mut j);
            logf!("volumes: the last run ended without putting {n} back; done now: {done}");
        }
        j.pid = std::process::id();
        Guard { path: Some(path), j, ..Default::default() }
    }

    /// The level owed to a program that ended turned down in an earlier run: handed out once.
    pub fn owed(&mut self, exe: &str) -> Option<f32> {
        self.j.owed.remove(exe) // the file follows with the next keep()
    }

    /// Before a session's volume is changed: its level goes to disk. False — it could not be written.
    pub fn note(&mut self, key: &str, exe: &str, vol: f32) -> bool {
        if self.path.is_none() {
            return true;
        }
        if self.j.sess.contains_key(key) {
            return !self.failed;
        }
        self.j.sess.insert(key.into(), Entry { exe: exe.into(), vol });
        let ok = self.save();
        self.ensure_watcher();
        ok
    }

    /// The level of a program that ended while turned down and could not be put back.
    pub fn owe(&mut self, exe: &str, vol: f32) {
        self.j.owed.insert(exe.into(), vol);
    }

    /// The sessions changed now (key, exe, the user's level): written only when that differs from the file.
    /// linger — sessions put back stay in it for a while.
    pub fn keep<'a>(&mut self, now: impl Iterator<Item = (&'a str, &'a str, f32)>, owed_before: usize, linger: bool) {
        if self.path.is_none() {
            return;
        }
        let mut sess: BTreeMap<String, Entry> = now.map(|(k, e, vol)| (k.to_string(), Entry { exe: e.to_string(), vol })).collect();
        self.done.retain(|k, _| linger && !sess.contains_key(k) && self.j.sess.contains_key(k));
        if linger {
            for (k, e) in self.j.sess.iter().filter(|(k, _)| !sess.contains_key(*k)).map(|(k, e)| (k.clone(), e.clone())).collect::<Vec<_>>() {
                if self.done.entry(k.clone()).or_insert_with(Instant::now).elapsed() < LINGER {
                    sess.insert(k, e);
                }
            }
        }
        if sess != self.j.sess || owed_before != self.j.owed.len() || self.failed {
            self.j.sess = sess;
            self.save();
        }
        if !self.j.sess.is_empty() {
            self.ensure_watcher();
        }
    }

    pub fn owed_len(&self) -> usize {
        self.j.owed.len()
    }

    fn save(&mut self) -> bool {
        let Some(path) = &self.path else { return true };
        let r = self.j.write(path);
        if let Err(e) = &r
            && !self.failed
        {
            logf!("volumes: the journal cannot be written: {e}");
        }
        self.failed = r.is_err();
        !self.failed
    }

    /// Starts the watcher, once a volume is changed, and again if it ended.
    fn ensure_watcher(&mut self) {
        if self.watcher.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
            return;
        }
        if self.no_watcher.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        let Some(path) = &self.path else { return };
        let Some(exe) = self.exe.clone().or_else(|| std::env::current_exe().ok()) else { return };
        let r = Command::new(exe).arg(ARG).arg(std::process::id().to_string()).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn();
        match r {
            Ok(c) => self.watcher = Some(c),
            Err(e) => {
                if self.no_watcher.replace(Instant::now()).is_none() {
                    logf!("volumes: no watcher: {e}");
                }
            }
        }
    }

    /// Whether a watcher runs (a program is turned far down only with one).
    pub fn watched(&mut self) -> bool {
        self.path.is_none() || self.watcher.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    #[cfg(test)]
    pub fn open_with(dir: &Path, exe: &Path) -> Guard {
        Guard { exe: Some(exe.into()), ..Guard::open(dir) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("weyrdrgb-volguard-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A guard whose "watcher" is a program that ends at once: no copy of the test exe is started.
    fn guard(d: &Path) -> Guard {
        Guard::open_with(d, Path::new(r"C:\Windows\System32\where.exe"))
    }

    #[test]
    fn written_before_the_change_and_gone_after() {
        let d = dir("note");
        let mut g = guard(&d);
        assert!(!d.join(FILE).exists(), "nothing changed — no file");
        assert!(g.note("s1", "music.exe", 0.8));
        let j = Journal::read(&d.join(FILE));
        assert_eq!((j.pid, j.sess["s1"].vol, j.sess["s1"].exe.as_str()), (std::process::id(), 0.8, "music.exe"));
        // the user changed the level: the file follows
        g.keep([("s1", "music.exe", 0.5)].into_iter(), 0, true);
        assert_eq!(Journal::read(&d.join(FILE)).sess["s1"].vol, 0.5);
        g.keep(std::iter::empty(), 0, true);
        assert!(d.join(FILE).exists(), "it may be turned down again in a moment");
        g.keep(std::iter::empty(), 0, false);
        assert!(!d.join(FILE).exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_program_gone_meanwhile_is_owed_its_level() {
        let d = dir("owed");
        assert!(guard(&d).note("no such session", "music.exe", 0.8));
        // the next start: that session is gone
        let mut g = guard(&d);
        assert_eq!(g.owed_len(), 1);
        assert_eq!(Journal::read(&d.join(FILE)).owed["music.exe"], 0.8, "kept until the program is back");
        assert_eq!((g.owed("music.exe"), g.owed("music.exe")), (Some(0.8), None));
        g.keep(std::iter::empty(), 1, true);
        assert!(!d.join(FILE).exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_damaged_journal_does_no_harm() {
        let d = dir("bad");
        fs::write(d.join(FILE), "{\"pid\": 1, \"sess\": [").unwrap();
        assert_eq!(guard(&d).owed_len(), 0);
        fs::write(d.join(FILE), r#"{"pid":1,"sess":{"a":{"exe":"x.exe","vol":7.0}},"owed":{"y.exe":-1.0}}"#).unwrap();
        assert_eq!(guard(&d).owed_len(), 0, "levels out of range are dropped");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_watcher_leaves_another_apps_journal_alone() {
        let d = dir("other");
        let mut g = guard(&d);
        g.note("s1", "music.exe", 0.8);
        // a process id that does not exist: it ends at once
        assert_eq!(watch(u32::MAX - 3, &d.join(FILE)), 0);
        assert!(Journal::read(&d.join(FILE)).sess.contains_key("s1"));
        fs::remove_dir_all(d).unwrap();
    }
}
