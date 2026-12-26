//! A minimal WASAPI wrapper for routing: capture (from a microphone or as a loopback of an output
//! device — this is how virtual cables are read) and output. All calls — from a thread with COM
//! (MTA) initialized.

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Media::Audio::{AUDCLNT_SHAREMODE_SHARED, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, WAVEFORMATEX},
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject},
        },
    },
    core::{HSTRING, w},
};

use crate::dsp::{SampleFmt, scratch};

const STREAM_LOOPBACK: u32 = 0x0002_0000;
const STREAM_EVENT: u32 = 0x0004_0000;
const STREAM_NO_PERSIST: u32 = 0x0008_0000;
const BUF_SILENT: u32 = 0x2;
/// the device dropped data before this packet (the thread came too late)
const BUF_GAP: u32 = 0x1;

pub fn hr_err(what: &str, e: &windows::core::Error) -> String {
    format!("{what}: 0x{:08x}", e.code().0 as u32)
}

/// A clear explanation of typical device errors (Ukrainian text — translated by the window).
pub fn err_hint(err: &str) -> &'static str {
    if err.contains("0x8889000a") {
        "Пристрій зайнятий: його вже використовує інша програма або той самий кабель."
    } else if err.contains("device not found") || err.contains("0x88890004") {
        "Пристрій не знайдено — можливо, його від'єднано або вимкнено."
    } else if err.contains("feedback") {
        "Вивід не може бути тим самим пристроєм, що й вхід."
    } else if err.contains("mic input is a virtual cable") {
        "Мікрофоном обрано віртуальний кабель — оберіть справжній мікрофон."
    } else if err.contains("unsupported device format") || err.contains("0x88890008") {
        "Непідтримуваний формат пристрою."
    } else {
        ""
    }
}

/// Reads WAVEFORMATEX / WAVEFORMATEXTENSIBLE; false — a format the app cannot handle.
fn parse_wave_format(p: *const WAVEFORMATEX) -> (SampleFmt, bool) {
    let b = unsafe { std::slice::from_raw_parts(p as *const u8, 18) };
    let u16at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let tag = u16at(0);
    let mut f = SampleFmt {
        channels: u16at(2) as usize,
        rate: u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        block: u16at(12) as usize,
        bits: u16at(14) as u32,
        float: false,
    };
    let cb = u16at(16);
    match tag {
        3 => f.float = true,
        1 => {}
        0xFFFE => {
            if cb < 22 {
                return (f, false);
            }
            let x = unsafe { std::slice::from_raw_parts(p as *const u8, 40) };
            let valid = u16::from_le_bytes([x[18], x[19]]);
            if valid > 0 {
                f.bits = valid as u32;
            }
            match u32::from_le_bytes([x[24], x[25], x[26], x[27]]) {
                3 => f.float = true,
                1 => {}
                _ => return (f, false),
            }
        }
        _ => return (f, false),
    }
    if f.float && f.bits != 32 {
        return (f, false);
    }
    let ok = f.channels > 0 && f.channels <= 16 && f.rate >= 8000 && f.block > 0;
    (f, ok)
}

pub struct Client {
    pub dev: IMMDevice,
    client: IAudioClient,
    rc: Option<IAudioRenderClient>,
    cc: Option<IAudioCaptureClient>,
    event: HANDLE,
    pub fmt: SampleFmt,
    pub buf_frames: u32,
    /// the Windows audio engine period, frames
    pub period: u32,
}

