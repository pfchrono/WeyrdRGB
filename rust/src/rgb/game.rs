//! Lights for games: the look of a game shows from the moment it comes to the front until it ends
//! (switching to another window for a while changes nothing). The saved look stays as it is: it is only
//! covered meanwhile, and a look chosen by hand uncovers it until the game's next start.
//! What a game gets: the look chosen for it, else (if wanted) the ready-made one of a known game, else
//! the one for any other game.

use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Look, RgbCfg, known};
use crate::{appinfo, util};

/// Which look a game gets: "" — none, the usual one stays; "auto" — the ready-made one of a known game;
/// "s:<id>" — a mood of known.rs; "p:<name>" — a saved profile.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Games {
    /// known games get their ready-made looks
    pub known: bool,
    /// games may set the lights themselves (live/mod.rs)
    pub live: bool,
    /// the look for any other game
    #[serde(skip_serializing_if = "String::is_empty")]
    pub other: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub list: Vec<GameLook>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GameLook {
    /// exe, lower case (`key`)
    pub app: String,
    pub name: String,
    pub look: String,
}

/// A change from the window: the game gets `look`, or leaves the list.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct GamePatch {
    pub app: String,
    look: String,
    pub remove: bool,
}

const MAX_GAMES: usize = 200;

/// A game is kept under the first of its exe names.
pub fn key(exe: &str) -> String {
    let e = clean(exe);
    known::of(&e).map_or(e, |k| k.exes[0].to_string())
}

fn valid(c: &RgbCfg, app: &str, look: &str) -> bool {
    match look.split_at_checked(2) {
        Some(("s:", id)) => known::mood(id).is_some(),
        Some(("p:", name)) => c.profiles.iter().any(|p| p.name == name),
        _ => look.is_empty() || look == "auto" && known::of(app).is_some(),
    }
}

pub fn set(c: &mut RgbCfg, p: GamePatch) {
    let app = key(&p.app);
    if p.remove {
        c.games.list.retain(|g| g.app != app);
    } else if !app.is_empty() && valid(c, &app, &p.look) {
        match c.games.list.iter().position(|g| g.app == app) {
            Some(i) => c.games.list[i].look = p.look,
            None if c.games.list.len() < MAX_GAMES => {
                let name = known::of(&app).map_or_else(|| appinfo::display_name(&app), |k| k.name.into());
                c.games.list.push(GameLook { app, name, look: p.look });
                c.games.list.sort_by_key(|g| g.name.to_lowercase());
            }
            None => {}
        }
    }
}

pub fn set_other(c: &mut RgbCfg, look: String) {
    if valid(c, "", &look) {
        c.games.other = look;
    }
}

/// After loading, and after a profile went away: games of older versions were kept with the profiles,
/// and nothing points to a look that is not there.
pub fn tidy(c: &mut RgbCfg) {
    // a game that became known since then is kept under another exe
    for g in &mut c.games.list {
        g.app = key(&g.app);
        if g.name.is_empty() {
            g.name = known::of(&g.app).map_or_else(|| g.app.clone(), |k| k.name.into());
        }
    }
    for i in 0..c.profiles.len() {
        let app = key(&std::mem::take(&mut c.profiles[i].app));
        if !app.is_empty() && !c.games.list.iter().any(|g| g.app == app) {
            let look = format!("p:{}", c.profiles[i].name);
            set(c, GamePatch { app, look, remove: false });
        }
    }
    let mut list = std::mem::take(&mut c.games.list);
    let mut seen = std::collections::HashSet::new();
    list.retain(|g| !g.app.is_empty() && seen.insert(g.app.clone()));
    list.iter_mut().filter(|g| !valid(c, &g.app, &g.look)).for_each(|g| g.look.clear());
    list.truncate(MAX_GAMES);
    c.games.list = list;
    if !valid(c, "", &c.games.other) {
        c.games.other.clear();
    }
}

