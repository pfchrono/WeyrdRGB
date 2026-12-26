//! SteelSeries GameSense: a game says once which lights an event is for and how its value becomes a
//! colour, and from then on sends only values. A game that says nothing for a while (15 seconds unless
//! it asked for another time) is over.
//! Lights of single keys are drawn on the picture of a keyboard; those of mice, headsets and the like
//! have no place there and fill what the keys leave dark.

use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{Answer, COLS, Grid, Live, ROWS, keys, strip, title};
use crate::{logf, rgb::Rgb};

const SILENCE: Duration = Duration::from_secs(15);
const MAX_GAMES: usize = 16;
const MAX_EVENTS: usize = 256;
const MAX_HANDLERS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
struct Event {
    value: f64,
    frame: Value,
    /// when the value changed: blinking starts then
    since: Instant,
    /// counts all updates of the game
    order: u64,
}

struct Game {
    name: String,
    silence: Duration,
    handlers: BTreeMap<String, Vec<Value>>,
    events: HashMap<String, Event>,
    /// None — it is over (or has said only what its events look like)
    since: Option<Instant>,
    heard: Instant,
    updates: u64,
}

pub struct Sense {
    games: BTreeMap<String, Game>,
}

/// `{red, green, blue}` or `[r, g, b]`
fn plain(v: &Value) -> Option<Rgb> {
    let n = |x: &Value| x.as_f64().map(|f| f.clamp(0.0, 255.0) as u8);
    match v.as_array() {
        Some(a) if a.len() == 3 => Some([n(&a[0])?, n(&a[1])?, n(&a[2])?]),
        Some(_) => None,
        None => Some([n(&v["red"])?, n(&v["green"])?, n(&v["blue"])?]),
    }
}

/// From a list of `{low, high, <key>}` what is meant for `value`; anything else is meant for all.
fn ranged<'a>(mut v: &'a Value, key: &str, value: f64) -> Option<&'a Value> {
    while let Some(list) = v.as_array() {
        v = &list.iter().find(|r| r["low"].as_f64().is_some_and(|l| value >= l) && r["high"].as_f64().is_some_and(|h| value <= h))?[key];
    }
    Some(v)
}

fn color(spec: &Value, value: f64) -> Option<Rgb> {
    // three plain numbers are a colour, not ranges
    let in_ranges = spec.as_array().is_some_and(|a| a.first().is_some_and(Value::is_object));
    let c = if in_ranges { ranged(spec, "color", value)? } else { spec };
    if let g @ Value::Object(_) = &c["gradient"] {
        let (a, b) = (plain(&g["zero"])?, plain(&g["hundred"])?);
        let k = value.clamp(0.0, 100.0) / 100.0;
        return Some(std::array::from_fn(|i| (f64::from(a[i]) * (1.0 - k) + f64::from(b[i]) * k).round() as u8));
    }
    // a fixed colour is off at zero, one from a range is not
    if value == 0.0 && !in_ranges { Some([0; 3]) } else { plain(c) }
}

/// Whether blinking lights are lit now.
fn lit(rate: &Value, value: f64, past: Duration) -> bool {
    let get = |k: &str| ranged(&rate[k], k, value).and_then(Value::as_f64).unwrap_or(0.0);
    let (hz, times) = (get("frequency").min(30.0), get("repeat_limit"));
    let at = past.as_secs_f64() * hz;
    hz <= 0.0 || times > 0.0 && at >= times || at.fract() < 0.5
}

impl Game {
    fn stop(&mut self) {
        self.events.clear();
        self.since = None;
    }

