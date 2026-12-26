//! Light profiles bound to a game: its look shows from the moment the game comes to the front until
//! it ends (switching to another window for a while changes nothing). The saved look stays as it is:
//! it is only covered meanwhile, and a look chosen by hand uncovers it until the game's next start.

use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::{RgbCfg, RgbProfile};
use crate::{appinfo, util};

/// A running program and its exe (lower case).
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub pid: u32,
    pub exe: String,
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
    pub fn exe(&self) -> Option<&str> {
        self.game.as_ref().filter(|g| !self.overruled.contains(g)).map(|g| g.exe.as_str())
    }

    /// The user chose a look by hand.
    pub fn overrule(&mut self) {
        if let Some(g) = self.game.clone().filter(|g| !self.overruled.contains(g)) {
            self.overruled.push(g);
        }
    }

    /// `front`: the program in front. The last bound one that was in front counts while it runs.
    fn update(&mut self, front: Option<Game>, bound: impl Fn(&str) -> bool, runs: impl Fn(&Game) -> bool) {
        self.overruled.retain(&runs);
        match (front, &self.game) {
            (Some(f), _) if bound(&f.exe) => self.game = Some(f),
            (_, Some(g)) if bound(&g.exe) && runs(g) => {}
            _ => self.game = None,
        }
    }

    /// (every second) Looks which program is in front.
    pub fn look(&mut self, profiles: &[RgbProfile]) {
        let bound = |exe: &str| profiles.iter().any(|p| p.app == exe);
        if profiles.iter().all(|p| p.app.is_empty()) {
            *self = Playing::NONE;
            return;
        }
        self.update(front(), bound, |g| exe_of(&util::exe_path_raw(g.pid)) == g.exe);
    }
}

fn exe_of(path: &str) -> String {
    appinfo::canonical(&util::base_name(path).to_lowercase()).to_string()
}

fn front() -> Option<Game> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    let path = if pid == 0 { String::new() } else { util::exe_path_raw(pid) };
    (!path.is_empty()).then(|| Game { pid, exe: appinfo::app_of(&path) })
}

/// The settings with the look of the running game over them. Lights that are off stay off.
pub fn covered(c: &RgbCfg, exe: Option<&str>) -> RgbCfg {
    let mut c = c.clone();
    if let Some(p) = exe.and_then(|e| c.profiles.iter().find(|p| p.app == e)).cloned() {
        (c.sync, c.all, c.dev, c.brightness) = (p.sync, p.all, p.dev, p.brightness);
    }
    c
}

/// An exe name as profiles keep it; "" for anything else.
pub fn clean(app: &str) -> String {
    let a = app.trim().to_lowercase();
    let fine = a.ends_with(".exe") && a.len() <= 255 && !a.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c));
    if fine { appinfo::canonical(&a).to_string() } else { String::new() }
}

#[derive(serde::Serialize)]
pub struct App {
    exe: String,
    name: String,
}

/// Programs with a window now, to choose the game from.
pub fn running() -> Vec<App> {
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
        let exe = appinfo::app_of(&path);
        if !out.iter().any(|a| a.exe == exe) {
            out.push(App { name: appinfo::display_name(&exe), exe });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(pid: u32, exe: &str) -> Option<Game> {
        Some(Game { pid, exe: exe.into() })
    }

    #[test]
    fn a_game_keeps_its_look_until_it_ends() {
        let mut p = Playing::NONE;
        let bound = |e: &str| e == "a.exe" || e == "b.exe";
        p.update(game(1, "x.exe"), bound, |_| true);
        assert_eq!(p.exe(), None);
        p.update(game(2, "a.exe"), bound, |_| true);
        assert_eq!(p.exe(), Some("a.exe"));
        // another window, no window at all, and another game
        p.update(game(1, "x.exe"), bound, |_| true);
        p.update(None, bound, |_| true);
        assert_eq!(p.exe(), Some("a.exe"));
        p.update(game(3, "b.exe"), bound, |_| true);
        assert_eq!(p.exe(), Some("b.exe"));
        p.update(game(1, "x.exe"), bound, |_| false);
        assert_eq!(p.exe(), None);
        // no longer bound
        p.update(game(2, "a.exe"), bound, |_| true);
        p.update(None, |_| false, |_| true);
        assert_eq!(p.exe(), None);
    }

    #[test]
    fn a_look_chosen_by_hand_wins_until_the_next_start() {
        let mut p = Playing::NONE;
        p.overrule(); // no game: nothing to overrule
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(p.exe(), Some("a.exe"));
        p.overrule();
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(p.exe(), None);
        // another game meanwhile does not bring its look back
        p.update(game(3, "b.exe"), |_| true, |_| true);
        assert_eq!(p.exe(), Some("b.exe"));
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(p.exe(), None);
        p.update(None, |_| true, |_| false);
        p.update(game(2, "a.exe"), |_| true, |_| true);
        assert_eq!(p.exe(), Some("a.exe"));
    }

    #[test]
    fn covering_keeps_the_rest() {
        let mut c = RgbCfg { on: false, brightness: 80, ..Default::default() };
        c.zones.insert("a/1".into(), 7);
        c.profiles.push(RgbProfile { name: "Raid".into(), app: "a.exe".into(), brightness: 30, sync: true, ..Default::default() });
        assert_eq!(covered(&c, None), c);
        assert_eq!(covered(&c, Some("b.exe")), c);
        let g = covered(&c, Some("a.exe"));
        assert_eq!((g.on, g.brightness, g.zones == c.zones), (false, 30, true));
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
