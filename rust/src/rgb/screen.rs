//! The colours of the main screen from left to right, for the lights that copy it. Windows hands out
//! the finished picture (desktop duplication); the graphics card shrinks it, and only a thumbnail of
//! some 60 × 30 points is read. No picture is kept, and no game is touched.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270},
                CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
            },
        },
    },
    core::Interface,
};

use super::worker::Worker;
use crate::router::wasapi::hr_err;

pub const COLUMNS: usize = 32;

/// Red, green and blue 0..1 of each part of the screen, left to right.
pub type Screen = [[f32; 3]; COLUMNS];

static NOW: Mutex<Screen> = Mutex::new([[0.0; 3]; COLUMNS]);
static WORKER: Worker = Worker::new("rgb-screen");

pub fn now() -> Screen {
    *NOW.lock().unwrap_or_else(|p| p.into_inner())
}

fn set(s: Screen) {
    *NOW.lock().unwrap_or_else(|p| p.into_inner()) = s;
}

/// Watches only while a look needs it.
pub fn want(on: bool) {
    WORKER.want(on, watch, || set(Screen::default()));
}

/// The lights are drawn no more often than this.
const FRAME: Duration = Duration::from_millis(40);

fn watch() -> Result<(), String> {
    let mut eye = Eye::open()?;
    let (mut target, mut shown) = (now(), now());
    let mut last = Instant::now();
    while WORKER.wanted() {
        match eye.look() {
            Ok(Some(s)) => target = s,
            Ok(None) => {}
            // another resolution, a full-screen game, the lock screen: open it again
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return Ok(()),
            Err(e) => return Err(hr_err("the screen", &e)),
        }
        // cuts are softened a little
        let k = 1.0 - (-last.elapsed().as_secs_f32() / 0.12).exp();
        last = Instant::now();
        for (s, t) in shown.iter_mut().flatten().zip(target.iter().flatten()) {
            *s += (t - *s) * k;
        }
        set(shown);
        std::thread::sleep(FRAME);
    }
    Ok(())
}

/// Where the shrunk picture is made and read.
struct Small {
    from: (u32, u32),
    mips: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    /// the shrunk copy that is read, and its size
    level: u32,
    out: ID3D11Texture2D,
    size: (usize, usize),
}

struct Eye {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    turned: DXGI_MODE_ROTATION,
    small: Option<Small>,
}

/// The main screen (the one at 0, 0) and the graphics card it hangs on.
fn main_screen() -> Result<(IDXGIAdapter1, IDXGIOutput1), String> {
    let f: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(|e| hr_err("DXGI", &e))?;
    for a in (0..).map_while(|i| unsafe { f.EnumAdapters1(i) }.ok()) {
        for o in (0..).map_while(|i| unsafe { a.EnumOutputs(i) }.ok()) {
            let Ok(d) = (unsafe { o.GetDesc() }) else { continue };
            let r = d.DesktopCoordinates;
            if d.AttachedToDesktop.as_bool() && (r.left, r.top) == (0, 0) {
                return Ok((a, o.cast().map_err(|e| hr_err("the screen", &e))?));
            }
        }
    }
    Err("no screen".into())
}

impl Eye {
    fn open() -> Result<Eye, String> {
        let (card, screen) = main_screen()?;
        let (mut dev, mut ctx) = (None, None);
        unsafe { D3D11CreateDevice(&card, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)) }
            .map_err(|e| hr_err("Direct3D", &e))?;
        let (dev, ctx) = dev.zip(ctx).ok_or("Direct3D: no device")?;
        let dup = unsafe { screen.DuplicateOutput(&dev) }.map_err(|e| hr_err("the screen cannot be read", &e))?;
        let turned = unsafe { dup.GetDesc() }.Rotation;
        Ok(Eye { dev, ctx, dup, turned, small: None })
    }

    /// The colours now; None — nothing has changed.
    fn look(&mut self) -> windows::core::Result<Option<Screen>> {
        let (mut info, mut res) = (DXGI_OUTDUPL_FRAME_INFO::default(), None::<IDXGIResource>);
        match unsafe { self.dup.AcquireNextFrame(0, &mut info, &mut res) } {
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            r => r?,
        }
        // LastPresentTime 0: only the pointer moved
        let r = match res {
            Some(res) if info.LastPresentTime != 0 => self.shrink(&res).map(Some),
            _ => Ok(None),
        };
        unsafe { self.dup.ReleaseFrame() }?;
        if r?.is_none() {
            return Ok(None);
        }
        self.read().map(Some)
    }

    /// Copies the picture on the graphics card and has it shrunk there.
    fn shrink(&mut self, res: &IDXGIResource) -> windows::core::Result<()> {
        let tex: ID3D11Texture2D = res.cast()?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut d) };
        if self.small.as_ref().is_none_or(|s| s.from != (d.Width, d.Height)) {
            self.small = Some(self.make(d.Width, d.Height)?);
        }
        let Some(s) = &self.small else { return Ok(()) };
        unsafe {
            self.ctx.CopySubresourceRegion(&s.mips, 0, 0, 0, 0, &tex, 0, None);
            self.ctx.GenerateMips(&s.view);
            self.ctx.CopySubresourceRegion(&s.out, 0, 0, 0, 0, &s.mips, s.level, None);
        }
        Ok(())
    }

    fn make(&self, w: u32, h: u32) -> windows::core::Result<Small> {
        let mut level = 0;
        while (w >> level).max(h >> level) > 64 {
            level += 1;
        }
        let mut d = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: level + 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM, // what DuplicateOutput always gives
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        d.SampleDesc.Count = 1;
        let none = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        let (mut mips, mut view, mut out) = (None, None, None);
        unsafe { self.dev.CreateTexture2D(&d, None, Some(&mut mips)) }?;
        let mips: ID3D11Texture2D = mips.ok_or_else(none)?;
        unsafe { self.dev.CreateShaderResourceView(&mips, None, Some(&mut view)) }?;
        let size = ((w >> level).max(1), (h >> level).max(1));
        d = D3D11_TEXTURE2D_DESC { Width: size.0, Height: size.1, MipLevels: 1, Usage: D3D11_USAGE_STAGING, BindFlags: 0, MiscFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..d };
        unsafe { self.dev.CreateTexture2D(&d, None, Some(&mut out)) }?;
        Ok(Small { from: (w, h), mips, view: view.ok_or_else(none)?, level, out: out.ok_or_else(none)?, size: (size.0 as usize, size.1 as usize) })
    }

    fn read(&self) -> windows::core::Result<Screen> {
        let Some(s) = &self.small else { return Ok(Screen::default()) };
        let mut m = Default::default();
        unsafe { self.ctx.Map(&s.out, 0, D3D11_MAP_READ, 0, Some(&mut m)) }?;
        let (w, h) = s.size;
        let pitch = m.RowPitch as usize;
        let data = unsafe { std::slice::from_raw_parts(m.pData as *const u8, pitch * (h - 1) + w * 4) };
        let r = columns(data, w, h, pitch, self.turned);
        unsafe { self.ctx.Unmap(&s.out, 0) };
        Ok(r)
    }
}

