//! Game State Integration: Valve's own way for Counter-Strike 2 and Dota 2 to tell other programs how the
//! player is doing. A small file in the game's folder says where to; the game reads it when it starts and
//! from then on sends JSON. The user puts the file there with a button, and takes it away with another.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{Answer, COLUMNS, Live, Screen};
use crate::{logf, util};

/// The file in the game's folder names it, so it is always the same.
pub const PORT: u16 = 47913;
/// The games speak at least every 10 seconds (HEARTBEAT); while they load, they may miss one or two.
const SILENCE: Duration = Duration::from_secs(30);
const HEARTBEAT: u32 = 10;
/// Fewer than three flashes a second: more can harm people with epilepsy.
const BLINKS: f32 = 2.0;
const MARK: &str = "WeyrdRGB";

type Color = [f32; 3];
const RED: Color = [1.0, 0.0, 0.0];
const ORANGE: Color = [1.0, 0.35, 0.0];
const BLUE: Color = [0.0, 0.3, 1.0];
const GREEN: Color = [0.0, 1.0, 0.1];
const WHITE: Color = [1.0; 3];

struct Kind {
    id: &'static str,
    name: &'static str,
    app: u32,
    /// under steamapps\common; the last folder may be missing
    dir: &'static str,
    cfg: &'static str,
    wants: &'static [&'static str],
    picture: fn(&Value, f32) -> Option<Screen>,
}

static KINDS: [Kind; 2] = [
    Kind { id: "cs2", name: "Counter-Strike 2", app: 730, dir: r"Counter-Strike Global Offensive\game\csgo\cfg", cfg: "", wants: &["provider", "map", "round", "player_id", "player_state"], picture: cs2 },
    Kind { id: "dota2", name: "Dota 2", app: 570, dir: r"dota 2 beta\game\dota\cfg", cfg: "gamestate_integration", wants: &["provider", "map", "player", "hero"], picture: dota2 },
];

// ---------- what the games say ----------

struct Said {
    state: Value,
    since: Instant,
    heard: Instant,
}

pub struct Feeds {
    /// by KINDS
    games: [Option<Said>; 2],
}

impl Feeds {
    pub const NEW: Feeds = Feeds { games: [None, None] };

    pub fn answer(&mut self, method: &str, path: &str, body: &[u8], now: Instant) -> Answer {
        let Some(i) = KINDS.iter().position(|k| k.id == path.trim_matches('/')) else { return (404, Value::Null) };
        let state = serde_json::from_slice::<Value>(body).ok().filter(|v| method == "POST" && v["provider"]["appid"] == KINDS[i].app);
        let Some(state) = state else { return (400, Value::Null) };
        let since = self.games[i].as_ref().map_or(now, |s| s.since);
        self.games[i] = Some(Said { state, since, heard: now });
        (200, json!({}))
    }

    pub fn there(&mut self, now: Instant) -> Vec<(Instant, String)> {
        self.games.iter_mut().for_each(|g| _ = g.take_if(|s| now.saturating_duration_since(s.heard) >= SILENCE));
        KINDS.iter().zip(&self.games).filter_map(|(k, g)| Some((g.as_ref()?.since, format!("feed:{}", k.id)))).collect()
    }

    pub fn picture(&self, key: &str, now: Instant) -> Option<Live> {
        let i = KINDS.iter().position(|k| Some(k.id) == key.strip_prefix("feed:"))?;
        let s = self.games[i].as_ref()?;
        // every blink starts from the same moment, however often the game speaks
        let strip = (KINDS[i].picture)(&s.state, now.saturating_duration_since(s.since).as_secs_f32())?;
        Some(Live { name: KINDS[i].name.into(), strip })
    }
}

fn mix(a: Color, b: Color, k: f32) -> Color {
    let k = k.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] * (1.0 - k) + b[i] * k)
}

fn dim(c: Color, k: f32) -> Color {
    c.map(|v| v * k)
}

/// 0 to 1 and back, softly.
fn wave(t: f32) -> f32 {
    0.5 - 0.5 * (t * BLINKS * std::f32::consts::TAU).cos()
}

/// `full` from the left as far as `part` (0 to 1) goes, `rest` after that.
fn bar(part: f32, full: Color, rest: Color) -> Screen {
    let lit = part.clamp(0.0, 1.0) * COLUMNS as f32;
    std::array::from_fn(|i| mix(rest, full, lit - i as f32))
}

fn part(v: &Value, of: f32) -> Option<f32> {
    v.as_f64().map(|n| (n as f32 / of).clamp(0.0, 1.0))
}

