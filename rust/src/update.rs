//! Updates from the releases on GitHub, HTTPS downloads through WinHTTP (TLS and the proxy settings come from
//! Windows) and restarting the app. A new release is looked for once a day (can be turned off) and on
//! request; it is installed only when the user says so.

use std::{
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use windows::{
    Win32::Security::Cryptography::{
        BCRYPT_ECCKEY_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
        BCryptDestroyKey, BCryptHash, BCryptImportKeyPair, BCryptVerifySignature,
    },
    Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{APP_NAME, APP_VER, config, logf, rgb::service::setup, server, util};

/// The page of the latest release (listed in server::OPEN_URLS).
pub const RELEASES_PAGE: &str = "https://github.com/pfchrono/WeyrdRGB/releases/latest";
const API_PATH: &str = "/repos/pfchrono/WeyrdRGB/releases/latest";
/// Where the release files lie on github.com (the exe is taken only from there).
const DOWNLOADS: &str = "/pfchrono/WeyrdRGB/releases/download/";
/// A release description is a few KB; anything far larger is not that answer.
const MAX_BODY: usize = 1 << 20;
const HOUR: Duration = Duration::from_secs(3600);

/// A newer release: its version, the path of its exe on github.com and the SHA-256 GitHub gives for it.
#[derive(Clone, Debug, PartialEq)]
struct Release {
    ver: String,
    exe: String,
    sha256: String,
}

static FOUND: Mutex<Option<Release>> = Mutex::new(None);
/// Held while the exe is being replaced; true once it was (this copy is quitting then).
static REPLACED: Mutex<bool> = Mutex::new(false);

fn found() -> Option<Release> {
    FOUND.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// The version of the newer release found, "" — none known.
pub fn newer() -> String {
    found().map(|r| r.ver).unwrap_or_default()
}

/// Looks for a new release a minute after the start and then once a day (after an hour when that failed).
/// Having run for that minute, this version works: the one before it is not needed any more.
pub fn start() {
    if cfg!(debug_assertions) {
        return;
    }
    std::thread::spawn(|| {
        let mut last: Option<(Instant, Duration)> = None;
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if last.is_none() {
                remove_old();
            }
            if config::with(|c| c.updates) && last.is_none_or(|(t, wait)| t.elapsed() >= wait) {
                last = Some((Instant::now(), if check().is_ok() { 24 * HOUR } else { HOUR }));
            }
        }
    });
}

/// (the installed copy cannot: its next update does it)
fn remove_old() {
    if let (Ok(false), Ok(cur)) = (REPLACED.try_lock().as_deref(), std::env::current_exe()) {
        let _ = fs::remove_file(format!("{}.old", cur.display()));
    }
}

/// (any thread; blocks for up to ~20 s) The version of a newer release, "" when this one is the newest.
pub fn check() -> Result<String, String> {
    let r = latest();
    logf!("update check: {r:?}");
    let r = r?;
    *FOUND.lock().unwrap_or_else(|p| p.into_inner()) = r;
    server::notify_subs();
    Ok(newer())
}

fn latest() -> Result<Option<Release>, String> {
    let body = match get_bytes("api.github.com", API_PATH, MAX_BODY) {
        Err(e) if e == "HTTP 404" => return Err("no release published yet".into()),
        r => r?,
    };
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    parse(&v, APP_VER)
}

/// The release GitHub describes when it is newer than `cur`; an error when its exe is not there (yet).
fn parse(v: &serde_json::Value, cur: &str) -> Result<Option<Release>, String> {
    let ver = v["tag_name"].as_str().unwrap_or("").trim().trim_start_matches('v').to_string();
    if ver.is_empty() || !ver.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)) {
        return Err("odd answer from GitHub".into());
    }
    if !crate::version::newer(&ver, cur) {
        return Ok(None);
    }
    let name = format!("{APP_NAME}-{ver}.exe");
    let a = v["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name.as_str()).ok_or("the release has no exe yet")?;
    let exe = a["browser_download_url"].as_str().and_then(|u| u.strip_prefix("https://github.com")).filter(|p| p.starts_with(DOWNLOADS)).ok_or("odd download address")?;
    let sha256 = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|d| d.len() == 64).ok_or("the release has no checksum")?;
    Ok(Some(Release { ver, exe: exe.into(), sha256: sha256.to_ascii_lowercase() }))
}

