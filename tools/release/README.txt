WeyrdRGB {version}
{rule}

A Windows tray app for the lights of the whole PC and, when switched on, for headset
sound: a game / chat balance, an equalizer, microphone processing, headset settings.

This is the portable copy. The installer (WeyrdRGB-{version}-setup.exe) does all of this for you, and only
it can set up the light service for drive and memory lights.

Start
-----
1. Unpack this folder anywhere you can write, e.g. C:\Programs\WeyrdRGB.
2. Run WeyrdRGB.exe. It is not code-signed: if Windows SmartScreen warns you,
   click "More info" -> "Run anyway".
3. The icon appears in the tray; click it to open the window.

Needs Windows 10 or 11 (64-bit) with the Microsoft Edge WebView2 Runtime
(already part of Windows 11).

Lights: a list of what works by itself and what needs OpenRGB is on
https://github.com/pfchrono/WeyrdRGB

Updates: Settings -> About.
Settings, the log and crash reports: %APPDATA%\WeyrdRGB
Uninstall: quit from the tray menu, run "WeyrdRGB.exe --uninstall" (it takes the sound module
off your outputs and the autostart entry away), then delete this folder and %APPDATA%\WeyrdRGB.

WeyrdRGB is a fork of Arcmix by Fenderenko (https://github.com/Fenderenko/Arcmix), which grew
out of the idea of Swiftlyx's OpenChatMix (https://github.com/Swiftlyx/OpenChatMix).
License: GNU GPL v3 (LICENSE.txt). Third-party notices: THIRD_PARTY.md, OFL-Onest.txt (the
Onest font built into the app).