/// Health in the colour of the team; a planted bomb, a flash and fire over it.
fn cs2(v: &Value, t: f32) -> Option<Screen> {
    let (player, round) = (&v["player"], &v["round"]);
    let state = &player["state"];
    if v["map"].is_null() || player["activity"] == "menu" {
        return None;
    }
    // the dead watch others, and then it is they who are "player"
    let own_eyes = player["steamid"] == v["provider"]["steamid"];
    let health = part(&state["health"], 100.0)? * f32::from(u8::from(own_eyes));
    let side = |team: &Value| if team == "CT" { BLUE } else { ORANGE };
    if let (Some("over"), Some(_)) = (round["phase"].as_str(), round["win_team"].as_str()) {
        return Some([dim(side(&round["win_team"]), 0.4 + 0.6 * wave(t / 2.0)); COLUMNS]);
    }
    let own = side(&player["team"]);
    let mut s = match health {
        0.0 => [dim(own, 0.08); COLUMNS],
        h if h <= 0.25 => bar(h, mix(dim(RED, 0.3), RED, wave(t / 2.0)), dim(RED, 0.05)),
        h => bar(h, own, dim(RED, 0.15)),
    };
    if round["bomb"] == "planted" {
        s = s.map(|c| mix(c, RED, wave(t)));
    }
    let over = |k: &str| part(&state[k], 255.0).filter(|_| own_eyes).unwrap_or(0.0);
    let (fire, flash) = (over("burning"), over("flashed"));
    Some(s.map(|c| mix(mix(c, [1.0, 0.2, 0.0], fire * 0.8), WHITE, flash)))
}

/// Health from green to red, and mana in blue where health is missing; dark while waiting to come back.
fn dota2(v: &Value, t: f32) -> Option<Screen> {
    let (map, hero) = (&v["map"], &v["hero"]);
    if !matches!(map["game_state"].as_str(), Some("DOTA_GAMERULES_STATE_PRE_GAME" | "DOTA_GAMERULES_STATE_GAME_IN_PROGRESS")) {
        return None;
    }
    let (health, mana) = (part(&hero["health_percent"], 100.0)?, part(&hero["mana_percent"], 100.0).unwrap_or(0.0));
    let s = match health {
        _ if hero["alive"] == false => [dim(WHITE, 0.06); COLUMNS],
        h if h <= 0.25 => bar(h, mix(dim(RED, 0.3), RED, wave(t / 2.0)), dim(BLUE, 0.3 * mana)),
        h => bar(h, mix(RED, GREEN, (h - 0.25) / 0.5), dim(BLUE, 0.3 * mana)),
    };
    Some(if map["paused"] == true { s.map(|c| dim(c, 0.3)) } else { s })
}

// ---------- the file in the game's folder ----------

/// A game that is on this PC, for the window.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Found {
    id: &'static str,
    name: &'static str,
    /// it is told to speak to us
    on: bool,
    /// the last change did not work
    failed: bool,
}

/// Looking wakes sleeping disks, so it is done once and after a change.
static FOUND: Mutex<Option<Vec<Found>>> = Mutex::new(None);

fn known() -> MutexGuard<'static, Option<Vec<Found>>> {
    FOUND.lock().unwrap_or_else(|p| p.into_inner())
}

