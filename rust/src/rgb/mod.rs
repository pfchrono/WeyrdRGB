//! Lighting: one thread owns the hardware connection and draws the chosen looks on every device found.

pub mod conflicts;
mod display;
mod effects;
pub mod game;
mod helper;
mod known;
mod lights;
mod live;
mod openrgb;
pub mod service;
mod screen;
mod sound;
mod usb;
mod worker;

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, MutexGuard, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

pub use effects::Look;
use effects::{Around, EFFECTS, frame, parse_color, period};

use crate::{config, logf, server};

pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub name: String,
    pub min: u32,
    pub max: u32,
    pub leds: u32,
}

impl Zone {
    /// An addressable header: the hardware cannot tell how many LEDs hang on it.
    pub fn resizable(&self) -> bool {
        self.max > self.min
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// the number the backend knows it by
    pub id: u32,
    /// OpenRGB's device type
    pub kind: u32,
    pub name: String,
    /// where it is connected: the path of its HID interface, or OpenRGB's words for it
    pub at: String,
    pub leds: usize,
    pub zones: Vec<Zone>,
    /// the column of each LED on a keyboard, so that effects run across it and not key by key; empty — a line
    pub cols: Vec<u8>,
}

pub enum Poll {
    Idle,
    /// the device list is another one now
    Changed,
    Closed,
}

/// Rounds of an effect before it starts over: those with random parts differ from round to round.
const ROUNDS: f64 = 4096.0;

/// Access to the lights: our own drivers (usb) and OpenRGB, joined in lights.rs.
trait Backend {
    fn devices(&mut self) -> Result<Vec<Device>, String>;
    /// Switches a device from its own effects to colours set by software.
    fn take_control(&mut self, id: u32) -> Result<(), String>;
    /// Gives a device its own effects back where it needs to be told.
    fn release(&mut self, _id: u32) -> Result<(), String> {
        Ok(())
    }
    fn resize_zone(&mut self, id: u32, zone: u32, leds: u32) -> Result<(), String>;
    fn write(&mut self, id: u32, colors: &[Rgb]) -> Result<(), String>;
    fn poll(&mut self) -> Poll;
    /// Why OpenRGB cannot be used; Ok while it answers.
    fn openrgb(&self) -> Result<(), String> {
        Ok(())
    }
}

// ---------- settings ----------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RgbCfg {
    /// off — the lights are left alone
    pub on: bool,
    /// every device shows `all`; otherwise each its own look
    pub sync: bool,
    pub all: Look,
    /// device key → its own look
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dev: BTreeMap<String, Look>,
    /// 0..100
    pub brightness: i32,
    /// "device key/zone number" → LEDs on an addressable header
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub zones: BTreeMap<String, u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<RgbProfile>,
    /// looks that come with games (game.rs)
    pub games: game::Games,
    /// dark while Windows has the screens off
    pub sleep: bool,
}

