//! The app's side of the light service (service/mod.rs): its lights as a `Backend`. A thread of its own
//! talks to the service, so one that hangs does not hold up the other lights.

use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use windows::Win32::{Foundation::HANDLE, System::Pipes::GetNamedPipeServerProcessId};

use super::{
    Backend, Device, Poll, Rgb, Zone, conflicts,
    service::{Hello, Info, PIPE, REV, board::Sensors, games_request, list_request, paint_request, receive, send, sensors_request},
};
use crate::logf;

const LOOK: Duration = Duration::from_secs(3);
/// An installed service of another version answered: it is not used, the window offers to replace it.
pub static OTHER_REV: AtomicBool = AtomicBool::new(false);

/// Between the lighting thread and the one that talks to the service.
#[derive(Default)]
struct Desk {
    lights: Vec<Info>,
    changed: bool,
    /// the service was asked at least once
    asked: bool,
    /// the newest colours not sent yet
    frames: HashMap<u32, Vec<Rgb>>,
    /// nobody needs the thread any more
    done: bool,
}

type Shared = Arc<(Mutex<Desk>, Condvar)>;

fn lock(s: &Shared) -> MutexGuard<'_, Desk> {
    s.0.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct Helper(Shared);

impl Drop for Helper {
    fn drop(&mut self) {
        lock(&self.0).done = true;
        self.0.1.notify_all();
    }
}

impl Helper {
    pub fn new() -> Self {
        Self::on(PIPE)
    }

    fn on(name: &str) -> Self {
        let s = Shared::default();
        let link = Link { name: name.into(), pipe: None, notes: Vec::new() };
        let theirs = s.clone();
        let started = std::thread::Builder::new().name("light-service".into()).spawn(move || link.run(&theirs)).is_ok();
        if started {
            // it answers at once if it runs: its lights are there from the start
            drop(s.1.wait_timeout_while(lock(&s), Duration::from_millis(500), |d| !d.asked));
        }
        Helper(s)
    }
}

struct Link {
    name: String,
    pipe: Option<File>,
    notes: Vec<String>,
}

fn connect(name: &str) -> Option<File> {
    // reading and writing without "create more pipes of this name", which the service does not give;
    // it may learn who we are, not act as us
    const READ_WRITE: u32 = 0x12019b;
    const SECURITY_IDENTIFICATION: u32 = 0x10000;
    let service = if name == PIPE { Some(conflicts::light_service_pid()?) } else { None };
    let f = OpenOptions::new().access_mode(READ_WRITE).security_qos_flags(SECURITY_IDENTIFICATION).open(name).ok()?;
    let mut pid = 0;
    unsafe { GetNamedPipeServerProcessId(HANDLE(f.as_raw_handle()), &mut pid) }.ok()?;
    // any program can make a pipe of that name while the service does not run
    service.is_none_or(|s| s == pid).then_some(f)
}

/// (any thread) What the motherboard's sensors say. None — no service, or one that does not know them.
pub fn sensors() -> Option<Sensors> {
    if OTHER_REV.load(Ordering::Relaxed) {
        return None;
    }
    let mut p = connect(PIPE)?;
    send(&mut p, &sensors_request()).and_then(|_| receive(&mut p)).ok().and_then(|m| serde_json::from_slice(&m).ok())
}

/// (any thread) Has the service keep the memory for games' Chroma lights, or let it go.
pub fn games(on: bool) -> Result<(), String> {
    if OTHER_REV.load(Ordering::Relaxed) {
        return Err("the light service is of another version".into());
    }
    let mut p = connect(PIPE).ok_or("no light service")?;
    let m = send(&mut p, &games_request(on)).and_then(|_| receive(&mut p)).map_err(|e| e.to_string())?;
    match serde_json::from_slice::<String>(&m) {
        Ok(e) if e.is_empty() => Ok(()),
        Ok(e) => Err(e),
        Err(e) => Err(e.to_string()),
    }
}

impl Link {
    /// The service's list; a connection it has closed is made anew.
    fn ask(&mut self) -> Option<Hello> {
        for _ in 0..2 {
            if self.pipe.is_none() {
                self.pipe = Some(connect(&self.name)?);
            }
            let p = self.pipe.as_mut()?;
            if let Some(h) = send(p, &list_request()).and_then(|_| receive(p)).ok().and_then(|m| serde_json::from_slice(&m).ok()) {
                return Some(h);
            }
            self.pipe = None;
        }
        None
    }