/// Opens a device by id. render — output; loopback — capture of what plays on an output device;
/// otherwise — normal recording (a microphone).
pub fn open(en: &IMMDeviceEnumerator, id: &str, render: bool, loopback: bool) -> Result<Client, String> {
    let dev = unsafe { en.GetDevice(&HSTRING::from(id)) }.map_err(|e| hr_err("device not found", &e))?;
    let client: IAudioClient = unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|e| hr_err("Activate", &e))?;
    let wfx = unsafe { client.GetMixFormat() }.map_err(|e| hr_err("GetMixFormat", &e))?;
    if wfx.is_null() {
        return Err("GetMixFormat: null".into());
    }
    struct Free(*mut WAVEFORMATEX);
    impl Drop for Free {
        fn drop(&mut self) {
            unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
        }
    }
    let _free = Free(wfx);
    let (f, ok) = parse_wave_format(wfx);
    if !ok {
        return Err(format!("unsupported device format ({} ch, {} Hz, {} bit)", f.channels, f.rate, f.bits));
    }
    let mut flags = STREAM_NO_PERSIST;
    let mut dur = 200_000i64; // 20 ms (100 ns units)
    // output and a microphone wake their thread by event when data is due; loopback capture is
    // polled (its events are not reliable on every Windows 10)
    if render {
        flags |= STREAM_EVENT;
    } else {
        dur = 1_000_000; // 100 ms: room for a thread that comes late under a heavy load; packets are read as they come, no latency
        if loopback {
            flags |= STREAM_LOOPBACK;
        } else {
            flags |= STREAM_EVENT;
        }
    }
    unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, dur, 0, wfx, None) }.map_err(|e| hr_err("Initialize", &e))?;
    let buf_frames = unsafe { client.GetBufferSize() }.unwrap_or(0);
    let (mut def_period, mut min_period) = (0i64, 0i64);
    let mut period = 0u32;
    if unsafe { client.GetDevicePeriod(Some(&mut def_period), Some(&mut min_period)) }.is_ok() && def_period > 0 {
        period = (def_period * f.rate as i64 / 10_000_000) as u32;
    }
    if period == 0 || period > buf_frames {
        period = buf_frames / 2;
    }
    let mut c = Client { dev, client, rc: None, cc: None, event: HANDLE::default(), fmt: f, buf_frames, period };
    if render || !loopback {
        c.event = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| hr_err("CreateEvent", &e))?;
        unsafe { c.client.SetEventHandle(c.event) }.map_err(|e| hr_err("SetEventHandle", &e))?;
    }
    if render {
        c.rc = Some(unsafe { c.client.GetService() }.map_err(|e| hr_err("GetService", &e))?);
    } else {
        c.cc = Some(unsafe { c.client.GetService() }.map_err(|e| hr_err("GetService", &e))?);
    }
    Ok(c)
}

impl Client {
    /// prefill — frames of silence put ahead for output (0 — the whole buffer).
    pub fn start(&self, mut prefill: u32) -> Result<(), String> {
        if let Some(rc) = &self.rc {
            // a bit of silence before the start so the engine has something to play
            if prefill == 0 || prefill > self.buf_frames {
                prefill = self.buf_frames;
            }
            unsafe {
                if rc.GetBuffer(prefill).is_ok() {
                    let _ = rc.ReleaseBuffer(prefill, BUF_SILENT);
                }
            }
        }
        unsafe { self.client.Start() }.map_err(|e| hr_err("Start", &e))
    }

    pub fn padding(&self) -> windows::core::Result<u32> {
        unsafe { self.client.GetCurrentPadding() }
    }

    /// The stream wakes its thread by event (output, a microphone), not by polling.
    pub fn evented(&self) -> bool {
        !self.event.is_invalid()
    }

    /// Waits for the stream event (up to ms).
    pub fn wait(&self, ms: u32) {
        unsafe {
            WaitForSingleObject(self.event, ms);
        }
    }

    /// Writes n frames that fill produces (f32, the device channels).
    pub fn render_frames(&self, n: u32, tmp: &mut Vec<f32>, fill: impl FnOnce(&mut [f32], usize)) -> windows::core::Result<()> {
        let Some(rc) = &self.rc else { return Ok(()) };
        if n == 0 {
            return Ok(()); // GetBuffer gives no memory for nothing
        }
        let data = unsafe { rc.GetBuffer(n) }?;
        let buf = scratch(tmp, n as usize * self.fmt.channels);
        fill(buf, n as usize);
        let dst = unsafe { std::slice::from_raw_parts_mut(data, n as usize * self.fmt.block) };
        self.fmt.from_float(dst, buf, n as usize);
        unsafe { rc.ReleaseBuffer(n, 0) }
    }