/// The picture (BGRA rows of `pitch` bytes) as colours from left to right. Colourful points count for
/// more than grey ones, or everything on a screen averages to the same grey.
fn columns(data: &[u8], w: usize, h: usize, pitch: usize, turned: DXGI_MODE_ROTATION) -> Screen {
    let mut sum = [[0.0f32; 4]; COLUMNS];
    for y in 0..h {
        for x in 0..w {
            let p = &data[y * pitch + x * 4..];
            let c = [p[2], p[1], p[0]].map(|v| v as f32 / 255.0);
            let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
            let k = 0.15 + (hi - lo) + 0.2 * hi;
            // the picture comes as the panel shows it, before the screen was turned
            let (at, of) = match turned {
                DXGI_MODE_ROTATION_ROTATE90 => (h - 1 - y, h),
                DXGI_MODE_ROTATION_ROTATE180 => (w - 1 - x, w),
                DXGI_MODE_ROTATION_ROTATE270 => (y, h),
                _ => (x, w),
            };
            // every column it covers: a narrow picture has fewer points than there are columns
            for s in &mut sum[at * COLUMNS / of..((at + 1) * COLUMNS).div_ceil(of)] {
                for i in 0..3 {
                    s[i] += c[i] * k;
                }
                s[3] += k;
            }
        }
    }
    sum.map(|s| {
        let c = [s[0], s[1], s[2]].map(|v| v / s[3].max(1e-6));
        let grey = (c[0] + c[1] + c[2]) / 3.0;
        // LEDs look paler than a screen
        c.map(|v| (grey + (v - grey) * 1.4).clamp(0.0, 1.0).powf(1.5))
    })
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_MODE_ROTATION_IDENTITY;

    use super::*;

    /// A picture 8 × 4 with red on its left half and blue on the right, in rows of 40 bytes.
    fn picture() -> Vec<u8> {
        (0..4).flat_map(|_| (0..10).flat_map(|x| if x < 4 { [0, 0, 255, 255] } else { [255, 0, 0, 255] })).collect()
    }

    #[test]
    fn left_to_right() {
        let s = columns(&picture(), 8, 4, 40, DXGI_MODE_ROTATION_IDENTITY);
        assert_eq!((s[0], s[15], s[16], s[31]), ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]));
        let s = columns(&picture(), 8, 4, 40, DXGI_MODE_ROTATION_ROTATE180);
        assert_eq!((s[0], s[31]), ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
        // turned by a quarter, each column has both colours
        let s = columns(&picture(), 8, 4, 40, DXGI_MODE_ROTATION_ROTATE90);
        assert!(s.iter().all(|c| c[0] > 0.1 && c[2] > 0.1), "{s:?}");
    }

    #[test]
    fn colour_beats_grey() {
        // one green point among grey ones
        let p: Vec<u8> = (0..16).flat_map(|i| if i == 5 { [0, 255, 0, 255] } else { [60, 60, 60, 255] }).collect();
        let s = columns(&p, 1, 16, 4, DXGI_MODE_ROTATION_IDENTITY);
        assert!(s[0][1] > 2.0 * s[0][0], "{:?}", s[0]);
        assert_eq!(columns(&[0; 64], 1, 16, 4, DXGI_MODE_ROTATION_IDENTITY), Screen::default());
    }

    /// Reads the real screen for five seconds and prints colours only:
    /// `cargo test sees_this_screen -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn sees_this_screen() {
        let mut eye = Eye::open().unwrap();
        let (from, mut frames, mut spent, mut last) = (Instant::now(), 0, Duration::ZERO, None);
        while from.elapsed() < Duration::from_secs(5) {
            let t = Instant::now();
            if let Some(s) = eye.look().unwrap() {
                frames += 1;
                spent += t.elapsed();
                last = Some(s);
            }
            std::thread::sleep(FRAME);
        }
        let hex: Vec<String> = last.expect("no picture").iter().step_by(4).map(|c| c.iter().map(|v| format!("{:02X}", (v * 255.0) as u8)).collect()).collect();
        println!("{frames} pictures, {:?} each: {}", spent / frames.max(1), hex.join(" "));
    }
}
