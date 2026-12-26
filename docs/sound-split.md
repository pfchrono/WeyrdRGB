# Separate sound for Game, Chat and Media without cables

Status: plan. The measurements were made on 2026-12-26 on Windows 11 build 26300; nothing is built yet.

## The idea

- **Game** keeps playing straight to the headset. Its equalizer runs in our module in the Windows audio
  engine, as the Windows equalizer does today. No added delay.
- **Chat** and **Media** are captured per program (process loopback), get their own equalizer and volume in
  the app, and are played to the headset as a *raw* stream, which our module leaves alone.
- The original of a captured program is turned down very far (not muted), and the copy is amplified back.

No driver, no virtual cable, no administrator rights beyond the module that is already there.

## What was measured

The tests are in `rust/src/router/wasapi.rs` (ignored by default, each says how to run it).

| Question | Test | Result |
|---|---|---|
| Is the copy usable when the program is muted? | `tap_turned_down` | No, it is silent |
| And when it is turned down? | `tap_turned_down` | Yes. The copy gets quieter with the square of the volume, but stays clean about 127 dB below the tone |
| How late is the copy of one program? | `tap_delay` | About 48 ms after the program wrote it |
| How late is the loopback of a whole output (how cables are read)? | `tap_delay` | About 15 ms |
| Does the headset accept a raw stream? | `raw_stream` | Yes, and both Realtek outputs too |
| Does a raw stream pass by our equalizer? | `raw_skips_eq` | Yes: +0.0 dB raw against +0.6 dB usual at 12 kHz, background at -50 dB |

With the app's own output buffer, Chat and Media should come about 50 to 60 ms later than now. This sum is
an estimate, not a measurement.

## Ways that were ruled out

- **A virtual sound card of our own**: a driver needs an EV certificate and Microsoft's signature.
- **Doing all of it in the module**: Windows does not tell a module which program a stream belongs to.
- **Capturing Game too**: about 50 ms is too late for games.

## Limits

- The Game equalizer also applies to every program that is in no group (system sounds, for example).
- Programs that take the output exclusively, or play to another output, cannot be split.
- If WeyrdRGB dies, captured programs would stay almost silent. This has to be solved first (step 1).
- The Windows volume mixer shows captured programs near zero.
- The square law of the volume is undocumented, so the app has to measure it, not assume it.
- ChatMix and ducking set the same program volumes today and must act on the copy instead.

## Steps

1. **Safety**: remember the volumes that were changed, on disk, before changing them; put them back at exit,
   at the next start, and by a small watcher process when the app dies.
2. **One program**: capture, amplify and play one Media program as a raw stream, behind a switch that is off
   by default. Measure the real delay and listen for clicks and leaks.
3. **Groups**: all programs of Chat and Media, with their equalizers; ChatMix, ducking and the level meters
   move to the copy.
4. **Window**: the Game / Chat / Media tabs of the equalizer work without cables; cables stay as a choice.
5. **Fallback**: when capturing fails, the program goes back to playing directly.

Step 2 decides: if it clicks, leaks or is too late, the work stops there.