impl Default for RgbCfg {
    fn default() -> Self {
        RgbCfg { on: false, sync: true, all: Look::default(), dev: BTreeMap::new(), brightness: 100, zones: BTreeMap::new(), profiles: Vec::new(), games: game::Games::default(), sleep: true }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RgbProfile {
    pub name: String,
    pub sync: bool,
    pub all: Look,
    pub dev: BTreeMap<String, Look>,
    pub brightness: i32,
    /// the game it was for up to 0.12.0 (moved to `games` by game.rs)
    #[serde(skip_serializing_if = "String::is_empty")]
    pub app: String,
}

impl RgbCfg {
    fn look(&self, key: &str) -> &Look {
        if self.sync { &self.all } else { self.dev.get(key).unwrap_or(&self.all) }
    }
}

const MAX_PROFILES: usize = 30;

/// Settings from a file (it may be edited by hand or come from someone else): only values the window
/// could have set, as it puts the colours into its page.
pub fn sanitize(c: &mut RgbCfg) {
    let fix = |l: &mut Look| {
        let d = Look::default();
        if !EFFECTS.contains(&l.fx.as_str()) {
            l.fx = d.fx;
        }
        if parse_color(&l.c1).is_none() {
            l.c1 = d.c1;
        }
        if parse_color(&l.c2).is_none() {
            l.c2 = d.c2;
        }
        l.speed = l.speed.clamp(1, 100);
    };
    fix(&mut c.all);
    c.dev.values_mut().for_each(fix);
    c.brightness = c.brightness.clamp(0, 100);
    c.profiles.truncate(MAX_PROFILES);
    for p in &mut c.profiles {
        fix(&mut p.all);
        p.dev.values_mut().for_each(fix);
        p.brightness = p.brightness.clamp(0, 100);
    }
    game::tidy(c);
}

/// A change from the window (/api/rgb); every value is checked before it is stored.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Patch {
    on: Option<bool>,
    sync: Option<bool>,
    brightness: Option<i32>,
    sleep: Option<bool>,
    /// the device the look below is for ("" — all)
    dev: String,
    fx: Option<String>,
    c1: Option<String>,
    c2: Option<String>,
    speed: Option<i32>,
    zone: Option<ZonePatch>,
    /// "save" | "load" | "delete" the profile `name`
    profile: String,
    name: String,
    game: Option<game::GamePatch>,
    /// known games get their ready-made looks
    known: Option<bool>,
    /// games may set the lights themselves
    live: Option<bool>,
    /// the look for any other game
    other: Option<String>,
    /// "stop" | "start"
    aura: String,
    /// "install" the driver for memory lights
    memory: String,
    /// "install" what brings Razer's library for games
    library: String,
    /// "stop" | "start" Razer's Chroma services
    razer: String,
    /// a game of live/feeds.rs, and whether it is to speak to us
    feed: String,
    feed_on: bool,
    /// "install" (or replace) | "remove" our light service
    service: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ZonePatch {
    dev: String,
    i: u32,
    leds: u32,
}

impl Patch {
    fn changes_look(&self) -> bool {
        self.fx.is_some() || self.c1.is_some() || self.c2.is_some() || self.speed.is_some()
    }
}

pub fn patch(p: Patch) {
    if p.memory == "install" && std::mem::replace(&mut shared().memory, "busy") != "busy" {
        std::thread::spawn(|| {
            let ok = conflicts::install_memory_driver();
            shared().memory = if ok { "" } else { "failed" };
            server::notify_subs();
        });
    }
    if p.library == "install" && std::mem::replace(&mut shared().library, "busy") != "busy" {
        std::thread::spawn(|| {
            let r = live::library::install();
            shared().library = match r {
                Ok(()) => "",
                Err(live::library::Failed::Download) => "unreachable",
                Err(live::library::Failed::Install) => "failed",
            };
            refresh_aura();
            server::notify_subs();
        });
    }
    if !p.feed.is_empty() {
        let (feed, on) = (p.feed.clone(), p.feed_on);
        std::thread::spawn(move || {
            live::feeds::connect(&feed, on);
            server::notify_subs();
        });
    }
    if matches!(p.razer.as_str(), "stop" | "start") && std::mem::replace(&mut shared().razer, "busy") != "busy" {
        let run = p.razer == "start";
        std::thread::spawn(move || {
            let ok = conflicts::set_razer(run);
            shared().razer = if ok || run { "" } else { "failed" };
            refresh_aura();
            server::notify_subs();
        });
    }
    if (p.service == "remove" || p.service == "install" && service::setup::installed()) && std::mem::replace(&mut shared().service, "busy") != "busy" {
        let install = p.service == "install";
        std::thread::spawn(move || {
            let ok = conflicts::set_light_service(install);
            if ok {
                helper::OTHER_REV.store(false, Ordering::Relaxed); // the new one says which it is
            }
            shared().service = if install && !ok { "failed" } else { "" };
            refresh_aura();
            server::notify_subs();
        });
    }
    if matches!(p.aura.as_str(), "stop" | "start") {
        let run = p.aura == "start";
        std::thread::spawn(move || {
            conflicts::set_aura(run);
            RESTART.store(true, Ordering::Release); // the chip has to be taken over again
            refresh_aura();
        });
    }
    if !p.dev.is_empty() && !shared().devs.iter().any(|(k, _)| *k == p.dev) {
        return; // unplugged meanwhile
    }
    let by_hand = p.changes_look() || p.sync.is_some() || p.brightness.is_some() || p.profile == "load";
    let max = p.zone.as_ref().and_then(|z| zone_max(&z.dev, z.i));
    let (game, games) = (p.game.as_ref().filter(|g| !g.remove).map(|g| game::key(&g.app)), p.known.is_some() || p.other.is_some() || p.live.is_some());
    config::set_later(|c| apply(&mut c.rgb, p, max));
    if by_hand {
        shared().playing.overrule(); // after the change, or the look from before it flashes up
        live::overrule();
    }
    if let Some(g) = game {
        shared().playing.chosen(&g);
    }
    if games {
        shared().playing.all_chosen();
        live::chosen();
    }
    server::notify_subs();
}

/// `zone_max`: the most LEDs the zone of the patch takes (None — there is no such zone).
fn apply(c: &mut RgbCfg, p: Patch, zone_max: Option<u32>) {
    let look_changed = p.changes_look();
    if let Some(v) = p.sync {
        c.sync = v;
    }
    if let Some(v) = p.sleep {
        c.sleep = v;
    }
    if let Some(v) = p.brightness {
        c.brightness = v.clamp(0, 100);
    }
    if look_changed {
        let base = c.all.clone();
        let l = if p.dev.is_empty() { &mut c.all } else { c.dev.entry(p.dev).or_insert(base) };
        if let Some(v) = p.fx.filter(|v| EFFECTS.contains(&v.as_str())) {
            l.fx = v;
        }
        if let Some(v) = p.c1.filter(|v| parse_color(v).is_some()) {
            l.c1 = v;
        }
        if let Some(v) = p.c2.filter(|v| parse_color(v).is_some()) {
            l.c2 = v;
        }
        if let Some(v) = p.speed {
            l.speed = v.clamp(1, 100);
        }
        c.on = true; // choosing a look means wanting to see it
    }
    if let (Some(z), Some(max)) = (p.zone, zone_max) {
        c.zones.insert(format!("{}/{}", z.dev, z.i), z.leds.min(max));
    }
    let name: String = p.name.trim().chars().take(40).collect();
    match p.profile.as_str() {
        "save" if !name.is_empty() => {
            let n = RgbProfile { name, app: String::new(), sync: c.sync, all: c.all.clone(), dev: c.dev.clone(), brightness: c.brightness };
            match c.profiles.iter().position(|x| x.name == n.name) {
                Some(i) => c.profiles[i] = n,
                None if c.profiles.len() < MAX_PROFILES => c.profiles.push(n),
                None => {}
            }
        }
        "load" => {
            if let Some(x) = c.profiles.iter().find(|x| x.name == name).cloned() {
                (c.on, c.sync, c.all, c.dev, c.brightness) = (true, x.sync, x.all, x.dev, x.brightness);
            }
        }
        "delete" => {
            c.profiles.retain(|x| x.name != name);
            game::tidy(c);
        }
        _ => {}
    }
    if let Some(v) = p.known {
        c.games.known = v;
    }
    if let Some(v) = p.live {
        c.games.live = v;
    }
    if let Some(v) = p.other {
        game::set_other(c, v);
    }
    if let Some(g) = p.game {
        game::set(c, g);
    }
    if let Some(v) = p.on {
        c.on = v;
    }
}

// ---------- state for the window ----------

#[derive(Default)]
struct Shared {
    /// OpenRGB answers
    connected: bool,
    err: String,
    aura: &'static str,
    /// the driver for memory lights: "" fine, "missing", "busy" installing, "failed"
    memory: &'static str,
    /// fetching Razer's library: "", "busy", "unreachable", "failed" (the installer did not finish)
    library: &'static str,
    /// Razer's Chroma services: "" not installed, "running", "stopped", "busy", "failed" (not stopped)
    razer: &'static str,
    /// our light service: "" not known yet, "on", "missing", "stopped", "old", "busy" with it, "failed" to
    /// install
    service: &'static str,
    devs: Vec<(String, Device)>,
    playing: game::Playing,
    /// the game that sets the lights now
    live: Option<String>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { connected: false, err: String::new(), aura: "", memory: "", library: "", razer: "", service: "", devs: Vec::new(), playing: game::Playing::NONE, live: None });
/// take the devices over again
static RESTART: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
/// the lights' thread has let everything go
static DONE: AtomicBool = AtomicBool::new(false);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|p| p.into_inner())
}