/// The folders of Steam's libraries, from its libraryfolders.vdf.
fn libraries(vdf: &str) -> Vec<PathBuf> {
    vdf.lines().filter_map(|l| l.trim().strip_prefix("\"path\"")?.trim().strip_prefix('"')?.strip_suffix('"').map(|p| p.replace(r"\\", r"\").into())).collect()
}

fn steam() -> Vec<PathBuf> {
    let Some(dir) = util::reg_open(r"Software\Valve\Steam").and_then(|k| k.string("SteamPath")) else { return Vec::new() };
    let dir = PathBuf::from(dir);
    let mut all = fs::read_to_string(dir.join(r"steamapps\libraryfolders.vdf")).map(|s| libraries(&s)).unwrap_or_default();
    if !all.contains(&dir) {
        all.push(dir);
    }
    all
}

/// Where the file of this game belongs, if the game is in one of the libraries.
fn file(k: &Kind, libraries: &[PathBuf]) -> Option<PathBuf> {
    let apps = libraries.iter().map(|l| l.join("steamapps")).find(|a| a.join(format!("appmanifest_{}.acf", k.app)).is_file() && a.join("common").join(k.dir).is_dir())?;
    Some(apps.join("common").join(k.dir).join(k.cfg).join("gamestate_integration_weyrdrgb.cfg"))
}

fn config(k: &Kind) -> String {
    let wants: String = k.wants.iter().map(|w| format!("        \"{w}\" \"1\"\r\n")).collect();
    format!(
        "\"{MARK}\"\r\n{{\r\n    \"uri\" \"http://127.0.0.1:{PORT}/{}\"\r\n    \"timeout\" \"1.0\"\r\n    \"buffer\" \"0.1\"\r\n    \"throttle\" \"0.1\"\r\n    \"heartbeat\" \"{HEARTBEAT}.0\"\r\n    \"data\"\r\n    {{\r\n{wants}    }}\r\n}}\r\n",
        k.id
    )
}

fn put(k: &Kind, at: &Path, on: bool) -> io::Result<()> {
    if on {
        at.parent().map_or(Ok(()), fs::create_dir_all)?;
        return fs::write(at, config(k));
    }
    match fs::remove_file(at) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn search(failed: &str) -> Vec<Found> {
    let all = steam();
    KINDS.iter().filter_map(|k| file(k, &all).map(|f| Found { id: k.id, name: k.name, on: f.is_file(), failed: k.id == failed })).collect()
}

/// The games on this PC; empty until they were looked for.
pub fn found() -> Vec<Found> {
    known().clone().unwrap_or_default()
}

/// Another look the next time: a game may have been installed meanwhile.
pub fn forget() {
    *known() = None;
}

/// (any thread) Looks for the games, the first time only.
pub fn look() {
    if known().is_some() {
        return;
    }
    *known() = Some(Vec::new());
    std::thread::spawn(|| {
        let f = search("");
        *known() = Some(f);
        crate::server::notify_subs();
    });
}

/// (background thread) The game speaks to us from its next start on, or no more.
pub fn connect(id: &str, on: bool) {
    let Some(k) = KINDS.iter().find(|k| k.id == id) else { return };
    let r = file(k, &steam()).ok_or_else(|| io::ErrorKind::NotFound.into()).and_then(|f| put(k, &f, on));
    logf!("rgb: {} {}: {r:?}", if on { "connecting" } else { "disconnecting" }, k.name);
    let f = search(if r.is_err() { id } else { "" });
    *known() = Some(f);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(f: &mut Feeds, path: &str, v: &Value, at: Instant) -> u16 {
        f.answer("POST", path, v.to_string().as_bytes(), at).0
    }

    fn match_of_cs(health: u32) -> Value {
        json!({ "provider": { "name": "Counter-Strike: Global Offensive", "appid": 730, "steamid": "1" }, "map": { "phase": "live" }, "round": { "phase": "live" },
            "player": { "steamid": "1", "team": "CT", "activity": "playing", "state": { "health": health, "armor": 100, "flashed": 0, "burning": 0 } } })
    }

    fn near(a: Color, b: Color) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
    }

    #[test]
    fn heard_until_it_is_silent() {
        let (mut f, t) = (Feeds::NEW, Instant::now());
        assert_eq!(say(&mut f, "/cs2", &match_of_cs(100), t), 200);
        assert_eq!(f.there(t), [(t, "feed:cs2".to_string())]);
        assert_eq!(f.picture("feed:cs2", t).unwrap().name, "Counter-Strike 2");
        assert!(f.picture("feed:dota2", t).is_none() && f.picture("cs2", t).is_none());
        // the start stays the same while it goes on speaking
        assert_eq!(say(&mut f, "/cs2", &match_of_cs(50), t + Duration::from_secs(20)), 200);
        assert_eq!(f.there(t + Duration::from_secs(49)).len(), 1);
        assert_eq!(f.there(t + Duration::from_secs(50)), []);
    }

    #[test]
    fn others_are_not_taken_for_a_game() {
        let (mut f, t) = (Feeds::NEW, Instant::now());
        assert_eq!(say(&mut f, "/dota2", &match_of_cs(100), t), 400);
        assert_eq!(say(&mut f, "/tf2", &match_of_cs(100), t), 404);
        assert_eq!(f.answer("GET", "/cs2", b"", t).0, 400);
        assert_eq!(f.answer("POST", "/cs2", b"[1,", t).0, 400);
        assert!(f.there(t).is_empty());
    }

    #[test]
    fn counter_strike() {
        let mut v = match_of_cs(100);
        assert!(cs2(&v, 0.0).unwrap().iter().all(|c| near(*c, BLUE)));
        v["player"]["state"]["health"] = json!(50);
        let s = cs2(&v, 0.0).unwrap();
        assert!(near(s[0], BLUE) && near(s[COLUMNS - 1], dim(RED, 0.15)));
        v["round"]["bomb"] = json!("planted");
        assert!(near(cs2(&v, 0.5 / BLINKS).unwrap()[0], RED));
        v["player"]["state"]["flashed"] = json!(255);
        assert!(near(cs2(&v, 0.1).unwrap()[5], WHITE));
        // dead, watching a teammate who is well and blinded: only the bomb is ours too
        v["player"]["steamid"] = json!("2");
        let s = cs2(&v, 0.0).unwrap();
        assert!(near(s[0], dim(BLUE, 0.08)) && near(s[0], s[COLUMNS - 1]) && near(cs2(&v, 0.5 / BLINKS).unwrap()[0], RED));
        v["round"] = json!({ "phase": "over", "win_team": "T", "bomb": "exploded" });
        assert!(near(cs2(&v, 1.0 / BLINKS).unwrap()[0], ORANGE));
        // the menu, and a player without a body yet: the usual look
        v["player"]["activity"] = json!("menu");
        assert!(cs2(&v, 0.0).is_none());
        assert!(cs2(&json!({ "map": {}, "player": { "activity": "playing" } }), 0.0).is_none());
    }

    #[test]
    fn dota() {
        let mut v = json!({ "provider": { "appid": 570 }, "map": { "game_state": "DOTA_GAMERULES_STATE_GAME_IN_PROGRESS", "paused": false }, "hero": { "alive": true, "health_percent": 100, "mana_percent": 50 } });
        assert!(near(dota2(&v, 0.0).unwrap()[COLUMNS - 1], GREEN));
        v["hero"]["health_percent"] = json!(50);
        let s = dota2(&v, 0.0).unwrap();
        assert!(near(s[0], mix(RED, GREEN, 0.5)) && near(s[COLUMNS - 1], dim(BLUE, 0.15)));
        v["hero"]["alive"] = json!(false);
        assert!(dota2(&v, 0.0).unwrap()[0][0] < 0.1);
        for (k, x) in [("hero", json!({})), ("map", json!({ "game_state": "DOTA_GAMERULES_STATE_HERO_SELECTION" }))] {
            let mut w = v.clone();
            w[k] = x;
            assert!(dota2(&w, 0.0).is_none(), "{k}");
        }
    }

    /// At most three flashes in any second, whatever the game says.
    #[test]
    fn it_never_flickers() {
        const { assert!(BLINKS < 3.0) };
        let mut v = match_of_cs(10);
        v["round"]["bomb"] = json!("planted");
        let red: Vec<f32> = (0..200).map(|i| cs2(&v, i as f32 / 200.0).unwrap()[COLUMNS - 1][0]).collect();
        let peaks = red.windows(3).filter(|w| w[1] > w[0] && w[1] >= w[2]).count();
        assert!(peaks <= 3, "{peaks}");
    }

    #[test]
    fn the_file_comes_and_goes() {
        let root = std::env::temp_dir().join(format!("weyrd-steam-{}", std::process::id()));
        let lib = root.join("Second Library");
        let k = &KINDS[1];
        fs::create_dir_all(lib.join(r"steamapps\common").join(k.dir)).unwrap();
        let all = libraries(&format!("\"libraryfolders\"\r\n{{\r\n\t\"0\"\r\n\t{{\r\n\t\t\"path\"\t\t\"{}\"\r\n\t\t\"label\"\t\t\"\"\r\n", lib.display().to_string().replace('\\', r"\\")));
        assert_eq!(all, [lib.clone()]);
        // files left behind by a removed game do not count
        assert!(file(k, &all).is_none());
        fs::write(lib.join(r"steamapps\appmanifest_570.acf"), "").unwrap();
        let at = file(k, &all).unwrap();
        assert!(at.ends_with(r"dota\cfg\gamestate_integration\gamestate_integration_weyrdrgb.cfg") && file(&KINDS[0], &all).is_none());
        put(k, &at, true).unwrap();
        let text = fs::read_to_string(&at).unwrap();
        assert!(text.contains(&format!("\"uri\" \"http://127.0.0.1:{PORT}/dota2\"")) && text.matches('{').count() == text.matches('}').count() && text.matches('"').count() % 2 == 0);
        put(k, &at, false).unwrap();
        put(k, &at, false).unwrap(); // gone already
        assert!(!at.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