    /// Reads all ready packets; f gets f32 (the device channels) and the frame count. Returns how many
    /// came after a gap (the device dropped data the thread was too late for).
    pub fn capture_all(&self, tmp: &mut Vec<f32>, mut f: impl FnMut(&mut [f32], usize)) -> windows::core::Result<u32> {
        let Some(cc) = &self.cc else { return Ok(0) };
        let mut gaps = 0;
        loop {
            if unsafe { cc.GetNextPacketSize() }? == 0 {
                return Ok(gaps);
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
            unsafe { cc.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }?;
            if flags & BUF_GAP != 0 {
                gaps += 1;
            }
            if frames > 0 {
                let n = frames as usize * self.fmt.channels;
                let buf = scratch(tmp, n);
                if flags & BUF_SILENT != 0 || data.is_null() {
                    buf.fill(0.0);
                } else {
                    let src = unsafe { std::slice::from_raw_parts(data, frames as usize * self.fmt.block) };
                    self.fmt.to_float(buf, src, frames as usize);
                }
                f(buf, frames as usize);
            }
            unsafe { cc.ReleaseBuffer(frames) }?;
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            if !self.event.is_invalid() {
                let _ = CloseHandle(self.event);
            }
        }
    }
}

/// A thread for sound: COM (MTA) and the "Pro Audio" priority. Dropped last on the thread (declare
/// it first) so all COM objects are gone before COM is uninitialized.
pub struct AudioThread(Option<HANDLE>);

pub fn audio_thread() -> AudioThread {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut idx = 0u32;
        AudioThread(AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut idx).ok())
    }
}

