# ptt-latch

A tiny Windows tray app that turns League of Legends team voice (push-to-talk only since [patch 26.23](https://www.leagueoflegends.com/news/game-updates/league-of-legends-patch-26-23-notes/): "Team Voice can only be used with push-to-talk transmission") into a
toggle: tap to go live, tap again to mute. It presses your Team push-to-talk key for you while you are live.

## How it works in one line

You press a toggle key once: ptt-latch holds your Team push-to-talk key down for you (you're live). Press the toggle
key again: it lets go (you're muted). Your normal push-to-talk keeps working as before.

## Setup

1. Run `ptt-latch.exe`. A grey dot appears in the tray. That's it: ptt-latch reads your Team push-to-talk key from
   League's settings by itself (League's default is `C`).
2. Recommended: in League, Settings > Hotkeys > Communication, give Team push-to-talk a second key: `End`.
   ptt-latch then holds `End` instead of `C`, so `C` still works normally by hand and nothing gets typed into chat
   when you go live. (Why `End`: Riot ignores some keys when a program presses them; `End` is tested to work, is not
   used by League and never types anything. See the key list below.)
3. Optional: tray menu > Start with Windows.

## Controls

| You want to | Do this |
|---|---|
| Go live (open mic) | Press the toggle key, `Pause` by default |
| Mute again | Press the toggle key again |
| Talk just while holding a key | Use your normal push-to-talk key (`C`) like always |
| Use a mouse button instead | Set `mouse_toggle = X1` (Mouse 4) or `X2` (Mouse 5): a tap toggles, a hold is push-to-talk. ptt-latch takes that button over while League is in front, so only use one you don't need for anything else in League |

- Change the toggle key with `toggle_key` in `ptt-latch.ini` (tray menu > Open settings, then Reload settings).
  Many laptops have no `Pause` key: use for example `F9` or `Ctrl+F9`. Outside League the toggle key is a global
  Windows hotkey, so use a function key or a combo, not a plain letter.
- It keeps working when you alt-tab out of the game.
- Tray menu: Mute now, Open settings, Reload settings, Start with Windows, Quit.
- Tones are optional (`tones = on`): rising = live, falling = muted, two low = error. Off by default.

## What you see

There is no overlay, on purpose. A window drawn over the game (a "MIC LIVE" pill, tried in 0.1-0.3) took
League's borderless mode from "Hardware Composed: Independent Flip" to "Composed: Flip" in a PresentMon capture:
time until a frame is displayed went from 1.25 ms to 16.4 ms, input-to-photon from 2.9 ms to 18.7 ms, and each
toggle caused a 40-58 ms hitch. So the indicators are:

- League's own talking indicator.
- The tray dot: grey = muted, red = live, amber = live but Riot is not sending (no team voice in this phase, or
  Riot ignored the key). Hover for the tooltip.
- Optional tones (`tones = on`); with tones on, amber also repeats an error tone every 10 s until it clears.

## Which keys work as Team push-to-talk

Riot ignores some keys when a program presses them. Measured in the Practice Tool against the League client's
own `isTransmitEnabled`:

- Works: letters (tested `k`), Home, End, F12, Mouse 4. F1-F11 and digits are assumed to behave like F12 and letters.
- Does not work: F13, F24, Insert, Scroll Lock, Page Up, Pause, Numpad 0.
- Not tested: everything else (for example Semicolon, F14-F23, Page Down, arrows, Mouse 5).

`transmit_key = auto` picks, in this order: End/Home/F1-F12, then letters and digits (they type into chat while
you talk), then a mouse button (its release is also sent to the window under the cursor), then an untested key.
Known-bad keys are skipped and named in the log. An explicit `transmit_key` that is known-bad is obeyed with a warning.

## ptt-latch.ini

| key | default | meaning |
|---|---|---|
| `toggle_key` | `Pause` | F1-F24, Pause, ScrollLock, Insert, Home, End, PageUp, PageDown, Numpad0-9, A-Z, 0-9, optional `Ctrl+`/`Alt+`/`Shift+`/`Win+`; `none` = off. Must differ from the transmit key. |
| `mouse_toggle` | `off` | `X1` (Mouse 4), `X2` (Mouse 5) or `off`: tap = toggle, hold = push-to-talk, only while League is in front |
| `tap_ms` | `250` | a press shorter than this is a tap |
| `transmit_key` | `auto` | `auto` reads League's `Config\input.ini`; or a key name, `X1`, `X2` |
| `tones` | `off` | `on` / `off`: short sounds for live / muted / error |
| `verify` | `on` | while live, ask the League client whether Riot is really sending; auto-mute when the game ends |
| `pill` | (gone) | removed in 0.3.1; an old `pill = ...` line is ignored with a log line |

The log is `ptt-latch.log` next to the exe.

## Resources (measured 2026-12-11, release build 0.4.0, Windows 11)

- Exe 380 KB (388,608 bytes), no dependencies beyond Windows itself.
- Idle, muted, fresh start (also after many toggles): 0 ms of CPU in 60 s, 1.55 MB private memory, 151 handles, 1 thread.
- Live with `verify = on`, 30 s: 78 ms of CPU (about 0.3 % of one core), 4.3 MB private memory.
- After the first live period with `verify = on` the process stays at about 4.1 MB private, 360 handles and
  7 threads even when muted: that is Windows' own HTTPS stack (WinHTTP) staying loaded, and it cannot be unloaded
  (tried: loading and freeing winhttp.dll per live period changed nothing). `verify = off` avoids it completely.
- The mouse and keyboard hooks exist only while a League window is in front. A hook costs a little on every key or
  mouse event while League is in front (the keyboard hook compares one key code per keystroke). Not measured
  separately from the figures above.
- While live and `verify = on`: every 3 s one local request to the League client (the game phase), plus a second
  one (the voice session) while a game is in progress. Nothing is sent anywhere else.

## Good to know

- If ptt-latch is killed (Task Manager, crash) while you are live, Windows still considers the transmit key held:
  start ptt-latch again (it releases the key at start) or tap the key yourself.
- On Quit (or logoff/shutdown) ptt-latch retries a refused key-up for up to 2 s; if Windows still refuses (locked
  screen, elevated window in front) it logs `QUIT: the transmit key could not be released` and exits, and the key
  stays down until you tap it.
- Amber means Riot is not sending although the key is held. ptt-latch re-presses the key once before showing it.

## Is this allowed?

ptt-latch presses a key you bound, the same key you would press by hand. It never reads or writes game memory or
game files, and it only reads the League client's local API (read-only). Riot's terms forbid unauthorized
third-party programs and Riot has not ruled on tools like this one. Use it at your own risk.

## Build

Needs Rust 1.73 or newer (built with current stable; older versions not tried). The only dependency is the `windows-sys` crate.

- On Windows with the MSVC toolchain: `cargo build --release` (the exe is `target\release\ptt-latch.exe`).
- Cross-compiling from Linux: install the target (`rustup target add x86_64-pc-windows-gnullvm`) and an
  llvm-mingw toolchain, then point cargo at its clang as the linker, for example in `.cargo/config.toml`:

  ```
  [target.x86_64-pc-windows-gnullvm]
  linker = "/path/to/llvm-mingw/bin/x86_64-w64-mingw32-clang"
  ```

  and run `cargo build --release --target x86_64-pc-windows-gnullvm`.
- `cargo test` runs the platform-independent logic tests on any OS (on Linux: `cargo test --target x86_64-unknown-linux-gnu`
  if your default target is a Windows one).

## License

MIT, see `LICENSE`.
