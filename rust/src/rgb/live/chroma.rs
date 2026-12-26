//! Razer's Chroma SDK over HTTP, as games and tools without Razer's library use it: a session on port
//! 54235, a heartbeat every second, effects for each kind of device. A session that says nothing for
//! 15 seconds is over. Colours are numbers 0xBBGGRR.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{Answer, COLS, Grid, Live, ROWS, strip, title};
use crate::{logf, rgb::Rgb};

pub const PORT: u16 = 54235;
const SILENCE: Duration = Duration::from_secs(15);
const MAX_SESSIONS: usize = 16;
const MAX_KEPT: usize = 256;

/// Razer's result codes
const OK: u32 = 0;
const INVALID: u32 = 87;
const NOT_FOUND: u32 = 1168;

/// In the order the lights take them from: the keyboard says most.
const DEVICES: [&str; 6] = ["keyboard", "chromalink", "mouse", "mousepad", "headset", "keypad"];

struct Session {
    id: u32,
    name: String,
    start: Instant,
    heard: Instant,
    /// by DEVICES
    shown: [Option<Grid>; 6],
    /// effects made earlier, to be shown by their number
    kept: HashMap<String, (usize, Option<Grid>)>,
    made: u32,
    tick: u32,
}

pub struct Chroma {
    all: Vec<Session>,
    made: u32,
}

fn color(v: &Value) -> Option<Rgb> {
    let n = u32::try_from(v.as_u64()?).ok()?;
    Some([n as u8, (n >> 8) as u8, (n >> 16) as u8])
}

/// Rows of any size, or a single row, stretched over the keyboard's picture. A keyboard's own rows fit as
/// they are.
fn grid(v: &Value) -> Option<Grid> {
    let one = |r: &Value| -> Option<Vec<Rgb>> { r.as_array().filter(|a| (1..=64).contains(&a.len()))?.iter().map(color).collect() };
    let all = v.as_array().filter(|a| (1..=64).contains(&a.len()))?;
    let rows: Vec<Vec<Rgb>> = if all[0].is_array() { all.iter().map(one).collect::<Option<_>>()? } else { vec![one(v)?] };
    Some(std::array::from_fn(|y| {
        let r = &rows[y * rows.len() / ROWS];
        std::array::from_fn(|x| r[x * r.len() / COLS])
    }))
}

/// None — not an effect we know; Some(None) — the device is let go.
fn effect(v: &Value) -> Option<Option<Grid>> {
    let p = &v["param"];
    match v["effect"].as_str()? {
        "CHROMA_NONE" => Some(None),
        "CHROMA_STATIC" => color(&p["color"]).map(|c| Some([[c; COLS]; ROWS])),
        "CHROMA_CUSTOM" | "CHROMA_CUSTOM2" | "CHROMA_CUSTOM_KEY" if p.is_object() => {
            let mut g = grid(&p["color"])?;
            // single keys over it: those with the flag in the highest byte
            for (y, r) in p["key"].as_array().into_iter().flatten().take(ROWS).enumerate() {
                for (x, k) in r.as_array().into_iter().flatten().take(COLS).enumerate() {
                    if k.as_u64().is_some_and(|n| n & 0x0100_0000 != 0) {
                        g[y][x] = color(k)?;
                    }
                }
            }
            Some(Some(g))
        }
        "CHROMA_CUSTOM" | "CHROMA_CUSTOM2" => grid(p).map(Some),
        _ => None,
    }
}

fn result(code: u32) -> Answer {
    (200, json!({ "result": code }))
}

impl Session {
    fn device(&mut self, i: usize, method: &str, body: &Value) -> Answer {
        let many = body["effects"].as_array();
        let mut one = |v: &Value| {
            let Some(e) = effect(v) else { return json!({ "result": INVALID }) };
            if method == "PUT" {
                self.shown[i] = e;
                return json!({ "result": OK });
            }
            if self.kept.len() >= MAX_KEPT {
                return json!({ "result": INVALID });
            }
            self.made += 1;
            let id = format!("{:08x}-0000-4000-8000-{:012x}", self.made, self.id);
            self.kept.insert(id.clone(), (i, e));
            json!({ "id": id, "result": OK })
        };
        match many {
            Some(m) => (200, json!({ "results": m.iter().take(MAX_KEPT).map(one).collect::<Vec<_>>() })),
            None => (200, one(body)),
        }
    }