/// A running program and its exe (lower case).
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub pid: u32,
    pub exe: String,
    /// it lies where shops install their games
    pub shop: bool,
}

/// The look a game covers the usual one with.
struct Shown {
    name: String,
    sync: bool,
    all: Look,
    dev: BTreeMap<String, Look>,
    brightness: i32,
}

fn shown(c: &RgbCfg, g: &Game) -> Option<Shown> {
    let app = key(&g.exe);
    let k = known::of(&app);
    let own = c.games.list.iter().find(|x| x.app == app).map(|x| x.look.as_str());
    let id = own.or((c.games.known && k.is_some()).then_some("auto")).or((g.shop || k.is_some()).then_some(c.games.other.as_str()))?;
    let made = |all: Look, name: &str| Shown { name: name.into(), sync: true, all, dev: BTreeMap::new(), brightness: c.brightness };
    match id.split_at_checked(2) {
        Some(("s:", m)) => known::MOODS.iter().find(|x| x.0 == m).and_then(|x| Some(made(known::mood(m)?, x.1))),
        Some(("p:", name)) => {
            c.profiles.iter().find(|p| p.name == name).map(|p| Shown { name: name.into(), sync: p.sync, all: p.all.clone(), dev: p.dev.clone(), brightness: p.brightness })
        }
        _ if id == "auto" => k.map(|k| made(k.look(), k.name)),
        _ => None,
    }
}

/// The name of the look that is on because of a game.
pub fn playing(c: &RgbCfg, g: Option<&Game>) -> String {
    g.filter(|_| c.on).and_then(|g| shown(c, g)).map(|s| s.name).unwrap_or_default()
}

#[derive(Default)]
pub struct Playing {
    game: Option<Game>,
    /// running games during which the user chose another look
    overruled: Vec<Game>,
}

impl Playing {
    pub const NONE: Playing = Playing { game: None, overruled: Vec::new() };

    /// The game whose look is on.
    pub fn game(&self) -> Option<&Game> {
        self.game.as_ref().filter(|g| !self.overruled.contains(g))
    }

    /// The user chose a look for the game `app`: it shows at once.
    pub fn chosen(&mut self, app: &str) {
        self.overruled.retain(|g| key(&g.exe) != app);
    }

    /// The user changed what games get: it shows at once.
    pub fn all_chosen(&mut self) {
        self.overruled.clear();
    }

    /// The user chose a look by hand.
    pub fn overrule(&mut self) {
        if let Some(g) = self.game.clone().filter(|g| !self.overruled.contains(g)) {
            self.overruled.push(g);
        }
    }

    /// `front`: the program in front. The last bound one that was in front counts while it runs.
    fn update(&mut self, front: Option<Game>, bound: impl Fn(&Game) -> bool, runs: impl Fn(&Game) -> bool) {
        self.overruled.retain(&runs);
        match (front, &self.game) {
            (Some(f), _) if bound(&f) => self.game = Some(f),
            (_, Some(g)) if bound(g) && runs(g) => {}
            _ => self.game = None,
        }
    }

    /// (every second) Looks which program is in front.
    pub fn look(&mut self, c: &RgbCfg) {
        if !c.games.known && c.games.other.is_empty() && c.games.list.is_empty() {
            *self = Playing::NONE;
            return;
        }
        self.update(front(), |g| shown(c, g).is_some(), |g| exe_of(&util::exe_path_raw(g.pid)) == g.exe);
    }
}

fn exe_of(path: &str) -> String {
    appinfo::canonical(&util::base_name(path).to_lowercase()).to_string()
}

fn front() -> Option<Game> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    let path = if pid == 0 { String::new() } else { util::exe_path_raw(pid) };
    (!path.is_empty()).then(|| Game { pid, exe: appinfo::app_of(&path), shop: in_shop(&path) })
}

