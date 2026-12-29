# WeyrdRGB

One Windows tray app for the lights of the whole PC and for your sound: colours, temperatures, equalizer, game / chat
balance and microphone clean-up, in place of a separate program from every maker. No account, no virtual audio cable
needed for the equalizer or the microphone.

![The RGB, Mix and Sound tabs](docs/main.png)

## What it does

**Lights**
- One look for everything, or one per device: 22 effects from static and gradient to comet, twinkle, fire, aurora and rainbow; two colors where they fit, each with its own brightness, plus overall brightness and speed.
- Lights that follow the sound of the PC: Pulse, Meter, Spectrum and Party. They hear what plays on the default output, never a microphone, and nothing is recorded.
- Lights that copy the colors of the main screen, left to right.
- Lights go dark while Windows has the screens off.
- Lights for games: about a hundred known games come with ready-made colors, any other game from Steam, Epic, Xbox and
  other shops can get a mood such as Space or Horror, and each game can have a look or a saved profile of your choice.
  It shows while the game runs, and your own look comes back when it ends.
- Lights set by the game itself: games that send effects to SteelSeries GG or to Razer Chroma can send them to WeyrdRGB
  instead, without either program. Nothing is put into the game. Games that use Razer's own library, such as Warframe, also
  need the light service and Razer's signed `RzChromaSDK64.dll` in `System32`. WeyrdRGB does not come with that file, but
  can download and start Razer's own Chroma SDK installer, which brings it (Razer's license applies). That installer also
  adds Razer's Chroma services; **Pause** in the same place keeps them from taking those games' lights. Tried
  with Warframe; other games may need a fix or two. Running that installer from WeyrdRGB and **Pause** have not been
  tried on a real PC yet.
- Counter-Strike 2 and Dota 2 can tell WeyrdRGB how you are doing, through Valve's own Game State Integration: health,
  the planted bomb, flashbangs, mana. **Connect** puts one small settings file into the game's folder, **Disconnect** takes
  it away. Dota 2 also needs `-gamestateintegration` in its launch options. Tested with made-up matches only so far.
- Own drivers for the devices below; everything else through OpenRGB, if you run it.
- Drive and memory lights through a small light service, so the app itself never runs as administrator.
- Notices ASUS Aura repainting your lights and can pause it.

**Temperatures and fans** (shown, never set)
- Graphics cards; with the light service and PawnIO also AMD Ryzen processors, the motherboard and its fans (ASUS boards
  with a Nuvoton NCT6798D or NCT6799D chip).

**Sound** (off until you switch it on; details in [docs/AUDIO.md](docs/AUDIO.md))
- Equalizer for everything you hear, on any output device, inside Windows' own audio engine.
- 60 presets in groups: 19 games and game types, movies and video, music, chat and voices; save your own, or load a
  correction for your headphones (AutoEQ, needs Equalizer APO).
- Game / chat balance for any apps, volume per app, game ducking while someone talks, volume levelling.
- Output devices by priority: sound follows the headset when it connects and leaves.
- Separate equalizers for game, chat and media without virtual cables (experimental, off by default): chat and media
  programs are split off and played by WeyrdRGB about a tenth of a second later, games play directly. The equalizer of
  game needs the WeyrdRGB sound module. Virtual cables still work as another way.

**Microphone**
- Noise suppression, compressor, noise gate and limit inside Windows: every app that records the microphone gets the
  processed voice, without a virtual cable.
- Two noise suppressors to choose from, both on any processor: RNNoise (light, +20 ms) and DeepFilterNet 3 (takes out
  more typing and voices around you, +40 ms; quiet voices, held notes and whispers come through).
- NVIDIA noise and echo removal (RTX cards) and VST plugins, through a virtual cable.
- Remove PC sound from microphone: videos, music and voices from your speakers are taken out of what the microphone
  hears, inside Windows. Off by default; while you and the PC talk at once, your voice may lose a little.
- An app's sound in the microphone: the others hear your music or a clip, with its own loudness, quieter while you speak. No
  virtual cable needed; off again after every start.
- Mute hotkey, push-to-talk, "hear yourself".