    /// Shows (PUT) or forgets (DELETE) effects made before.
    fn by_number(&mut self, method: &str, body: &Value) -> Answer {
        let mut one = |id: &str| match method {
            "PUT" => self.kept.get(id).map_or(NOT_FOUND, |(i, e)| {
                self.shown[*i] = *e;
                OK
            }),
            _ => self.kept.remove(id).map_or(NOT_FOUND, |_| OK),
        };
        match (body["id"].as_str(), body["ids"].as_array()) {
            (Some(id), _) => result(one(id)),
            (_, Some(ids)) => (200, json!({ "results": ids.iter().take(MAX_KEPT).filter_map(Value::as_str).map(|id| json!({ "id": id, "result": one(id) })).collect::<Vec<_>>() })),
            _ => result(INVALID),
        }
    }
}

impl Chroma {
    pub const NEW: Chroma = Chroma { all: Vec::new(), made: 0 };

    fn tidy(&mut self, now: Instant) {
        self.all.retain(|s| now.saturating_duration_since(s.heard) < SILENCE);
    }

    pub fn answer(&mut self, method: &str, path: &str, body: &[u8], now: Instant) -> Answer {
        self.tidy(now);
        let p = path.to_ascii_lowercase();
        let parts: Vec<&str> = p.split('/').filter(|x| !x.is_empty() && *x != "razer").collect();
        let v = || serde_json::from_slice::<Value>(body).ok();
        match (method, parts.as_slice()) {
            ("GET", ["chromasdk"]) => (200, json!({ "core": "3.37.1", "device": "3.37.1", "version": "3.37.1" })),
            ("POST", ["chromasdk"]) => v().map_or((400, Value::Null), |v| self.open(&v, now)),
            (_, [sid, "chromasdk", rest @ ..]) => {
                let id = sid.strip_prefix("sid=").and_then(|n| n.parse().ok());
                let Some(at) = self.all.iter().position(|s| Some(s.id) == id) else { return (404, Value::Null) };
                if (method, rest) == ("DELETE", &[]) {
                    self.all.remove(at);
                    return result(OK);
                }
                let s = &mut self.all[at];
                s.heard = now;
                match (method, rest) {
                    ("PUT" | "POST", ["heartbeat"]) => {
                        s.tick += 1;
                        (200, json!({ "tick": s.tick }))
                    }
                    ("PUT" | "DELETE", ["effect"]) => v().map_or(result(INVALID), |v| s.by_number(method, &v)),
                    ("PUT" | "POST", [d]) => match (DEVICES.iter().position(|x| x == d), v()) {
                        (Some(i), Some(v)) => s.device(i, method, &v),
                        (Some(_), None) => result(INVALID),
                        _ => (404, Value::Null),
                    },
                    _ => (404, Value::Null),
                }
            }
            _ => (404, Value::Null),
        }
    }

    fn open(&mut self, v: &Value, now: Instant) -> Answer {
        if self.all.len() >= MAX_SESSIONS {
            return (400, Value::Null);
        }
        let name = Some(title(v["title"].as_str().unwrap_or(""))).filter(|n| !n.is_empty()).unwrap_or("A game".into());
        logf!("rgb: “{name}” opened a Chroma session");
        self.made += 1;
        // some programs take the number for a port
        let id = u32::from(PORT) + self.made;
        self.all.push(Session { id, name, start: now, heard: now, shown: [None; 6], kept: HashMap::new(), made: 0, tick: 0 });
        (200, json!({ "sessionid": id, "uri": format!("http://localhost:{PORT}/sid={id}/chromasdk") }))
    }

    /// The open sessions: when they began and their keys.
    pub fn there(&mut self, now: Instant) -> Vec<(Instant, String)> {
        self.tidy(now);
        self.all.iter().map(|s| (s.start, format!("chroma:{}", s.id))).collect()
    }