fn zone_max(key: &str, i: u32) -> Option<u32> {
    let s = shared();
    let (_, d) = s.devs.iter().find(|(k, _)| k == key)?;
    d.zones.get(i as usize).filter(|z| z.resizable()).map(|z| z.max)
}

#[derive(Serialize)]
pub struct StateJson {
    on: bool,
    sync: bool,
    brightness: i32,
    sleep: bool,
    all: Look,
    connected: bool,
    err: String,
    aura: &'static str,
    memory: &'static str,
    library: &'static str,
    razer: &'static str,
    service: &'static str,
    /// the light service can be installed from this copy of the app
    installed: bool,
    /// their names
    profiles: Vec<String>,
    games: game::Games,
    /// the look that is on now because of a running game
    playing: String,
    /// the game that sets the lights itself now
    live: String,
    /// another program listens for Chroma games
    chroma_taken: bool,
    /// what keeps games with Razer's own library from being heard
    native_missing: &'static str,
    /// games that can tell how the player is doing
    feeds: Vec<live::feeds::Found>,
    feeds_taken: bool,
    devs: Vec<DevJson>,
}

#[derive(Serialize)]
struct DevJson {
    key: String,
    name: String,
    kind: u32,
    leds: usize,
    /// driven by us, not through OpenRGB
    own: bool,
    /// its lights were seen working
    seen: bool,
    look: Look,
    zones: Vec<ZoneJson>,
}

#[derive(Serialize)]
struct ZoneJson {
    i: usize,
    name: String,
    leds: u32,
    max: u32,
}

/// The devices somebody saw working. All others follow what is known of their protocol; the page says so and
/// asks for a report. A new line here follows such a report.
const SEEN: [&str; 6] = ["Sony DualSense", "SteelSeries Apex 3", "Razer Nommo Chroma", "ASUS PRIME X570-PRO", "Corsair Vengeance RGB Pro DDR4", "Seagate Device"];

fn seen(name: &str) -> bool {
    SEEN.contains(&name)
}