**SteelSeries Arctis headsets**: battery with hints when it runs low, begins to charge and is full, ChatMix dial, sidetone, power-off time, the headset's own equalizer.

**Around it**: profiles, also switched by the game in front; themes; nine languages; updates only when you click.

## Every tab

The pictures are made by `tools/shots.py` with sample data.

<details><summary><b>RGB</b>: lights, temperatures and fans</summary>

![The RGB tab](docs/lights.png)
</details>
<details><summary><b>Mix and Sound</b>: game / chat balance, apps, equalizer, profiles, volume levelling, ducking</summary>

![The Mix and Sound tabs](docs/sound.png)
</details>
<details><summary><b>Microphone</b>: processing, noise suppression, compressor, hear yourself</summary>

![The Microphone tab and two of its steps](docs/microphone.png)
</details>
<details><summary><b>Settings</b>: general, features, appearance</summary>

![Settings, General and Appearance](docs/settings.png)
</details>
<details><summary><b>Settings</b>: devices, headset, hotkeys</summary>

![Devices, headset and hotkeys](docs/settings-more.png)
</details>
<details><summary><b>Settings</b>: about, backup and help</summary>

![About, backup and help](docs/about.png)
</details>

## Status

WeyrdRGB has drivers of its own for these; nothing else has to be installed:

| Device | Checked on the real thing |
|---|---|
| Sony DualSense, over USB and Bluetooth | yes |
| Sony DualSense Edge | no |
| SteelSeries keyboards: Apex 3, 5, 7, 9, Pro, M750, 350 and their TKL and Mini versions | Apex 3 |
| SteelSeries mice and mats: Aerox 3, 5, 9, Rival (not the 5 and 650), Sensei TEN and 310, QCK Prism | no |
| Razer keyboards, keypads, laptops, mice, mats, headsets, speakers and accessories, 198 models | Nommo Chroma |
| Corsair strip controllers: Lighting Node Core and Pro, Commander Pro (lights only), LS100, LT100, 1000D, SPEC OMEGA | no |
| Corsair keyboards, mice, mats and the ST100 stand from K55, K65, K70, K95, K100, M55, M65, Harpoon, Ironclaw, Scimitar and their relatives, on a cable, 75 models | no |
| Corsair Void Pro headsets | no |
| Logitech G mice on a cable: G203, G303, G403, G502, G703, G900, G903, G Pro | no |
| Logitech keyboards on a cable: G213, G813, G815, G915, G915 TKL | no |
| Logitech headsets G633, G635, G733, G933, G935, and the X56 HOTAS | no |
| HyperX keyboards, mice, mats and microphones on USB: Alloy, Pulsefire, Fury Ultra, QuadCast and their relatives, 37 models | no |
| NZXT Hue 2, RGB & Fan Controllers, Smart Devices, the B650E board, Kraken X2, M2, X3 and 2024 coolers (lights only), the Lift mouse | no |
| Lian Li Uni Hub AL, SL V2, AL V2 and SL Infinity, Galahad II Trinity, Strimer L Connect (lights only) | no |
| Roccat keyboards, mice and the Elo 7.1 headset: Vulcan, Pyro, Magma, Horde Aimo, Burst, Kone and their relatives, 24 models | no |
| Cooler Master keyboards, mice, ARGB controllers, two monitors, the GD160 desk and Radeon RX 6000 and 6900 cards: MasterKeys, SK, MK, CK, MM and their relatives, 30 models | no |
| ASUS motherboards with Aura USB, and what hangs on their addressable headers | PRIME X570-PRO |
| Seagate FireCuda HDD, external (light service) | yes |
| Corsair DDR4 memory: Vengeance RGB Pro, Pro SL, RS, Dominator Platinum, on AMD chipsets (light service + PawnIO) | Vengeance RGB Pro |