    fn update(&mut self, event: &str, data: &Value, now: Instant) {
        // it may come as text
        let read = data.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
        let data = read.as_ref().unwrap_or(data);
        if !self.events.contains_key(event) && self.events.len() >= MAX_EVENTS {
            return;
        }
        self.since.get_or_insert(now);
        self.updates += 1;
        let was = self.events.get(event);
        let v = &data["value"];
        let value = v.as_f64().or(v.as_bool().map(|b| f64::from(u8::from(b)))).or(was.map(|w| w.value)).unwrap_or(1.0);
        let since = was.filter(|w| w.value == value).map_or(now, |w| w.since);
        self.events.insert(event.into(), Event { value, frame: data["frame"].clone(), since, order: self.updates });
    }

    fn picture(&self, now: Instant) -> Option<Live> {
        let mut g: Grid = [[[0; 3]; COLS]; ROWS];
        let mut rest = [0; 3];
        let mut any = false;
        let mut all: Vec<(&str, &Event, &Value)> = self.events.iter().filter_map(|(n, e)| Some((n.as_str(), e, self.handlers.get(n)?))).flat_map(|(n, e, h)| h.iter().map(move |h| (n, e, h))).collect();
        // a game that was running before us does not say again what its events look like, but a whole
        // picture speaks for itself
        let picture = json!({ "mode": "partial-bitmap" });
        all.extend(self.events.iter().filter(|(n, e)| !self.handlers.contains_key(*n) && e.frame["bitmap"].is_array()).map(|(n, e)| (n.as_str(), e, &picture)));
        let whole = |h: &Value| matches!(h["mode"].as_str(), Some("bitmap" | "partial-bitmap"));
        // events that a whole picture leaves out; the list sent with it counts for more than the one bound
        let mut spared: Vec<&str> = Vec::new();
        for (_, e, h) in all.iter().filter(|(_, _, h)| h["mode"] == "partial-bitmap") {
            let list = e.frame["excluded-events"].as_array().or(h["excluded-events"].as_array());
            spared.extend(list.into_iter().flatten().take(MAX_EVENTS).filter_map(Value::as_str));
        }
        // later events over earlier ones, those left out over all
        all.sort_by_key(|(n, e, _)| (spared.contains(n), e.order));
        for (_, e, h) in all {
            if whole(h) {
                let Some(b) = e.frame["bitmap"].as_array().filter(|b| b.len() == ROWS * COLS) else { continue };
                any = true;
                for (i, c) in b.iter().enumerate() {
                    g[i / COLS][i % COLS] = plain(c).unwrap_or_default();
                }
                continue;
            }
            let c = match h["mode"].as_str() {
                Some("context-color") => h["context-frame-key"].as_str().and_then(|k| plain(&e.frame[k])),
                Some("color" | "percent" | "count") => color(&h["color"], e.value),
                _ => None, // screens and vibration
            };
            let Some(c) = c else { continue };
            any = true;
            let c = if lit(&h["rate"], e.value, now.saturating_duration_since(e.since)) { c } else { [0; 3] };
            let keyboard = matches!(h["device-type"].as_str(), Some("rgb-per-key-zones" | "keyboard"));
            let zone: Vec<u8> = match h["custom-zone-keys"].as_array() {
                Some(k) => k.iter().take(ROWS * COLS).filter_map(|k| u8::try_from(k.as_u64()?).ok()).collect(),
                None if keyboard => keys::zone(h["zone"].as_str().unwrap_or("")),
                None => Vec::new(),
            };
            if zone.is_empty() {
                // keys we do not know are left out
                if c != [0; 3] && !keyboard && h["custom-zone-keys"].is_null() {
                    rest = c;
                }
                continue;
            }
            // how much of the zone is lit
            let n = match h["mode"].as_str() {
                Some("percent") => e.value.clamp(0.0, 100.0) / 100.0 * zone.len() as f64,
                Some("count") => e.value.max(0.0),
                _ => zone.len() as f64,
            };
            for (i, (y, x)) in zone.iter().enumerate().filter_map(|(i, k)| Some((i, keys::place(*k)?))) {
                let k = (n - i as f64).clamp(0.0, 1.0);
                g[y][x] = c.map(|v| (f64::from(v) * k) as u8);
            }
        }
        any.then(|| Live { name: self.name.clone(), strip: strip(&g, rest) })
    }
}

