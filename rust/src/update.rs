//! HTTPS downloads through WinHTTP (TLS and the proxy settings come from Windows) and restarting the app.

use std::{ffi::c_void, fs};

use windows::{
    Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{APP_VER, logf};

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
    std::process::Command::new(&cur).arg("--after-update").arg(std::process::id().to_string()).spawn().map_err(|e| e.to_string())?;
    logf!("restart: a new copy started");
    Ok(())
}

/// (the new copy, before anything else) The previous copy is still quitting: waited for (it holds the
/// single-copy mutex), its renamed exe removed after.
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
    if let Ok(cur) = std::env::current_exe() {
        let _ = fs::remove_file(format!("{}.old", cur.display()));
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
