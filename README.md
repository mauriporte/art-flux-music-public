# Flux Music

[Flux](https://github.com/sandydoo/flux) (the open-source tribute to the macOS Drift screensaver) that moves to the
music you play. One small listener on a Windows PC hears **only Spotify** and broadcasts the beat on your LAN, so
every Flux on your network (a window on the PC, the screensavers, a Raspberry Pi) reacts in sync. When the music
stops, Flux eases back to its calm self.

- **Bass rules the motion:** the bass pushes the fluid harder, big kicks set off radial "explosions".
- **Mids** speed up the drift; **loudness** sets a gentle brightness (no flashing).
- **Only Spotify:** Windows process loopback on Spotify's process tree, so a game or anything else playing is
  ignored. Works with the normal Spotify desktop app; no Spotify API, no Premium.

## Parts

- `flux-listener`: runs an FFT, sends bass / mid / treble / loudness about 60 times a second as UDP broadcast on
  port 47777, and stops sending in silence.
  - Windows: captures only Spotify and follows it across restarts; `--process Other.exe` listens to another app.
  - Linux: captures whatever the default output plays (its PipeWire/PulseAudio monitor, through `parec`).
  - `--to host:port` (repeatable; default `255.255.255.255:47777` and `127.0.0.1:47777`).
- Several senders at once: every Flux follows the one that started playing last; when it stops, the one still
  playing takes over.
- `flux-music` (Windows, Linux): the Flux that listens.
  - Windows window: never takes focus (a fullscreen game on another monitor stays fullscreen), 60 fps cap,
    **Low power** (30 fps, lighter simulation), right-click menu: Always on top, Borderless, Low power,
    Language (Automatic / English / Español). Global hotkeys **Ctrl+Alt+T / B / L**. Remembers its place.
  - `flux-music.exe /s`: the screensaver mode (every monitor, closes on any input); install a copy as
    `FluxMusic.scr` to pick it in Windows' screensaver settings.
  - On aarch64 Linux (Raspberry Pi 4) it runs fullscreen as a screensaver with settings light enough for the Pi.
- `flux-saver-mac` (macOS, Intel): Flux Music as a screensaver, `FluxMusic.saver`. The Rust part is a static
  library (`cargo build --release -p flux-saver-mac --target x86_64-apple-darwin`, cross-builds from Windows);
  `flux-saver-mac/saver/build.sh` links it on the Mac with the Command Line Tools. The sandboxed screensaver host
  (legacyScreenSaver) may receive UDP, so it follows the beat like every other Flux. Tested on macOS 12 Monterey.
- `projectm-music`: [projectM](https://github.com/projectM-visualizer/projectm) (MilkDrop presets) moving to the same
  music. It hears the PC's own sound first (Windows loopback), otherwise the newest sender on the LAN: its wave packets
  (`FXW1`), or a wave built from the four levels for senders that only send those. Starts fullscreen over every monitor;
  Winamp-style keys (Space/H/Backspace, L lock, R random, G group, Z X C V B player, F fullscreen); preset groups in
  `groups/`, a starting preset in `default.txt`; a calm sound keeps presets drawing in silence.
  - Follow mode (UDP 47779): every projectM announces its preset; one set to follow shows the same (and the same lock),
    starts on what the others show, and switches between Flux Music and projectM with the device that leads.
  - Remote control from the same machine: UDP 127.0.0.1:47778 `next` / `prev` / `lock` / `lock on|off` /
    `follow` / `follow on|off` / `group` / `status` (JSON answer).
  - Needs libprojectM 4 built and installed (`PROJECTM_DIR` = its install prefix); `install-projectm.cmd` installs it
    on Windows, with `projectM.scr` as a launcher for the screensaver list.
- `flux` (library): upstream Flux plus `Flux::set_music(push, drift, brightness)` and `Flux::set_burst(x, y, strength)`.
  With all knobs at 1 and no burst it is upstream Flux exactly.

## Packet (UDP 47777)

20 bytes: `FXM1`, then bass, mid, treble, loudness as little-endian `f32` in 0..1. Wave packets for projectM:
`FXW1`, sample rate (LE `u32`), then mono LE `i16` samples. Easy to read from anything else
(an Android screensaver, a web page through a bridge, LEDs...).

## Build

    cargo test -p flux -p flux-listener -p flux-music
    cargo build --release -p flux-listener -p flux-music
    explorer.exe install-windows.cmd     # Windows: installs both, a Start-menu icon, the listener at login, FluxMusic.scr

Raspberry Pi 4 (cross-compiled with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)):

    cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.36 -p flux-music

## Licence

MIT. projectM-music links libprojectM, which is LGPL-2.1 (not included here). Flux is © 2021 Sander Melnikov (see `LICENSE`); this builds on upstream commit in `UPSTREAM_COMMIT`.