pub fn state(c: &RgbCfg) -> StateJson {
    let s = shared();
    let zones = |key: &str, d: &Device| {
        let of = |(i, z): (usize, &Zone)| ZoneJson { i, name: z.name.clone(), leds: c.zones.get(&format!("{key}/{i}")).copied().unwrap_or(z.leds), max: z.max };
        d.zones.iter().enumerate().filter(|(_, z)| z.resizable()).map(of).collect()
    };
    StateJson {
        on: c.on,
        sync: c.sync,
        brightness: c.brightness,
        sleep: c.sleep,
        all: c.all.clone(),
        connected: s.connected,
        err: s.err.clone(),
        aura: s.aura,
        memory: s.memory,
        library: s.library,
        razer: s.razer,
        service: s.service,
        installed: service::setup::installed(),
        profiles: c.profiles.iter().map(|p| p.name.clone()).collect(),
        games: c.games.clone(),
        playing: game::playing(c, s.playing.game()),
        live: s.live.clone().unwrap_or_default(),
        chroma_taken: live::chroma_taken(),
        native_missing: if c.games.live { live::native_missing() } else { "" },
        feeds: live::feeds::found(),
        feeds_taken: live::feeds_taken(),
        devs: s.devs.iter().map(|(k, d)| DevJson { key: k.clone(), name: d.name.clone(), kind: d.kind, leds: d.leds, own: lights::own(d.id), seen: seen(&d.name), look: c.look(k).clone(), zones: zones(k, d) }).collect(),
    }
}

/// What is known about the memory driver after a look at it.
fn memory_now(was: &'static str, installed: bool) -> &'static str {
    match (was, installed) {
        ("busy", _) | ("failed", false) => was,
        (_, true) => "",
        (_, false) => "missing",
    }
}

/// The same about Razer's Chroma services; `state` as `conflicts::razer` gives it.
fn razer_now(was: &'static str, state: &'static str) -> &'static str {
    match (was, state) {
        ("busy", _) | ("failed", "running") => was,
        _ => state,
    }
}

