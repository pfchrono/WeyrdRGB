//! The default microphone as it is: raw mode leaves Windows' effects out, WeyrdRGB's own too.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use windows::Win32::{Media::Audio::*, System::Com::*};

pub fn microphone(secs: u64) -> Result<Vec<f32>, String> {
    record(secs).map_err(|e| format!("the microphone cannot be recorded: {e}"))
}

fn record(secs: u64) -> windows::core::Result<Vec<f32>> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eCapture, eConsole)?;
        let c: IAudioClient2 = dev.Activate(CLSCTX_ALL, None)?;
        let props = AudioClientProperties { cbSize: size_of::<AudioClientProperties>() as u32, Options: AUDCLNT_STREAMOPTIONS_RAW, ..Default::default() };
        if c.SetClientProperties(&props).is_err() {
            println!("This microphone cannot be recorded without Windows' effects.");
            println!("Switch \"Process microphone\" OFF in WeyrdRGB (Microphone tab), then press Enter. Switch it on again after.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        // 48 kHz mono float, converted by Windows
        let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 1, nSamplesPerSec: 48000, nAvgBytesPerSec: 192000, nBlockAlign: 4, wBitsPerSample: 32, cbSize: 0 };
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 5_000_000, 0, &f, None)?;
        let cap: IAudioCaptureClient = c.GetService()?;
        println!("Recording {secs} s. Talk, stay quiet for a moment, type, let the fans run…");
        c.Start()?;
        let (start, mut out) = (Instant::now(), Vec::new());
        while out.len() < secs as usize * 48000 && start.elapsed() < Duration::from_secs(secs + 3) {
            std::thread::sleep(Duration::from_millis(20));
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
                cap.GetBuffer(&mut p, &mut n, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    out.resize(out.len() + n as usize, 0.0);
                } else {
                    out.extend_from_slice(std::slice::from_raw_parts(p as *const f32, n as usize));
                }
                cap.ReleaseBuffer(n)?;
            }
            print!("\r{:>3} s ", out.len() / 48000);
            let _ = std::io::stdout().flush();
        }
        c.Stop()?;
        println!();
        Ok(out)
    }
}
