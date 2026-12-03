# harbor

A launcher for the Xbox Series compatibility layer's engine — the thing the other
launchers do around `darner.exe` / `victory.exe`, written so that it accepts **any**
engine tree, whatever its crates are called.

That last point is the reason this exists. The launcher this project replaces refuses
a runner whose workspace does not carry the `victory-*` app and format crates by name,
which rules out Darner (renamed to `darner-*`) and every fork that followed the rename.
harbor does not care: it points at an executable and at a game folder.

## What it does today

```
harbor doctor [game folder]   machine report and game folder check
harbor stats <log...>         what the logs say: fps, memory, drops
harbor config                 write or print harbor.toml
harbor play <game folder>     launch the engine with the configured switches
```

`harbor stats` is the part with no equivalent in the other launchers. Given one or
more engine logs it reports the mean, median and worst frame rate, the drawn frames
per second counters, the texture re-uploads, the dropped draws, the missing pipeline
methods, and — the one that matters on 16 GB of RAM — every `working set emptied`
event with the free memory before it and how long the stall lasted, grouped in ten
minute blocks.

Example, from this machine's own sessions:

```
duree 75 min, 823 echantillons de fps
fps moyen 8.7, median 6.4, pire 1.2 | frame p95 406.7 ms
draws/frame max 12105
collines memoire : 74 vidages, RAM libre avant min 29 Mo / median 836 Mo
cout d'un vidage : median 7135 ms, max 9961 ms
textures re-uploadées 200 | draws jetés (pipeline) 1610 | indirect 834
```

## Requirements

- Windows 10 or 11, 64-bit
- Rust 1.88 or newer to build (`cargo build --release`)
- Your own dump of the Xbox Series build, with its engine executable beside
  `game_scarlett_master.exe`

No third-party crates: the build needs no network.

## Status

Working: the four commands above, on real engine logs and a real install.

Not yet: a window, a preload with a progress bar, the DLSS / FSR / D3D12 fetch, and a
memory guard that stops the preload before Windows starts paging. `harbor doctor`
also looks for the NVIDIA DLSS files only in the game folder, while the launcher
beside it keeps them under its own `nvidia-sdk` — that check overstates what is
missing.

## Licence

GPL-3.0-or-later, the engine's own licence.
