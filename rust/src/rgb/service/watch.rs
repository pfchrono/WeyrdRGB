//! One thread asks the sensors, and only when somebody wants to know. The answers wait here, so a sensor that
//! hangs holds that thread alone and never the pipe.

use std::{
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use super::{HARDWARE, board, board::Sensors, cpu};

struct Desk {
    asked: bool,
    last: Option<(Instant, Sensors)>,
}

static DESK: Mutex<Desk> = Mutex::new(Desk { asked: false, last: None });
static ASKED: Condvar = Condvar::new();
static READY: Condvar = Condvar::new();
/// The sensors are asked at most this often, whoever asks.
const FRESH: Duration = Duration::from_millis(1500);
/// The most a request waits for new values.
const PATIENCE: Duration = Duration::from_millis(700);
/// Older values are not shown as today's.
const STALE: Duration = Duration::from_secs(6);

fn desk() -> MutexGuard<'static, Desk> {
    DESK.lock().unwrap_or_else(|p| p.into_inner())
}

impl Desk {
    fn since(&self, age: Duration) -> Option<&Sensors> {
        self.last.as_ref().filter(|(t, _)| t.elapsed() < age).map(|(_, s)| s)
    }
}

pub fn latest() -> Sensors {
    let mut d = desk();
    if d.since(FRESH).is_none() {
        d.asked = true;
        ASKED.notify_one();
        d = READY.wait_timeout_while(d, PATIENCE, |d| d.since(FRESH).is_none()).unwrap_or_else(|p| p.into_inner()).0;
    }
    d.since(STALE).cloned().unwrap_or_else(|| Sensors { err: "still waiting for its answer".into(), ..Default::default() })
}

fn sample(mut read: impl FnMut() -> Sensors) {
    loop {
        let mut d = ASKED.wait_while(desk(), |d| !d.asked).unwrap_or_else(|p| p.into_inner());
        d.asked = false;
        // asked once more while the last values were on their way
        if d.since(FRESH).is_some() {
            continue;
        }
        drop(d);
        let s = read();
        desk().last = Some((Instant::now(), s));
        READY.notify_all();
    }
}

pub fn start() {
    let _ = std::thread::Builder::new().name("sensors".into()).spawn(|| {
        let (mut board, mut cpu) = (board::Watch::default(), cpu::Cpu::default());
        sample(|| {
            let mut s = board.read();
            let _hw = HARDWARE.read();
            cpu.add_to(&mut s);
            s
        });
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn a_hung_sensor_holds_nobody() {
        static READS: AtomicU32 = AtomicU32::new(0);
        std::thread::spawn(|| {
            sample(|| {
                if READS.fetch_add(1, Ordering::SeqCst) > 0 {
                    std::thread::sleep(Duration::from_secs(60));
                }
                Sensors { err: "first".into(), ..Default::default() }
            })
        });
        for _ in 0..50 {
            assert_eq!(latest().err, "first");
        }
        assert_eq!(READS.load(Ordering::SeqCst), 1); // many requests, one reading
        std::thread::sleep(FRESH);
        let t = Instant::now();
        assert_eq!(latest().err, "first"); // hung now: the last values, soon
        assert!(t.elapsed() < PATIENCE * 2);
    }
}