Everything else goes through [OpenRGB](https://openrgb.org) while it runs on `127.0.0.1:6742`: other memory and drives, graphics cards, and the other [devices it supports](https://openrgb.org/devices.html). The aim is to need it for less and less. A device we drive ourselves is never driven through OpenRGB too.

The RGB tab marks what has not been checked as *not tried yet*, with a button to tell us. It follows OpenRGB's code to the byte as far as we can tell, but nobody has seen it work here yet. Reports are welcome, best with *Settings → Backup and help → Diagnostic report*: your name, folders and device numbers are blanked out in it, but names of programs, devices and profiles stay, so look through it before you post it.

Not driven by us, though OpenRGB does: Razer's Hanbo cooler, its addressable RGB controller and devices behind another device's receiver; SteelSeries' Arctis headsets and Rival 5 (what shows a color may also store it in the device, too often for its memory), the Siberia 350 and the Rival 650. The light of the Aerox 5 and 9 that reacts to clicks is left as it is. From Corsair: devices behind a Slipstream receiver, and the coolers and hubs (Hydro, Commander Core, iCUE Link) whose software mode takes over fans and pumps too. From Logitech: devices behind a Lightspeed receiver or on the Powerplay mat, the G522 headset, the keyboards G410, G512, G513, G810, G910 and G Pro, which take colors on a second interface, and the G600 mouse, which stores every color. From NZXT: the Hue+, on a serial port. From Lian Li: the first Uni Hub SL (OpenRGB's code for it is under GPL 2 only, which does not go together with version 3) and what needs a USB driver of its own. From Roccat: the Kova, Kone XP, Burst Pro Air and Sense mats, where a color may also be stored in the device. From Cooler Master: the MP750 mats and small RGB controller, which store every color, and the CK721, CK351 and MK721, which take only their own effects. On a Lian Li Uni Hub, set the number of LEDs of each channel first: it cannot tell.

To add a device of a protocol we know, add a line to the `SPECS` of its maker or to `MODELS` in `rust/src/rgb/usb/mod.rs`. The lists of Razer and Corsair are written by `tools/razer_models.py` and `tools/corsair_models.py` from OpenRGB's sources. A new protocol is a file beside them with a `Driver`.

Windows lets only administrators reach memory and drive lights, and WeyrdRGB does not run as one. The RGB page offers to install the *light service* for them: a copy of the program in Program Files that runs as `WeyrdRGBLights`. It takes only colours from the app, touches only the devices named above, and can be removed on the same page; uninstalling WeyrdRGB removes it too.

Memory also needs the signed [PawnIO](https://pawnio.eu) driver. The RGB page offers to install it, or do it yourself:

```
winget install namazso.PawnIO
```

ASUS Aura (`LightingService`) repaints the motherboard and fan header while it runs. The RGB page says so and can stop it until Windows restarts.

The audio features do not start while the original Arcmix runs: both would set the same volumes and talk to the same headset. If Arcmix left its sound module on your outputs, the RGB page offers to replace it with WeyrdRGB's.

## Install and update

The releases page has `WeyrdRGB-<version>-setup.exe`. It installs into Program Files (Windows asks for permission; other programs cannot change it there) and offers what is missing on the PC, each from its author through winget: WebView2 (needed), PawnIO (memory lights) and OpenRGB (devices without a driver here). The zip is the portable copy: everything but the light service.

**Settings → About** checks GitHub for a newer release, on request and once a day (can be turned off). Nothing installs until you click Update. The installed version then asks for permission and downloads the update itself, into Program Files, after checking its SHA-256. Once a signing key is built in (`assets/update.pub`), it also takes only what that key signed.

## Release

Commits are named `feat: …`, `fix: …` and so on; the changelog comes from them. Small updates and fixes raise the last number, a big feature the middle one.

```
python tools/release.py --dry-run   # what the next version would be
python tools/release.py             # writes it with CHANGELOG.md and commits: 0.4.0 -> 0.4.1
python tools/release.py --big       # the same for a big feature: 0.4.1 -> 0.5.0
python tools/release.py --tag       # tags it
```

Releases are built here and uploaded: install [Inno Setup 6](https://jrsoftware.org/isinfo.php) then run `python tools/build.py` and `python tools/package.py`.

Updates are signed here, not on GitHub, so that nobody who gets into the account can send one out. `pwsh tools/sign.ps1 -NewKey` makes the key once, `-Backup <file>` copies it under a password: without the key, copies already installed can only be updated by hand. From then on `tools/package.py` writes `WeyrdRGB-<version>.exe.sig`; upload it with the exe. GitHub Actions only builds and tests.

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