/// The same about our light service; `state` as `conflicts::light_service_state` gives it.
fn service_now(was: &'static str, state: &str, other_rev: bool) -> &'static str {
    match (was, state, other_rev) {
        ("busy", ..) => was,
        (_, "running", false) => "on",
        ("failed", ..) => was,
        (_, "running", true) => "old",
        (_, "", _) => "missing",
        _ => "stopped",
    }
}

pub use helper::sensors as board_sensors;

fn refresh_aura() {
    let (now, driver, ours, theirs) = (conflicts::aura(), conflicts::memory_driver(), conflicts::light_service_state(), conflicts::razer());
    let changed = {
        let mut s = shared();
        let memory = memory_now(s.memory, driver);
        let service = service_now(s.service, ours, helper::OTHER_REV.load(Ordering::Relaxed));
        let razer = razer_now(s.razer, theirs);
        let changed = (s.aura, s.memory, s.service, s.razer) != (now, memory, service, razer);
        (s.aura, s.memory, s.service, s.razer) = (now, memory, service, razer);
        changed
    };
    if changed {
        server::notify_subs();
    }
}

// ---------- the lighting thread ----------

/// Devices of the same model get "#2", "#3"... in the order they are found.
fn keyed(devs: Vec<Device>) -> Vec<(String, Device)> {
    let mut seen: HashMap<String, u32> = HashMap::new();
    devs.into_iter()
        .map(|d| {
            let n = seen.entry(d.name.clone()).or_default();
            *n += 1;
            (if *n == 1 { d.name.clone() } else { format!("{} #{n}", d.name) }, d)
        })
        .collect()
}

/// Memory sits on the slow SMBus (shared with the sensors) and a drive's lights go through its disk
/// commands: fewer frames for them.
fn frame_time(kind: u32) -> Duration {
    const DRAM: u32 = 1;
    const STORAGE: u32 = 14;
    Duration::from_millis(if matches!(kind, DRAM | STORAGE) { 100 } else { 40 })
}

/// A still look is written again this often: another program or the device itself may have changed it.
const RESEND: Duration = Duration::from_secs(10);

struct Track {
    shown: Vec<Rgb>,
    /// when `shown` was written
    sent: Instant,
    at: Instant,
    phase: f64,
}

struct Session {
    b: Box<dyn Backend>,
    devs: Vec<(String, Device)>,
    /// by device key
    tracks: HashMap<String, Track>,
    controlled: bool,
}

impl Session {
    fn open(b: Box<dyn Backend>, c: &RgbCfg) -> Result<Session, String> {
        let mut s = Session { b, devs: Vec::new(), tracks: HashMap::new(), controlled: false };
        s.scan(c)?;
        Ok(s)
    }

    fn scan(&mut self, c: &RgbCfg) -> Result<(), String> {
        let mut devs = keyed(self.b.devices()?);
        if self.fit_zones(&devs, c)? {
            devs = keyed(self.b.devices()?);
        }
        self.devs = devs;
        self.tracks.clear();
        self.controlled = false;
        Ok(())
    }

    /// Gives the addressable headers the LED numbers from the settings; true when one changed.
    fn fit_zones(&mut self, devs: &[(String, Device)], c: &RgbCfg) -> Result<bool, String> {
        let mut any = false;
        if !c.on {
            return Ok(any);
        }
        for (k, d) in devs {
            for (i, z) in d.zones.iter().enumerate().filter(|(_, z)| z.resizable()) {
                if let Some(n) = c.zones.get(&format!("{k}/{i}")).map(|n| (*n).clamp(z.min, z.max)).filter(|n| *n != z.leds) {
                    self.b.resize_zone(d.id, i as u32, n)?;
                    any = true;
                }
            }
        }
        Ok(any)
    }

    /// Draws what is due at `now`.
    fn draw(&mut self, c: &RgbCfg, now: Instant, live: &screen::Screen) -> Result<(), String> {
        if !c.on {
            if std::mem::take(&mut self.controlled) {
                for (_, d) in &self.devs {
                    self.b.release(d.id)?;
                }
            }
            return Ok(());
        }
        if !self.controlled {
            for (_, d) in &self.devs {
                self.b.take_control(d.id)?;
            }
            self.tracks.clear();
            self.controlled = true;
        }
        let around = Around { sound: sound::now(), screen: screen::now(), live: *live };
        for (k, d) in &self.devs {
            let look = c.look(k);
            let t = self.tracks.entry(k.clone()).or_insert_with(|| Track { shown: Vec::new(), sent: now, at: now, phase: 0.0 });
            let past = now.duration_since(t.at);
            if !t.shown.is_empty() && past < frame_time(d.kind) {
                continue;
            }
            t.at = now;
            t.phase = if look.animated() { (t.phase + past.as_secs_f64() / period(look.speed)) % ROUNDS } else { 0.0 };
            let f = across(look, d, t.phase, c.brightness, &around);
            if f != t.shown || now.duration_since(t.sent) >= RESEND {
                self.b.write(d.id, &f)?;
                (t.shown, t.sent) = (f, now);
            }
        }
        Ok(())
    }
}

/// The colours of a device: by column where it has them, along the line otherwise.
fn across(look: &Look, d: &Device, phase: f64, brightness: i32, around: &Around) -> Vec<Rgb> {
    // with these every LED goes its own way
    if d.cols.is_empty() || matches!(look.fx.as_str(), "twinkle" | "fire") {
        return frame(look, d.leds, phase, brightness, around);
    }
    let wide = d.cols.iter().max().map_or(0, |c| usize::from(*c) + 1);
    let line = frame(look, wide, phase, brightness, around);
    d.cols.iter().map(|c| line[usize::from(*c)]).collect()
}

fn show(s: &Session) {
    let link = s.b.openrgb();
    set_link(link.is_ok(), link.err().as_deref().unwrap_or(""), s.devs.clone());
}

fn set_link(connected: bool, err: &str, devs: Vec<(String, Device)>) {
    let changed = {
        let mut s = shared();
        let changed = s.connected != connected || s.err != err || s.devs != devs;
        (s.connected, s.err, s.devs) = (connected, err.to_string(), devs);
        changed
    };
    if changed {
        let s = shared();
        let theirs: Vec<&str> = s.devs.iter().filter(|(_, d)| !lights::own(d.id)).map(|(k, _)| k.as_str()).collect();
        logf!("rgb: {} devices, OpenRGB: {}, through it: {}", s.devs.len(), if connected { "connected" } else { err }, if theirs.is_empty() { "none".into() } else { theirs.join(", ") });
        drop(s);
        server::notify_subs();
    }
}

pub fn start() {
    std::thread::Builder::new()
        .name("rgb".into())
        .spawn(|| {
            display::watch();
            // a panic in a pass drops the connection and starts over
            while !STOP.load(Ordering::Acquire) {
                crate::util::safely("rgb", run);
                if !STOP.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            DONE.store(true, Ordering::Release);
        })
        .ok();
}

/// The lights keep the last colours after the app quits, but for devices that want to be let go: they get a moment.
pub fn shutdown() {
    STOP.store(true, Ordering::Release);
    let end = Instant::now() + Duration::from_millis(400);
    while !DONE.load(Ordering::Acquire) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn run() {
    let mut session: Option<Session> = None;
    let mut retry = Instant::now();
    let mut check = Instant::now();
    let mut seen = u64::MAX;
    let mut c = RgbCfg::default();
    // the look of a running game covers the chosen one
    let mut playing: Option<game::Game> = None;
    let mut look_at = Instant::now();
    let mut dark = false;
    // a game that sets the lights itself covers them all
    let mut sender: Option<String> = None;
    let mut strip = screen::Screen::default();
    let mut last = Instant::now();
    let mut woke = None;
    while !STOP.load(Ordering::Acquire) {
        let now = Instant::now();
        // the PC slept: once the devices are back, take them over again
        if now.duration_since(last) > Duration::from_secs(20) {
            woke = Some(now + Duration::from_secs(5));
        }
        if woke.is_some_and(|t| now >= t) {
            woke = None;
            RESTART.store(true, Ordering::Release);
        }
        if now >= check {
            check = now + Duration::from_secs(5);
            refresh_aura();
        }
        if now >= look_at {
            look_at = now + Duration::from_secs(1);
            let c = config::with(|c| c.rgb.clone());
            shared().playing.look(&c);
        }
        let game = shared().playing.game().cloned();
        live::want(config::with(|c| c.rgb.on && c.rgb.games.live));
        let live = live::now(now);
        strip = live.as_ref().map_or(strip, |l| l.strip);
        let live = live.map(|l| l.name);
        let g = config::generation();
        let mut rescan = false;
        let off = display::off();
        if g != seen || game != playing || off != dark || live != sender {
            dark = off;
            if live != sender {
                logf!("rgb: {}", live.as_ref().map_or("no game sets the lights any more".into(), |n| format!("“{n}” sets the lights")));
                shared().live = live.clone();
                sender = live;
                server::notify_subs();
            }
            if game != playing {
                logf!("rgb: {}", game.as_ref().map_or("the look from before the game".into(), |g| format!("the look for {}", g.exe)));
                playing = game;
                server::notify_subs();
            }
            seen = g;
            let mut n = config::with(|c| game::covered(&c.rgb, playing.as_ref()));
            if sender.is_some() {
                (n.sync, n.all.fx, n.brightness) = (true, "live".into(), config::with(|c| c.rgb.brightness));
            }
            if dark && n.sleep {
                (n.sync, n.all.fx) = (true, "off".into());
            }
            rescan = n.zones != c.zones || n.on && !c.on; // off, the headers are left alone too
            c = n;
        }
        if session.is_none() && now >= retry {
            retry = now + Duration::from_secs(5);
            match Session::open(Box::new(lights::Lights::new()), &c) {
                Ok(s) => {
                    show(&s);
                    session = Some(s);
                }
                Err(e) => set_link(false, &e, Vec::new()),
            }
        }
        if let Some(s) = session.as_mut() {
            if let Err(e) = pass(s, &c, rescan, &strip) {
                set_link(false, &e, Vec::new());
                session = None;
            }
        }
        // a slow device is no sleep of the PC
        last = Instant::now();
        let chosen = |f: fn(&Look) -> bool| session.as_ref().is_some_and(|s| c.on && s.devs.iter().any(|(k, _)| f(c.look(k))));
        sound::want(chosen(Look::hears));
        screen::want(chosen(Look::sees));
        // nothing moves: a few looks a second at the settings are enough
        let moving = chosen(Look::animated);
        std::thread::sleep(Duration::from_millis(if moving { 20 } else { 60 }));
    }
    live::want(false);
}

fn pass(s: &mut Session, c: &RgbCfg, rescan: bool, live: &screen::Screen) -> Result<(), String> {
    let changed = match s.b.poll() {
        Poll::Closed => return Err("the connection was closed".into()),
        Poll::Changed => true,
        Poll::Idle => false,
    };
    if changed || rescan {
        s.scan(c)?;
        show(s);
    }
    if RESTART.swap(false, Ordering::AcqRel) {
        s.controlled = false;
    }
    s.draw(c, Instant::now(), live)
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;

    #[derive(Default)]
    struct Log {
        devs: Vec<Device>,
        taken: Vec<u32>,
        released: Vec<u32>,
        writes: Vec<(u32, Vec<Rgb>)>,
    }

    /// The names the light service gives them, or the page would go on asking about them.
    #[test]
    fn the_light_services_devices_were_seen() {
        for (name, source) in [("Corsair Vengeance RGB Pro DDR4", include_str!("service/memory.rs")), ("Seagate Device", include_str!("service/drives.rs"))] {
            assert!(seen(name) && source.contains(&format!("\"{name}\"")), "{name}");
        }
        assert!(!seen("Corsair Vengeance RGB Pro SL DDR4"));
    }

    struct Fake(Rc<RefCell<Log>>);

    impl Backend for Fake {
        fn devices(&mut self) -> Result<Vec<Device>, String> {
            Ok(self.0.borrow().devs.clone())
        }
        fn take_control(&mut self, id: u32) -> Result<(), String> {
            self.0.borrow_mut().taken.push(id);
            Ok(())
        }
        fn release(&mut self, id: u32) -> Result<(), String> {
            self.0.borrow_mut().released.push(id);
            Ok(())
        }
        fn resize_zone(&mut self, id: u32, zone: u32, leds: u32) -> Result<(), String> {
            let mut l = self.0.borrow_mut();
            let d = &mut l.devs[id as usize];
            d.zones[zone as usize].leds = leds;
            d.leds = d.zones.iter().map(|z| z.leds as usize).sum();
            Ok(())
        }
        fn write(&mut self, id: u32, colors: &[Rgb]) -> Result<(), String> {
            self.0.borrow_mut().writes.push((id, colors.to_vec()));
            Ok(())
        }
        fn poll(&mut self) -> Poll {
            Poll::Idle
        }
    }

    fn setup() -> Rc<RefCell<Log>> {
        let dev = |id, name: &str, max| Device { id, kind: 0, name: name.into(), at: String::new(), leds: 2, zones: vec![Zone { name: "z".into(), min: 2, max, leds: 2 }], cols: Vec::new() };
        Rc::new(RefCell::new(Log { devs: vec![dev(0, "RAM", 2), dev(1, "RAM", 2), dev(2, "Board", 100)], ..Default::default() }))
    }

    fn red() -> Patch {
        Patch { c1: Some("#FF0000".into()), ..Default::default() }
    }

    #[test]
    fn same_models_get_their_own_keys() {
        let k: Vec<String> = keyed(setup().borrow().devs.clone()).into_iter().map(|(k, _)| k).collect();
        assert_eq!(k, ["RAM", "RAM #2", "Board"]);
    }

    #[test]
    fn a_game_s_own_lights_cover_the_look() {
        let l = setup();
        let mut c = RgbCfg { on: true, brightness: 50, ..Default::default() };
        c.all.fx = "live".into();
        Session::open(Box::new(Fake(l.clone())), &c).unwrap().draw(&c, Instant::now(), &[[1.0, 0.0, 0.0]; screen::COLUMNS]).unwrap();
        assert!(l.borrow().writes.iter().all(|w| w.1 == [[128, 0, 0]; 2]) && l.borrow().writes.len() == 3);
        // it cannot be chosen, only covered with
        sanitize(&mut c);
        assert_eq!(c.all.fx, "static");
    }

    #[test]
    fn off_leaves_the_lights_alone() {
        let l = setup();
        let c = RgbCfg::default();
        Session::open(Box::new(Fake(l.clone())), &c).unwrap().draw(&c, Instant::now(), &Default::default()).unwrap();
        assert!(l.borrow().taken.is_empty() && l.borrow().writes.is_empty());
    }

    #[test]
    fn turned_off_every_device_is_released_once() {
        let l = setup();
        let mut c = RgbCfg::default();
        apply(&mut c, red(), None);
        let mut s = Session::open(Box::new(Fake(l.clone())), &c).unwrap();
        s.draw(&c, Instant::now(), &Default::default()).unwrap();
        assert!(l.borrow().released.is_empty());
        c.on = false;
        s.draw(&c, Instant::now(), &Default::default()).unwrap();
        s.draw(&c, Instant::now(), &Default::default()).unwrap();
        assert_eq!(l.borrow().released, [0, 1, 2]);
    }

    #[test]
    fn effects_run_across_a_keyboard() {
        let look = |fx: &str| Look { fx: fx.into(), ..Default::default() };
        let mut d = setup().borrow().devs[0].clone();
        (d.leds, d.cols) = (6, vec![0, 1, 2, 0, 1, 2]);
        let f = across(&look("rainbow"), &d, 0.3, 100, &Around::default());
        assert_eq!(f[..3], f[3..]);
        assert_eq!(f[..3], frame(&look("rainbow"), 3, 0.3, 100, &Around::default()));
        let own = across(&look("fire"), &d, 0.3, 100, &Around::default());
        assert_eq!(own, frame(&look("fire"), 6, 0.3, 100, &Around::default()));
    }

    #[test]
    fn a_still_look_is_written_once() {
        let l = setup();
        let mut c = RgbCfg::default();
        apply(&mut c, red(), None);
        let mut s = Session::open(Box::new(Fake(l.clone())), &c).unwrap();
        let t = Instant::now();
        for i in 0..5 {
            s.draw(&c, t + Duration::from_millis(200 * i), &Default::default()).unwrap();
        }
        assert_eq!(l.borrow().taken, [0, 1, 2]);
        assert_eq!(l.borrow().writes.len(), 3);
        assert_eq!(l.borrow().writes[0].1, [[255, 0, 0]; 2]);
        s.controlled = false; // taken over again (Aura stopped): everything is written anew
        s.draw(&c, t + Duration::from_secs(2), &Default::default()).unwrap();
        assert_eq!(l.borrow().writes.len(), 6);
    }

    #[test]
    fn header_size_comes_from_the_settings() {
        let l = setup();
        let mut c = RgbCfg::default();
        c.zones.insert("Board/0".into(), 16);
        c.on = true;
        c.zones.insert("RAM/0".into(), 50); // fixed: not touched
        let s = Session::open(Box::new(Fake(l.clone())), &c).unwrap();
        assert_eq!(s.devs.iter().map(|(_, d)| d.leds).collect::<Vec<_>>(), [2, 2, 16]);
    }

    #[test]
    fn own_looks_only_without_sync() {
        let mut c = RgbCfg::default();
        apply(&mut c, Patch { dev: "RAM".into(), ..red() }, None);
        assert_eq!(c.look("RAM"), &c.all);
        apply(&mut c, Patch { sync: Some(false), ..Default::default() }, None);
        assert_eq!(c.look("RAM").c1, "#FF0000");
        assert_eq!(c.look("Board"), &c.all);
    }

    #[test]
    fn bad_values_are_refused() {
        let mut c = RgbCfg::default();
        let all = c.all.clone();
        apply(&mut c, Patch { fx: Some("strobe".into()), c1: Some("red".into()), brightness: Some(900), zone: Some(ZonePatch { dev: "x".into(), i: 0, leds: 5 }), ..Default::default() }, None);
        assert_eq!((c.all.clone(), c.brightness, c.zones.len()), (all, 100, 0));
        apply(&mut c, Patch { zone: Some(ZonePatch { dev: "x".into(), i: 0, leds: 9000 }), ..Default::default() }, Some(500));
        assert_eq!(c.zones["x/0"], 500);
    }

    #[test]
    fn a_still_look_is_repeated_now_and_then() {
        let l = setup();
        let mut c = RgbCfg::default();
        apply(&mut c, red(), None);
        let mut s = Session::open(Box::new(Fake(l.clone())), &c).unwrap();
        let t = Instant::now();
        s.draw(&c, t, &Default::default()).unwrap();
        s.draw(&c, t + RESEND, &Default::default()).unwrap();
        assert_eq!(l.borrow().writes.len(), 6);
    }

    #[test]
    fn settings_from_a_file_are_checked() {
        let bad = Look { fx: "x".into(), c1: "\"><img>".into(), c2: "".into(), speed: 0 };
        let mut c = RgbCfg { all: bad.clone(), brightness: 500, ..Default::default() };
        c.dev.insert("a".into(), bad.clone());
        c.profiles.push(RgbProfile { all: bad, ..Default::default() });
        sanitize(&mut c);
        let ok = Look { speed: 1, ..Default::default() };
        assert_eq!((&c.all, &c.dev["a"], &c.profiles[0].all, c.brightness), (&ok, &ok, &ok, 100));
    }

    #[test]
    fn the_state_of_razers_services() {
        assert_eq!([razer_now("", ""), razer_now("", "running"), razer_now("running", "stopped"), razer_now("stopped", "")], ["", "running", "stopped", ""]);
        // a try that failed is told until they stop; "busy" ends by itself
        assert_eq!([razer_now("failed", "running"), razer_now("failed", "stopped"), razer_now("busy", "stopped")], ["failed", "stopped", "busy"]);
    }

    #[test]
    fn the_memory_driver_state() {
        assert_eq!(memory_now("", false), "missing");
        assert_eq!(memory_now("missing", true), "");
        assert_eq!(memory_now("failed", false), "failed");
        assert_eq!(memory_now("failed", true), "");
        assert_eq!(memory_now("busy", true), "busy"); // ends by itself
    }

    #[test]
    fn the_light_service_state() {
        assert_eq!((service_now("", "", false), service_now("missing", "running", false), service_now("on", "running", true)), ("missing", "on", "old"));
        assert_eq!((service_now("on", "stopped", false), service_now("stopped", "running", false)), ("stopped", "on"));
        // told until it works: a refused permission, a service that does not start
        assert_eq!((service_now("failed", "", false), service_now("failed", "running", true), service_now("failed", "stopped", false)), ("failed", "failed", "failed"));
        assert_eq!((service_now("failed", "running", false), service_now("busy", "running", false)), ("on", "busy"));
    }

    #[test]
    fn profiles() {
        let op = |op: &str, name: &str| Patch { profile: op.into(), name: name.into(), ..Default::default() };
        let mut c = RgbCfg::default();
        apply(&mut c, red(), None);
        apply(&mut c, op("save", " Night "), None);
        apply(&mut c, op("save", "  "), None);
        apply(&mut c, Patch { c1: Some("#00FF00".into()), brightness: Some(10), ..Default::default() }, None);
        apply(&mut c, op("load", "Night"), None);
        assert_eq!((c.all.c1.as_str(), c.brightness, c.profiles.len()), ("#FF0000", 100, 1));
        apply(&mut c, op("save", "Night"), None);
        assert_eq!(c.profiles.len(), 1);
        // a game that has the look of a profile loses it with the profile, and stays in the list
        let game = || Patch { game: Some(serde_json::from_str(r#"{"app":"Game.exe","look":"p:Night"}"#).unwrap()), ..Default::default() };
        apply(&mut c, op("save", "Raid"), None);
        apply(&mut c, game(), None);
        apply(&mut c, Patch { known: Some(true), other: Some("p:Raid".into()), ..Default::default() }, None);
        apply(&mut c, op("save", "Night"), None);
        assert_eq!((c.games.known, c.games.other.as_str(), c.games.list.len()), (true, "p:Raid", 1));
        apply(&mut c, op("delete", "Raid"), None);
        apply(&mut c, op("delete", "Night"), None);
        assert!(c.profiles.is_empty() && c.games.list[0].look.is_empty() && c.games.other.is_empty());
    }
}