    fn look(&mut self) -> Vec<Info> {
        let Some(mut h) = self.ask() else { return Vec::new() };
        OTHER_REV.store(h.rev != REV, Ordering::Relaxed);
        if h.rev != REV {
            return Vec::new();
        }
        for n in h.notes.iter().filter(|n| !self.notes.contains(n)) {
            logf!("rgb: light service: {n}");
        }
        self.notes = h.notes;
        h.lights.retain(|l| (1..=1024).contains(&l.leds));
        h.lights
    }

    fn run(mut self, s: &Shared) {
        let mut look = Instant::now();
        loop {
            if Instant::now() >= look {
                let lights = self.look();
                look = Instant::now() + LOOK;
                let mut d = lock(s);
                d.changed |= d.asked && lights != d.lights;
                (d.lights, d.asked) = (lights, true);
                s.1.notify_all();
            }
            let frames = {
                let wait = look.saturating_duration_since(Instant::now());
                let mut d = s.1.wait_timeout_while(lock(s), wait, |d| d.frames.is_empty() && !d.done).unwrap_or_else(|p| p.into_inner()).0;
                if d.done {
                    return;
                }
                std::mem::take(&mut d.frames)
            };
            for (id, f) in frames {
                if self.pipe.as_mut().is_some_and(|p| send(p, &paint_request(id, &f)).is_err()) {
                    self.pipe = None;
                    look = Instant::now();
                }
            }
        }
    }
}

impl Backend for Helper {
    fn devices(&mut self) -> Result<Vec<Device>, String> {
        let one = |i: &Info| Device {
            id: i.id,
            kind: i.kind,
            name: i.name.clone(),
            at: i.at.clone(),
            leds: i.leds as usize,
            zones: vec![Zone { name: i.zone.clone(), min: i.leds, max: i.leds, leds: i.leds }],
            cols: Vec::new(),
        };
        Ok(lock(&self.0).lights.iter().map(one).collect())
    }

    /// The colours themselves take these lights over.
    fn take_control(&mut self, _: u32) -> Result<(), String> {
        Ok(())
    }

    fn resize_zone(&mut self, _: u32, _: u32, _: u32) -> Result<(), String> {
        Ok(())
    }

    /// Without the service its lights are gone; the others go on.
    fn write(&mut self, id: u32, colors: &[Rgb]) -> Result<(), String> {
        lock(&self.0).frames.insert(id, colors.to_vec());
        self.0.1.notify_all();
        Ok(())
    }

    fn poll(&mut self) -> Poll {
        if std::mem::take(&mut lock(&self.0).changed) { Poll::Changed } else { Poll::Idle }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::service::tests::{SHOWN, start}, *};

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Through a real pipe: a light appears, is painted, fails once and comes back in its place.
    #[test]
    fn a_light_through_the_service() {
        let pipe = format!(r"\\.\pipe\WeyrdRGBTest-{}", std::process::id());
        start(&pipe);
        until("pipe", || connect(&pipe).is_some());
        let mut h = Helper::on(&pipe);
        until("light", || !h.devices().unwrap().is_empty());
        let d = h.devices().unwrap().remove(0);
        assert_eq!((d.name.as_str(), d.leds, d.zones[0].resizable()), ("Fake", 2, false));
        let shown = |c: Rgb, n: usize| SHOWN.lock().unwrap().iter().filter(|f| f[0] == c).count() >= n;
        h.write(d.id, &[[1; 3]]).unwrap(); // a wrong number of LEDs is not shown
        std::thread::sleep(Duration::from_millis(200));
        h.write(d.id, &[[1; 3], [2; 3]]).unwrap();
        until("colours", || shown([1; 3], 1));
        h.write(d.id, &[[6; 3]; 2]).unwrap();
        until("the failed colours again", || shown([6; 3], 2));
        assert_eq!(h.devices().unwrap()[0].id, d.id);
        assert!(SHOWN.lock().unwrap().iter().all(|f| f.len() == 2));
        drop(h);
        // the next one connects after the first has gone
        let mut l = Link { name: pipe, pipe: None, notes: Vec::new() };
        until("connected again", || l.ask().is_some());
        assert!(["broken: does not open", "here: dead"].iter().all(|n| l.look().len() == 1 && l.notes.iter().any(|x| x == n)));
        // one that says nothing is let go
        std::thread::sleep(super::super::service::SILENCE + Duration::from_secs(2));
        assert!(send(l.pipe.as_mut().unwrap(), &list_request()).and_then(|_| receive(l.pipe.as_mut().unwrap())).is_err());
        assert!(l.ask().is_some());
    }
}
