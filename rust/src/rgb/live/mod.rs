//! Games that set the lights themselves. Many send their effects to a program on the same PC: to
//! SteelSeries GG (gamesense.rs) or to Razer's Chroma, over HTTP (chroma.rs) or with Razer's library
//! (native.rs, shared.rs). While the user wants it, this listens in their place. Two of Valve's games tell how
//! the player is doing, and the lights are ours (feeds.rs). Nothing is put into a game or read from it: it
//! sends or it does not.
//! What comes in ends up as one strip of colours, left to right, that every device shows.

mod chroma;
pub mod feeds;
mod gamesense;
mod keys;
pub mod library;
mod native;
mod shared;

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    Rgb,
    screen::{COLUMNS, Screen},
};
use crate::{
    http::{self, Reply, Request},
    logf,
};

/// Both senders see a keyboard as 6 rows of 22 keys.
pub const ROWS: usize = 6;
pub const COLS: usize = 22;
pub type Grid = [[Rgb; COLS]; ROWS];

/// What a game shows at a moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub name: String,
    pub strip: Screen,
}

/// An answer: HTTP status and JSON.
type Answer = (u16, serde_json::Value);

struct Desk {
    chroma: chroma::Chroma,
    sense: gamesense::Sense,
    native: native::Native,
    feeds: feeds::Feeds,
    /// games during which the user chose a look by hand
    overruled: Vec<String>,
}

static DESK: Mutex<Desk> = Mutex::new(Desk { chroma: chroma::Chroma::NEW, sense: gamesense::Sense::NEW, native: native::Native::NEW, feeds: feeds::Feeds::NEW, overruled: Vec::new() });
static SERVERS: Mutex<Option<Servers>> = Mutex::new(None);

fn desk() -> MutexGuard<'static, Desk> {
    DESK.lock().unwrap_or_else(|p| p.into_inner())
}

impl Desk {
    /// The games that are there, whether they show something or not; the one started last comes first,
    /// so two of them do not take turns.
    fn there(&mut self, now: Instant) -> Vec<String> {
        let mut all = self.chroma.there(now);
        all.extend(self.sense.there(now));
        all.extend(self.native.there());
        all.extend(self.feeds.there(now));
        all.sort_by(|a, b| b.cmp(a));
        all.into_iter().map(|x| x.1).collect()
    }

    fn picture(&self, key: &str, now: Instant) -> Option<Live> {
        self.chroma.picture(key).or_else(|| self.native.picture(key, now)).or_else(|| self.sense.picture(key, now)).or_else(|| self.feeds.picture(key, now))
    }

    fn now(&mut self, now: Instant) -> Option<Live> {
        let there = self.there(now);
        self.overruled.retain(|o| there.contains(o)); // the others are over
        there.iter().filter(|k| !self.overruled.contains(k)).find_map(|k| self.picture(k, now))
    }

    fn overrule(&mut self, now: Instant) {
        // all that show something: a game may send in both ways
        let shown: Vec<String> = self.there(now).into_iter().filter(|k| self.picture(k, now).is_some()).collect();
        self.overruled.extend(shown);
        self.overruled.sort();
        self.overruled.dedup();
    }
}

/// What a game shows now, unless the user chose something else meanwhile.
pub fn now(now: Instant) -> Option<Live> {
    desk().now(now)
}

/// The user chose a look by hand: it stays until the game's next start.
pub fn overrule() {
    desk().overrule(Instant::now());
}

/// The user asked for the games' own lights again.
pub fn chosen() {
    desk().overruled.clear();
}

/// The colours from left to right. In each column the lit keys count by how bright they are, so one lit
/// key is not lost among dark ones; columns without any show `rest`.
fn strip(g: &Grid, rest: Rgb) -> Screen {
    std::array::from_fn(|s| {
        let x = s * COLS / COLUMNS;
        let mut sum = [0.0f32; 4];
        for c in g.iter().map(|row| row[x]) {
            let k = f32::from(c[0].max(c[1]).max(c[2]));
            (0..3).for_each(|i| sum[i] += f32::from(c[i]) * k);
            sum[3] += k;
        }
        if sum[3] > 0.0 { [sum[0], sum[1], sum[2]].map(|v| v / sum[3] / 255.0) } else { rest.map(|v| f32::from(v) / 255.0) }
    })
}

