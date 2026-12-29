# Third-party code and notices

WeyrdRGB is licensed under the GNU GPL v3 (see [LICENSE](LICENSE)). It includes, or is built from, the works below.

## Arcmix — GPL-3.0

WeyrdRGB is a fork of [Arcmix](https://github.com/Fenderenko/Arcmix) by Fenderenko: the window, the tray, the audio features
and the module in the Windows audio engine are its code, changed since. Licensed under the GNU GPL v3, the same text as
[LICENSE](LICENSE).

## OpenChatMix — MIT

`rust/src/voice.rs` (quiet voices, held notes and whispers under DeepFilterNet) is a port to Rust from
[OpenChatMix](https://github.com/Swiftlyx/OpenChatMix) by Swiftlyx, 4.2; the place of the tray icon on a taskbar laid out from right to
left (`rust/src/tray.rs`) and an app's sound in the microphone (`rust/src/appmix.rs`, `rust/src/router/appmic.rs`) follow it too.

```
MIT License

Copyright (c) 2026 Swiftlyx

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## OpenRGB — GPL-2.0-or-later

The light drivers in `rust/src/rgb/usb` and `rust/src/rgb/service` are ports to Rust of controllers from [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB)
(commit 68d357c; Razer, SteelSeries, Corsair on USB, Logitech and the brands after it: commit be4e3c0), by these authors and other contributors:

- `sony.rs`: SonyDualSenseController by Flora Aubry
- `steelseries.rs`: SteelSeriesController by Eric Samuelson (Edbgon), Chris M (Dr_No), Paul K. Gerke, Filipe S. (filipesn), Joseph East (dripsnek),
  Florian Heilmann (FHeilmann), David Lee (RAMChYLD), B Horn (bahorn), Bobby Quantum (BobbyQuantum), Ensar S (esensar) and A Ingram (Woodsy900)
- `razer.rs`, `razer_models.rs`: RazerController by Adam Honse (CalcProgrammer1) and Greg Sandstrom (superstrom), which builds on [OpenRazer](https://github.com/openrazer/openrazer)
- `corsair.rs`, `corsair_models.rs`: CorsairLightingNodeController and CorsairPeripheralController by Adam Honse (CalcProgrammer1), CorsairPeripheralV2Controller by Chris M (Dr_No),
  CorsairVoidController by Derek Ross
- `logitech.rs`: LogitechController by TheRogueZeta, Eric Samuelson (Edbgon), Cheerpipe, Chris M (Dr_No) and Adam Honse (CalcProgrammer1)
- `coolermaster.rs`, `coolermaster_keys.rs`, `coolermaster_argb.rs`: CoolerMasterController by Chris M (Dr_No), Tam D (too.manyhobbies), Wikus van Rooyen, Dracrius,
  Frans Meulenbroeks, Nic W (midgetspy), Morgan Guimard (morg), Fabian R (kderazorback), Daniel Clark (megadjc), Logan Phillips (Eclipse) and Eric Samuelson (Edbgon)
- `hyperx.rs`: HyperXKeyboardController, HyperXMouseController, HyperXMousematController and HyperXMicrophoneV2Controller by Adam Honse (CalcProgrammer1),
  KundaPanda (vojdo), Derek Huber, Volodymyr Nazarchuk (Vavooon), Mike White (kamaaina), carlos jordao, Ricardo Amorim, Santeri Pikarinen (santeri3700),
  Morgan Guimard (morg), Matt Silva (thesilvanator) and Logan Phillips (Eclipse)
- `nzxt.rs`: NZXTHue1Controller, NZXTHue2Controller, NZXTKrakenController and NZXTMouseController by Adam Honse (CalcProgrammer1), Martin Hartl (inlart) and Ferrah Aiko
- `lianli.rs`: LianLiController by Oliver P, Luca Lovisa, Will Kennedy, Simon McKenna, Chris M (Dr_No) and Michael Losert (not its LianLiUniHubSLController, GPL-2.0-only)
- `roccat.rs`, `roccat_keys.rs`: RoccatController by Mola19, Morgan Guimard (morg), Garrett Denham (GardenOfWyers), Plunti, Thibaud M (enlight3d), Julian and Flora Aubry
- `aura.rs`: AsusAuraUSBController by Martin Hartl (inlart)
- `drives.rs`: SeagateController by Adam Honse (CalcProgrammer1)
- `memory.rs`: CorsairDRAMController by Adam Honse (CalcProgrammer1) and Erik Gilling (konkers)

They are used here under version 3 of the GNU GPL, the same text as [LICENSE](LICENSE).

## neuron — GPL-3.0-or-later

`native.rs` and `shared.rs` in `rust/src/rgb/live` and `room.rs` in `rust/src/rgb/service`, which hear games that use Razer's
own library, are ported to our code from `crates/neuron-host/src/adapters/chroma_shm.rs` of [neuron](https://github.com/worflor/neuron),
Copyright (c) 2026 Woflo Labs; changed and shortened in 2026. The files in `rust/src/rgb/live/data` (a table and records of a
game, for tests) are from there too, unchanged. GPL-3.0-or-later, with an additional permission by its authors that is not
used here; the same text as [LICENSE](LICENSE). No file of Razer's is included; the app
can fetch Razer's own installer from Razer's server when the user asks for it, under Razer's license.
That newer games call on a pipe, and the registry value the library waits for, we learned from
[OpenSynapse](https://github.com/A1mAssist/OpenSynapse); no code of it is used.

## PawnIO.Modules — LGPL-2.1-or-later

`SmbusPIIX4.bin` and `AMDFamily17.bin` in `rust/src/rgb/service` are the signed modules (release 0.2.12) of [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules)
by namazso, unchanged; Copyright (C) 2025 Steve-Tech (SmbusPIIX4) and 2025 namazso (AMDFamily17). The light service loads them into the PawnIO driver to reach the memory bus of AMD
chipsets and to the temperature of AMD processors. Their sources are [SmbusPIIX4.p](https://github.com/namazso/PawnIO.Modules/blob/main/SmbusPIIX4.p)
and [AMDFamily17.p](https://github.com/namazso/PawnIO.Modules/blob/main/AMDFamily17.p); the license text is in
[docs/licenses/LGPL-2.1.txt](docs/licenses/LGPL-2.1.txt) (LGPL-2.1.txt beside the program).

## LibreHardwareMonitor — MPL-2.0

`board.rs` and `cpu.rs` in `rust/src/rgb/service` take the registers of the sensors from Nct677X.cs and Amd17Cpu.cs of
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor), Copyright (C) LibreHardwareMonitor and
Contributors, partial Copyright (C) Michael Möller and Contributors. The Mozilla Public License 2.0 is at https://mozilla.org/MPL/2.0/.

## DeepFilterNet — MIT or Apache-2.0

`rust/src/dfnet.rs` is a Rust implementation of [DeepFilterNet 3](https://github.com/Rikorose/DeepFilterNet) by
Hendrik Schröter (commit 7b14b89) after its library libDF and its exported model; `assets/dfn3.bin`, inside the app, holds
the weights of that model as 16-bit floats (converted with `tools/dfn_model.py`). Used here under the MIT license:

```
The MIT License (MIT)
Copyright (c) 2021 Hendrik Schröter

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

For comparisons `rust/lab` also uses the original, unchanged: its runtime (`rust/df`, with both license texts) and
the model (`rust/models/DeepFilterNet3_onnx.tar.gz`). Those are not in the app.

## Linux-Arctis-Manager — GPL-3.0

[Linux-Arctis-Manager](https://github.com/elegos/Linux-Arctis-Manager) by elegos and contributors.

- `web/devices.json` is generated from its `device-configs` by `tools/gen_devices.py`.
- `rust/src/devs/engine.rs` and `rust/src/devs/builtins.rs` port part of its device description engine to Rust.
- Writing the equalizer curve to the headset memory once on exit follows its approach.

Licensed under the GNU GPL v3, the same text as [LICENSE](LICENSE).

## sonora (WebRTC's echo canceller and automatic gain) — BSD-3-Clause

`rust/src/aec.rs` uses [sonora](https://github.com/dignifiedquire/sonora) 0.3.0, a Rust port of the audio processing of
[WebRTC](https://webrtc.org) by dignifiedquire: the crates `sonora`, `sonora-aec3`, `sonora-agc2`, `sonora-common-audio`,
`sonora-fft`, `sonora-ns` and `sonora-simd`.

```
Copyright (c) 2011, The WebRTC Project Authors. All rights reserved.
Copyright (c) 2016, Arun Raghavan and contributors. All rights reserved.
Copyright (c) 2026, dignifiedquire. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

  * Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.

  * Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in
    the documentation and/or other materials provided with the
    distribution.

  * Neither the name of Google nor the names of its contributors may
    be used to endorse or promote products derived from this software
    without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## RNNoise — BSD-3-Clause

`rust/src/rnnoise.rs` is a Rust port of [RNNoise](https://github.com/xiph/rnnoise) (classic version, commit 7f449bf),
and `assets/rnnoise.bin` contains its built-in model weights (extracted with `tools/rnnoise_model.py`).
The port also includes parts of the Opus codec code bundled with RNNoise (KISS FFT, pitch analysis, LPC).

```
Copyright (c) 2017, Mozilla
Copyright (c) 2007-2017, Jean-Marc Valin
Copyright (c) 2005-2017, Xiph.Org Foundation
Copyright (c) 2003-2004, Mark Borgerding
Copyright (c) 2007-2008 CSIRO
Copyright (c) 2008-2011 Octasic Inc.
Copyright (c) 2018 Gregor Richards

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of the Xiph.Org Foundation nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Onest font — SIL OFL 1.1

`web/onest.ttf` (embedded into `Arcmix.exe`) is the [Onest](https://github.com/googlefonts/onest) font,
Copyright 2021 The Onest Project Authors. The license text is in [web/OFL-Onest.txt](web/OFL-Onest.txt).

## Lucide icons — ISC

The icons of the window (`web/app.js`, `web/index.html`) are drawn from the [Lucide](https://lucide.dev) icon set.

```
ISC License

Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022 as part of Feather (MIT).
All other copyright (c) for Lucide are held by Lucide Contributors 2022.

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

The MIT License (MIT) (for portions derived from Feather)

Copyright (c) 2013-2022 Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Rust crates

Compiled into `Arcmix.exe` from crates.io (exact versions in `rust/Cargo.lock`):

| Crates | License | Copyright |
|---|---|---|
| `windows`, `windows-core`, `windows-collections`, `windows-future`, `windows-link`, `windows-numerics`, `windows-result`, `windows-strings`, `windows-threading` | MIT or Apache-2.0 | Microsoft Corporation |
| `webview2-com`, `webview2-com-sys` | MIT | the [webview2-rs](https://github.com/wravery/webview2-rs) authors |
| `serde`, `serde_core`, `serde_json`, `itoa`, `zmij`, `thiserror` | MIT or Apache-2.0 (`zmij`: MIT) | their authors (David Tolnay and contributors) |
| `regex-lite` | MIT or Apache-2.0 | Copyright (c) 2014 The Rust Project Developers |
| `memchr` | MIT or Unlicense | Copyright (c) 2015 Andrew Gallant |
| `bytemuck` | Zlib, Apache-2.0 or MIT | Copyright (c) 2019 Daniel "Lokathor" Gee |
| `cpufeatures` | MIT or Apache-2.0 | Copyright (c) 2020-2026 The RustCrypto Project Developers |
| `derive_more` | MIT | Copyright (c) 2016 Jelte Fennema |
| `pin-project-lite` | MIT or Apache-2.0 | taiki-e and contributors |
| `tracing`, `tracing-core` | MIT | Copyright (c) 2019 Tokio Contributors |

Arcmix uses them under the MIT license:

```
MIT License

Copyright (c) Microsoft Corporation.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The other MIT crates use the same text with their own copyright holders listed above.

Build-time only (procedural macros, not part of the exe): `serde_derive`, `thiserror-impl`, `webview2-com-macros`,
`windows-implement`, `windows-interface`, `bytemuck_derive`, `derive_more-impl`, `tracing-attributes`, `rustc_version`, `semver`, `unicode-xid`, `syn`, `quote`, `proc-macro2`, `unicode-ident`.

## WebView2 loader

`webview2-com-sys` links `WebView2LoaderStatic.lib` from the Microsoft Edge WebView2 SDK
(NuGet package [Microsoft.Web.WebView2](https://www.nuget.org/packages/Microsoft.Web.WebView2)) statically,
© Microsoft Corporation, under that SDK's license. The WebView2 Runtime itself is part of Windows and is not included.

## Interfaces and references (no code copied)

- **VST 3 SDK** ([pluginterfaces](https://github.com/steinbergmedia/vst3_pluginterfaces), MIT, Steinberg Media
  Technologies GmbH): structure layouts and method order in `rust/src/vst/vst3.rs` follow its headers.
  VST is a registered trademark of Steinberg Media Technologies GmbH.
- **EarTrumpet** ([File-New-Project/EarTrumpet](https://github.com/File-New-Project/EarTrumpet), MIT): the layout
  of the Windows interface for an app's own output device (`rust/src/audio/com.rs`).
- **HeadsetControl** ([Sapd/HeadsetControl](https://github.com/Sapd/HeadsetControl), GPL-3.0): a reference for the
  Arctis 7+ commands (`rust/src/devs/hid.rs`).
- **Arctis Sound Manager** ([loteran/Arctis-Sound-Manager](https://github.com/loteran/Arctis-Sound-Manager),
  GPL-3.0): a reference for the parametric headset equalizer of Nova 7 Gen 2 and others — the little-endian band
  fields and the pause between frames (`rust/src/devs/builtins.rs`, `rust/src/devs/hid.rs`).
- **Audio EQ Cookbook** by Robert Bristow-Johnson: the peaking filter formulas (`rust/src/dsp.rs`).
- **OpenChatMix** ([Swiftlyx/OpenChatMix](https://github.com/Swiftlyx/OpenChatMix), MIT): the idea and the first
  groundwork Arcmix grew out of.

## Used when installed, not included

These are separate programs that the user installs. WeyrdRGB contains none of their code or files.

- [OpenRGB](https://openrgb.org) by Adam Honse (CalcProgrammer1) and contributors, GPL-2.0. WeyrdRGB talks to its SDK server
  over a local network connection to reach the lights.
- [PawnIO](https://pawnio.eu) by namazso, a signed kernel driver. WeyrdRGB's light service and OpenRGB need it to reach lights on the SMBus,
  such as Corsair memory. [Its source](https://github.com/namazso/PawnIO) is GPL-2.0-or-later with an exception for programs
  that only use its device interface.

## Not included

[VB-CABLE](https://vb-audio.com/Cable/) and [VB-CABLE A+B](https://shop.vb-audio.com/en/audio-apps/12-vb-cable-ab.html)
by VB-Audio are not bundled; the app only links to their pages. Install them from VB-Audio.

The [NVIDIA Audio Effects SDK](https://developer.nvidia.com/maxine) is not bundled either. When the user has installed
it (RTX graphics cards), the "NVIDIA RTX" noise suppression loads `NVAudioEffects.dll` and its denoiser model from that
installation at run time. NVIDIA and RTX are trademarks of NVIDIA Corporation.

[Equalizer APO](https://sourceforge.net/projects/equalizerapo/) by Jonas Thedering is not bundled. When the user has
installed it, WeyrdRGB writes its own curve file (`weyrdrgb.txt`) into Equalizer APO's config folder and opens its Device
Selector; no Equalizer APO code is part of WeyrdRGB.

Headphone correction curves come from [AutoEq](https://github.com/jaakkopasanen/AutoEq) by Jaakko Pasanen (MIT
License, Copyright (c) 2018-2022 Jaakko Pasanen). They are not bundled: the index and the curve of the chosen model
are downloaded from that repository on request.
