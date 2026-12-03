# harbor

A launcher for the Xbox Series compatibility layer's engine — the thing the other
launchers do around `darner.exe` / `victory.exe`, written so that it accepts **any**
engine tree, whatever its crates are called.

That last point is the reason this exists. The launcher this project replaces refuses
a runner whose workspace does not carry the `victory-*` app and format crates by name,
which rules out Darner (renamed to `darner-*`) and every fork that followed the rename.
harbor does not care: it points at an executable and at a game folder.

## Lancer le jeu

1. **Construire harbor.** Dans ce dossier :

   ```
   cargo build --release
   ```

   Le binaire est `target\release\harbor.exe`. Rien à installer, aucune dépendance à
   télécharger.

2. **Poser le moteur à côté du jeu.** Prends `darner.exe` (le canal Releases Fluxer du
   projet, lien dans ses notes de version) et copie-le dans le dossier qui contient
   `game_scarlett_master.exe`, par exemple
   `C:\Jeux\GTA VI\GTA6.Xbox.v1.0.2.1-CYBERLEEK`.

3. **Écrire la configuration.** À côté de `harbor.exe` :

   ```
   harbor config write
   ```

   Ça crée `harbor.toml`. Corrige `game_dir` s'il ne pointe pas sur ton dossier de jeu.

4. **Vérifier.** Toujours à côté de `harbor.exe` :

   ```
   harbor doctor
   ```

   Il doit voir `game_scarlett_master.exe` et le moteur, et il te dit la RAM, la
   mémoire libre, le plafond de commit et la carte.

5. **Précharger une fois.** C'est long, c'est normal, et ça reprend où ça s'est arrêté :

   ```
   harbor preload
   ```

   Le garde mémoire coupe le préchargement si la RAM libre descend sous `min_free_mb`
   (3072 Mo par défaut) au lieu de laisser Windows paginer.

6. **Jouer.**

   ```
   harbor play
   ```

   Il pose les switches de `harbor.toml` dans l'environnement du moteur et le lance
   depuis le dossier du jeu.

`harbor play` et `harbor preload` prennent un dossier en argument pour une autre
installation que celle de `harbor.toml`.

## What it does

```
harbor doctor [game folder]   machine report and game folder check
harbor preload [game folder]  translate the shaders and build the host pipelines,
                              stopping under min_free_mb of free memory
harbor play [game folder]     launch the engine with harbor.toml's switches
harbor stats <log...>         what the logs say: fps, memory, drops
harbor config [write]         write or print harbor.toml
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
textures re-uploadées 200 | draws jetes (pipeline) 1610 | indirect 834
```

## harbor.toml

```
game_dir = "C:\\Jeux\\GTA VI\\GTA6.Xbox.v1.0.2.1-CYBERLEEK"
engine = "auto"            # auto: darner.exe puis victory.exe, in game_dir
res = "1440"
dlss = "quality"
frame_gen = "off"          # off is the only sane value on 8 GB of VRAM
fps_cap = "30"
water_light = false
reflection_fallback = true
leave_out = true
gpu_resident = false       # VIvidia's Class 2 ownership, on forks that have it
preload_jobs = 4
min_free_mb = 3072         # the memory guard's floor
```

Any unknown key is put into the engine's environment as it is, so
`VICTORY_TEXSPK_PASS_MS = "8"` or `VICTORY_TITLE_PROFILE = "off"` work without a new
harbor release.

## Requirements

- Windows 10 or 11, 64-bit
- Rust 1.88 or newer to build (`cargo build --release`)
- Your own dump of the Xbox Series build, with an engine executable beside
  `game_scarlett_master.exe`

No third-party crates: the build needs no network. Memory figures come straight from
`GlobalMemoryStatusEx` in kernel32, not from a PowerShell process per sample.

## Status

Working: the five commands above, on real engine logs and a real install.

Not yet: a window, a percentage progress bar for the preload (harbor echoes the
engine's own lines and guards on memory, but does not draw), the DLSS / FSR / D3D12
fetch, and a search for the DLSS files outside the game folder — the launcher beside
this one keeps them under its own `nvidia-sdk`, so `doctor` overstates what is missing.

## Licence

GPL-3.0-or-later, the engine's own licence.