impl Sense {
    pub const NEW: Sense = Sense { games: BTreeMap::new() };

    /// Nobody listens any more. What the events look like is kept: games say that only once.
    pub fn stop(&mut self) {
        self.games.values_mut().for_each(Game::stop);
    }

    fn game(&mut self, key: &str, now: Instant) -> Option<&mut Game> {
        if !self.games.contains_key(key) {
            if self.games.len() >= MAX_GAMES {
                let old = self.games.iter().min_by_key(|(_, g)| g.heard).map(|(k, _)| k.clone())?;
                self.games.remove(&old);
            }
            logf!("rgb: “{key}” says hello over GameSense");
            self.games.insert(key.into(), Game { name: key.into(), silence: SILENCE, handlers: BTreeMap::new(), events: HashMap::new(), since: None, heard: now, updates: 0 });
        }
        self.games.get_mut(key)
    }

    pub fn answer(&mut self, method: &str, path: &str, body: &[u8], now: Instant) -> Answer {
        const BAD: Answer = (400, Value::Null);
        let path = path.trim_matches('/');
        if path == "supports_multiple_game_events" {
            return (200, json!({}));
        }
        let Ok(v) = serde_json::from_slice::<Value>(body) else { return BAD };
        let key = title(v["game"].as_str().unwrap_or(""));
        if method != "POST" || key.is_empty() {
            return BAD;
        }
        let event = title(v["event"].as_str().unwrap_or(""));
        match path {
            "remove_game" => _ = self.games.remove(&key),
            "stop_game" => {
                if let Some(g) = self.games.get_mut(&key) {
                    g.events.clear();
                }
            }
            "game_heartbeat" => {
                if let Some(g) = self.games.get_mut(&key) {
                    g.heard = now;
                }
            }
            "game_metadata" | "register_game_event" | "bind_game_event" | "remove_game_event" | "game_event" | "multiple_game_events" => {
                let Some(g) = self.game(&key, now) else { return BAD };
                match path {
                    "game_metadata" => {
                        let name = title(v["game_display_name"].as_str().unwrap_or(""));
                        if !name.is_empty() {
                            g.name = name;
                        }
                        if let Some(ms) = v["deinitialize_timer_length_ms"].as_u64() {
                            g.silence = Duration::from_millis(ms.clamp(1000, 60000));
                        }
                    }
                    "bind_game_event" if !event.is_empty() => {
                        if g.handlers.len() < MAX_EVENTS || g.handlers.contains_key(&event) {
                            let h = v["handlers"].as_array().map(|h| h.iter().take(MAX_HANDLERS).cloned().collect()).unwrap_or_default();
                            g.handlers.insert(event.clone(), h);
                        }
                    }
                    "remove_game_event" => {
                        g.handlers.remove(&event);
                        g.events.remove(&event);
                    }
                    "game_event" if !event.is_empty() => {
                        g.heard = now;
                        g.update(&event, &v["data"], now);
                    }
                    "multiple_game_events" => {
                        g.heard = now;
                        for e in v["events"].as_array().into_iter().flatten().take(MAX_EVENTS) {
                            if let Some(n) = e["event"].as_str() {
                                g.update(&title(n), &e["data"], now);
                            }
                        }
                    }
                    "register_game_event" if !event.is_empty() => {}
                    _ => return BAD,
                }
            }
            "load_golisp_handlers" => {}
            _ => return (404, Value::Null),
        }
        (200, json!({ path: v["game"] }))
    }

    /// The games that are there: when they began and their keys.
    pub fn there(&mut self, now: Instant) -> Vec<(Instant, String)> {
        self.games.values_mut().filter(|g| now.saturating_duration_since(g.heard) >= g.silence).for_each(Game::stop);
        self.games.iter().filter_map(|(k, g)| Some((g.since?, format!("sense:{k}")))).collect()
    }