impl Drop for AudioThread {
    fn drop(&mut self) {
        unsafe {
            if let Some(h) = self.0 {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
            CoUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::ISimpleAudioVolume;

    /// What a capture of one program's own sound gives while that program is turned down or muted, and how
    /// late it comes. This process plays a faint tone to an output nobody listens to and captures itself:
    /// WEYRDRGB_TAP_OUT=<endpoint id> cargo test tap_turned_down -- --ignored --nocapture
    #[test]
    #[ignore]
    fn tap_turned_down() {
        let Ok(id) = std::env::var("WEYRDRGB_TAP_OUT") else { return };
        let _t = audio_thread();
        let en: IMMDeviceEnumerator = unsafe { windows::Win32::System::Com::CoCreateInstance(&windows::Win32::Media::Audio::MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        let out = open(&en, &id, true, false).unwrap();
        let vol: ISimpleAudioVolume = unsafe { out.client.GetService() }.unwrap();
        let (rate, ch) = (out.fmt.rate as f64, out.fmt.channels);
        println!("output {rate} Hz, {ch} channels, period {} frames", out.period);
        let tap = crate::audio::procmeter::activate(std::process::id()).unwrap();
        let wf = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 48000 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        unsafe { tap.Initialize(AUDCLNT_SHAREMODE_SHARED, STREAM_LOOPBACK | STREAM_EVENT, 200_000, 0, &wf, None) }.unwrap();
        let ev = unsafe { CreateEventW(None, false, false, None) }.unwrap();
        unsafe { tap.SetEventHandle(ev) }.unwrap();
        let cc: IAudioCaptureClient = unsafe { tap.GetService() }.unwrap();
        out.start(0).unwrap();
        unsafe { tap.Start() }.unwrap();
        let (mut tmp, mut n) = (Vec::new(), 0u64);
        const AMP: f64 = 0.01;
        for (level, mute) in [(1.0f32, false), (0.01, false), (0.0001, false), (0.000001, false), (1.0, true), (1.0, false)] {
            unsafe {
                vol.SetMasterVolume(level, std::ptr::null()).unwrap();
                vol.SetMute(mute, std::ptr::null()).unwrap();
            }
            // a second of tone, the level and the purity measured over the second half; then silence and a
            // tone again for the delay
            let (t0, mut sq, mut re, mut im, mut cnt) = (Instant::now(), 0f64, 0f64, 0f64, 0u64);
            let (mut on_at, mut heard): (Option<Instant>, Option<Duration>) = (None, None);
            while t0.elapsed() < Duration::from_millis(1800) {
                unsafe { WaitForSingleObject(ev, 5) };
                let el = t0.elapsed().as_millis();
                let tone = el < 1000 || el >= 1400;
                let free = out.buf_frames - out.padding().unwrap();
                if free >= out.period {
                    if el >= 1400 && on_at.is_none() {
                        on_at = Some(Instant::now());
                    }
                    out.render_frames(free, &mut tmp, |b, k| {
                        for i in 0..k {
                            let v = if tone { (AMP * (std::f64::consts::TAU * 1000.0 * (n + i as u64) as f64 / rate).sin()) as f32 } else { 0.0 };
                            b[i * ch..(i + 1) * ch].fill(v);
                        }
                    })
                    .unwrap();
                    n += free as u64;
                }
                while unsafe { cc.GetNextPacketSize() }.unwrap() > 0 {
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                    unsafe { cc.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.unwrap();
                    if frames > 0 && !data.is_null() && flags & BUF_SILENT == 0 {
                        let s = unsafe { std::slice::from_raw_parts(data as *const f32, frames as usize * 2) };
                        if (500..950).contains(&el) {
                            for f in s.chunks(2) {
                                let (v, a) = (f[0] as f64, std::f64::consts::TAU * 1000.0 * cnt as f64 / 48000.0);
                                (sq, re, im, cnt) = (sq + v * v, re + v * a.cos(), im + v * a.sin(), cnt + 1);
                            }
                        }
                        if let (Some(at), None) = (on_at, heard) {
                            if s.iter().any(|v| v.abs() as f64 > AMP * level as f64 * 0.1) {
                                heard = Some(at.elapsed());
                            }
                        }
                    }
                    unsafe { cc.ReleaseBuffer(frames) }.unwrap();
                }
            }
            let k = cnt.max(1) as f64;
            let (rms, tone) = ((sq / k).sqrt(), 2.0 * (re * re + im * im).sqrt() / k);
            let noise = (sq / k - tone * tone / 2.0).max(0.0).sqrt();
            println!("volume {level} mute {mute}: tone {tone:.3e} (played {AMP}), rest {:.0} dB below, {cnt} frames, heard after {heard:?} (own buffer {} frames)", 20.0 * (rms / noise.max(1e-30)).log10(), out.buf_frames);
        }
    }
    /// How late a program's own sound comes, beside the loopback of the whole output (how cables are read):
    /// WEYRDRGB_TAP_OUT=<endpoint id> cargo test tap_delay -- --ignored --nocapture
    #[test]
    #[ignore]
    fn tap_delay() {
        let Ok(id) = std::env::var("WEYRDRGB_TAP_OUT") else { return };
        let _t = audio_thread();
        let en: IMMDeviceEnumerator = unsafe { windows::Win32::System::Com::CoCreateInstance(&windows::Win32::Media::Audio::MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        for buf in [0i64, 50_000, 200_000, -1] {
            let out = open(&en, &id, true, false).unwrap();
            let ch = out.fmt.channels;
            let tap = if buf < 0 {
                unsafe { out.dev.Activate::<IAudioClient>(CLSCTX_ALL, None) }.unwrap()
            } else {
                crate::audio::procmeter::activate(std::process::id()).unwrap()
            };
            let wf = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 48000 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
            let r = unsafe { tap.Initialize(AUDCLNT_SHAREMODE_SHARED, STREAM_LOOPBACK | if buf < 0 { 0 } else { STREAM_EVENT }, buf.max(0), 0, &wf, None) };
            if let Err(e) = r {
                println!("buffer {buf}: {e}");
                continue;
            }
            let ev = unsafe { CreateEventW(None, false, false, None) }.unwrap();
            if buf >= 0 {
                unsafe { tap.SetEventHandle(ev) }.unwrap();
            }
            let cc: IAudioCaptureClient = unsafe { tap.GetService() }.unwrap();
            out.start(out.period).unwrap();
            unsafe { tap.Start() }.unwrap();
            let (t0, mut tmp, mut got, mut size) = (Instant::now(), Vec::new(), Vec::new(), 0u32);
            let (mut next, mut sent): (Duration, Option<Instant>) = (Duration::from_millis(400), None);
            while t0.elapsed() < Duration::from_secs(8) {
                unsafe { WaitForSingleObject(ev, 1) };
                // one period ahead at most, as a game would
                if out.padding().unwrap() < out.period {
                    let click = sent.is_none() && t0.elapsed() >= next;
                    if click {
                        (sent, next) = (Some(Instant::now()), t0.elapsed() + Duration::from_millis(237));
                    }
                    out.render_frames(out.period, &mut tmp, |b, _| {
                        b.fill(0.0);
                        if click {
                            b[..ch * 8].fill(0.01);
                        }
                    })
                    .unwrap();
                }
                while unsafe { cc.GetNextPacketSize() }.unwrap() > 0 {
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                    unsafe { cc.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.unwrap();
                    size = size.max(frames);
                    if frames > 0 && !data.is_null() && flags & BUF_SILENT == 0 {
                        let s = unsafe { std::slice::from_raw_parts(data as *const f32, frames as usize * 2) };
                        if s.iter().any(|v| v.abs() > 0.002) {
                            if let Some(at) = sent.take() {
                                got.push(at.elapsed().as_secs_f64() * 1e3);
                            }
                        }
                    }
                    unsafe { cc.ReleaseBuffer(frames) }.unwrap();
                }
                if sent.is_some_and(|t| t.elapsed() > Duration::from_millis(200)) {
                    sent = None;
                }
            }
            got.sort_by(f64::total_cmp);
            let at = |q: f64| got.get((got.len() as f64 * q) as usize).copied().unwrap_or(-1.0);
            let what = if buf < 0 { "whole output".into() } else { format!("one program, buffer {} ms", buf / 10_000) };
            println!("{what}: {} clicks, ms after it was written: least {:.1}, middle {:.1}, late {:.1}; packets of {size}", got.len(), at(0.0), at(0.5), at(0.9));
        }
    }
    /// Whether an output takes a raw stream (one the effects of the device leave alone); nothing is played:
    /// WEYRDRGB_TAP_OUT=<endpoint id> cargo test raw_stream -- --ignored --nocapture
    #[test]
    #[ignore]
    fn raw_stream() {
        use windows::Win32::Media::Audio::{AUDCLNT_STREAMOPTIONS_RAW, AudioCategory_Media, AudioClientProperties, IAudioClient2};
        let Ok(ids) = std::env::var("WEYRDRGB_TAP_OUT") else { return };
        let _t = audio_thread();
        let en: IMMDeviceEnumerator = unsafe { windows::Win32::System::Com::CoCreateInstance(&windows::Win32::Media::Audio::MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        for id in ids.split(';') {
            let r = (|| unsafe {
                let dev = en.GetDevice(&HSTRING::from(id))?;
                let c: IAudioClient2 = dev.Activate(CLSCTX_ALL, None)?;
                let p = AudioClientProperties { cbSize: size_of::<AudioClientProperties>() as u32, bIsOffload: false.into(), eCategory: AudioCategory_Media, Options: AUDCLNT_STREAMOPTIONS_RAW };
                c.SetClientProperties(&p)?;
                let wf = c.GetMixFormat()?;
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, STREAM_EVENT | STREAM_NO_PERSIST, 200_000, 0, wf, None)
            })();
            println!("{id}: raw stream {r:?}");
        }
    }
    /// Whether a raw stream really passes by the equalizer of the output: a usual and a raw stream at once, each
    /// with faint tones of its own, read back from the whole output; the third number of a pitch is what is
    /// there without any tone. Tells something only while the output's equalizer is not flat:
    /// WEYRDRGB_TAP_OUT=<endpoint id> cargo test raw_skips_eq -- --ignored --nocapture
    #[test]
    #[ignore]
    fn raw_skips_eq() {
        use windows::Win32::Media::Audio::{AUDCLNT_STREAMOPTIONS, AUDCLNT_STREAMOPTIONS_RAW, AudioCategory_Media, AudioClientProperties, IAudioClient2};
        let Ok(id) = std::env::var("WEYRDRGB_TAP_OUT") else { return };
        let _t = audio_thread();
        let en: IMMDeviceEnumerator = unsafe { windows::Win32::System::Com::CoCreateInstance(&windows::Win32::Media::Audio::MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        const AMP: f64 = 0.001;
        // usual, raw, nothing
        const TONES: [[f64; 3]; 3] = [[40.0, 43.0, 46.0], [64.0, 67.0, 70.0], [12_000.0, 12_050.0, 12_100.0]];
        let ear = open(&en, &id, false, true).unwrap();
        let (rate, ch, block) = (ear.fmt.rate as f64, ear.fmt.channels, ear.fmt.block);
        let play = |opt| unsafe {
            let c: IAudioClient2 = ear.dev.Activate(CLSCTX_ALL, None).unwrap();
            let p = AudioClientProperties { cbSize: size_of::<AudioClientProperties>() as u32, bIsOffload: false.into(), eCategory: AudioCategory_Media, Options: opt };
            c.SetClientProperties(&p).unwrap();
            let wf = c.GetMixFormat().unwrap();
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, STREAM_NO_PERSIST, 1_000_000, 0, wf, None).unwrap();
            CoTaskMemFree(Some(wf as *const _));
            let rc: IAudioRenderClient = c.GetService().unwrap();
            (c, rc)
        };
        let outs = [play(AUDCLNT_STREAMOPTIONS(0)), play(AUDCLNT_STREAMOPTIONS_RAW)];
        ear.start(0).unwrap();
        let (mut n, mut tmp, mut sums, mut k, t0) = ([0u64; 2], Vec::new(), [[(0f64, 0f64); 3]; 3], 0u64, Instant::now());
        let mut started = false;
        while t0.elapsed() < Duration::from_secs(20) {
            for (w, (c, rc)) in outs.iter().enumerate() {
                let free = unsafe { c.GetBufferSize().unwrap() - c.GetCurrentPadding().unwrap() };
                if free == 0 {
                    continue;
                }
                let mut f = vec![0f32; free as usize * ch];
                for i in 0..free as usize {
                    let t = (n[w] + i as u64) as f64 / rate;
                    f[i * ch..(i + 1) * ch].fill(TONES.iter().map(|h| AMP * (std::f64::consts::TAU * h[w] * t).sin()).sum::<f64>() as f32);
                }
                let d = unsafe { rc.GetBuffer(free) }.unwrap();
                ear.fmt.from_float(unsafe { std::slice::from_raw_parts_mut(d, free as usize * block) }, &f, free as usize);
                unsafe { rc.ReleaseBuffer(free, 0) }.unwrap();
                n[w] += free as u64;
            }
            if !started {
                started = true;
                outs.iter().for_each(|(c, _)| unsafe { c.Start() }.unwrap());
            }
            let on = t0.elapsed() > Duration::from_millis(700);
            ear.capture_all(&mut tmp, |b, frames| {
                for i in 0..if on { frames } else { 0 } {
                    let (v, t) = (b[i * ch] as f64, k as f64 / rate);
                    for (s, h) in sums.iter_mut().flatten().zip(TONES.iter().flatten()) {
                        let a = std::f64::consts::TAU * h * t;
                        (s.0, s.1) = (s.0 + v * a.cos(), s.1 + v * a.sin());
                    }
                    k += 1;
                }
            })
            .unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        for (s, h) in sums.iter().zip(TONES) {
            let d = s.map(|s| 20.0 * (2.0 * (s.0 * s.0 + s.1 * s.1).sqrt() / k.max(1) as f64 / AMP).log10());
            println!("near {} Hz: usual {:+.1} dB, raw {:+.1} dB, no tone {:+.1} dB", h[0], d[0], d[1], d[2]);
        }
    }
}