    pub fn picture(&self, key: &str) -> Option<Live> {
        let s = self.all.iter().find(|s| key.strip_prefix("chroma:").and_then(|n| n.parse().ok()) == Some(s.id))?;
        let lit = |g: &&Grid| g.iter().flatten().any(|c| *c != [0; 3]);
        let all = || s.shown.iter().flatten();
        // a device that is all dark says less than a lit one
        let g = all().find(lit).or(all().next())?;
        Some(Live { name: s.name.clone(), strip: strip(g, [0; 3]) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(c: &mut Chroma, m: &str, p: &str, v: Value, at: Instant) -> Answer {
        c.answer(m, p, v.to_string().as_bytes(), at)
    }

    impl Chroma {
        fn now(&mut self, now: Instant) -> Option<Live> {
            self.there(now).iter().rev().find_map(|x| self.picture(&x.1))
        }
    }

    fn open(c: &mut Chroma, name: &str, at: Instant) -> String {
        let (code, v) = ask(c, "POST", "/razer/chromasdk", json!({ "title": name }), at);
        assert_eq!(code, 200);
        assert!(v["sessionid"].is_u64());
        v["uri"].as_str().unwrap().strip_prefix("http://localhost:54235").unwrap().to_string()
    }

    #[test]
    fn a_session_from_start_to_silence() {
        let (mut c, t) = (Chroma::NEW, Instant::now());
        let u = open(&mut c, "Test\u{7}Game", t);
        assert!(c.now(t).is_none(), "nothing shown yet");
        // 0xBBGGRR
        let red = json!({ "effect": "CHROMA_STATIC", "param": { "color": 255 } });
        assert_eq!(ask(&mut c, "PUT", &format!("{u}/keyboard"), red, t).1["result"], 0);
        let l = c.now(t).unwrap();
        assert_eq!((l.name.as_str(), l.strip[3]), ("TestGame", [1.0, 0.0, 0.0]));
        assert_eq!(ask(&mut c, "PUT", &format!("{u}/heartbeat"), Value::Null, t + SILENCE / 2).1["tick"], 1);
        assert!(c.now(t + SILENCE).is_some());
        assert!(c.now(t + SILENCE * 2).is_none());
        assert_eq!(ask(&mut c, "PUT", &format!("{u}/heartbeat"), Value::Null, t + SILENCE * 2).0, 404);
    }

    #[test]
    fn pictures_and_single_keys() {
        let mut rows = vec![vec![0u32; 22]; 6];
        rows[1][21] = 0xff0000;
        let g = effect(&json!({ "effect": "CHROMA_CUSTOM", "param": rows })).unwrap().unwrap();
        assert_eq!((g[1][21], g[1][20]), ([0, 0, 255], [0; 3]));
        rows[1][21] = 0x01000000; // a key set to black
        let g = effect(&json!({ "effect": "CHROMA_CUSTOM_KEY", "param": { "color": vec![vec![255u32; 22]; 6], "key": rows } })).unwrap().unwrap();
        assert_eq!((g[1][21], g[0][0]), ([0; 3], [255, 0, 0]));
        // five lights in a row
        let g = effect(&json!({ "effect": "CHROMA_CUSTOM", "param": [255, 0, 0, 0, 65280] })).unwrap().unwrap();
        assert_eq!((g[0][0], g[5][21]), ([255, 0, 0], [0, 255, 0]));
        for bad in [json!({ "effect": "CHROMA_WAVE" }), json!({ "effect": "CHROMA_CUSTOM", "param": [] }), json!({ "effect": "CHROMA_CUSTOM", "param": [[]] }), json!({ "effect": "CHROMA_STATIC", "param": { "color": -1 } }), json!(3)] {
            assert!(effect(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn effects_made_earlier() {
        let (mut c, t) = (Chroma::NEW, Instant::now());
        let u = open(&mut c, "", t);
        let made = ask(&mut c, "POST", &format!("{u}/mouse"), json!({ "effect": "CHROMA_STATIC", "param": { "color": 65280 } }), t).1;
        assert!(c.now(t).is_none(), "made, not shown");
        let id = json!({ "id": made["id"] });
        assert_eq!(ask(&mut c, "PUT", &format!("{u}/effect"), id.clone(), t).1["result"], 0);
        assert_eq!(c.now(t).unwrap().strip[0], [0.0, 1.0, 0.0]);
        // a dark keyboard does not hide the lit mouse
        ask(&mut c, "PUT", &format!("{u}/keyboard"), json!({ "effect": "CHROMA_STATIC", "param": { "color": 0 } }), t);
        assert_eq!(c.now(t).unwrap().strip[0], [0.0, 1.0, 0.0]);
        assert_eq!(ask(&mut c, "DELETE", &format!("{u}/effect"), id.clone(), t).1["result"], 0);
        assert_eq!(ask(&mut c, "PUT", &format!("{u}/effect"), id, t).1["result"], NOT_FOUND);
        // the newer session shows, and the older one again after it
        let u2 = open(&mut c, "Second", t);
        ask(&mut c, "PUT", &format!("{u2}/headset"), json!({ "effect": "CHROMA_STATIC", "param": { "color": 255 } }), t);
        assert_eq!(c.now(t).unwrap().name, "Second");
        assert_eq!(ask(&mut c, "DELETE", &u2, Value::Null, t).1["result"], 0);
        assert_eq!(c.now(t).unwrap().name, "A game");
        assert_eq!(ask(&mut c, "POST", "/razer/other", Value::Null, t).0, 404);
        assert_eq!(c.answer("POST", "/razer/chromasdk", b"{", t).0, 400);
    }

    #[test]
    fn not_without_end() {
        let (mut c, t) = (Chroma::NEW, Instant::now());
        (0..MAX_SESSIONS).for_each(|_| _ = open(&mut c, "x", t));
        assert_eq!(ask(&mut c, "POST", "/razer/chromasdk", json!({}), t).0, 400);
        assert_eq!(ask(&mut c, "POST", "/razer/chromasdk", json!({}), t + SILENCE).0, 200);
    }
}