/// Whether an exe lies in a folder shops install games to. Their launchers and the tools sold there
/// are no games.
fn in_shop(path: &str) -> bool {
    const SHOPS: [&str; 9] =
        [r"\steamapps\common\", r"\epic games\", r"\xboxgames\", r"\gog galaxy\games\", r"\gog games\", r"\riot games\", r"\ea games\", r"\ubisoft game launcher\games\", r"\rockstar games\"];
    const TOOLS: [&str; 23] = [
        r"\epic games\launcher\", r"\epic games\ue_", r"\riot client\", r"\rockstar games\launcher\", r"\social club\", r"\steamworks shared\", r"\steamvr\", r"\wallpaper_engine\", r"\soundpad\", r"\blender\",
        r"\obs studio\", r"\aseprite\", r"\virtual desktop", r"\lossless scaling\", r"\3dmark\", r"\pcmark", r"\dsx\",
        r"\ovr", r"\bigscreen\", r"\deovr", r"\rpg maker", r"\visual novel engine\", r"\proton",
    ];
    // what lies beside games in their own folders
    const BESIDE: [&str; 7] = ["trainer", "editor", "manager", "launcher", "server", "tool", "setup"];
    let p = path.to_lowercase();
    if BESIDE.iter().any(|w| util::base_name(&p).contains(w)) {
        return false;
    }
    SHOPS.iter().any(|s| p.contains(s)) && !TOOLS.iter().any(|t| p.contains(t))
}

/// The settings with the look of the running game over them. Lights that are off stay off.
pub fn covered(c: &RgbCfg, game: Option<&Game>) -> RgbCfg {
    let mut c = c.clone();
    if let Some(s) = game.and_then(|g| shown(&c, g)) {
        (c.sync, c.all, c.dev, c.brightness) = (s.sync, s.all, s.dev, s.brightness);
    }
    c
}

/// An exe name as profiles keep it; "" for anything else.
pub fn clean(app: &str) -> String {
    let a = app.trim().to_lowercase();
    let fine = a.ends_with(".exe") && a.len() <= 255 && !a.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c));
    if fine { appinfo::canonical(&a).to_string() } else { String::new() }
}

#[derive(Serialize)]
pub struct App {
    exe: String,
    name: String,
    /// it is known or lies where shops install games
    game: bool,
}

#[derive(Serialize)]
pub struct Choice {
    running: Vec<App>,
    known: Vec<App>,
    /// id and name
    moods: Vec<(&'static str, &'static str)>,
}

/// What the window offers for games.
pub fn choice() -> Choice {
    Choice {
        running: running(),
        known: known::KNOWN.iter().map(|k| App { exe: k.exes[0].into(), name: k.name.into(), game: true }).collect(),
        moods: known::MOODS.iter().map(|m| (m.0, m.1)).collect(),
    }
}

/// Games first.
fn sort(a: &mut [App]) {
    a.sort_by_key(|a| (!a.game, a.name.to_lowercase()));
}