/// The first that is not all dark, or the first: a dark device says less than a lit one.
fn brightest(all: &[Grid]) -> Option<&Grid> {
    all.iter().find(|g| g.iter().flatten().any(|c| *c != [0; 3])).or(all.first())
}

/// A name from outside, for the window and the log.
fn title(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().into()
}

// ---------- listening ----------

struct Servers {
    stop: Arc<AtomicBool>,
    at: Vec<SocketAddr>,
    chroma: bool,
    feeds: bool,
    /// ours, for coreProps.json; None — it is not announced
    sense: Option<u16>,
    /// the address in coreProps.json did not answer the last time
    dead: bool,
    check: Instant,
    native: Option<std::thread::JoinHandle<()>>,
}

/// (all the time, by the lights' thread) Listens while it is wanted.
pub fn want(on: bool) {
    let mut s = SERVERS.lock().unwrap_or_else(|p| p.into_inner());
    match (on, s.as_mut()) {
        (true, None) => *s = Some(Servers::open()),
        (true, Some(v)) => v.look_after(),
        (false, Some(_)) => {
            if let Some(v) = s.take() {
                v.close();
            }
            let d = &mut *desk();
            d.chroma = chroma::Chroma::NEW;
            d.sense.stop();
            d.native = native::Native::NEW;
            d.feeds = feeds::Feeds::NEW;
            feeds::forget();
            d.overruled.clear();
        }
        (false, None) => {}
    }
}

/// Another program holds the Chroma port.
pub fn chroma_taken() -> bool {
    SERVERS.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|s| !s.chroma)
}

/// The same of the port that Counter-Strike 2 and Dota 2 speak to.
pub fn feeds_taken() -> bool {
    SERVERS.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|s| !s.feeds)
}

/// What keeps games with Razer's own library from being heard: "library", "service" or "taken".
pub fn native_missing() -> &'static str {
    shared::missing()
}

const LOOK: Duration = Duration::from_secs(5);
/// The same one every time if it is free: a running game asks for the address only once.
const SENSE_PORT: u16 = 47912;
/// More than any real request needs.
const MAX_BODY: usize = 256 * 1024;
const SOON: Duration = Duration::from_millis(200);

impl Servers {
    fn open() -> Servers {
        let mut s = Servers { stop: Arc::default(), at: Vec::new(), chroma: false, feeds: false, sense: None, dead: false, check: Instant::now(), native: None };
        s.sense = s.listen(ours(SENSE_PORT), sense_http).or_else(|| s.listen(ours(0), sense_http)).map(|a| a.port());
        feeds::look();
        s.look_after();
        let stop = s.stop.clone();
        s.native = std::thread::Builder::new().name("rgb-chroma".into()).spawn(move || shared::run(&stop)).ok();
        s
    }

    fn listen(&mut self, at: SocketAddr, h: fn(&Request, &mut TcpStream) -> Reply) -> Option<SocketAddr> {
        let ln = TcpListener::bind(at).ok()?;
        let at = ln.local_addr().ok()?;
        let stop = self.stop.clone();
        let gone = stop.clone();
        // open connections end too, so that a game comes back on a new one
        let h: Arc<http::Handler> = Arc::new(move |r: &Request, s: &mut TcpStream| if gone.load(Ordering::Acquire) { Reply::Taken } else { h(r, s) });
        std::thread::Builder::new().name("rgb-live".into()).spawn(move || http::serve_until(ln, h, &stop)).ok()?;
        self.at.push(at);
        Some(at)
    }

    /// The Chroma port may become free later, and SteelSeries GG may come and go.
    fn look_after(&mut self) {
        let now = Instant::now();
        if now < self.check {
            return;
        }
        self.check = now + LOOK;
        // a server on all addresses would not keep us from taking this one from it
        if !self.chroma && TcpStream::connect_timeout(&ours(chroma::PORT), SOON).is_err() {
            self.chroma = self.listen((Ipv4Addr::LOCALHOST, chroma::PORT).into(), chroma_http).is_some();
            if self.chroma {
                // "localhost" means this one first for some programs
                self.listen((Ipv6Addr::LOCALHOST, chroma::PORT).into(), chroma_http);
                logf!("rgb: listening for games on the Chroma port");
                crate::server::notify_subs();
            }
        }
        if !self.feeds {
            self.feeds = self.listen(ours(feeds::PORT), feeds_http).is_some();
            if self.feeds {
                logf!("rgb: listening for Counter-Strike 2 and Dota 2");
                crate::server::notify_subs();
            }
        }
        if let (Some(port), Some(file)) = (self.sense, core_props()) {
            match announce(&file, port, self.dead) {
                Ok(dead) => self.dead = dead,
                Err(e) => {
                    logf!("rgb: SteelSeries games are not heard, coreProps.json: {e}");
                    self.sense = None;
                }
            }
        }
    }

