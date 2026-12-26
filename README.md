# WeyrdRGB

One Windows tray app for every light in the PC, and for the sound of a SteelSeries Arctis headset.

- **RGB**: one look for everything or one per device; static, breathe, fade, color cycle, rainbow, dark; brightness, speed, saved profiles.
- **Audio** (off until you switch it on): game / chat balance, equalizer, microphone processing, headset settings. See [docs/AUDIO.md](docs/AUDIO.md).

## Status

Lights are reached through a running [OpenRGB](https://openrgb.org) server on `127.0.0.1:6742`. That is a stopgap: `rust/src/rgb/mod.rs` has a `Backend` trait so drivers of our own can take its place.

ASUS Aura (`LightingService`) repaints the motherboard and fan header while it runs. The RGB page says so and can stop it until Windows restarts.

The audio features do not start while the original Arcmix runs: both would set the same volumes and talk to the same headset.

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
