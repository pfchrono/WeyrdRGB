//! The diagnostic report: a zip on the desktop with the log, settings and system info. People post these for
//! everyone to see, so what tells who they are is blanked out first.

use std::{borrow::Cow, fs, path::Path, sync::LazyLock};

use regex_lite::{Captures, Regex};
use serde_json::Value;
use windows::Win32::UI::Shell::FOLDERID_Desktop;

use crate::{APP_NAME, APP_VER, config, i18n, logf, png, settings::known_folder, util};

const NOTE: &str = "User and PC names, folders, addresses and the numbers of devices are blanked out in this report.\nNames of programs, devices and profiles are not: look through it before you post it where everyone can see it.\n\n";

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a pattern of ours")
}

/// "C:\" or "\\server", where a path starts. "\\?\" is left to DEVICE.
static PATH: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)(?:^|[^a-z0-9])[a-z]:[\\/]|(?:^|[\s"'(=])\\\\+[^\\?.\s]"#));
static SEP: LazyLock<Regex> = LazyLock::new(|| re(r"[\\/]+"));
/// Which one of the same devices it is: often its serial number.
static DEVICE: LazyLock<Regex> = LazyLock::new(|| re(r##"(?i)(#[^#\s"]+#|vid_[0-9a-f]{4}&pid_[0-9a-f]{4}[^\\#\s"]*\\+)([^#\\\s"]+)"##));
static MAIL: LazyLock<Regex> = LazyLock::new(|| re(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+"));
/// Accounts, ids of devices, Bluetooth and network cards.
static ID: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)S-1-5-21(?:-\d+)+|[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}|\b[0-9a-f]{2}(?:[:-][0-9a-f]{2}){5}\b"));
/// Long numbers without a name: keys and addresses, if every sign is a hexadecimal one.
static LONG: LazyLock<Regex> = LazyLock::new(|| re(r"[0-9A-Za-z.]{12,}"));
static HOME_NET: LazyLock<Regex> = LazyLock::new(|| re(r"\b(?:10\.\d{1,3}|192\.168|169\.254|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b"));

struct Censor {
    /// what to look for, in small letters, and what to put there; longer ones first
    names: Vec<(Vec<char>, &'static str)>,
    /// the same id gets the same number in all files
    ids: Vec<String>,
}

impl Censor {
    fn new(names: impl IntoIterator<Item = (String, &'static str)>) -> Censor {
        let mut names: Vec<_> = names.into_iter().map(|(n, to)| (small(n.trim()), to)).filter(|(n, _)| n.len() > 1).collect();
        names.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
        Censor { names, ids: Vec::new() }
    }

    fn id(&mut self, s: &str) -> String {
        let s = s.to_ascii_lowercase();
        let i = self.ids.iter().position(|x| *x == s).unwrap_or_else(|| {
            self.ids.push(s);
            self.ids.len() - 1
        });
        format!("<id {}>", i + 1)
    }

    fn text(&mut self, s: &str) -> String {
        let s = paths(s);
        let s = DEVICE.replace_all(&s, |c: &Captures| format!("{}{}", &c[1], self.id(&c[2])));
        let s = MAIL.replace_all(&s, "<mail>");
        let s = ID.replace_all(&s, |c: &Captures| self.id(&c[0]));
        let s = LONG.replace_all(&s, |c: &Captures| {
            let all = &c[0];
            let bare = all.trim_matches('.');
            if bare.len() >= 12 && bare.bytes().all(|b| b.is_ascii_hexdigit()) { all.replace(bare, &self.id(bare)) } else { all.into() }
        });
        let s = HOME_NET.replace_all(&s, "<address>");
        self.whole_words(&s)
    }

    /// Names, wherever no letter or digit touches them.
    fn whole_words(&self, s: &str) -> String {
        let all: Vec<char> = s.chars().collect();
        let low: Vec<char> = all.iter().map(|c| lower(*c)).collect();
        let (mut out, mut i) = (String::with_capacity(s.len()), 0);
        while i < all.len() {
            let free = i == 0 || !all[i - 1].is_alphanumeric();
            let hit = self.names.iter().find(|(n, _)| free && low[i..].starts_with(n) && !low.get(i + n.len()).is_some_and(|c| c.is_alphanumeric()));
            match hit {
                Some((n, to)) => {
                    out += to;
                    i += n.len();
                }
                None => {
                    out.push(all[i]);
                    i += 1;
                }
            }
        }
        out
    }

    fn json(&mut self, v: Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(a) => a.into_iter().map(|x| self.json(x)).collect(),
            Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (self.text(&k), self.json(x))).collect()),
            other => other,
        }
    }
}

/// One sign for one sign, so that places stay the same.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn small(s: &str) -> Vec<char> {
    s.chars().map(lower).collect()
}

/// Of a path only the drive and the last part stay, unless it is a folder that every PC has.
fn paths(s: &str) -> Cow<'_, str> {
    let starts: Vec<usize> = PATH.find_iter(s).map(|m| m.start() + m.as_str().find(':').map_or_else(|| m.as_str().find('\\').unwrap_or(0), |i| i - 1)).collect();
    if starts.is_empty() {
        return s.into();
    }
    let (mut out, mut done) = (String::new(), 0);
    for (n, &from) in starts.iter().enumerate() {
        if from < done {
            continue;
        }
        let drive = if s[from..].starts_with('\\') { 0 } else { 2 };
        let stop = s[from + drive..].find(['"', '<', '>', '|', '*', '?', ':', '\r', '\n']).map_or(s.len(), |i| from + drive + i);
        let end = starts[n + 1..].iter().copied().find(|x| *x > from + drive).map_or(stop, |x| x.min(stop)).max(from + drive);
        let parts: Vec<&str> = SEP.split(&s[from + drive..end]).filter(|p| !p.is_empty()).collect();
        out += &s[done..from + drive];
        done = end;
        let common = drive > 0 && parts.first().is_some_and(|p| ["program files", "program files (x86)", "programdata", "windows"].contains(&p.to_lowercase().as_str()));
        match &parts[..] {
            _ if common => out += &s[from + drive..end],
            [] => out += r"\",
            // a user's own folder
            [users, _] if users.eq_ignore_ascii_case("users") => out += r"\Users\<user>",
            [one] if drive > 0 => out += &format!(r"\{one}"),
            [.., last] => out += &format!(r"{}…\{last}", if drive > 0 { r"\" } else { r"\\" }),
        }
    }
    (out + &s[done..]).into()
}

/// "John" and "Smith" of "Headphones (John Smith's AirPods)".
fn owner(device: &str) -> Vec<String> {
    let Some(end) = device.find("'s ").or_else(|| device.find("’s ")) else { return Vec::new() };
    let name = device[..end].rsplit('(').next().unwrap_or_default();
    name.split(|c: char| !c.is_alphanumeric() && c != '-').filter(|w| w.chars().any(char::is_alphabetic)).map(String::from).collect()
}

/// Who uses this PC, as far as Windows and the names of the devices tell.
fn known<'a>(devices: impl Iterator<Item = &'a str>) -> Vec<(String, &'static str)> {
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    let home = Path::new(&var("USERPROFILE")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut all = vec![(var("USERNAME"), "<user>"), (home, "<user>"), (var("COMPUTERNAME"), "<pc>"), (var("USERDOMAIN"), "<pc>")];
    all.extend(devices.flat_map(owner).map(|n| (n, "<owner>")));
    all
}

fn system_info(r: &[crate::audio::AudioDev], c: &[crate::audio::AudioDev]) -> String {
    let mut b = format!("{APP_NAME} {APP_VER} (Rust)\n");
    let v = crate::windows_version();
    b += &format!("Windows {}.{} build {}\n", v.0, v.1, v.2);
    b += &format!("UI language: {} (Windows: {})\n", i18n::lang(), i18n::system_lang());
    let hs = crate::headset::snapshot();
    b += &format!("Headset: {}, connected {}, powered {}, battery {}% (known {})\n", hs.dev_name, hs.connected, hs.powered, hs.batt_pct, hs.have_batt);
    for (kind, list) in [("output", r), ("capture", c)] {
        for x in list {
            b += &format!("{kind}: {}{}{}\n", x.name, if x.default { " [default]" } else { "" }, if x.is_virtual { " [virtual]" } else { "" });
        }
    }
    let (rt, mic, split) = crate::router::status(&config::get());
    b += &format!("routing: {rt:?}\nmic processing: {mic:?}\nsplit: {split:?}\n");
    for p in crate::vst::status() {
        b += &format!("vst: {} {}\n", p.name, p.err);
    }
    b
}

/// A zip on the desktop with the log, crash report, settings and system info; returns its path.
pub fn make() -> Result<String, String> {
    let desk = known_folder(&FOLDERID_Desktop).unwrap_or_else(|| util::data_dir().to_path_buf());
    let path = desk.join(format!("WeyrdRGB-report-{}.zip", util::file_stamp()));
    let mut c = config::get();
    for p in c.plugin_slots_mut() {
        p.state.clear(); // plugin state is large and tells nothing for diagnostics
    }
    let (outs, mics) = crate::audio::list_devices();
    let devices = outs.iter().chain(&mics).map(|d| d.name.as_str()).chain(c.out_devs.iter().map(|d| d.name.as_str()));
    let mut censor = Censor::new(known(devices));
    let mut files = Vec::new();
    for n in ["log.txt", "crash.txt"] {
        if let Ok(b) = fs::read(util::data_dir().join(n)) {
            files.push((n.to_string(), censor.text(&String::from_utf8_lossy(&b)).into_bytes()));
        }
    }
    if let Ok(b) = serde_json::to_value(&c).and_then(|v| serde_json::to_vec_pretty(&censor.json(v))) {
        files.push(("config.json".into(), b));
    }
    files.push(("system.txt".into(), format!("{NOTE}{}", censor.text(&system_info(&outs, &mics))).into_bytes()));
    fs::write(&path, png::zip(&files)).map_err(|e| e.to_string())?;
    let p = path.display().to_string();
    logf!("report saved: {p}");
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn censor() -> Censor {
        Censor::new([("max".into(), "<user>"), ("MAX-PC".into(), "<pc>"), ("Zoë".into(), "<owner>"), ("Іван".into(), "<owner>"), (String::new(), "<user>"), ("a".into(), "<user>")])
    }

    fn check(pairs: &[(&str, &str)]) {
        for (from, to) in pairs {
            assert_eq!(censor().text(from), *to, "{from}");
        }
    }

    #[test]
    fn names_go() {
        check(&[
            ("Max on max-pc, MAX.", "<user> on <pc>, <user>."),
            ("maximum, climax, max1 and max_backup", "maximum, climax, max1 and <user>_backup"),
            ("ІВАН і Іванна; ZOË's phone", "<owner> і Іванна; <owner>'s phone"),
            ("write to max.power+x@mail.example.com now", "write to <mail> now"),
        ]);
    }

    #[test]
    fn folders_go() {
        check(&[
            (r"settings folder: C:\Users\Max\AppData\Roaming\WeyrdRGB", r"settings folder: C:\…\WeyrdRGB"),
            (r"C:\Users\Somebody", r"C:\Users\<user>"),
            (r#"("D:\\My Family\\eq.vst3"), in 2 ch"#, r#"("D:\…\eq.vst3"), in 2 ch"#),
            (r"old C:/a b/x.exe → D:\c\y.exe: gone", r"old C:\…\x.exe → D:\…\y.exe: gone"),
            (r"C:\Program Files\WeyrdRGB\WeyrdRGB.exe", r"C:\Program Files\WeyrdRGB\WeyrdRGB.exe"),
            (r"from \\NAS\private\a.json", r"from \\…\a.json"),
            (r"at \\?\C:\Users\Jane Doe\AppData\x.dll", r"at \\?\C:\…\x.dll"),
            (r"D:\", r"D:\"),
            (r"page https://github.com/x/y at 12:30:05", r"page https://github.com/x/y at 12:30:05"),
        ]);
    }

    #[test]
    fn numbers_of_devices_go() {
        check(&[
            (r"failed to open \\?\hid#vid_1532&pid_0518&mi_02#8&2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}", r"failed to open \\?\hid#vid_1532&pid_0518&mi_02#<id 1>#{<id 2>}"),
            (r"USB\VID_1532&PID_0518\PM1234X", r"USB\VID_1532&PID_0518\<id 1>"),
            ("a0:b1:c2:d3:e4:f5 and A0:B1:C2:D3:E4:F5, 5c:1a:2b:3c:4d:5e", "<id 1> and <id 1>, <id 2>"),
            ("http://127.0.0.1:51234/?k=0123456789abcdef0123456789abcdef.", "http://127.0.0.1:51234/?k=<id 1>."),
            ("S-1-5-21-111-222-333-1001 at 192.168.1.20", "<id 1> at <address>"),
        ]);
    }

    #[test]
    fn what_helps_stays() {
        for s in [
            "2026-12-26 16:05:29 rgb: 7 devices, OpenRGB: connection timed out, through it: none",
            "SetDefaultEndpoint: 0x80070005, handle 0x00007ff61234abcd, r=0.30000001192092896",
            "Windows 10.0 build 26300, WebView2 143.0.3650.96, port 127.0.0.1:6742",
            "rgb: own driver for ASUS PRIME X570-PRO; “Warframe” closed Razer's library while in front",
            "command 0x3a(5): true; #8A2BFF #2 device; Corsair Vengeance RGB Pro #2",
        ] {
            assert_eq!(censor().text(s), s);
        }
    }

    #[test]
    fn one_number_for_one_id_in_settings_too() {
        let mut c = censor();
        assert_eq!(c.text("{0.0.0.00000000}.{087b5659-9d55-4dc7-9452-c57204a9fed0}"), "{0.0.0.00000000}.{<id 1>}");
        let v = c.json(serde_json::json!({ "outs": [{ "id": "{087B5659-9D55-4DC7-9452-C57204A9FED0}", "name": "Zoë's AirPods" }], "at": r"C:\Users\max\x\y.txt", "dev": { "Max's lamp": 5 }, "on": true }));
        assert_eq!(v, serde_json::json!({ "outs": [{ "id": "{<id 1>}", "name": "<owner>'s AirPods" }], "at": r"C:\…\y.txt", "dev": { "<user>'s lamp": 5 }, "on": true }));
    }

    #[test]
    fn owners_of_devices() {
        assert_eq!(["Headphones (John Smith's AirPods)", "Zoë’s Buds", "Speakers (Realtek)", "'s x"].map(owner), [vec!["John", "Smith"], vec!["Zoë"], vec![], vec![]]);
        let mut c = Censor::new(known(["AirPods (John Smith's AirPods)"].into_iter()));
        assert_eq!(c.text("output: AirPods (John Smith's AirPods)"), "output: AirPods (<owner> <owner>'s AirPods)");
    }
}
