# EdgeTouch

Turn the edges of a Windows laptop touchpad into controls: slide the left edge for screen
brightness, the right edge for volume, hold the top edge for shortcuts or media keys.

A single native Rust executable (~300 KB, ~2 MB RAM, 0% CPU when idle). No installer, no runtime.

## Requirements

- Windows 10 or 11.
- A **Windows Precision Touchpad**. Check *Settings > Bluetooth & devices > Touchpad*: it should
  say "Your PC has a precision touchpad". Most laptops from 2016 on have one.
- Brightness control works on built-in laptop screens (it uses the `\\.\LCD` display driver).

EdgeTouch reads your touchpad's own size and capabilities from its HID descriptor at runtime, so
it is not tied to one laptop model. To see what it found on your machine:

```
edgetouch.exe --info
```

## Install

1. Download `edgetouch-windows-x64.zip` from the [Releases](../../releases) page and unzip it
   anywhere you like.
2. Run `edgetouch.exe`. A tray icon appears (look under the `^` arrow on the taskbar).
3. Optional, start with Windows: press `Win+R`, type `shell:startup`, and put a shortcut to
   `edgetouch.exe` in that folder.

Settings are saved in `config.toml` next to the exe. To uninstall, quit from the tray menu and
delete the folder (and the startup shortcut, if you made one).

## Gestures

| Gesture | Default action |
|---|---|
| Double-tap the **top-left or top-right corner**, then slide the left edge | Brightness (top = 100%, bottom = 0%) |
| ...then slide the right edge | Volume |
| Triple-tap the **top-left corner** | Open the Claude desktop app |
| Hold a finger still on the **top edge**, left / middle / right part, for 2 s | `Win+D` / play-pause / next track |

The edges switch themselves off 2.5 s after you stop touching them, so normal cursor use and
clicks near the edges are not affected. Two-finger gestures always pass through to Windows.

An on-screen bar shows the level while you slide.

## Settings panel

Left-click the tray icon (or run `edgetouch.exe --settings`).

- **SETTINGS**: turn EdgeTouch on/off, choose what each edge controls, the auto-off time, and what
  the triple-tap and the three top-edge holds do, with a hold time for each.
  Action words: `CLAUDE`, `NEXT`, `SKIP`, `SPEED+`, `SPEED-`, `SPEED=`, or any key combo such as
  `CTRL+ALT+T`, `WIN+D`, `MEDIA_PLAY`, `VOLUME_MUTE`, `F5`. Leave a box empty to turn it off.
- **ZONES**: a drawing of your touchpad at its real proportions. Drag the edges, the top strip and
  its two dividers, and the corners to fit your hand. A dot shows where your finger is right now.

## Playback actions (per app)

`NEXT`, `SKIP` (jump forward), `SPEED+`, `SPEED-` and `SPEED=` look at the app in the foreground
and send that app's key. Built in: VLC, mpv, PotPlayer, Windows Media Player, KMPlayer, GOM, and
YouTube / Udemy / Netflix in Chrome, Edge, Firefox, Zen and Coc Coc.

- Apps not in the table get **no keys** (so nothing is ever typed into a document), except
  `NEXT`, which falls back to the system "next track" media key (works with Spotify and most
  players).
- Add or change apps in `config.toml` with `app_keys` lines; the file explains the format.
- The KMPlayer, GOM, mpv, YouTube, Udemy and Netflix keys have not all been tested by hand.
- Punctuation keys (`]`, `[`, `.`, `,`) assume a US keyboard layout.

## Build from source

Needs Rust (stable, MSVC toolchain) on Windows.

```
cargo test
cargo build --release
```

The binary is `target\release\edgetouch.exe`. A debug build (`cargo run`) opens a console that
logs every gesture state change.

## Known limits

- Brightness: built-in laptop panels only; no external-monitor (DDC/CI) support yet.
- Only the first touchpad found is shown in the ZONES drawing.
- Pads that report several fingers across multiple reports ("hybrid mode") are supported for the
  single-finger gestures EdgeTouch uses; multi-finger input is passed straight to Windows.