/// Programs with a window now, to choose the game from.
fn running() -> Vec<App> {
    let mut out: Vec<App> = Vec::new();
    for w in appinfo::top_windows() {
        if w.title.is_empty() || w.pid == std::process::id() || !appinfo::is_visible(w.hwnd) {
            continue;
        }
        let path = util::exe_path_of(w.pid);
        // Windows' own windows are no games
        if path.is_empty() || path.to_lowercase().contains(r"\windows\") {
            continue;
        }
        let exe = key(&appinfo::app_of(&path));
        if !exe.is_empty() && !out.iter().any(|a| a.exe == exe) {
            out.push(App { name: known::of(&exe).map_or_else(|| appinfo::display_name(&exe), |k| k.name.into()), game: known::of(&exe).is_some() || in_shop(&path), exe });
        }
    }
    sort(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rgb::RgbProfile;

    fn game(pid: u32, exe: &str) -> Option<Game> {
        Some(Game { pid, exe: exe.into(), shop: false })
    }

    fn exe(p: &Playing) -> Option<&str> {
        p.game().map(|g| g.exe.as_str())
    }

    #[test]
    fn a_game_keeps_its_look_until_it_ends() {
        let mut p = Playing::NONE;
        let bound = |g: &Game| g.exe == "a.exe" || g.exe == "b.exe";
        p.update(game(1, "x.exe"), bound, |_| true);
        assert_eq!(exe(&p), None);
        p.update(game(2, "a.exe"), bound, |_| true);
        assert_eq!(exe(&p), Some("a.exe"));
        // another window, no window at all, and another game
        p.update(game(1, "x.exe"), bound, |_| true);
        p.update(None, bound, |_| true);
        assert_eq!(exe(&p), Some("a.exe"));
        p.update(game(3, "b.exe"), bound, |_| true);
        assert_eq!(exe(&p), Some("b.exe"));
        p.update(game(1, "x.exe"), bound, |_| false);
        assert_eq!(exe(&p), None);
        // no longer bound
        p.update(game(2, "a.exe"), bound, |_| true);
        p.update(None, |_| false, |_| true);
        assert_eq!(exe(&p), None);
    }

    #[test]
    fn a_look_chosen_by_hand_wins_until_the_next_start() {
        let mut p = Playing::NONE;
        p.overrule(); // no game: nothing to overrule
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(exe(&p), Some("a.exe"));
        p.overrule();
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(exe(&p), None);
        // another game meanwhile does not bring its look back
        p.update(game(3, "b.exe"), |_| true, |_| true);
        assert_eq!(exe(&p), Some("b.exe"));
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(exe(&p), None);
        p.update(None, |_| true, |_| false);
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(exe(&p), Some("a.exe"));
    }

    #[test]
    fn covering_keeps_the_rest() {
        let mut c = RgbCfg { on: false, brightness: 80, ..Default::default() };
        c.zones.insert("a/1".into(), 7);
        c.profiles.push(RgbProfile { name: "Raid".into(), brightness: 30, sync: true, ..Default::default() });
        set(&mut c, GamePatch { app: "A.exe".into(), look: "p:Raid".into(), remove: false });
        assert_eq!(covered(&c, None), c);
        assert_eq!(covered(&c, game(1, "b.exe").as_ref()), c);
        let g = covered(&c, game(1, "a.exe").as_ref());
        assert_eq!((g.on, g.brightness, g.zones == c.zones), (false, 30, true));
        assert_eq!(playing(&c, game(1, "a.exe").as_ref()), "");
        c.on = true;
        assert_eq!(playing(&c, game(1, "a.exe").as_ref()), "Raid");
    }

    #[test]
    fn what_a_game_gets() {
        let on = |c: &RgbCfg, exe: &str, shop: bool| playing(c, Some(&Game { pid: 1, exe: exe.into(), shop }));
        let put = |c: &mut RgbCfg, app: &str, look: &str| set(c, GamePatch { app: app.into(), look: look.into(), remove: false });
        let mut c = RgbCfg { on: true, brightness: 40, ..Default::default() };
        // nothing unless asked for
        assert_eq!((on(&c, "destiny2.exe", true), on(&c, "x.exe", true)), (String::new(), String::new()));
        c.games.known = true;
        assert_eq!((on(&c, "destiny2.exe", false), on(&c, "x.exe", true)), ("Destiny 2".into(), String::new()));
        let g = covered(&c, game(1, "destiny2.exe").as_ref());
        assert_eq!((g.all, g.brightness), (known::of("destiny2.exe").unwrap().look(), 40));
        // any other game, but not any other program
        set_other(&mut c, "s:space".into());
        assert_eq!((on(&c, "x.exe", true), on(&c, "x.exe", false)), ("Space".into(), String::new()));
        c.games.known = false;
        assert_eq!(on(&c, "destiny2.exe", false), "Space");
        // the look chosen for a game wins, under any of its exe names; "" keeps the usual one
        put(&mut c, "gta5.exe", "s:neon");
        assert_eq!((c.games.list[0].app.as_str(), c.games.list[0].name.as_str()), ("gta5_enhanced.exe", "Grand Theft Auto V"));
        assert_eq!((on(&c, "gta5.exe", true), on(&c, "gta5_enhanced.exe", true)), ("Neon city".into(), "Neon city".into()));
        put(&mut c, "gta5.exe", "");
        assert_eq!((on(&c, "gta5.exe", true), c.games.list.len()), (String::new(), 1));
        // looks that are not there
        for bad in ["s:nope", "p:nope", "nope", "ä", "auto"] {
            put(&mut c, "x.exe", bad);
            set_other(&mut c, bad.into());
        }
        assert_eq!((c.games.list.len(), c.games.other.as_str()), (1, "s:space"));
        set(&mut c, GamePatch { app: "gta5.exe".into(), remove: true, ..Default::default() });
        assert!(c.games.list.is_empty());
    }

    #[test]
    fn games_of_older_versions_move_to_the_list() {
        let mut c = RgbCfg::default();
        c.profiles.push(RgbProfile { name: "Raid".into(), app: "destiny2.exe".into(), ..Default::default() });
        c.games.other = "p:gone".into();
        c.games.list = vec![GameLook { app: "a.exe".into(), name: "A".into(), look: "p:gone".into() }, GameLook { app: "<b>.exe".into(), ..Default::default() }];
        tidy(&mut c);
        let a = GameLook { app: "a.exe".into(), name: "A".into(), look: String::new() };
        assert_eq!(c.games, Games { known: false, live: false, other: String::new(), list: vec![a, GameLook { app: "destiny2.exe".into(), name: "Destiny 2".into(), look: "p:Raid".into() }] });
        assert_eq!(c.profiles[0].app, "");
        let was = c.clone();
        tidy(&mut c);
        assert_eq!(c, was);
        c.profiles.clear();
        tidy(&mut c);
        assert!(c.games.list.len() == 2 && c.games.list[1].look.is_empty());
        // kept under the exe that stands for the game now
        c.games.list = vec![GameLook { app: "GTA5.exe".into(), look: "s:neon".into(), ..Default::default() }];
        tidy(&mut c);
        assert_eq!(c.games.list, [GameLook { app: "gta5_enhanced.exe".into(), name: "Grand Theft Auto V".into(), look: "s:neon".into() }]);
    }

    #[test]
    fn games_by_their_folder() {
        for (p, game) in [
            (r"D:\SteamLibrary\steamapps\common\Some Game\bin\game.exe", true),
            (r"B:\SteamLibrary\steamapps\common\Some Game\Some Game v1.0 Plus 26 Trainer.exe", false),
            (r"F:\SteamLibrary\steamapps\common\OVR Toolkit\OVR Toolkit.exe", false),
            (r"C:\XboxGames\Some Game\Content\game.exe", true),
            (r"C:\Program Files (x86)\Steam\steam.exe", false),
            (r"C:\Program Files (x86)\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe", false),
            (r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe", false),
            (r"C:\Windows\explorer.exe", false),
        ] {
            assert_eq!(in_shop(p), game, "{p}");
        }
    }

    #[test]
    fn games_come_first() {
        let mut a: Vec<App> = [("Dropbox", false), ("terraria", true), ("Spotify", false), ("Balatro", true)].map(|(n, game)| App { exe: String::new(), name: n.into(), game }).into();
        sort(&mut a);
        assert_eq!(a.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Balatro", "terraria", "Dropbox", "Spotify"]);
    }

    #[test]
    fn exe_names() {
        assert_eq!(clean(" Destiny2.EXE "), "destiny2.exe");
        assert_eq!(clean("steamwebhelper.exe"), "steam.exe");
        for bad in ["", "destiny2", r"c:\a.exe", "<b>.exe", "a\n.exe"] {
            assert_eq!(clean(bad), "", "{bad}");
        }
    }

    /// What the window would offer: `cargo test running_programs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn running_programs() {
        for a in running() {
            println!("{} ({})", a.name, a.exe);
        }
    }
}