fn hash(data: &[u8]) -> Result<[u8; 32], String> {
    let mut h = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut h) }.ok().map_err(|e| e.to_string())?;
    Ok(h)
}

pub fn sha256(data: &[u8]) -> Result<String, String> {
    Ok(hash(data)?.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whose updates are taken: X and Y of a P-256 key (tools/sign.ps1 -NewKey), so that someone who gets into the
/// GitHub account cannot update anyone. Empty: no key was made yet, only GitHub's checksum counts.
const TRUSTED: &str = include_str!("../../assets/update.pub");

/// In the errors about it.
const SIGNATURE: &str = "signature of the update";

/// 128 hex digits.
fn hex64(s: &str) -> Option<[u8; 64]> {
    let s = s.trim().as_bytes();
    if s.len() != 128 {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = [0; 64];
    for (o, p) in out.iter_mut().zip(s.chunks(2)) {
        *o = digit(p[0])? << 4 | digit(p[1])?;
    }
    Some(out)
}

/// Is `sig` (ECDSA, r and s) the owner's of `key` for this version with this checksum? The version is part of
/// what is signed: an older exe cannot be passed off as a new one.
fn signed(key: &str, ver: &str, sha256: &str, sig: &str) -> bool {
    let (Some(key), Some(sig)) = (hex64(key), hex64(sig)) else { return false };
    let Ok(digest) = hash(format!("WeyrdRGB update\n{ver}\n{sha256}\n").as_bytes()) else { return false };
    let head = BCRYPT_ECCKEY_BLOB { dwMagic: BCRYPT_ECDSA_PUBLIC_P256_MAGIC, cbKey: 32 };
    let blob = [&head.dwMagic.to_le_bytes()[..], &head.cbKey.to_le_bytes(), &key].concat();
    let mut k = BCRYPT_KEY_HANDLE::default();
    unsafe {
        if BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPUBLIC_BLOB, &mut k, &blob, 0).is_err() {
            return false;
        }
        let ok = BCryptVerifySignature(k, None, &digest, &sig, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(k);
        ok
    }
}

/// (any thread; blocks while downloading) Puts the release's exe in place of the running one (which can be
/// renamed, not overwritten) and starts it; the new copy waits for this one to quit (main:
/// --after-update). The caller quits then. Err — nothing changed. The installed copy lies where only
/// administrators write: an elevated copy of it does the replacing.
pub fn install() -> Result<(), String> {
    let mut replaced = REPLACED.try_lock().map_err(|_| "already updating")?;
    if *replaced {
        return Err("already restarting".into());
    }
    let r = found().ok_or("no update found")?;
    let cur = std::env::current_exe().map_err(|e| e.to_string())?;
    if setup::installed() {
        match crate::apo::run_elevated(&cur.to_string_lossy(), &format!("{ELEVATED_ARG} {}", r.ver)) {
            Some(0) => {}
            None => return Err("Windows did not get your permission".into()),
            Some(5) => return Err("the signature of the update is missing or wrong: not installed".into()),
            Some(3) => return Err("the download failed or is damaged".into()),
            Some(c) => return Err(format!("the program could not be replaced ({c})")),
        }
        *replaced = true;
        start_copy(&cur).map_err(|e| format!("updated, but not restarted: {e}"))?;
    } else {
        put(&cur, &r, &download(&r)?, start_copy)?;
        *replaced = true;
    }
    logf!("update: {APP_VER} → {} in place, restarting", r.ver);
    Ok(())
}

pub const ELEVATED_ARG: &str = "--update";
/// The new exe is started with it before the old one is given up.
pub const CHECK_ARG: &str = "--check";

/// (the elevated copy of the installed app) Asks GitHub itself and takes nothing from the user's folders, where
/// another program could change it. `ver` is what the user agreed to. 0 — done, 2 — bad request, 3 — the
/// download, 4 — files, 5 — the signature.
pub fn elevated(ver: &str) -> i32 {
    if !setup::installed() {
        return 2;
    }
    let Ok(cur) = std::env::current_exe() else { return 4 };
    let Ok(Some(r)) = latest() else { return 3 };
    if r.ver != ver {
        return 3;
    }
    let body = match download(&r) {
        Ok(b) => b,
        Err(e) => {
            logf!("update to {ver}: {e}");
            return if e.contains(SIGNATURE) { 5 } else { 3 };
        }
    };
    let starts = |exe: &Path| match std::process::Command::new(exe).arg(CHECK_ARG).status() {
        Ok(s) if s.success() => Ok(()),
        r => Err(format!("the new version does not start: {r:?}")),
    };
    if put(&cur, &r, &body, starts).is_err() {
        return 4;
    }
    // the version in the list of installed apps
    if util::reg_open_hklm64(crate::adopt::ENTRY).is_some()
        && let Some(k) = util::reg_create_hklm64(crate::adopt::ENTRY)
    {
        k.set_string("DisplayVersion", ver);
        k.set_string("DisplayName", &format!("{APP_NAME} {ver}"));
    }
    // the light service gets the new version with the same permission; if not, the window offers it
    if crate::rgb::conflicts::light_service() {
        let _ = std::process::Command::new(&cur).args([crate::rgb::conflicts::ELEVATED_ARG, "lights-install"]).status();
    }
    0
}

fn download(r: &Release) -> Result<Vec<u8>, String> {
    let body = get_bytes("github.com", &r.exe, 64 << 20)?;
    if !body.starts_with(b"MZ") || sha256(&body)? != r.sha256 {
        return Err("the download is damaged".into());
    }
    if !TRUSTED.trim().is_empty() {
        let sig = get_bytes("github.com", &format!("{}.sig", r.exe), 1024).map_err(|e| format!("no {SIGNATURE}: {e}"))?;
        if !signed(TRUSTED, &r.ver, &r.sha256, &String::from_utf8_lossy(&sig)) {
            return Err(format!("wrong {SIGNATURE}, not installed"));
        }
    }
    Ok(body)
}

/// A free name for the exe that is replaced: an older one may still run in another user's session.
fn old_name(cur: &Path) -> PathBuf {
    let name = |i: u32| PathBuf::from(format!("{}.old{}", cur.display(), if i == 0 { String::new() } else { i.to_string() }));
    (0..9).map(name).find(|p| !p.exists() || fs::remove_file(p).is_ok()).unwrap_or_else(|| name(9))
}

fn put(cur: &Path, r: &Release, body: &[u8], start: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let new = PathBuf::from(format!("{}.new", cur.display()));
    let old = old_name(cur);
    let done = fs::write(&new, body).map_err(|e| format!("{}: {e}", new.display())).and_then(|_| {
        // the version inside the file, not just its name
        let n = new.to_string_lossy();
        let info = |what: &str| crate::appinfo::file_string_info(&n, what);
        if info("ProductName") != APP_NAME || info("ProductVersion") != r.ver {
            return Err("the download is not the expected version".into());
        }
        swap(cur, &new, &old, start)
    });
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

/// `new` in place of `cur`, which is kept as `old`; put back when the new one does not start.
fn swap(cur: &Path, new: &Path, old: &Path, start: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let _ = fs::remove_file(old);
    fs::rename(cur, old).map_err(|e| format!("{}: {e}", cur.display()))?;
    let started = fs::rename(new, cur).map_err(|e| e.to_string()).and_then(|_| start(cur));
    if started.is_err() {
        let _ = fs::rename(cur, new);
        let _ = fs::rename(old, cur);
    }
    started
}

fn start_copy(exe: &Path) -> Result<(), String> {
    std::process::Command::new(exe).arg("--after-update").arg(std::process::id().to_string()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Starts a new copy of the running exe that waits for this one to quit (main: --after-update) and shows
/// its window; the caller quits then. Frees what cannot be unloaded from a running process (the NVIDIA
/// libraries).
pub fn restart() -> Result<(), String> {
    let cur = std::env::current_exe().map_err(|e| e.to_string())?;
    start_copy(&cur)?;
    logf!("restart: a new copy started");
    Ok(())
}

/// (the new copy, before anything else) The previous copy is still quitting: waited for (it holds the
/// single-copy mutex). Its renamed exe stays until this one has run for a minute (start).
pub fn after_update(pid: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, 60_000);
            let _ = CloseHandle(h);
        }
    }
}

/// An open HTTPS GET with the answer received (status 200); the session and the connection live as
/// long as the request.
struct Get {
    _ses: Handle,
    _con: Handle,
    req: Handle,
}

fn get(host: &str, path: &str, accept: &str) -> Result<Get, String> {
    unsafe {
        let agent = HSTRING::from(format!("WeyrdRGB/{APP_VER}"));
        let ses = Handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if ses.0.is_null() {
            return Err("WinHttpOpen".into());
        }
        let _ = WinHttpSetTimeouts(ses.0, 5000, 5000, 5000, 8000);
        let con = Handle(WinHttpConnect(ses.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if con.0.is_null() {
            return Err("WinHttpConnect".into());
        }
        // redirects (to a download host) are followed by WinHTTP itself
        let req = Handle(WinHttpOpenRequest(con.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() {
            return Err("WinHttpOpenRequest".into());
        }
        let headers: Vec<u16> = format!("Accept: {accept}
").encode_utf16().collect();
        WinHttpSendRequest(req.0, Some(&headers), None, 0, 0, 0).and_then(|_| WinHttpReceiveResponse(req.0, std::ptr::null_mut())).map_err(|e| e.to_string())?;
        let (mut code, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut c_void), &mut len, std::ptr::null_mut())
            .map_err(|e| e.to_string())?;
        if code != 200 {
            return Err(format!("HTTP {code}"));
        }
        Ok(Get { _ses: ses, _con: con, req })
    }
}

impl Get {
    /// The next piece of the body into buf; 0 at the end.
    fn read(&self, buf: &mut [u8]) -> Result<usize, String> {
        let mut n = 0u32;
        unsafe { WinHttpReadData(self.req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n) }.map_err(|e| e.to_string())?;
        Ok(n as usize)
    }
}

/// (any thread; blocks) A whole file over HTTPS, at most `max` bytes.
pub fn get_bytes(host: &str, path: &str, max: usize) -> Result<Vec<u8>, String> {
    let g = get(host, path, "*/*")?;
    let mut body = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = g.read(&mut buf)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
        if body.len() > max {
            return Err("larger than expected".into());
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(tag: &str, url: &str, digest: &str) -> serde_json::Value {
        json!({ "tag_name": tag, "assets": [{ "name": "WeyrdRGB-0.3.0-setup.exe" }, { "name": "WeyrdRGB-0.3.0.exe", "browser_download_url": url, "digest": digest }] })
    }

    #[test]
    fn a_newer_release_is_found() {
        let url = "https://github.com/pfchrono/WeyrdRGB/releases/download/v0.3.0/WeyrdRGB-0.3.0.exe";
        let sum = format!("sha256:{}", "AB".repeat(32));
        let v = answer("v0.3.0", url, &sum);
        let r = parse(&v, "0.2.0").unwrap().unwrap();
        assert_eq!((r.ver.as_str(), r.exe.as_str(), r.sha256), ("0.3.0", &url[18..], "ab".repeat(32)));
        assert_eq!(parse(&v, "0.3.0"), Ok(None));
        assert!(parse(&answer("v0.3.0", "https://github.com/someone/else/x.exe", &sum), "0.2.0").is_err());
        assert!(parse(&answer("v0.3.0", url, ""), "0.2.0").is_err());
        assert!(parse(&answer("v0.4.0", url, &sum), "0.2.0").is_err()); // its exe is not there yet
        assert!(parse(&json!({ "message": "?" }), "0.2.0").is_err());
    }

    #[test]
    fn a_new_exe_that_does_not_start_is_taken_back() {
        let dir = std::env::temp_dir().join(format!("weyrdrgb-swap-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let [cur, new, old] = ["a.exe", "a.exe.new", "a.exe.old"].map(|n| dir.join(n));
        let read = |p: &Path| fs::read_to_string(p).unwrap_or_default();
        for (p, t) in [(&cur, "1"), (&new, "2"), (&old, "0")] {
            fs::write(p, t).unwrap();
        }
        assert!(swap(&cur, &new, &old, |_| Err("no".into())).is_err());
        assert_eq!((read(&cur), read(&new)), ("1".into(), "2".into()));
        assert_eq!(swap(&cur, &new, &old, |p| if read(p) == "2" { Ok(()) } else { Err("?".into()) }), Ok(()));
        assert_eq!((read(&cur), read(&old), new.exists()), ("2".into(), "1".into(), false));
        assert!(swap(&cur, &new, &old, |_| Ok(())).is_err()); // nothing to put in: the program stays
        assert_eq!(read(&cur), "2");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn checksum() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Made with tools/sign.ps1's way of signing and a key thrown away since.
    #[test]
    fn only_the_right_signature() {
        const KEY: &str = "c37ffa5e2a41b6737bbcf00a8817d68a5132ac86a53a227502340967ce82fbd9e20082253971948dd4d8915f4fa8da14e111a20aed4e7dcf12a73498ca52c6f1";
        const SIG: &str = "c6d98241a8c3f2080573fabfdbc916f201fb99e039c58319640ff9fd92cca33e6fe3f0ee713ed02aebb0da94f7895aa786f1e2ce12d14a5c623659849b24d2f8";
        let sum = "ab".repeat(32);
        assert!(signed(KEY, "1.2.3", &sum, SIG) && signed(&format!("{KEY}\n"), "1.2.3", &sum, &format!("{SIG}\r\n")));
        assert!(!signed(KEY, "1.2.4", &sum, SIG) && !signed(KEY, "1.2.3", &"ac".repeat(32), SIG));
        let other = |s: &str| format!("{}{}", if s.starts_with('c') { 'd' } else { 'c' }, &s[1..]);
        assert!(!signed(KEY, "1.2.3", &sum, &other(SIG)) && !signed(&other(KEY), "1.2.3", &sum, SIG));
        for bad in ["", "00", &"0".repeat(128), &"é".repeat(64), &SIG[..126]] {
            assert!(!signed(KEY, "1.2.3", &sum, bad) && !signed(bad, "1.2.3", &sum, SIG), "{bad}");
        }
    }

    /// The key in the app is a whole one or none.
    #[test]
    fn the_key_in_the_app() {
        assert!(TRUSTED.trim().is_empty() || hex64(TRUSTED).is_some());
    }

    /// The packed exe of this version against the key in the app: `cargo test real_signature -- --ignored`.
    #[test]
    #[ignore]
    fn real_signature() {
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../{APP_NAME}-{APP_VER}.exe"));
        let sum = sha256(&fs::read(&exe).unwrap()).unwrap();
        let sig = fs::read_to_string(format!("{}.sig", exe.display())).unwrap();
        assert!(signed(TRUSTED, APP_VER, &sum, &sig));
        assert!(!signed(TRUSTED, "99.0.0", &sum, &sig) && !signed(TRUSTED, APP_VER, &"0".repeat(64), &sig));
    }

    /// Asks GitHub: `cargo test real_check -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_check() {
        println!("{:?}", latest());
    }
}
