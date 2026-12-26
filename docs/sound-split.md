# Separate sound for Game, Chat and Media without cables

Status: all five steps are built (`rust/src/audio/volguard.rs`, `rust/src/router/split.rs`), switched off by
default: Settings → Devices → "Chat and Media without cables". The measurements were made on 2026-12-26 on
Windows 11 build 26300.

## The idea

- **Game** keeps playing straight to the headset. Its equalizer runs in our module in the Windows audio
  engine, as the Windows equalizer does today. No added delay.
- **Chat** and **Media** are captured per program (process loopback), get their own equalizer and volume in
  the app, and are played to the headset. While Game has a curve of its own, that is a *raw* stream, which our
  module leaves alone; otherwise a usual one, so volume levelling and the curve of everything work on it as well.
- The original of a captured program is turned down very far (not muted), and the copy is amplified back.

No driver, no virtual cable, no administrator rights beyond the module that is already there.

## What was measured

The tests are in `rust/src/router/wasapi.rs` and `rust/src/audio/mod.rs` (ignored by default, each says how to run
it). They play sound: they refuse an output that is Windows' default or in use, but not one with speakers on it.

| Question | Test | Result |
|---|---|---|
| Is the copy usable when the program is muted? | `tap_turned_down` | No, it is silent |
| And when it is turned down? | `tap_turned_down` | Yes. The copy gets quieter by as much as the program (0.001 gives 0.001), and stays clean about 129 dB below the tone |
| How late is the copy of one program? | `tap_delay` | About 48 ms after the program wrote it |
| How late is the loopback of a whole output (how cables are read)? | `tap_delay` | About 15 ms |
| Does the headset accept a raw stream? | `raw_stream` | Yes, and both Realtek outputs too |
| Does a raw stream pass by our equalizer? | `raw_skips_eq` | Yes: +0.0 dB raw against +0.6 dB usual at 12 kHz, background at -50 dB |
| Does Windows remember the low volume when the program quits? | `volume_after_quit` | Yes, but the ended session can still be given its volume back |
| How late is the finished split? | `split_plays_clean` | 68 to 88 ms after the program's own stream in six runs |
| Does it click, is it as loud as before? | `split_plays_clean` | No clicks in 8 s of a steady tone, the same loudness. With less than 10 ms of reserve in the output buffer it ran dry on a virtual device |
| Do two groups at once keep apart? | `groups_are_split` | Yes: Chat at 50 % and a -12 dB curve on Chat change Chat only; when Chat is let go, Media goes on |
| Is the volume back when the app is killed? | `split_app_killed` | Yes, 27 ms after the kill |

An earlier version of this table said that the copy gets quieter with the *square* of the volume. That came
from a test in which the player and the capture were one process; with two processes, as in real use, it is 1:1.

## Ways that were ruled out

- **A virtual sound card of our own**: a driver needs an EV certificate and Microsoft's signature.
- **Doing all of it in the module**: Windows does not tell a module which program a stream belongs to.
- **Capturing Game too**: about 50 ms is too late for games.

## Limits

- The Game equalizer also applies to every program that is in no group (system sounds, for example).
- Programs that take the output exclusively, or play to another output, cannot be split.
- If WeyrdRGB dies, the watcher gives the program its volume back. If both are ended at once (End process tree,
  a crash of Windows), the next start of WeyrdRGB does; until then the program is almost silent.
- The Windows volume mixer shows captured programs near zero.
- How the copy follows the volume is undocumented. The app compares the copy with the program before, and
  lets go of the program when the copy is far too quiet.
- A part of the program at full volume would be amplified 1000 times. Every packet is checked, and one that is too
  loud is replaced by silence until the program is turned down again.
- The start costs a gap of about a quarter of a second.
- ChatMix and ducking still set the volume of the program itself, and the copy follows. Ducking and the level
  marks listen to the copy: the program itself is only a whisper.
- While Game has its own curve, volume levelling does not work on split programs (their raw stream passes by it).
- Windows copies a program together with the programs it started. When one of those is in another group (a game
  started from a chat program), the program is not split and plays directly. The same goes for a program that
  plays to two devices at once.
- A chat program is split after it has sounded for one second, so the sound of a single message is not cut.
- A program that also plays into the cable of microphone processing (a soundboard) is not split: the others would
  hear a whisper.
- The curve of Game is taken back when WeyrdRGB quits. After a crash it stays on all sound until the next start.
- Switching the curve of Game on or off starts every split anew, with a short gap.
- At most eight programs are split at once; the others play directly.

## Steps

1. **Safety**: remember the volumes that were changed, on disk, before changing them; put them back at exit,
   at the next start, and by a small watcher process when the app dies.
2. **One program**: capture, amplify and play one Media program as a raw stream, behind a switch that is off
   by default. Measure the real delay and listen for clicks and leaks.
3. **Groups**: all programs of Chat and Media, with their equalizers; ChatMix, ducking and the level meters
   move to the copy.
4. **Window**: the Game / Chat / Media tabs of the equalizer work without cables; cables stay as a choice.
5. **Fallback**: when capturing fails, falls silent or hangs, the program goes back to playing directly. It is
   tried again after a pause, and left alone after three failures while it was turned down.

Step 2 was listened to before the others were built (a video in a browser, also over a game stream): clean, and
no lag behind the picture.