    fn close(self) {
        self.stop.store(true, Ordering::Release);
        for a in &self.at {
            let _ = TcpStream::connect_timeout(a, SOON); // wakes the listener
        }
        if let (Some(port), Some(file)) = (self.sense, core_props()) {
            withdraw(&file, port);
        }
        // a game is told that nobody listens, also when the app ends
        let from = Instant::now();
        while self.native.as_ref().is_some_and(|t| !t.is_finished()) && from.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Where games look up the address of SteelSeries GG.
fn core_props() -> Option<PathBuf> {
    super::service::setup::program_data().map(|d| d.join(r"SteelSeries\SteelSeries Engine 3\coreProps.json"))
}

fn address(file: &std::path::Path) -> Option<SocketAddr> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    v["address"].as_str()?.parse().ok()
}

fn ours(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}

/// Puts our address where games look for SteelSeries GG, unless GG itself runs. True — the address there
/// does not answer: it is replaced only when that was so before (`dead`), as GG may be just starting.
fn announce(file: &std::path::Path, port: u16, dead: bool) -> std::io::Result<bool> {
    if let Some(there) = address(file) {
        if there == ours(port) || there.ip().is_loopback() && TcpStream::connect_timeout(&there, SOON).is_ok() {
            return Ok(false);
        }
        if !dead {
            return Ok(true);
        }
    }
    file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(file, serde_json::json!({ "address": ours(port).to_string() }).to_string())?;
    logf!("rgb: listening for games in place of SteelSeries GG");
    Ok(false)
}

/// Without the file games know that nobody listens.
fn withdraw(file: &std::path::Path, port: u16) {
    if address(file) == Some(ours(port)) {
        let _ = std::fs::remove_file(file);
    }
}

/// Only programs on this PC, no web pages: a browser names the page it asks for.
fn local(r: &Request) -> bool {
    let host = r.header("Host").unwrap_or("");
    let name = host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(host, |x| x.0);
    let here = ["localhost", "127.0.0.1", "[::1]"].iter().any(|h| name.eq_ignore_ascii_case(h));
    here && r.header("Origin").is_none() && r.header("Sec-Fetch-Site").is_none()
}

fn reply(r: &Request, f: impl FnOnce(&mut Desk) -> Answer) -> Reply {
    if !local(r) {
        return Reply::Status(403, "Forbidden");
    }
    if r.body.len() > MAX_BODY {
        return Reply::Status(413, "Content Too Large");
    }
    match f(&mut desk()) {
        (200, v) => http::json(&v),
        (404, _) => Reply::Status(404, "Not Found"),
        _ => Reply::Status(400, "Bad Request"),
    }
}

fn chroma_http(r: &Request, _: &mut TcpStream) -> Reply {
    reply(r, |d| d.chroma.answer(&r.method, &r.path, &r.body, Instant::now()))
}

fn sense_http(r: &Request, _: &mut TcpStream) -> Reply {
    reply(r, |d| d.sense.answer(&r.method, &r.path, &r.body, Instant::now()))
}

fn feeds_http(r: &Request, _: &mut TcpStream) -> Reply {
    reply(r, |d| d.feeds.answer(&r.method, &r.path, &r.body, Instant::now()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    #[test]
    fn one_lit_key_is_seen() {
        let mut g = [[[0; 3]; COLS]; ROWS];
        g[2][0] = [255, 0, 0];
        g[5][21] = [0, 128, 0];
        let s = strip(&g, [0, 0, 255]);
        assert_eq!((s[0], s[10]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
        assert!((s[COLUMNS - 1][1] - 128.0 / 255.0).abs() < 1e-6 && s[COLUMNS - 1][2] == 0.0);
    }

    #[test]
    fn the_address_file() {
        let dir = std::env::temp_dir().join(format!("weyrd-props-{}", std::process::id()));
        let file = dir.join("a").join("coreProps.json");
        assert!(!announce(&file, 5, false).unwrap());
        assert_eq!(address(&file), Some(ours(5)));
        withdraw(&file, 6); // another's stays
        assert!(file.exists());
        // a running GG keeps its file, a dead one does not
        let gg = TcpListener::bind("127.0.0.1:0").unwrap();
        let theirs = gg.local_addr().unwrap();
        std::fs::write(&file, format!(r#"{{"address":"{theirs}","encryptedAddress":"x"}}"#)).unwrap();
        assert!(!announce(&file, 5, true).unwrap());
        assert_eq!(address(&file), Some(theirs));
        drop(gg);
        assert!(announce(&file, 5, false).unwrap());
        assert_eq!(address(&file), Some(theirs));
        assert!(!announce(&file, 5, true).unwrap());
        assert_eq!(address(&file), Some(ours(5)));
        withdraw(&file, 5);
        assert!(!file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_look_chosen_by_hand_stays() {
        let mut d = Desk { chroma: chroma::Chroma::NEW, sense: gamesense::Sense::NEW, native: native::Native::NEW, feeds: feeds::Feeds::NEW, overruled: Vec::new() };
        let t = Instant::now();
        let s = Duration::from_secs;
        let say = |d: &mut Desk, p: &str, v: serde_json::Value, at| assert_eq!(d.sense.answer("POST", p, v.to_string().as_bytes(), at).0, 200);
        let hit = serde_json::json!({ "game": "G", "event": "E", "data": { "value": 1 } });
        let handler = serde_json::json!({ "device-type": "mouse", "zone": "wheel", "mode": "color", "color": { "red": 255, "green": 0, "blue": 0 } });
        say(&mut d, "/bind_game_event", serde_json::json!({ "game": "G", "event": "E", "handlers": [handler] }), t);
        say(&mut d, "/game_event", hit.clone(), t);
        assert_eq!(d.now(t).unwrap().name, "G");
        // a tool that started later is in front, and gives way when it shows nothing
        let (_, v) = d.chroma.answer("POST", "/razer/chromasdk", br#"{"title":"Tool"}"#, t + s(1));
        let at = format!("/sid={}/chromasdk/mouse", v["sessionid"]);
        d.chroma.answer("PUT", &at, br#"{"effect":"CHROMA_STATIC","param":{"color":255}}"#, t + s(1));
        say(&mut d, "/game_event", hit.clone(), t + s(2));
        assert_eq!(d.now(t + s(2)).unwrap().name, "Tool");
        d.chroma.answer("PUT", &at, br#"{"effect":"CHROMA_NONE"}"#, t + s(2));
        assert_eq!(d.now(t + s(2)).unwrap().name, "G");
        // by hand: a pause of the game does not bring it back, its next start does
        d.overrule(t + s(2));
        assert!(d.now(t + s(2)).is_none());
        say(&mut d, "/stop_game", serde_json::json!({ "game": "G" }), t + s(3));
        assert!(d.now(t + s(3)).is_none());
        say(&mut d, "/game_event", hit.clone(), t + s(4));
        assert!(d.now(t + s(4)).is_none());
        assert!(d.now(t + s(30)).is_none());
        say(&mut d, "/game_event", hit, t + s(31));
        assert_eq!(d.now(t + s(31)).unwrap().name, "G");
    }

    /// Shows what a running game sends, for 50 seconds. The app must not listen meanwhile.
    #[test]
    #[ignore = "needs a game that sends its lights"]
    fn real_game() {
        let from = Instant::now();
        let (mut last, mut frames) = (None, 0);
        while from.elapsed() < Duration::from_secs(50) {
            want(true);
            let l = now(Instant::now());
            if l != last {
                frames += 1;
                if frames % 40 == 1 {
                    let hex = |c: &[f32; 3]| c.iter().map(|v| format!("{:02x}", (v * 255.0) as u8)).collect::<String>();
                    println!("{:5.1} s {:?}", from.elapsed().as_secs_f32(), l.as_ref().map(|l| (l.name.as_str(), l.strip.iter().step_by(5).map(hex).collect::<Vec<_>>())));
                }
                last = l;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        for (k, g) in desk().sense.known() {
            println!("{k}: {g}");
        }
        want(false);
        println!("{frames} pictures");
        assert!(frames > 0);
    }

    fn ask(at: SocketAddr, head: &str, body: &str) -> String {
        let mut s = TcpStream::connect(at).unwrap();
        write!(s, "POST /game_event HTTP/1.1\r\n{head}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        s.shutdown(std::net::Shutdown::Write).unwrap();
        let mut out = String::new();
        // Windows now and then ends a finished connection with a reset: the answer has to be whole by then
        if let Err(e) = s.read_to_string(&mut out) {
            assert!(e.kind() == std::io::ErrorKind::ConnectionReset && (out.ends_with('}') || out.ends_with("Forbidden")), "{e}: {out}");
        }
        out
    }

    /// Over real sockets: a game is heard, a web page is not, and afterwards nobody listens.
    #[test]
    fn listens_and_stops() {
        let mut s = Servers { stop: Arc::default(), at: Vec::new(), chroma: true, feeds: true, sense: None, dead: false, check: Instant::now(), native: None };
        let at = s.listen(ours(0), sense_http).unwrap();
        let body = r#"{"game":"SOCKET","event":"X","data":{"value":1}}"#;
        assert!(ask(at, "Host: 127.0.0.1:1\r\n", body).starts_with("HTTP/1.1 200"));
        for bad in ["Host: evil.example\r\n", "Host: localhost\r\nOrigin: https://evil.example\r\n", ""] {
            assert!(ask(at, bad, body).starts_with("HTTP/1.1 403"), "{bad}");
        }
        // as .NET sends it
        let mut c = TcpStream::connect(at).unwrap();
        let (x, y) = body.split_at(9);
        write!(c, "POST /game_event HTTP/1.1\r\nHost: localhost\r\nExpect: 100-continue\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{x}\r\n{:X};a=b\r\n{y}\r\n0\r\n\r\n", x.len(), y.len()).unwrap();
        let mut got = [0; 512];
        let mut out = String::new();
        while !out.contains("200 OK") {
            let n = c.read(&mut got).unwrap();
            assert!(n > 0, "{out}");
            out += std::str::from_utf8(&got[..n]).unwrap();
        }
        assert!(out.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200"), "{out}");
        s.close();
        // the open connection ends with it
        write!(c, "POST /game_event HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
        while c.read(&mut got).is_ok_and(|n| n > 0) {}
        std::thread::sleep(Duration::from_millis(300));
        assert!(TcpStream::connect_timeout(&at, Duration::from_millis(500)).is_err());
    }

    /// The real port and a real request, with tools/feed_client.py as the game. Needs Python, and no other
    /// WeyrdRGB listening there.
    #[test]
    #[ignore]
    fn a_stand_in_game_is_heard() {
        let mut s = Servers { stop: Arc::default(), at: Vec::new(), chroma: false, feeds: false, sense: None, dead: false, check: Instant::now(), native: None };
        s.listen(ours(feeds::PORT), feeds_http).expect("the port is taken");
        for (game, least) in [("cs2", 5), ("dota2", 3)] {
            let client = concat!(env!("CARGO_MANIFEST_DIR"), "/../tools/feed_client.py");
            let mut c = std::process::Command::new("python").args(["-X", "utf8", client, game, "0.6"]).spawn().unwrap();
            let key = format!("feed:{game}");
            let mut seen: Vec<[u8; 3]> = Vec::new();
            let ok = loop {
                if let Some(end) = c.try_wait().unwrap() {
                    break end.success();
                }
                let picture = desk().feeds.picture(&key, Instant::now());
                if let Some(l) = picture {
                    let first = l.strip[0].map(|v| (v * 255.0) as u8);
                    if seen.last() != Some(&first) {
                        seen.push(first);
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            println!("{game}: {seen:?}");
            assert!(ok && seen.len() >= least, "{game}");
            // the last step is the menu: the usual look again
            assert!(desk().feeds.picture(&key, Instant::now()).is_none());
        }
        s.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect_timeout(&ours(feeds::PORT), SOON);
    }
}
