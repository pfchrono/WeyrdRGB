# WeyrdRGB

One Windows tray app for every light in the PC, and for the sound of a SteelSeries Arctis headset.

- **RGB**: one look for everything or one per device; static, breathe, fade, color cycle, rainbow, dark; brightness, speed, saved profiles.
- **Temperatures and fans**, only shown, never set: graphics cards; with the light service and PawnIO also AMD Ryzen processors, the motherboard and its fans (ASUS boards with a Nuvoton NCT6798D or NCT6799D chip).
- **Audio** (off until you switch it on): game / chat balance, equalizer, microphone processing, headset settings. See [docs/AUDIO.md](docs/AUDIO.md).

## Status

WeyrdRGB has drivers of its own for these; nothing else has to be installed:

| Device | Checked on the real thing |
|---|---|
| Sony DualSense, over USB | yes |
| Sony DualSense over Bluetooth, DualSense Edge | no |
| SteelSeries Apex 3 | yes |
| SteelSeries Apex 3 TKL | no |
| Razer Nommo Chroma | yes |
| ASUS motherboards with Aura USB, and what hangs on their addressable headers | PRIME X570-PRO |
| Seagate FireCuda HDD, external (light service) | taken over by our driver, colours not confirmed |
| Corsair DDR4 memory: Vengeance RGB Pro, Pro SL, RS, Dominator Platinum, on AMD chipsets (light service + PawnIO) | Vengeance RGB Pro taken over by our driver, colours not confirmed |

Everything else goes through [OpenRGB](https://openrgb.org) while it runs on `127.0.0.1:6742`: other memory and drives, graphics cards, and the other [devices it supports](https://openrgb.org/devices.html). The aim is to need it for less and less. A device we drive ourselves is never driven through OpenRGB too.

To add a device of a protocol we know, add a line to `MODELS` in `rust/src/rgb/usb/mod.rs`. A new protocol is a file beside it with a `Driver`.

Windows lets only administrators reach memory and drive lights, and WeyrdRGB does not run as one. The RGB page offers to install the *light service* for them: a copy of the program in Program Files that runs as `WeyrdRGBLights`. It takes only colours from the app, touches only the devices named above, and can be removed on the same page; uninstalling WeyrdRGB removes it too.

Memory also needs the signed [PawnIO](https://pawnio.eu) driver. The RGB page offers to install it, or do it yourself:

```
winget install namazso.PawnIO
```

ASUS Aura (`LightingService`) repaints the motherboard and fan header while it runs. The RGB page says so and can stop it until Windows restarts.

The audio features do not start while the original Arcmix runs: both would set the same volumes and talk to the same headset. If Arcmix left its sound module on your outputs, the RGB page offers to replace it with WeyrdRGB's.

## Install and update

The releases page has `WeyrdRGB-<version>-setup.exe`. It installs into Program Files (Windows asks for permission; other programs cannot change it there) and offers what is missing on the PC, each from its author through winget: WebView2 (needed), PawnIO (memory lights) and OpenRGB (devices without a driver here). The zip is the portable copy: everything but the light service.

**Settings → About** checks GitHub for a newer release, on request and once a day (can be turned off). Nothing installs until you click Update. The installed version then asks for permission and downloads the update itself, into Program Files, after checking its SHA-256.

## Release

Commits are named `feat: …`, `fix: …` and so on; the changelog comes from them. Small updates and fixes raise the last number, a big feature the middle one.

```
python tools/release.py --dry-run   # what the next version would be
python tools/release.py             # writes it with CHANGELOG.md and commits: 0.4.0 -> 0.4.1
python tools/release.py --big       # the same for a big feature: 0.4.1 -> 0.5.0
python tools/release.py --tag       # tags it; pushing the tag publishes the release
```

GitHub Actions builds the installer. To build it here, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run `python tools/package.py` after a release build.

## Build

Rust (MSVC) on Windows. The audio module is embedded in the app, so it comes first:

```
cd rust/apo && cargo build --release
cd .. && cargo test && cargo build --release
```

The result is `rust/target/release/weyrdrgb.exe`. Debug builds read the page from `web/` while they run. `python tools/mkicon.py` redraws the icon.

Settings and the log are in `%APPDATA%\WeyrdRGB`.

## Where it comes from

WeyrdRGB is a fork of [Arcmix](https://github.com/Fenderenko/Arcmix) by Fenderenko, which itself grew out of [OpenChatMix](https://github.com/Swiftlyx/OpenChatMix) by Swiftlyx. The window, the tray and the whole audio half are their work. Other components are listed in [THIRD_PARTY.md](THIRD_PARTY.md).

License: GPL-3.0, as upstream ([LICENSE](LICENSE)).
