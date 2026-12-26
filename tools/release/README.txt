WeyrdRGB {version}
{rule}

A Windows tray app for the lights of the whole PC and, when switched on, for headset
sound: a game / chat balance, an equalizer, microphone processing, headset settings.

Start
-----
1. Unpack this folder anywhere, e.g. C:\Programs\WeyrdRGB.
2. Run WeyrdRGB.exe. It is not code-signed: if Windows SmartScreen warns you,
   click "More info" -> "Run anyway".
3. The icon appears in the tray; click it to open the window.

Needs Windows 10 or 11 (64-bit) with the Microsoft Edge WebView2 Runtime
(already part of Windows 11).

Settings, the log and crash reports: %APPDATA%\WeyrdRGB
Start with Windows: Settings -> General -> Start with Windows.
Uninstall: turn that off, quit from the tray menu, delete this folder and %APPDATA%\WeyrdRGB.

The "EQ Windows" equalizer runs as WeyrdRGB's own module in the Windows audio engine.
WeyrdRGB puts it on every output device by itself (Windows asks for administrator
permission once for all of them); the switch is in the first-run guide. Remove puts
everything back.

Microphone processing and audio routing need a virtual audio cable,
e.g. the free VB-CABLE: https://vb-audio.com/Cable/

WeyrdRGB is a fork of Arcmix (which has the guide to the audio features):
https://github.com/Fenderenko/Arcmix

Українською
-----------
Розпакуйте теку будь-куди й запустіть WeyrdRGB.exe. Якщо Windows SmartScreen попередить —
«Докладніше» -> «Усе одно запустити». Значок з'явиться в треї. Мову можна змінити в
Налаштування -> Загальне -> Мова. Посібник українською — README.uk.md на GitHub.

Support WeyrdRGB: https://send.monobank.ua/jar/6VR4c6nxzz

WeyrdRGB grew out of the idea of Swiftlyx's OpenChatMix: https://github.com/Swiftlyx/OpenChatMix
Made by Fenderenko. License: GNU GPL v3 (LICENSE.txt). Third-party notices: THIRD_PARTY.md,
OFL-Onest.txt (the Onest font built into the app).