    pub fn picture(&self, key: &str, now: Instant) -> Option<Live> {
        self.games.get(key.strip_prefix("sense:")?)?.picture(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rgb::screen::COLUMNS;

    impl Sense {
        /// For real_game: how many events a game has bound and sent, and the ways they are shown.
        pub fn known(&self) -> Vec<(&str, String)> {
            let ways = |g: &Game| g.handlers.values().flatten().map(|h| format!("{} {}", h["device-type"], h["mode"])).collect::<std::collections::BTreeSet<_>>();
            self.games.iter().map(|(k, g)| (k.as_str(), format!("{} bound, sent {:?}, {:?}", g.handlers.len(), g.events.keys().take(20).collect::<Vec<_>>(), ways(g)))).collect()
        }

        fn now(&mut self, now: Instant) -> Option<Live> {
            self.there(now).iter().find_map(|x| self.picture(&x.1, now))
        }
    }

    fn say(s: &mut Sense, path: &str, v: Value, at: Instant) {
        assert_eq!(s.answer("POST", path, v.to_string().as_bytes(), at).0, 200, "{path}");
    }

    fn bind(s: &mut Sense, event: &str, handler: Value, at: Instant) {
        say(s, "/bind_game_event", json!({ "game": "G", "event": event, "handlers": [handler] }), at);
    }

    fn send(s: &mut Sense, event: &str, value: i32, at: Instant) {
        say(s, "/game_event", json!({ "game": "G", "event": event, "data": { "value": value } }), at);
    }

    fn red() -> Value {
        json!({ "red": 255, "green": 0, "blue": 0 })
    }

    #[test]
    fn a_health_bar_until_silence() {
        let (mut s, t) = (Sense::NEW, Instant::now());
        say(&mut s, "/game_metadata", json!({ "game": "G", "game_display_name": "The Game", "deinitialize_timer_length_ms": 5000 }), t);
        bind(&mut s, "HP", json!({ "device-type": "rgb-per-key-zones", "zone": "function-keys", "mode": "percent", "color": { "gradient": { "zero": red(), "hundred": { "red": 0, "green": 255, "blue": 0 } } } }), t);
        assert!(s.now(t).is_none());
        send(&mut s, "HP", 50, t);
        let l = s.now(t).unwrap();
        assert_eq!(l.name, "The Game");
        // F1 sits in column 3, F12 in column 14
        assert_eq!((l.strip[5], l.strip[21]), ([128.0 / 255.0, 128.0 / 255.0, 0.0], [0.0; 3]));
        say(&mut s, "/game_heartbeat", json!({ "game": "G" }), t + Duration::from_secs(4));
        assert!(s.now(t + Duration::from_secs(8)).is_some());
        assert!(s.now(t + Duration::from_secs(10)).is_none());
        // it goes on without binding anew
        send(&mut s, "HP", 100, t + Duration::from_secs(11));
        assert!(s.now(t + Duration::from_secs(11)).is_some());
        say(&mut s, "/stop_game", json!({ "game": "G" }), t + Duration::from_secs(11));
        assert!(s.now(t + Duration::from_secs(11)).is_none());
    }

    #[test]
    fn colours() {
        let ranges = json!([{ "low": 0, "high": 10, "color": red() }, { "low": 11, "high": 100, "color": { "gradient": { "zero": { "red": 0, "green": 0, "blue": 0 }, "hundred": { "red": 0, "green": 0, "blue": 200 } } } }]);
        assert_eq!((color(&ranges, 0.0), color(&ranges, 50.0), color(&ranges, 101.0)), (Some([255, 0, 0]), Some([0, 0, 100]), None));
        assert_eq!((color(&red(), 1.0), color(&red(), 0.0), color(&json!("x"), 1.0)), (Some([255, 0, 0]), Some([0; 3]), None));
    }

    #[test]
    fn blinking() {
        let ms = Duration::from_millis;
        let r = json!({ "frequency": [{ "low": 1, "high": 10, "frequency": 2 }], "repeat_limit": 3 });
        assert_eq!([0, 300, 600, 1300, 1800].map(|t| lit(&r, 5.0, ms(t))), [true, false, true, false, true]);
        assert!(lit(&r, 20.0, ms(300)) && lit(&Value::Null, 5.0, ms(300)));
    }

    #[test]
    fn pictures_spare_some_keys_and_the_rest_fills_the_dark() {
        let (mut s, t) = (Sense::NEW, Instant::now());
        bind(&mut s, "KEY", json!({ "device-type": "rgb-per-key-zones", "custom-zone-keys": [41], "mode": "color", "color": red() }), t);
        bind(&mut s, "MOUSE", json!({ "device-type": "mouse", "zone": "wheel", "mode": "context-color", "context-frame-key": "c" }), t);
        // keys nobody knows do not colour everything
        bind(&mut s, "LOGO", json!({ "device-type": "rgb-per-key-zones", "zone": "logo", "mode": "color", "color": { "red": 9, "green": 9, "blue": 9 } }), t);
        bind(&mut s, "OLD", json!({ "device-type": "rgb-per-key-zones", "zone": "main-keyboard", "mode": "color", "color": red() }), t);
        bind(&mut s, "MAP", json!({ "device-type": "rgb-per-key-zones", "mode": "partial-bitmap", "excluded-events": ["OLD"] }), t);
        send(&mut s, "OLD", 1, t);
        send(&mut s, "KEY", 1, t);
        let mut bitmap = vec![[0, 0, 0]; 132];
        bitmap[21] = [0, 255, 0];
        // data as text, two events in one request
        let map = json!({ "frame": { "bitmap": bitmap, "excluded-events": ["KEY"] } }).to_string();
        say(&mut s, "/multiple_game_events", json!({ "game": "G", "events": [{ "event": "MAP", "data": map }, { "event": "MOUSE", "data": { "value": 1, "frame": { "c": { "red": 0, "green": 0, "blue": 255 } } } }] }), t);
        send(&mut s, "LOGO", 1, t);
        let l = s.now(t).unwrap().strip;
        assert_eq!((l[2], l[15], l[COLUMNS - 1]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]));
    }

    #[test]
    fn a_game_that_was_there_before_us() {
        let (mut s, t) = (Sense::NEW, Instant::now());
        send(&mut s, "LIFE", 3, t);
        assert!(s.now(t).is_none());
        say(&mut s, "/game_event", json!({ "game": "G", "event": "ALL", "data": { "frame": { "bitmap": vec![[0, 0, 255]; 132] } } }), t);
        assert!(s.now(t).unwrap().strip.iter().all(|c| *c == [0.0, 0.0, 1.0]));
    }

    #[test]
    fn nonsense() {
        let (mut s, t) = (Sense::NEW, Instant::now());
        for (p, b) in [("/game_event", "{"), ("/game_event", "{}"), ("/game_event", r#"{"game":"G"}"#), ("/bind_game_event", r#"{"game":3,"event":"X"}"#)] {
            assert_eq!(s.answer("POST", p, b.as_bytes(), t).0, 400, "{p} {b}");
        }
        assert_eq!(s.answer("POST", "/what", br#"{"game":"G"}"#, t).0, 404);
        bind(&mut s, "X", json!({ "mode": "bitmap" }), t);
        send(&mut s, "X", 1, t); // without its picture
        assert!(s.now(t).is_none());
        for i in 0..MAX_GAMES * 2 {
            say(&mut s, "/game_event", json!({ "game": format!("N{i}"), "event": "E", "data": {} }), t);
        }
        assert!(s.games.len() <= MAX_GAMES);
    }
}
