//! A thread that works only while a chosen look needs it (sound.rs, screen.rs).

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use crate::logf;

pub struct Worker {
    name: &'static str,
    wanted: AtomicBool,
    running: AtomicBool,
}

impl Worker {
    pub const fn new(name: &'static str) -> Self {
        Worker { name, wanted: AtomicBool::new(false), running: AtomicBool::new(false) }
    }

    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    /// Called all the time by the lights' thread. `round` works until it is not wanted or has to start
    /// over; `reset` clears what it gave: at the end, and when it has failed for some seconds (a prompt
    /// for permission hides the screen only shortly).
    pub fn want(&'static self, on: bool, round: fn() -> Result<(), String>, reset: fn()) {
        self.wanted.store(on, Ordering::Release);
        if !on || self.running.swap(true, Ordering::AcqRel) {
            return;
        }
        struct Over(&'static Worker, fn());
        impl Drop for Over {
            fn drop(&mut self) {
                (self.1)();
                self.0.running.store(false, Ordering::Release);
            }
        }
        let over = Over(self, reset); // dropped with the closure if the thread cannot start
        let _ = std::thread::Builder::new().name(self.name.into()).spawn(move || {
            let _over = over;
            crate::util::safely(self.name, || self.rounds(round, reset));
        });
    }

    fn rounds(&self, round: fn() -> Result<(), String>, reset: fn()) {
        let mut told = String::new();
        let mut good = Instant::now();
        while self.wanted() {
            let from = Instant::now();
            let mut pause = Duration::from_millis(100);
            let r = round();
            // a round that lasted has worked
            if r.is_ok() || from.elapsed() > Duration::from_secs(1) {
                good = Instant::now();
            }
            if let Err(e) = r {
                if good.elapsed() > Duration::from_secs(5) {
                    reset();
                }
                // the same error over and over is told once
                if e != told || from.elapsed() > Duration::from_secs(60) {
                    logf!("{}: {e}", self.name);
                    told = e;
                }
                pause = Duration::from_millis(500);
            }
            let from = Instant::now();
            while self.wanted() && from.elapsed() < pause {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}
