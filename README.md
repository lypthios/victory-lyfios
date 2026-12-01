# VIctory-Lyfios

A fork of [VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)
(itself built on [foxhound](https://github.com/readmet3xt-lab/foxhound) and
[VIctory](https://github.com/Marvisak/VIctory)) that adds **AMRE**, an
experimental Adaptive Memory & Resource Engine. Everything else is upstream's
work at its main, commit `5fabb46e` (after `v2026.11.30.03`): the loader, the
Direct3D 12 layer, the shader translator, DLSS and frame generation and the
F1 menu are unchanged; the F3 panel is upstream's with the lines named below
added. GPL-3.0-or-later, as upstream.

This is one person's experiment, not an upstream release. Problems with this
fork belong in this repository's issues, not upstream's.

## What AMRE is

Console titles are written for one memory shared by the CPU and the GPU. On a
PC with a graphics card of its own, VIctory already manages the two memories
with many mechanisms (admission by the video memory budget, pools, sweeps,
deferred release). AMRE adds one coordinating view over them:

- **Telemetry**: once a second, from a thread of its own, it reads the counters
  the layer already keeps (video memory budget and use, RAM and commit, bytes
  by kind, transfers, waits, frame times) and can write them as numbers to a
  JSONL file. The F3 panel gets a few AMRE lines.
- **Memory ledger**: a record for each host copy of a title texture, with
  bytes counted once. It only observes.
- **Budget controller** (v0.2): turns the card's use against its budget, the
  PC's free memory, the commit still to be had and how fast the use grows into
  a pressure state (NORMAL, ELEVATED, HIGH, CRITICAL, RECOVERY) with
  hysteresis, woken by the system's own budget-change notice. Starting lines,
  for an 8 GB card with 32 GB of RAM: free memory under 4 / 2 / 1 GB, commit
  under 6 / 3 / 1.5 GB, the card over 95% of its budget, or over it.
- **Preventive recovery** (v0.2): when the controller is on and those lines
  are crossed, the layer's own trims of idle pools (spare upload and scratch
  memory, idle lists, read-backs, the snapshot pool) run before the PC's
  memory is short by the layer's own, later rule, and optional work (the
  texture prefetch, buffers made ahead) is held back. Nothing in use is
  touched and the budget the layer reads is not changed.
- **Load transition governor** (v0.2): sees a burst of allocation (a scene
  streaming in) in the rates of textures made, bytes copied up, staging
  growth and pipelines queued, and for as long as it lasts holds optional
  work back, lets idle pools go early and looks at memory four times a second.
  It delays nothing a draw needs and inserts no waits.
- **Thrash guard** (v0.2): a texture copy that keeps being let go and made
  again within seconds is kept a while (at most 256 MB in all, only while
  nothing presses).
- **Predictor**: measures which textures come back after they were let go.
- **Vault** (v0.3): the keeper of the file-backed store. The CPU mirrors of
  two-sided buffer copies already live in temporary files of the session
  (`VICTORY_CARD_CPU_FILE=1`, about 1 GB in play: commit not charged). The
  vault gives them a limit and a check of the disk's room, and a cold tier:
  while the PC's memory is short it takes idle mirrors' pages out of the
  working set, measures what came back, and leaves a mirror that is in use
  alone for a time that doubles each time. Nothing else goes to a file:
  title memory is the title's own and hot, and one-sided copies are what
  the card reads.
- **Staging window** (v0.3): while memory is short and no burst of loading
  is under way, spare send memory is kept by what the last 3 to 5 seconds
  used instead of the last 10, so a load's leftovers go sooner.
- **Dropped draws by cause** (v0.3): the panel tells draws waiting for a
  pipeline from failed ones and from those left out on purpose.
- **Process memory, named again** (v0.3): measured on the card, each byte
  of GPU memory in use (the card's own or shared) is a byte of the
  process's private commit. The `process memory:` line says what is left
  unnamed with that counted.
- **Upstream sync** (v0.3.1): upstream's main at `5fabb46e` (the new F1
  menu and F3 panel, the loader's fixes), and six pull requests upstream had
  open and not merged, each with its author: 4864 (a warm shader-cache hit
  copies nothing), 4856 (Streamline's plugin directory), 4870 (out-of-memory
  recovery without allocating) as they are; 4860, 4756 and 4737 off unless
  asked for (`VICTORY_CARD_NO_MIRROR`, `VICTORY_TEXTURE_FAST_QUEUE`,
  `VICTORY_POOL_SMALL_HOST`), since no session here has measured them.
- **Late mirrors in files** (v0.4): a card copy made without a CPU mirror
  (`VICTORY_CARD_NO_MIRROR`, upstream PR 4860) gets it, when a shader comes
  to write it, as a file's view at the address reserved for it, not as
  private commit. Measured without the game: 64 mirrors of 8 MiB left out
  cost 0 MB; 16 made late cost 0 MB of private commit in files, 129 MB in
  process memory.
- **Pools by state** (v0.4, `VICTORY_AMRE_POOLS`): the next block of the
  CPU buffer pools is 8 MiB while memory is short, 16 MiB otherwise on a PC
  of 32 GiB or less, 32 MiB on a larger one. On a fixed sequence of 4000
  buffers: 2000 MB held after the burst with 8 MiB blocks against 4224 MB
  with 64 MiB ones, for 529 blocks made against 66.
- **Texture queue with AMRE** (v0.4, `VICTORY_TEXTURE_FAST_QUEUE`,
  upstream PR 4756): with the budget controller acting, second looks at
  textures already on the card are cut back as memory gets short (none at
  Critical but one aged look a pass), first uploads are never dropped, and a
  look that waited 120 frames gets a reserved share so it cannot starve.
- **Partial detile, coherent and still locked** (v0.4): the pass is one
  asking of the journal before any byte is read, checked again after, with
  the whole texture as the answer whenever anything moved. Its tests pass
  without the game; it stays locked until a played session is measured.
- **Memory profiles and the F1 menu** (v0.4): AMRE's switches are lines of
  the F1 menu, with three profiles (below).

The F3 panel shows nine lines while AMRE is on:

```
AMRE: ADAPTIVE  PROFILE BALANCED
MEMORY PRESSURE: NORMAL
BUDGET CONTROLLER: ACTIVE
RECLAIMED: 0 MB  EARLY 0 MB
FILE: 0 MB  COLD 0 MB  HOT 0
STAGING: 0 MB  IN PLACE 0 MB
LAZY MIRRORS: OFF
POOLS: OFF  TEX QUEUE: OFF
PARTIAL DETILE: LOCKED  UPLOAD: LOCKED
```

With lazy mirrors on the seventh line is `NO MIRROR: n MB  MADE LATE n MB`,
both since the start: the bytes of copies made without a mirror, and of
those the bytes that got one later. With the texture queue on the eighth
ends in `QUEUE: OFF n AGED n`: second looks put off, and let through by
age, since the start.

`RECLAIMED` is cumulative (what the trims gave back since the start, `EARLY`
the part AMRE asked for early). `FILE` is now: bytes in files, which
cost no commit. `COLD` is the part of them out of the working set as last
measured: physical memory given back, not the same thing as the commit.
`HOT` counts mirrors found in use after being taken out. `STAGING` is spare
send and texture staging memory held now. `IN PLACE` is title memory with no
host copy (upstream's in-place paths; 0 unless they are switched on).

What AMRE does **not** do, by design of its review: it does not change the
budget the layer reads, does not evict anything, writes nothing derived from
a title to disk, and the prototypes for partial texture detiling, partial
reads and a texture cache stay locked off in every mode (built into tests
only) until their reads are proven to see one coherent state of memory.

Honest status: built and tested with synthetic data; one play session of an
earlier build was looked at through aggregate numbers only. **No frame-rate
or stability gain of this version has been measured in a game.**

### Switches

| Switch | Values | Default in `victory play` | Meaning |
|---|---|---|---|
| `VICTORY_AMRE` | `0`, `observe`, `adaptive` | `adaptive` | off / numbers only / may act |
| `VICTORY_AMRE_BUDGET` | `0`, `1` | `1` | the budget controller may act (adaptive mode only) |
| `VICTORY_AMRE_PREDICT` | `0`, `1` | off | the predictor (observe or adaptive) |
| `VICTORY_AMRE_VAULT` | `0`, `1` | `1` | the vault's limit and cold tier (adaptive mode only) |
| `VICTORY_AMRE_VAULT_MB` | a number | `20480` | the most the files may hold |
| `VICTORY_AMRE_STAGING` | `0`, `1` | `1` | the shorter staging window under pressure (adaptive mode only) |
| `VICTORY_CARD_NO_MIRROR` | `0`, `1` | `0` | upstream PR 4860: a card copy has no CPU mirror until shaders write it |
| `VICTORY_TEXTURE_FAST_QUEUE` | `0`, `1` | `0` | upstream PR 4756: textures never uploaded go before re-checks |
| `VICTORY_POOL_SMALL_HOST` | `0`, `1` | `0` | upstream PR 4737: 16 MiB buffer blocks and budget-capped spares on small PCs |
| `VICTORY_AMRE_POOLS` | `0`, `1` | `0` (`1` in the experimental profile) | pool blocks sized by AMRE's state (adaptive mode only) |
| `VICTORY_AMRE_PROFILE` | `compatible`, `balanced`, `experimental` | `balanced` | read by `victory play`; the engine reads the switches it sets |
| `VICTORY_AMRE_LOG_DIR` | an absolute folder outside any source tree | none | where the JSONL file goes |

`victory play` (what a launcher starts) applies a memory profile, picked in
the F1 menu under **AMRE: MEMORY PROFILE** (every AMRE line needs SAVE AND
RESTART):

| Profile | What it sets |
|---|---|
| `compatible` | `VICTORY_AMRE=observe`: numbers on F3, nothing acts |
| `balanced` (default) | adaptive mode, the budget controller with its governor, the vault's cold tier, the staging window |
| `experimental` | `balanced`, and lazy CPU mirrors, pools by state, the texture queue with AMRE: tested without the game only |

Each part has its own F1 line (BY PROFILE, ON, OFF); ON or OFF there stands
whatever the profile is, and `--set NAME=value` wins over both. The locked
parts (incremental detiling, partial texture upload, the persistent
resource cache) are shown as LOCKED and are in no profile. No profile
touches DLSS, the resolution, frame generation or ray tracing. The engine
itself is off unless its switches are set, so `victory run` without them
behaves as upstream.

## Building

Windows 10 or 11 x64, [Rust](https://rustup.rs) (the toolchain is pinned in
`rust-toolchain.toml`), Visual Studio Build Tools with "Desktop development
with C++", Git.

```powershell
git clone https://github.com/lypthios/victory-lyfios
cd victory-lyfios
# once: put bcpack-tables.bin in place (next section)
cargo build --locked --release -p victory
```

The executable is `target\release\victory.exe`. Launchers that build runners
from source use
`cargo build --locked --release -p victory --features diagnostics --bins --target x86_64-pc-windows-msvc`,
which this tree builds as well (`target\x86_64-pc-windows-msvc\release\victory.exe`).

### BCPack tables

One file upstream ships is **not in this repository**:
`crates/victory-formats/src/bcpack-tables.bin` (77,982 bytes; SHA-256
`1f1d4760419202bb5672f0c428ce51e456b5d08fbaec8f371d043fd94e01c36b`). Upstream's own
[docs/asset-policy.md](docs/asset-policy.md) says of it that it is "part of
the format, not our work, and the repository's licence does not cover" it, so
the right to redistribute it here could not be confirmed. The build needs it
(`include_bytes!`). Get it from a copy of upstream you obtained yourself and
place it at that path; `.gitignore` keeps it out of commits. Without it the
build stops with "couldn't read ... bcpack-tables.bin".

### NVIDIA's files

DLSS and frame generation need NVIDIA Streamline (`sl.interposer.dll` and its
plugins). They are NVIDIA's, under NVIDIA's licences, and are never in this
repository. As upstream: `victory play` looks in the folder
`VICTORY_STREAMLINE_DIR` names, then in `nvidia-sdk\Streamline\bin\x64` under
`VICTORY_HOME` (default `%LOCALAPPDATA%\victory`; a launcher's runner folder
when it sets `VICTORY_HOME`), then in the same folder beside the executable,
and otherwise offers to fetch the official SDK from
[NVIDIA-RTX/Streamline](https://github.com/NVIDIA-RTX/Streamline). No path of
a particular PC is built in.
`VICTORY_LOCAL_SDK_ONLY=1` forbids any download: only files already there are used.

## Using it from a launcher

A launcher that starts VIctory forks with `victory run <exe> --execute --console <c>`
and sets only folders (`VICTORY_CONFIG`, `VICTORY_CACHE_DIR`, `VICTORY_DATA_DIR`),
as XSEmu does for a runner added from a repository, gets what `victory play`
gives: this fork takes such a start through `play`, with the launcher's folder
for this runner (the one its data folder lies in) as `VICTORY_HOME`. So the F1
menu's saved settings, DLSS, frame generation, the logs and the recommended
profile apply, and NVIDIA's files are looked for in `nvidia-sdk\Streamline\bin\x64`
of that folder. A start with any `VICTORY_...` switch in its environment, or
with `VICTORY_HOME`, stays a plain `run` (`VICTORY_RUN_PLAIN=1` is enough).

XSEmu notices that the BCPack tables are not in this repository and fetches
them itself for every build, so adding the repository's address there is all
an installation or an update takes.

Its **Pre-cache** button runs `victory warm --jobs N <game folder>`. In this
fork `warm` with a folder is the whole preparation (`preload`: every shader
translated, then the pipelines made), in the folders a start uses. Run it
once before the first start, and again after an update of this runner or of
the graphics driver: without it shaders and pipelines are made while playing,
which shows as stutter and as draws left out (the F3 panel's DROPPED).

The command line, the Cargo layout (`-p victory`, the `diagnostics` feature),
`victory play` and its options, `VICTORY_HOME` / `VICTORY_CACHE_DIR` /
`VICTORY_DATA_DIR`, `victory-settings.txt`, F1 and F3 are upstream's, so a
launcher that manages VIctory-NVIDIA manages this fork the same way. The
shader cache is keyed by the build, so a first start translates shaders again.

## Credits for this fork

- Everything upstream: see **Credits** below and
  [docs/UPSTREAM_AUTHORS.md](docs/UPSTREAM_AUTHORS.md). This repository starts
  from a snapshot of upstream; the commit-by-commit history of that work is in
  [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA).
- AMRE was written with [Claude Code](https://claude.com/claude-code) and
  reviewed with Codex.

---

The rest of this page is upstream's README for VIctory on NVIDIA, kept as it
was. Where it says "this fork", it means VIctory-NVIDIA; its issue tracker,
releases and discussions are upstream's, not this repository's.

# VIctory on NVIDIA

> **Reporting a problem?** Please attach **both** logs from the run that went
> wrong. Without them we can only guess. Paste `%LOCALAPPDATA%` into the address
> bar of File Explorer for the default paths below. With `VICTORY_HOME` set,
> look for `logs` there. `victory.exe config` shows the active `data_dir` for crash logs.
>
> 1. **The play log**, in `%LOCALAPPDATA%\victory\logs\`: the newest
>    `victory-nvidia-play-<date>-<time>-<number>.log` (from `victory.exe`) or
>    `victory-nvidia-<date>-<time>.log` (from the script launcher). The window
>    shows its path at the start, on the line `Log: ...`.
> 2. **The crash log**: `%LOCALAPPDATA%\VIctory\data\7952987A\crashes.log`, and,
>    if there is one from that run, the newest `victory-<date>-<time>-<number>.crash.log`
>    in `%LOCALAPPDATA%\VIctory\data\7952987A\temp\`.
>
> Also say which GPU, Windows version (10 or 11) and release you used.
>
> Many errors already have an answer in
> [docs/troubleshooting.md](docs/troubleshooting.md): look there first.

## Frame generation: what your card supports

| Your card | Frame generation | Limits |
| --- | --- | --- |
| GeForce RTX 40 and RTX 50 | **DLSS frame generation** | 2x on RTX 40; more than 2x (up to 6x) needs an RTX 50 |
| GeForce RTX 20 and RTX 30 | **AMD FSR 3 frame generation**, or **DLSS multi frame generation (MFG) through the [MFG Unlocker](https://github.com/dashdogy/MFG-Unlocker) mod** (F1, MFG UNLOCKER; see [below](#mfg-unlocker)) | FSR 3: **2x at most**. MFG Unlocker: a third-party mod, not made or supported by NVIDIA or by this fork; NVIDIA itself offers DLSS frame generation only on RTX 40 and later. DLSS upscaling works on these cards either way, so the Series X profile is fine |
| Other cards (no DLSS) | **None** | FSR 3 frame generation needs DLSS upscaling on, on both consoles |

- **At every start the game tells you** which one your card runs, and why
  not if it can't, at the top of the picture for the first 30 seconds (and
  in the console window).
- **F1 menu, FRAME GEN TYPE**: AUTO (DLSS where the card has it, else FSR 3),
  DLSS, or FSR 3 (also on an RTX 40/50, if you prefer it). FRAME GENERATION
  switches it off or on.
- FSR 3 needs DLSS upscaling on, on both consoles (so does a Series S picture
  other than 1280x720; with DLSS off the start says what was turned off).
- FSR 3 needs AMD's FidelityFX DLLs (`amd_fidelityfx_loader_dx12.dll` and
  `amd_fidelityfx_framegeneration_dx12.dll`, about 30 MB). They are AMD's and
  not part of this program. On a card without DLSS frame generation (or with
  FSR 3 chosen in F1) the first start of `victory.exe` asks once whether to
  download them from AMD's own GitHub (the FidelityFX SDK);
  `victory.exe get-fsr` does it later, and `Get-AMD-FSR.cmd` does it for the
  script launcher. Each file is checked against the copy this fork was tested
  with, and only loaded with AMD's valid signature. A `fidelityfx` folder next
  to `victory.exe`, or `VICTORY_FIDELITYFX_DIR`, works too.

## Quick start: how to run it

**The easy way: one file, nothing to build**

1. Download `victory.exe` from the
   [latest release](https://github.com/trustno1-coder/VIctory-NVIDIA/releases/latest).
2. Put it into the folder of **your own dump** of the title's Xbox Series
   build v1.0.2.1, next to `game_scarlett_master.exe`.
3. Double-click it. Windows may say the publisher is unknown (the file is not
   signed): "More info", then "Run anyway".

Every setting of the in-game **F1** menu, what it does and what it costs, is explained in
[The F1 menu: every setting explained](#the-f1-menu-every-setting-explained).

Prompts follow the F1 settings only, nothing is detected: Xbox button prompts
by default, keyboard keys when CONTROLS is KEYBOARD or MOUSE AND KEYBOARD is on.
Animated hold prompts keep their original icons. A custom mouse-and-keyboard
bindings file keeps the gamepad pictures.

- The first start asks once whether to download NVIDIA's DLSS and frame
  generation files (about 70 MB) from NVIDIA's own GitHub. They are NVIDIA's
  and are not part of this program; say no and the game still runs, with its
  own upscaling and no frame generation.
- Settings, saves, caches, logs and NVIDIA's and AMD's files are kept under
  `%LOCALAPPDATA%\victory`. The one exception is on Windows 10. Its own Direct3D 12
  stops at shader model 6.5, and the game's translated shaders need 6.6. Without
  6.6 the game shows a black screen and closes within seconds. So the first start
  there offers to fetch Microsoft's newer Direct3D 12 runtime (the D3D12 Agility
  SDK, `D3D12Core.dll`, about 22 MB from nuget.org). It goes into a `D3D12`
  folder beside `victory.exe`. `victory.exe get-d3d12` does the same by hand,
  `Get-D3D12.cmd` does it for a build of your own (into `target\release\D3D12`),
  and `scripts\play-nvidia.ps1` (and `PLAY_FRAMEGEN.cmd`)
  runs it when that folder is missing and no device runs shader model 6.6.
  The file is checked against Microsoft's signature and the tested SHA-256.
  Windows 11 keeps using its own runtime. A `D3D12` folder that is already
  there, for example from a repack or another guide (1.618, 1.620), is used
  at the version of its `D3D12Core.dll`. Before v2026.11.27.6 that version
  had to be 1.614, or Windows refused Direct3D 12 with `0x887E0003` (the
  fix in .4 and .5 did not take effect).
- To use another drive, set `$env:VICTORY_HOME = 'E:\VIctory Data'` in
  PowerShell, then run `.\victory.exe config` in that window to check the cache
  and save directories. For future launches, run `setx VICTORY_HOME "E:\VIctory Data"`
  and open a fresh terminal from Start. Use an absolute path outside the repository.
  VIctory creates missing directories. Existing files stay in their original location.
  To keep using existing saves, copy the `data` folder with the game closed or
  point `VICTORY_DATA_DIR` at the existing folder.
- `VICTORY_CACHE_DIR` and `VICTORY_DATA_DIR` each override the corresponding
  `[paths]` entry in `victory.toml`. Those entries take precedence over the
  `cache` and `data` defaults under `VICTORY_HOME`. The Pareto launcher uses
  `cache-pareto` unless `VICTORY_CACHE_DIR` is set. GPU drivers and third-party
  SDKs manage their own internal caches separately.
- You need Windows 10 or 11, 32 GB of RAM or more, an SSD and an NVIDIA
  GeForce RTX card with a recent driver. This repository and its releases
  contain no game files.
- **The first start of each new version makes every shader first.** A new
  `victory.exe`, with DLSS frame generation on, runs at about 14 fps on its first
  start and normally from then on. So the first start translates and builds
  every shader before the game's first frame, says so on the console, and then
  plays at the usual frame rate. It takes a while, and it doesn't happen again
  for that version (a mark is kept in `%LOCALAPPDATA%\victory\warmed`). The
  older behaviour, play ten seconds and start the game again, is still there:
  `--set VICTORY_WARMUP_RESTART=10`.
- <a id="mfg-unlocker"></a>**RTX 20 and 30 cards: DLSS multi frame generation
  (MFG) works through the [MFG Unlocker](https://github.com/dashdogy/MFG-Unlocker)
  mod.** The fork supports loading it, but the mod is someone else's: it is not
  made or supported by NVIDIA (whose DLSS frame generation is for RTX 40 and
  later) or by this fork, and we have not tested it on an RTX 20 or 30
  ourselves. It is an option, off by default: **F1, MFG UNLOCKER, ON**, then
  restart. On, the next start
  downloads it by itself from the mod's own GitHub release (v1.7.2, about 5 MB,
  checked against the SHA-256 its author published) into
  `%LOCALAPPDATA%\victory\mfg-unlocker`, and every start loads it. Nothing is
  renamed or copied. The script launcher loads it too
  (`scripts\play-nvidia.ps1`, and Steam through it): before, only
  `victory play` did, so a start from the script carried the switch and no mod.
  What it unlocks is DLSS frame generation, so **DLSS has to be on and FRAME
  GENERATION at 2X or more**; with frame generation off, or FSR 3 picked, the
  mod is left out rather than loaded for nothing, and the start says so.
  Generated frames appear only in the game itself, with its window focused —
  not on the title screen or while loading. The start's notice then reads
  `FRAME GEN: DLSS, UNLOCKED BY A MOD`. On an RTX 20 or 30 the first start also asks once (No unless
  you type y). `victory.exe get-mfg` downloads it by hand. The mod writes its own
  `RTXMFG-...` logs and settings beside `victory.exe`, and Backspace opens its
  menu. The start's notice says "UNLOCKED BY A MOD" and the log says it was
  loaded. If the game crashes or frame generation fails, turn it off in F1 (or
  add `VICTORY_MFG_UNLOCKER=` to `%LOCALAPPDATA%\victory\victory-settings.txt`).
  FSR 3 frame generation (2x) is the fully supported way on those cards. A
  `winmm.dll` copy of the mod beside `victory.exe` still works too.
- RTX 20 and 30 cards can also run
  [DLSS Enabler](https://www.nexusmods.com/site/mods/757) (not ours either;
  tried on an RTX 2080 with the script launcher): frame generation from 2x to
  6x by Streamline's count. It takes four steps of set-up and has known faults,
  in [docs/dlss.md](docs/dlss.md#rtx-20-and-30-cards-dlss-enabler-a-mod-not-ours).

**Choosing a GPU on a PC with more than one**

If VIctory picks a different GPU than you intended, open PowerShell in the
folder containing `victory.exe`. Set `VICTORY_ADAPTER` and launch from the same
window.

```powershell
$env:VICTORY_ADAPTER = 'RTX 5070 Ti'
.\victory.exe
```

Replace `RTX 5070 Ti` with a distinctive part of your GPU's name. VIctory
uses the first hardware adapter whose name contains that text, ignoring case.
If no name matches, it uses its default selection. Check the `adapter` field
on the `host device on the card` line in the play log to see which GPU it chose.

**In the game**

In F1, **CONTROLS** selects Auto, Keyboard, Gamepad, or DualSense (Native). Save and restart to apply it. Auto keeps the mixed input behavior. Keyboard uses keyboard gamepad emulation. Mouse capture remains a separate setting for Auto and Keyboard. Gamepad accepts XInput and uses native Sony HID when XInput is unavailable. DualSense (Native) reads the original DualSense and DualSense Edge over USB or Bluetooth, even if a virtual XInput pad is present.

- **F1** brings up the settings menu (arrow keys + Enter, or mouse hover,
  left-click `<`/`>`/actions, right-click back/close, and scroll wheel): DLSS,
  frame generation, frame rate cap, `VEHICLE AUTO-CENTER`, and more.
- For controller navigation in F1, set `VICTORY_MENU_PAD=menu` before
  launch. Open F1 with the keyboard or a spare controller button mapped
  to F1 in your input software. On the physical pad in slot 0, D-pad
  up/down picks a row, left/right changes its value, A (Cross) activates it
  and B (Circle) goes back. Select **STATS PANEL (F3)** to toggle F3.
- To also open or close F1 with L3+R3, use `VICTORY_MENU_PAD=1`. Press the
  two sticks within 250 ms of each other while they overlap. Release both
  to rearm. When the game uses that pad, both clicks reach it on their original samples,
  so this shortcut can also trigger a game binding. Use `menu` with a
  dedicated F1 binding if the game uses that combination.
- Controller navigation is off by default. It takes only fresh navigation
  presses while F1 is open, focused and has no controller toggle pending.
  A consumed press stays held back until release or focus loss. In the
  background the full pad passes through. Other controller slots, analog
  sticks and triggers pass through.
- In mouse and keyboard mode, the menu can still read the slot-zero XInput
  pad while the game keeps its keyboard and mouse input. In **Key Bindings**,
  select a row with A, then press the keyboard key or mouse button to assign.
  B cancels a pending assignment or returns to Settings.
- **F3** shows the stats panel (frame rate, frame generation, draws, GPU and
  memory numbers).
- **Pads**: Xbox (XInput) pads, PlayStation 4 and 5 pads, and generic HID
  pads (DirectInput pads), such as the no-name USB pads sold as "PC
  Controller" or "USB Gamepad" (tested with a DragonRise "PC Controller",
  0079:0126). An Xbox pad, while one is connected, is read instead of them.
  Generic pads do not rumble. Their buttons follow the PlayStation
  look-alike layout (Logitech and Nintendo pads get those makers' usual
  numbering, not tested here). A flight stick or a wheel is read as a pad
  too; if one moves the camera by itself, turn generic pads off (below). If
  yours comes out wrong, run `victory.exe pads` in a command prompt and
  press each button: it shows the number each one sends. Then add a line
  `VICTORY_PAD_BUTTONS=` to `%LOCALAPPDATA%\victory\victory-settings.txt`,
  with the numbers for A,B,X,Y,LB,RB,LT,RT,View,Menu,LS,RS (A is the bottom
  button). The default is `VICTORY_PAD_BUTTONS=3,2,4,1,5,6,7,8,9,10,11,12`.
  `VICTORY_GENERIC_PADS=0` turns generic pads off (`VICTORY_DUALSENSE=0`
  turns off only the PlayStation pads).
- **F8** toggles vehicle camera auto-center bypass live (bypassed by default;
  `VICTORY_VEHICLE_AUTO_CENTER=1` or **F1 > VEHICLE AUTO-CENTER** re-enables it).
- **F9** manually toggles mouse cursor capture; **`[`** / **`]`** step mouse
  sensitivity down/up by 15%.
- **Native 1:1 mouse aiming & keyboard controls** (`VICTORY_NATIVE_MOUSE=1` by
  default; `=0` falls back to `VICTORY_MOUSE_CAPTURE`):
  - **Camera & menus**: raw mouse deltas drive 1:1 camera radians with native
    ADS/zoom scaling, and automatically release/restore the cursor on the Pause
    menu, Map, Shop/Modal UI, and the **F1** overlay (click back in to re-lock
    without firing or aiming).
  - **World Map (`VICTORY_MENU_MOUSE=1` by default)**: drag with `LMB` (past
    4 px threshold) or `MMB` for 1:1 cursor-anchored panning, `LMB` click =
    `A` (select / waypoint), `MMB` click = `X`, `RMB` = `B` (back), wheel =
    native cursor-pivot zoom in/out, `Mouse4`/`Mouse5` = `LB`/`RB` tabs.
  - **In-game menus (`VICTORY_MENU_MOUSE=1` by default)**: hover mouse to
    select menu items, `LMB` = `A` (select), `RMB` = `B` (back), scroll wheel =
    fast D-pad `Up` / `Down`, `Mouse4`/`Mouse5` = `LB` / `RB` tabs.
  - **On foot / aircraft**: `WASD` move/pitch, `LMB` = RT (fire), `RMB` = LT
    (aim), `MMB` / `H` / `Ctrl` = R3, `Shift` / `F` = L3, `Space` / `Enter` = A,
    `R` / `Backspace` = B, `X` / `Y`, `Q` = LB, `E` = RB, `Esc` = Menu,
    `Tab` = View, Arrow keys = D-pad (when no controller is attached, `IJKL` and
    `Z`/`C` also drive the stand-in right stick and triggers).
  - **Radial wheel (`Q`)**: moving the mouse selects sectors; scrolling the
    mouse wheel cycles sub-slot items via `RT` / `LT` (`VICTORY_WHEEL_SCROLL_INVERT=1`
    inverts wheel direction).
  - **Driving (non-aircraft vehicles)**: `W` = RT (throttle), `S` = LT
    (brake/reverse), `A`/`D` steer, `LShift`/`LCtrl` pitch forward/back
    (bikes/boats), `Space` = A, `E` = RB (handbrake), `F` = L3 (horn), `MMB` = R3
    (look behind), and when the radial wheel is closed `RMB` = LB / `LMB` = RB.
  - **Tuning env vars**: `VICTORY_MOUSE_SENS` (default `0.0015`),
    `VICTORY_MOUSE_INVERT_Y=1`, `VICTORY_WHEEL_SENS` (default `0.008`),
    `VICTORY_WHEEL_SCROLL_INVERT=1`, `VICTORY_MAP_DRAG_SENS` (default `2.5`),
    `VICTORY_MAP_DRAG_INVERT=1`, `VICTORY_MENU_MOUSE=0`,
    `VICTORY_VEHICLE_AUTO_CENTER=1`, `VICTORY_NATIVE_MOUSE=0`. With native
    aiming disabled, the existing **F1 > MOUSE AND KEYBOARD** mode uses the
    custom keys and sensitivity in `bindings.ini`.

**Building it yourself instead**

Install [Rust](https://rustup.rs) and the
[Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
with "Desktop development with C++", then in PowerShell:

```powershell
git clone https://github.com/trustno1-coder/VIctory-NVIDIA
cd VIctory-NVIDIA
.\Get-NVIDIA-DLSS.cmd
powershell -ExecutionPolicy Bypass -File scripts\play-nvidia.ps1 -Exe 'D:\Games\MyDump\game_scarlett_master.exe'
```

Put the path to **your** `game_scarlett_master.exe` in the last line. The
first start builds the layer, which takes a few minutes.

**Starting it through Steam (controller support)**

A game started outside Steam gets neither Steam's overlay nor Steam Input,
which is what a Stadia controller needs (over Bluetooth it is a generic HID
pad, not XInput, and Steam Input is what turns it into the virtual Xbox pad the
title reads). Steam starts `victory.exe` itself:

1. Steam, **Games → Add a Non-Steam Game → Browse** → your `victory.exe`
   (`target\release\victory.exe` after a build, or the release's), then
   **Add Selected Programs**. Rename it if you like (right-click, Properties).

2. Right-click it, **Properties → Launch Options**, and put `play` and the path
   of **your own** `game_scarlett_master.exe` there:

   ```
   play "D:\Games\MyDump\game_scarlett_master.exe"
   ```

   Switches go after it as `--set NAME=VALUE`, e.g.
   `play "D:\Games\MyDump\game_scarlett_master.exe" --set VICTORY_AMBIENT=0.8`.
   A `victory.exe` beside `game_scarlett_master.exe` needs no launch options.

3. Controllers: Steam, **Settings → Controller** — turn on **Steam Input for
   Xbox/PlayStation controllers** and **Generic Gamepad Configuration Support**
   (a Stadia controller is a generic pad, so that second one is what makes
   Steam Input answer for it). Start the game from Steam and, in its controller
   settings, pick a gamepad template.

   The game has to be started from Steam for this: Steam Input only reaches a
   game Steam itself started. Pair the controller first (Stadia: hold
   **Stadia** + **Y** until the light flashes; Windows, Settings, Bluetooth),
   and check under Settings → Controller that Steam lists it.

   If nothing answers in the game, start it once with
   `... --set VICTORY_GAMEPAD_LOG=1`: the log
   (`%LOCALAPPDATA%\victory\logs`, the file the console names on its `Log:`
   line) then says, per pad slot, which XInput path answered and what the pad
   sent, or that no pad answered it at all.

   **F1's MOUSE AND KEYBOARD (`VICTORY_MNK=1`) turns the pad reader off
   altogether** — the mouse and the keyboard stand in for the pad instead, and
   then neither the Stadia controller nor Steam Input's virtual pad is read.
   For a controller, switch MOUSE AND KEYBOARD off in F1 (the console line
   `mouse/keyboard on: ...` at the start says when it is on).

- The whole chain is what Steam started (its PowerShell, the script,
  `victory.exe`, the title), so Steam counts the game as running and keeps its
  overlay and Steam Input on it until the game window closes.
- The F1 menu's saved settings stay where the script keeps them
  (`victory-settings.txt` in this folder), because this runs the same script.
- **Release download instead:** if `victory.exe` sits in your dump's folder, add
  *that* to Steam with no launch options — started with no arguments it plays
  the title beside it. Its switches are the built-in launcher's own, though,
  and its F1 menu saves to `%LOCALAPPDATA%\victory\victory-settings.txt`.

Options, requirements in full and the details are under
[How to run it](#how-to-run-it).

A fork of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer
that runs an Xbox Series title natively on Windows from files **you** supply,
tuned for **NVIDIA RTX** cards.

> **This repository contains no game files, code or assets.** You need your
> own legally obtained copy of the title. It is not affiliated with or endorsed
> by the title's developer or publisher, nor by NVIDIA. See
> [docs/asset-policy.md](docs/asset-policy.md).

## The F1 menu: every setting explained

Press **F1** while playing to open the settings menu. Use the arrow keys and
Enter, or the mouse. **Left and right** change the highlighted setting. On the
PAGE row they turn the page. The three lines at the bottom of the menu say what
the highlighted row does.

- **Changes are saved as you make them** to
  `%LOCALAPPDATA%\victory\victory-settings.txt` (or `VICTORY_HOME`).
- **Most settings apply at the next start.** Use **SAVE AND RESTART NOW** to
  apply them right away. The ones marked *live* below change at once.
- **A value in amber** is one you changed from the default.
- This guide is for **v2026.11.30.04 and later**. That version split the menu
  into pages and added PRESETS and the STATS PANEL page. Older releases have
  most of the same rows in one long list.

**Default** is what a fresh install starts with, and what RESET ALL TO PLAY DEFAULTS
brings back. A preset changes the rows it sets.

How to read the **Performance** column:

- **Faster** or **slower** is the effect on frame rate.
- **GPU** means the setting changes work done by the graphics card.
- **CPU** means it changes work done by the processor.
- **RAM** and **VRAM** mean it changes memory use.

To see what holds back *your* frame rate, turn on **WHAT LIMITS FPS (F2)**. It
names the bottleneck (the card, the CPU, or shaders still being built) and
suggests what to change.

### On every page

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **PRESETS** | CUSTOM, ULTRA PERFORMANCE, LOW, MEDIUM, HIGH, VERY HIGH, MAX (HIGHEST QUALITY) | **CUSTOM** | Sets resolution, console, DLSS, ray tracing and the lighting rows at once (see the table below). Changing any of those rows afterwards turns it back to CUSTOM. Needs a restart. | The biggest single lever. ULTRA PERFORMANCE gives the most fps and uses the least memory. MAX is the heaviest by far. |
| **PAGE** | PICTURE, LIGHTING, MEMORY, FRAME GENERATION, DISPLAY AND INFO, STATS PANEL, CONTROLS, TOOLS, ADVANCED | **PICTURE** | Which group of settings is shown. Never saved. The menu always opens on PICTURE. | None. |

What each preset sets:

| Preset | Console | Resolution | DLSS | Ray tracing | Lighting rows | Repainted textures |
| --- | --- | --- | --- | --- | --- | --- |
| ULTRA PERFORMANCE | Series S | 960x540 | Performance | Off | Off (light estimate, reflection estimate, fog cap and gray shadow lift all off) | Off |
| LOW | Series S | 960x540 | Performance | Off | On | Off |
| MEDIUM | Series S | 1280x720 | Quality | Off | On | Off |
| HIGH | Series X | 1920x1080 to 2560x1440 | Quality | Off | On | Off |
| VERY HIGH | Series X | 2560x1440 | DLAA (native) | Software | On | Off |
| MAX | Series X | 3840x2160 | DLAA (native) | Hardware | On | Every 4 frames |

ULTRA PERFORMANCE also keeps memory use low. Water light and the two left-out
passes (see LIGHTING) stay at their defaults in every preset.

### PICTURE

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **RESOLUTION** (Series X) | 2560X1440, 1920X1080 TO 2560X1440, 3840X2160 | **2560X1440** | The size the game draws at. "1920x1080 to 2560x1440" draws at 1080p and shows the result at 1440p. | One of the largest GPU costs. 1440p draws about 1.8 times the pixels of 1080p. 4K draws 2.25 times the pixels of 1440p and uses much more VRAM. |
| **RESOLUTION** (Series S) | 1280X720 (THE GAME), 1113X626, 960X540, 640X360 (ARMS FLICKER) | **1280X720 (THE GAME)** | Series S sizes; the picture shown is 1920x1080. Anything other than 720 needs DLSS (720 = Quality, 626 = Balanced, 540 = Performance, 360 = Ultra Performance). No DLAA on Series S: it stops the game during boot. | Smaller is faster. Avoid 640x360: the character's arms flicker. |
| **CONSOLE** | SERIES X, SERIES S (FASTER) | **SERIES X** | Which Xbox the game believes it runs on. Series X has more detail, longer view distance and larger textures. Series S is the cut-down version. | **Series S is much lighter** on GPU, CPU, RAM and VRAM. Use it on 8 GB cards or slower PCs. Series X looks better. |
| **DLSS** | QUALITY, BALANCED, PERFORMANCE, ULTRA PERFORMANCE, DLAA (NATIVE), OFF | **QUALITY** | NVIDIA upscaling. The game draws a smaller picture and DLSS rebuilds it at full size. DLAA draws at full size and uses DLSS only to smooth edges. Needs an RTX card. OFF shows the picture exactly as the game draws it. | Quality > Balanced > Performance > Ultra Performance, from best looking to fastest. DLAA is the slowest DLSS mode (native resolution) and the sharpest. OFF costs nothing extra but has no upscaling. |
| **DLSS MODEL** | DEFAULT, AUTO (BY MODE), K, J, M, L | **DEFAULT** | Which DLSS model does the upscaling. DEFAULT is the one the game ships with. AUTO uses NVIDIA's recommendation for the mode: M for Performance, L for Ultra Performance, K otherwise. | Small differences in sharpness and ghosting. The newer models (K, M, L) cost a little more GPU time. |
| **RAY TRACING** | OFF, SOFTWARE, HARDWARE | **OFF** | The game's ray-traced light, shadows and reflections. SOFTWARE runs them in shaders. HARDWARE runs them on the card's RT cores and is still a trial. With OFF, the LIGHT ESTIMATE stands in for them. | **Big GPU cost** either way. HARDWARE also uses a lot more VRAM (above 10 GB at Max). OFF is by far the fastest. |
| **GPU** | AUTO, then each graphics card in the PC | **AUTO** | Which card runs the game on a PC with more than one. AUTO uses the card the monitor is plugged into, otherwise the one with the most memory. | Pick your fastest card if AUTO picks wrong. |
| **FRAME RATE CAP** | NONE, 120, 60, 30 (THE GAME) | **NONE** | The most frames per second shown. 30 is what the console runs at. | A cap that your PC can always reach keeps frame pacing even, the card cooler and quieter. It never raises fps. |

### LIGHTING

These settings exist because, without ray tracing, the game would leave
some places unlit. They make up for what ray tracing would have provided.

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **LIGHT ESTIMATE** | 0.8, 1, 0.5, OFF | **0.8** | Light for places the game normally lights with ray tracing, made without it. Higher is brighter in shade and indoors. With OFF, rooms and shadows get much darker. | Very small. |
| **GRAY SHADOW LIFT** *(live)* | 0% (OFF) to 100% (MAX), in steps of 10% | **0% (OFF)** | Brightens the darkest pixels of the picture, before the HUD is drawn. For scenes that look too dark on your screen. | None. |
| **NEUTRAL PROBE LIGHT** | ON, OFF | **OFF** | Where the light estimate finds no light, use plain gray light instead of a colored tint. No effect with ray tracing on, or with LIGHT ESTIMATE off. | None. |
| **REFLECTION ESTIMATE** | ON, OFF | **OFF** | Reflections show a stand-in for what they would reflect, instead of just the sky. It can produce odd colors: turn it off if reflections look wrong. | Very small. |
| **FOG CAP** | 1, 1.5, 2, NONE | **1** | The brightest fog and haze may get. Lower keeps fog from glowing. NONE leaves fog as the game makes it. | None. |
| **WATER LIGHT** | OFF, ON | **OFF** | ON lights the water by its depth. OFF makes the water darker and bluer. It is off by default because ON showed dark blocks underwater on some cards. | OFF is a little faster. |
| **FACE RELOCATION AND HEAT HAZE** | LEFT OUT, RUN (SLOWER, SMEARS) | **LEFT OUT** | Two passes of the game: one adjusts faces, the other draws heat shimmer. They are skipped by default because they broke the picture (smears) on some cards. | LEFT OUT is faster. |
| **REPAINTED TEXTURES** | OFF, EVERY FRAME, EVERY 4 FRAMES | **OFF** | How often to look for textures the game redraws without saying so (screens, dynamic signs). More often shows changes sooner. | **Costs CPU time**: EVERY FRAME is the most expensive. OFF uses the normal checks. |

### MEMORY

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **VIDEO MEMORY LIMIT** | AUTO, 4 GB, 6 GB, 8 GB, 10 GB, 12 GB | **AUTO** | The most video memory (VRAM) the game aims to use. AUTO is what Windows says the card can give. A lower limit leaves room for other programs (browser, recording, Discord), but textures may load later. | Set it **below** your card's size if you get stutters or "out of memory" crashes with apps open. Setting it higher than the card has does not help. |
| **SOFT VIEWS (NO CUT FREEZES)** | ON, OFF | **ON** | Memory that the game maps at two addresses is kept as copies rather than as Windows views, which froze the game at cutscene cuts. | ON avoids freezes. It uses a little more RAM. |
| **TEXTURE NO WAIT** | ON, OFF | **ON** | A texture that is still loading is shown with whatever has arrived instead of the game waiting for all of it. | ON gives **fewer stalls**. A texture may look blurry for a moment. |
| **SKIP BIG COPY-BACKS** | ON, OFF | **ON** | What shaders write into big buffers stays on the card instead of being copied back to the PC every frame. | ON is **faster**. Turn it OFF only to test whether part of the picture is missing. |

### FRAME GENERATION

Frame generation adds frames that are made between the game's own frames.
Motion looks smoother, but the game itself does not run faster, and your
input gets slightly more delay.

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **FRAME GENERATION** | OFF, 2X, 3X, 4X, 5X, 6X (MOST) | **OFF** | How many frames are shown for each frame the game makes. 2X needs an RTX 40 or later (or FSR 3 or the mod on older cards). 3X and more need an RTX 50. | Raises the **shown** fps, not the game's own fps. It costs some GPU time and VRAM. Works best when the game already reaches 30 fps or more. |
| **FRAME GEN TYPE** | AUTO, DLSS, FSR 3 (OLDER CARDS), FSR 4 (EXPERIMENTAL) | **AUTO** | Which frame generation is used. AUTO picks DLSS on RTX 40 and later, and AMD FSR 3 (2x only) on older cards. FSR 3 needs DLSS upscaling on. | DLSS frame generation paces frames better. FSR 3 works on RTX 20 and 30 cards. |
| **FRAME GEN PAUSED IN MOVIES** | OFF, ON | **OFF** | ON pauses frame generation while the game plays a video. In the open world the game handles a video almost every frame, so ON can leave frame generation off the whole time. | Leave it OFF unless videos look wrong. |
| **MFG UNLOCKER (MOD, RTX 20/30)** | OFF, ON | **OFF** | A third-party mod, not ours, that lets RTX 20 and 30 cards run DLSS frame generation. With ON, it is downloaded from its GitHub at the next start. NVIDIA does not support it: if the game fails, turn it off. | Like DLSS frame generation, on cards NVIDIA does not offer it for. |
| **FORCE 3X ON RTX 40 (MOD)** | OFF, ON | **OFF** | 3x DLSS frame generation on RTX 40 through the same mod. RTX 40 has no flip metering, so pacing is less even than 2x. | More shown frames, less even pacing. |

### DISPLAY AND INFO

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **WHAT LIMITS FPS (F2)** *(live)* | OFF, ON | **OFF** | A line at the top says what holds your frame rate back (the card, the CPU, or shaders still being built) and what may help. **F2** turns it on or off while playing. | Negligible. The best first step when the game runs slowly. |
| **FPS AT THE TOP** *(live)* | ON, OFF | **ON** | The line at the top of the screen with the frame rate and how long each frame takes. | Negligible. |
| **FULLSCREEN (NO BORDER)** | OFF, ON | **OFF** | ON fills the screen with a borderless window. OFF is a normal window you can move and resize. | No real difference. |

### STATS PANEL

**F3** shows or hides the panel while playing. Every row on this page is
*live*.

| Setting | Options | Default | What it does |
| --- | --- | --- | --- |
| **STATS PANEL (F3)** | OFF, ON | **OFF** | The panel of numbers in the top corner. |
| **SEE-THROUGH** | OFF (SOLID), 25%, 50%, 75% | **OFF (SOLID)** | How much of the game shows through the panel's background. The text stays solid. |
| **FPS AND FRAME TIME** | SHOWN, HIDDEN | **SHOWN** | Frames per second, how long a frame takes, and the longest recent frame (stutters show up there). |
| **CONSOLE AND BUILD** | SHOWN, HIDDEN | **SHOWN** | Which console the game runs as, and which build of this program. |
| **RESOLUTION, DLSS, RAYS** | SHOWN, HIDDEN | **SHOWN** | The size drawn and shown, DLSS and its model, frame generation, and which ray tracing runs. |
| **GPU TIME AND DRAWS** | SHOWN, HIDDEN | **SHOWN** | How long the card works on a frame, and how long the game waits for it. A busy GPU means the card limits your fps. Also draws per frame, and draws skipped. |
| **GAME RAM AND VRAM** | SHOWN, HIDDEN | **SHOWN** | The RAM the game uses, and its video memory out of what Windows gives it, plus shared memory. |
| **CPU USE AND FREE RAM** | SHOWN, HIDDEN | **SHOWN** | How busy the CPU is (the game and the whole PC), free RAM, and how much more can be committed. |
| **PC SPECS (CPU, RAM, GPU)** | SHOWN, HIDDEN | **SHOWN** | Your CPU and its current clock, your RAM (size, speed, sticks), and your GPU and its video memory. Handy for screenshots in bug reports. |
| **GRAPHS** | SHOWN, HIDDEN | **SHOWN** | The last two minutes as graphs: fps, CPU use, RAM, VRAM. |
| **WHAT THE PANEL COSTS** | OFF, ON | **OFF** | How many microseconds the panel itself takes per frame. For testing. |


### CONTROLS

| Setting | Options | Default | What it does |
| --- | --- | --- | --- |
| **CONTROLS** | AUTO, KEYBOARD, GAMEPAD, DUALSENSE (NATIVE) | **AUTO** | AUTO shows controller prompts, or keyboard prompts when MOUSE AND KEYBOARD is on. KEYBOARD makes the game always see keyboard and mouse. GAMEPAD and DUALSENSE are controllers only; DUALSENSE reads a PlayStation 5 controller directly, over USB or Bluetooth. |
| **MOUSE CAPTURE** | OFF, ON | **OFF** | ON keeps the mouse inside the game window and hides the pointer while you play. |
| **MOUSE AND KEYBOARD** | OFF, ON | **OFF** | ON lets you play with keyboard and mouse, with keyboard prompts. The keys are set in KEY BINDINGS (saved in `%LOCALAPPDATA%\victory\bindings.ini`). |
| **KEY BINDINGS** | ENTER OPENS | **(no setting: a button)** | Opens the list of actions and their keys. Pick one, press Enter, then press the new key or mouse button. Needs MOUSE AND KEYBOARD on (and a restart after turning it on). |
| **VEHICLE AUTO-CENTER** *(live)* | OFF, ON | **OFF** | ON swings the camera back behind a vehicle you drive. OFF leaves the camera where you turned it. |
| **ENGLISH KEYBOARD** | OFF, ON | **OFF** | ON uses an English keyboard layout in the game window, so another language's input method does not take the keys. |

None of these change performance.

### TOOLS (SHADERS, SAVES, RESET)

| Action | What it does |
| --- | --- |
| **PRELOAD SHADERS (RESTARTS THE GAME)** | Saves, closes the game and builds every shader it knows of before starting again. That can take a while, but afterwards there are far fewer stutters while you play. Press Enter twice to confirm. Shaders are **not** preloaded unless you choose this. |
| **CLEAR SHADER CACHE (RESTARTS THE GAME)** | Deletes the built shaders and starts again. Use it if the picture is broken after an update. Expect stutters until the shaders are built again (or preload them). |
| **RESET ALL TO PLAY DEFAULTS** | Deletes your saved settings: the defaults return at the next start. Your game saves are kept. |
| **EXPORT SAVE** | Copies your game save into the `Saves` folder next to the game, as a zip you can share. Your settings are never included. |
| **IMPORT SAVE** | Loads a save from that `Saves` folder. |

These rows are on every page:

| Action | What it does |
| --- | --- |
| **CLOSE** | Closes the menu. Changes are already saved. |
| **SAVE AND CLOSE GAME** | Saves the settings and quits. Progress since your last in-game save is lost. |
| **SAVE AND RESTART NOW** | Saves the settings and restarts the game so they apply now. Progress since your last in-game save is lost. |
| **SAVE FOR NEXT START** | Saves the settings for the next start (changes are saved as you make them anyway). |

### ADVANCED (FOR TESTS)

These rows switch parts of how the console's work is translated for your PC.
**The defaults are the tested, fastest settings for most PCs.** Change one
only to test a problem, and change it back if nothing improves.

| Setting | Options | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| **EARLY DEPTH TEST** | ON, OFF | **ON** | Pixels hidden behind others are dropped before they are colored, as on the console. | ON is **faster**. OFF is only for tests. |
| **RELAY (SPEED, TRIANGLES)** | 2, 1, 0 OFF | **2** | Sends the game's drawing work to the card from a separate thread. Higher stages are faster. On some PCs they can show broken triangles: lower it if they do. | 2 has the least **CPU** time. |
| **CARD STEPS** | 2, 1, 0 OFF | **2** | Steps that used to make the CPU wait for the card are done on the card, in order. Lower it if the picture breaks. | 2 is **faster** (less CPU waiting). |
| **CONSTANTS AFTER PLACED COPIES** | OFF, ON | **OFF** | A fill that reads what a copy just wrote takes it from the card instead of waiting. | Faster on some PCs. A test. |
| **NARROW GPU BARRIERS** | OFF, ON | **OFF** | The waits between pieces of GPU work cover only what is used instead of everything. | Can be faster. Turn it OFF if the picture breaks. |
| **INDIRECT BATCH** | 2, 1, 0 OFF | **2** | Draws the game lets the card work out are sent in batches. Higher stages batch more. Lower it if parts of the picture go missing. | 2 is **faster** (less CPU). |
| **CARD COMPARES FROM (KB)** | 64, 1024 | **64** | The smallest game buffer whose changes are checked on the card instead of the CPU. 64 checks more buffers on the card. | 64 uses **less CPU**, a little more **VRAM**. |
| **CONSTANTS HEAP IN PLACE** | OFF, ON | **OFF** | The game's small graphics heap lives in card memory directly instead of as copies. | A test. Turn it OFF if the picture breaks. |
| **THIN LISTS** | ON, OFF | **ON** | The game's drawing calls are recorded on this program's own threads. Frame generation needs this or ASYNC SUBMIT. | Usually **faster**. |
| **JOIN PARTS** | 8, 1 (OFF) | **8** | How many parts of the game's work are sent to the card as one. 8 sends fewer, bigger pieces. | 8 uses **less CPU**. |
| **ASYNC SUBMIT (FRAME GEN WITHOUT THIN)** | OFF, ON | **OFF** | Work for the card is sent from a separate thread, in order. Lets frame generation run with THIN LISTS off. | Only needed with THIN LISTS off. |

### Quick advice

- **Slow?** Turn on WHAT LIMITS FPS (F2) first.
  - If it says **the card (GPU)**: turn RAY TRACING off, then lower RESOLUTION or use DLSS QUALITY/PERFORMANCE, then try SERIES S.
  - If it says **the CPU**: SERIES S helps the most. Resolution and DLSS help little, and frame generation smooths the motion without speeding up the game.
- **Stutters in the first minutes of a new version**: TOOLS > PRELOAD SHADERS.
- **Stutters or crashes with an 8 GB card**: use SERIES S, keep RAY TRACING off, and set VIDEO MEMORY LIMIT a little under your card's size.
- **Too dark**: raise LIGHT ESTIMATE to 1, or use GRAY SHADOW LIFT.
- **Odd colors in reflections**: turn REFLECTION ESTIMATE off.
- **Picture broken after an update**: TOOLS > CLEAR SHADER CACHE, then RESET ALL TO PLAY DEFAULTS if it is still broken.

## Every VICTORY_ setting

Everything the F1 menu changes, and much more, is a setting named `VICTORY_...`. This
list has all of them, grouped like the F1 pages. **The defaults are the tested ones**: most
players never need to change anything here, and the F1 menu covers the settings worth
changing. Use these to try a fix someone suggested, or to test a problem.

**How to change one:**

- Add a line `VICTORY_NAME=value` to `%LOCALAPPDATA%\victory\victory-settings.txt` (the file
  the F1 menu saves to; create it if it isn't there). Remove the line to go back to the default.
- Or start the game with `victory.exe --set VICTORY_NAME=value` (repeat `--set` for more).
- A setting already set in Windows' environment variables wins over both.
- Settings are read when the game starts: restart after changing one.

**Default** is what `victory.exe` starts with when you change nothing. *Not set* means the
setting is off unless you add it. The **Performance** column uses the same words as the F1
guide: **faster** or **slower** frame rate, and **GPU**, **CPU**, **RAM** or **VRAM** for what
it changes. *Not measured* means nobody has measured it yet.

Settings marked *Advanced* are tuned already: change one only to test a problem, and change
it back if nothing improves. Each group ends with the settings that only add logging or are
for tests; they don't change how the game plays.

<details><summary><b>Picture and upscaling</b> (27 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_ADAPTER` | part of a graphics card's name, e.g. 4070 | auto (not set) | Which graphics card runs the game on a PC with more than one. Auto uses the card your monitor is plugged into, otherwise the one with the most memory. Also in F1: PICTURE > GPU. | Pick your fastest card if auto picks wrong. |
| `VICTORY_DLSS_PRESET` | empty = default, auto, e, f, j, k, l, m | default (not set) | Which DLSS model does the upscaling. Default is the one the game ships with; auto uses NVIDIA's advice for the DLSS mode; or pick a model by letter. Also in F1: PICTURE > DLSS MODEL. | Small differences in sharpness and ghosting; newer models cost a little more GPU time. |
| `VICTORY_MENU_DLSS` | quality, balanced, performance, ultraperformance, dlaa, off | quality | The DLSS choice saved by the F1 menu. The game draws a smaller picture and DLSS rebuilds it at full size; DLAA draws at full size; off shows the picture as the game draws it. Needs an RTX card and NVIDIA's files (fetched at the next start). Also in F1: PICTURE > DLSS. | Quality > Balanced > Performance > Ultra Performance, from best looking to fastest; DLAA is the slowest DLSS mode. |
| `VICTORY_MENU_RES` | 1440, 1080to1440, 4k | 1440 | The Series X picture size saved by the F1 menu: 2560x1440; drawn at 1920x1080 and shown at 2560x1440; or the console's own 3840x2160. Ignored on Series S. Also in F1: PICTURE > RESOLUTION. | One of the largest GPU costs: 4K draws 2.25 times the pixels of 1440p and uses much more VRAM. |
| `VICTORY_MENU_S_RES` | 720, 626, 540, 360 | 720 (the game's own 1280x720) | The Series S drawing size saved by the F1 menu (the picture shown is 1920x1080). Sizes other than 720 need DLSS and set its mode: 720 quality, 626 balanced, 540 performance, 360 ultra performance; without DLSS it goes back to 720. Also in F1: PICTURE > RESOLUTION. | Smaller is faster; at 360 the character's arms flicker. |
| `VICTORY_SHADOW_LIFT` | 0 to 0.3 (0.03 = 10% in the menu) | 0 (off) | Brightens the darkest pixels of the picture before the HUD is drawn. For scenes that look too dark on your screen. Changes live. Also in F1: LIGHTING > GRAY SHADOW LIFT. | None. |
| `VICTORY_COMPOSE_NAN` | 0 = off | on (not set) | *Advanced.* When the display layers are put together, invalid colour values do not come out black. | Not measured. |
| `VICTORY_DEPTH_TWINS` | 0, stencil, nodepth | on (not set) | *Advanced.* Depth textures that shaders also write get a colour twin the PC side can write, copied back and forth. 0 makes none (those views are left empty); stencil only for formats with a stencil part; nodepth none for the depth part of such formats. | Not measured. |
| `VICTORY_DLSS` | 1 = on | 1 (on) in victory.exe when NVIDIA's DLSS files are present and the DLSS row is not OFF; off otherwise | *Advanced.* NVIDIA DLSS does the game's upscaling instead of its own upscaler. victory.exe sets it from the F1 DLSS row (and asks once to download NVIDIA's files, about 70 MB); change that row rather than this. Also in F1: PICTURE > DLSS. | Faster than OFF at the same output size, since the game draws a smaller picture (except DLAA). |
| `VICTORY_DLSS_JITTER` | x,y multipliers | 1,1 | *Advanced.* Scales or flips the camera jitter given to DLSS, for when a run needs a sign fix. | None. |
| `VICTORY_DLSS_MODE` | dlaa, quality, balanced, performance, ultraperformance | quality | *Advanced.* The size the game draws at before DLSS (or another upscaler) brings it to full size: quality is the largest and sharpest, ultraperformance the smallest; dlaa draws at full size. victory.exe sets it from the F1 DLSS row; DLAA becomes quality on Series S and where the full-size picture has no room (the 4K output). Also in F1: PICTURE > DLSS. | Quality > Balanced > Performance > Ultra Performance, from best looking to fastest; DLAA is the slowest. |
| `VICTORY_DLSS_MV` | x,y multipliers | 1,1 | *Advanced.* Scales or flips the motion vectors given to DLSS, for when a run needs a sign fix. | None. |
| `VICTORY_DLSS_RANGE` | 0 = off | on (not set) | *Advanced.* When a driver DLSS override (NVIDIA App) answers every mode with its own size, the mode is still offered if the game's picture size is within DLSS's range. Without it the picture could be black. | Not measured. |
| `VICTORY_DLSS_REACTIVE` | 0 = off | on (not set) | *Advanced.* The game's reactive mask is given to DLSS. 0 leaves it out. | Not measured. |
| `VICTORY_HDR_CLAMP` | 0 = off | on (not set) | *Advanced.* Holds the colours shaders write to the console's brightness range, as the console does. 0 lets out-of-range colours through. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None. |
| `VICTORY_NAN_SCRUB` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* Broken color values (not-a-number or infinity) that shaders write become 0. Without it they showed as black blobs that blur and DLSS spread across the picture. Part of the shader cache key: changing it rebuilds shaders. | Not measured. Changing it rebuilds the shader cache. |
| `VICTORY_NATIVE_1440P` | 1 = on | 1 (on) in victory.exe with Series X at 2560x1440; off otherwise | *Advanced.* The Series X game outputs a 2560x1440 picture instead of its 3840x2160 one. victory.exe sets it from the F1 RESOLUTION row; it works only with the known retail build and Series X. Also in F1: PICTURE > RESOLUTION. | Faster than the 4K output: far fewer pixels and less VRAM. |
| `VICTORY_NATIVE_4K` | 1 = on | off (not set) | *Advanced.* Series X at its 3840x2160 output with the scene drawn at full size and no upscaler (only when DLSS is off and the 1440p output is not used). The game runs out of its own memory budgets this way unless VICTORY_RT_HEAP_MB and VICTORY_SCENE_POOL_MB are raised. | Much slower and much more VRAM. |
| `VICTORY_NATIVE_SIZE` | WxH, e.g. 3440x1440 (1280-7680 by 720-4320, multiples of 8) | 2560x1440 | *Advanced.* The output size of the 1440p picture (Series X, RESOLUTION 2560X1440 or 1080P TO 1440P). Sizes wider than 2560 can break the picture past 2560 columns (a seam, ghosting), so change it only to test. | Larger sizes are slower and use more VRAM. |
| `VICTORY_NATIVE_WIDE` | 1 = on | off (not set) | *Advanced.* The 1440p picture takes the main monitor's shape (e.g. 3440x1440 on 21:9, 5120x1440 on 32:9) instead of 2560x1440. Off by default because wider pictures broke past 2560 columns (a seam, a ghosted half-head). | Wider pictures are slower and use more VRAM. |
| `VICTORY_PARTICLE_KNEE` | a number from 0.0001 to 1 | off (not set) | *Advanced.* Tones down the brightest highlights of one small-particle (dust) material above this level, keeping their colour. An experiment for over-bright particles. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_PC_FSR` | 1 = on | off (not set) | *Advanced.* AMD's PC FidelityFX upscaler does the game's upscaling, at the quality size, in place of DLSS. victory.exe sets it when FRAME GEN TYPE is FSR 4 (experimental). Also in F1: FRAME GENERATION > FRAME GEN TYPE. | Not measured. |
| `VICTORY_RENDER_1080P` | 1 = on | set by victory.exe when RESOLUTION is 1920x1080 to 2560x1440; off otherwise | *Advanced.* Series X draws at 1920x1080 and shows a 2560x1440 picture. With DLSS on it is ignored: the DLSS mode sets the drawing size. victory.exe sets it from the F1 RESOLUTION row. Also in F1: PICTURE > RESOLUTION. | Faster: 1440p draws about 1.8 times the pixels of 1080p. |
| `VICTORY_SAMPLE_MASK` | 0 = off | on (not set) | *Advanced.* Draws that use the console's sample mask drop the pixels it leaves out, as on the console. 0 draws them all. | Not measured. |
| `VICTORY_STREAMLINE_PRESENT` | 1 = on | off (not set) | *Advanced.* With DLSS and no frame generation, the swap chain goes through Streamline so it sees every present. | Not measured. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_RENDERER_TEMPORAL` | 1 = on | off (not set) | Without DLSS or frame generation, the game uses its own temporal upscaling instead of its FidelityFX (FSR 4) path. On the supported build the default code patches already do this, so it is for tests. |
| `VICTORY_SCISSOR_TEST` | full | off (not set) | An experiment: every scissor rectangle the game sets is widened to the whole picture, to tell whether missing walls are drawn and cut away or not drawn at all. Breaks the picture elsewhere. |

</details>

<details><summary><b>Frame generation</b> (16 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_FORCE_MFG_RTX40` | 1 = on | off (not set) | On RTX 40 cards: turns on the MFG Unlocker mod and raises DLSS frame generation from 2x to 3x. If the card still offers only 2x, 2x stays. Applies at the next start. Also in F1: FRAME GENERATION > FORCE 3X ON RTX 40 (MOD). | More frames shown, but pacing is less even than 2x (RTX 40 has no flip metering). |
| `VICTORY_MENU_FG_TYPE` | auto, dlss, fsr, fsr4 | auto | Which frame generation is used, as saved by the F1 menu. Auto uses DLSS on RTX 40 and later and AMD FSR 3 (2x only) on older cards; FSR 3 needs DLSS upscaling on; fsr4 is experimental and uses AMD's PC upscaler instead of DLSS. Also in F1: FRAME GENERATION > FRAME GEN TYPE. | DLSS frame generation paces frames better; FSR 3 works on RTX 20 and 30 cards. |
| `VICTORY_MENU_FRAMEGEN` | 0 (off), 2 to 6 | 0 (off) | Frame generation as saved by the F1 menu: how many frames are shown for each one the game makes. 2x needs an RTX 40 or later (or FSR 3 or the mod on older cards); 3x and more need an RTX 50. Once frame generation was on or ready at the start, it changes live. Also in F1: FRAME GENERATION > FRAME GENERATION. | Raises the shown fps, not the game's own; costs some GPU time and VRAM. Works best when the game already reaches 30 fps. |
| `VICTORY_MFG_UNLOCKER` | 1 = on | off (not set); asked once on RTX 20 and 30 cards | A third-party mod (MFG Unlocker) that lets RTX 20 and 30 cards run DLSS frame generation. On, it is downloaded from its author's GitHub (about 5 MB) and loaded only at starts with DLSS frame generation on or ready. NVIDIA does not support it: turn it off if the game fails. Also in F1: FRAME GENERATION > MFG UNLOCKER (MOD, RTX 20/30). | Like DLSS frame generation: more frames shown, some GPU time and VRAM. |
| `VICTORY_MOVIE_GATE` | 0, 1 (1 = on) | off (not set) | Pauses frame generation while the game plays a video, because it made the black borders of videos flicker. In the open world the game handles a video almost every frame, so this can leave frame generation off the whole time. Also in F1: FRAME GENERATION > FRAME GEN PAUSED IN MOVIES. | With it on, frame generation may stay off; leave it off unless videos look wrong. |
| `VICTORY_FG_BARS_CLEAR` | 1 = on | off (not set) | *Advanced.* With VICTORY_FG_RECT set: motion and depth are cleared outside the frame generation area (the movie bars) before FSR 3 frame generation runs. | Not measured. |
| `VICTORY_FG_RECT` | top,bottom (pixels or %), or auto | off (not set: the whole screen) | *Advanced.* The part of the screen FSR 3 frame generation works on, e.g. without movie bars. auto finds the bars itself (no motion and flat depth at the top and bottom) and goes back to the whole screen at a camera cut. | Not measured. |
| `VICTORY_FRAMEGEN` | 1 = on | off (not set) | *Advanced.* DLSS frame generation is set up for this start (on, or ready but off so F1 can switch it while playing). victory.exe sets it from the F1 FRAME GENERATION row when DLSS is on; needs an RTX 40 or later (or the MFG Unlocker mod). Also in F1: FRAME GENERATION > FRAME GENERATION. | Raises the shown frame rate, not the game's own; costs some GPU time and 1.5 to 2 GB of VRAM. Made ready but off it still costs frame rate. |
| `VICTORY_FRAMEGEN_HUDLESS` | 0 = off | on (not set) | *Advanced.* With frame generation (DLSS or FSR 3), a copy of the picture without the interface is given to it, taken just before the game draws its interface. 0 leaves that out. | Not measured. |
| `VICTORY_FRAMEGEN_REARM` | a number of presents; 0 = never | 90 | *Advanced.* If frame generation shows only one frame per game frame this many presents in a row while more are asked for, it is switched off and on again (about 5 seconds). | Not measured. |
| `VICTORY_FRAMEGEN_SNAPSHOT` | 1 = on | off (not set) | *Advanced.* With DLSS frame generation: depth and motion are copied as DLSS saw them, before another game pass can reuse those textures. | Not measured. |
| `VICTORY_FRAMEGEN_X` | 0 (ready but off), 2 to 6 | not set (frame generation off); 2 when frame generation is on without it | *Advanced.* How many frames are shown for each frame the game makes. victory.exe sets it from the F1 FRAME GENERATION row; more than 2x needs an RTX 50 (or a mod), and the card's own limit applies. Also in F1: FRAME GENERATION > FRAME GENERATION. | Higher shows more frames; the game itself does not run faster. |
| `VICTORY_FSR_FRAMEGEN` | 1 = FSR 3, 4 = FSR 4 (experimental) | off (not set) | *Advanced.* AMD FSR frame generation, for cards without DLSS frame generation. victory.exe sets it from FRAME GEN TYPE when frame generation is on or ready and DLSS upscaling is on (not DLAA); with AUTO it runs only where DLSS frame generation does not. FSR 3 is 2x only. Also in F1: FRAME GENERATION > FRAME GEN TYPE. | Raises the shown frame rate, not the game's own; uses some GPU time and VRAM. |
| `VICTORY_FSR_STREAMLINE_PRESENT` | 1 = on | off (not set) | *Advanced.* With FSR 3 frame generation and DLSS ready: FSR's display swap chain is made through Streamline, so Streamline sees the shown frames. | Not measured. |
| `VICTORY_MOVIE_GATE_SCENE` | 0, 1 (0 = off) | 1 (on) | *Advanced.* With VICTORY_MOVIE_GATE on, frame generation is not paused while the 3D scene is being drawn, so a TV or looping screen in the world does not switch it off for the whole session. 0 pauses for any video. | None. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_MFG_UNLOCKER_DLL` | a file path | set by victory.exe to the downloaded mod when it is loaded | Internal: the MFG Unlocker file to load before the game starts. victory.exe sets it itself when the mod is on and frame generation is on or ready; the script launcher sets it too. |

</details>

<details><summary><b>Lighting and ray tracing</b> (38 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_AMBIENT_AIR` | a multiple (1, 1.5, 2 ...); empty or 0 = no cap | 1 in victory.exe, no cap otherwise | Caps how bright fog and haze may get, as a multiple of the light around them. Without ray tracing the air indoors picks up the sky's light (a brown veil at sunset); a lower cap keeps fog from glowing. Also in F1: LIGHTING > FOG CAP. | None. |
| `VICTORY_AMBIENT_CHROMA_SCRUB` | 1 = on | off (not set) | Removes acid-green and electric-cyan specks that unbuilt or stale light probes leave on thin foliage edges, while keeping daylight, sky, water, warm light and plant colours. Try it if leaves show such specks. | Not measured. |
| `VICTORY_AMBIENT_RT` | least,most (e.g. 0.7,1.5) | off (not set) | With RAY TRACING on: keeps the light estimate running and holds the game's traced indirect light between least and most times the estimate, so rooms stop flickering or going black where the ray-tracing structures are partly wrong. Needs VICTORY_AMBIENT set to a number (0.8 in victory.exe). Reflections and fog stay the game's. | Not measured. |
| `VICTORY_AMBIENT_SPECULAR` | 1 = on, or share[,sky] (sky 0 to 1) | off (not set) in victory.exe | Reflections whose rays find nothing show the light estimate in the reflected direction instead of the sky. Off by default because these stand-in reflections took garbage colours (whole vehicles green or purple): turn it off if reflections look wrong. Also in F1: LIGHTING > REFLECTION ESTIMATE. | Very small. |
| `VICTORY_BVH_BUILDER` | 1 = on | off (not set) | Turns on the game's own ray tracing (software ray tracing in shaders): ray-traced light, shadows and reflections. Off, the light estimate stands in for it. With hardware ray tracing (VICTORY_HW_RT=1) also on, hardware ray tracing is kept and this is switched off. Also in F1: PICTURE > RAY TRACING. | Big GPU cost and more VRAM; off is by far the fastest. |
| `VICTORY_HW_RT` | 0, 1 (1 = on) | off (not set) | Hardware ray tracing: the game's ray-traced light, shadows and reflections run on the card's RT cores (needs a DirectX Raytracing 1.1 card). Still a trial. If VICTORY_BVH_BUILDER=1 is also set, hardware ray tracing wins and the software builder is turned off. Also in F1: PICTURE > RAY TRACING (HARDWARE). | Big GPU cost and uses a lot more VRAM (above 10 GB at Max). |
| `VICTORY_LEAVE_OUT` | a comma list of 16-digit shader hashes, or empty | 02384a60fda6f2d0,731a39171b568298 in victory.exe (face relocation and heat haze left out); empty otherwise | Shaders the program skips. The default skips two passes of the game, face relocation and heat shimmer, which smeared the picture on some cards. Empty runs them. Also in F1: LIGHTING > FACE RELOCATION AND HEAT HAZE. | Leaving them out is faster: the face relocation pass alone took 11.85 ms of GPU time a frame. |
| `VICTORY_MIRROR_AMBIENT` | a number from 0 to 16 (0 = off) | 1 | Without ray tracing, rooms seen in mirrors would be black except for sunlight. This adds stand-in light to what mirrors show; higher is brighter, 0 turns it off. | One extra pass when a mirror is on screen; not measured. |
| `VICTORY_PROBE_NEUTRAL` | a light level above 0, at most 2 (the F1 menu uses 0.3); 0 = off | off (not set); the F1 menu's ON sets 0.3 | Where the light estimate finds no light, uses plain gray light instead of a coloured tint or stale flashing colour. Needs LIGHT ESTIMATE on; no effect with ray tracing on. Also in F1: LIGHTING > NEUTRAL PROBE LIGHT. | None. |
| `VICTORY_WATER_LIGHT` | 1 = on | off (not set) | ON lights the water by its depth. OFF makes the water darker and bluer. Off by default because on 32-lane cards (NVIDIA) it showed dark blocks on the sea and cost about 15 ms of card time a frame. Also in F1: LIGHTING > WATER LIGHT. | OFF is faster (30 fps instead of 25 on the first boat ride, RTX 5070). |
| `VICTORY_ACTIVATE_RAYS` | 0 = leave the pass out | on (not set: the pass runs) | *Advanced.* The game's light-probe ray activation pass runs even without ray tracing. 0 leaves it out, as older builds did; then surfaces lit mostly by the probes (papers on walls, eyes) took a magenta or violet cast. | None: leaving it out gave no frame-rate gain in a tester's measurement. |
| `VICTORY_AMBIENT` | a number (share of the estimate, e.g. 0.5, 0.8, 1), 0 or off, constant:&lt;level> | 0.8 in victory.exe, off otherwise | *Advanced.* The light estimate: light for places the game normally lights with ray tracing, worked out from what is on screen when ray tracing is off. Higher is brighter in shade and indoors; off leaves rooms and shadows much darker. Also in F1: LIGHTING > LIGHT ESTIMATE. | Very small GPU cost. |
| `VICTORY_AMBIENT_ONCE` | 1 = on | off (not set) | *Advanced.* The light estimate counts one bounce of the game's own light only, without its own added light coming back into it. Without it rooms near pale walls and lamps can come out overexposed (about 1.9 times one bounce at 0.8). | Not measured. |
| `VICTORY_AMBIENT_SHADE` | strength,radius in metres | 1,0.6 | *Advanced.* How dark, and how wide, the shading in creases and corners is in the light estimate (used without ray tracing). | Not measured. |
| `VICTORY_AMBIENT_SPECULAR_ALPHA` | 0 = off | on (not set) | *Advanced.* With the reflection estimate on, transparent surfaces (glass, foam, wakes on water) get it too. With 0, glass in a dark room mirrors the bright sky. | Not measured. |
| `VICTORY_AMBIENT_SPECULAR_BOUND` | 1 = on | off (not set) | *Advanced.* With the reflection estimate on, it is also used where the game gives it no depth of the picture, as in the office of the opening minutes, where skin, glasses and eyes otherwise mirrored the sky. | Not measured. |
| `VICTORY_BVH_BOUNDS` | 0 = off | on (not set) | *Advanced.* Keeps the ray-tracing structure builder's memory reads and writes within the structures it works on, and treats an impossible size as empty. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_BVH_FENCES` | 0 = off | on (not set) | *Advanced.* Keeps the ray-tracing structure builder's shared updates in order with memory fences. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_BVH_MISS` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* With RAY TRACING off, the game's rays find nothing instead of walking ray-tracing structures that were never built, so no garbage light (purple or magenta plants). No effect with RAY TRACING on; always on with HARDWARE RAY TRACING. Shaders translated with and without it are cached apart. | Not measured. |
| `VICTORY_BVH_NO_HIT` | 1 = on | off (not set) | *Advanced.* The ray-tracing node tests answer 'no hit' and read nothing. Never with RAY TRACING on. Shaders translated with it are cached apart. | Not measured. |
| `VICTORY_BVH_SIZES_WAIT` | 1 = on | off (not set) | *Advanced.* With RAY TRACING on, submissions that ask for ray-tracing structure sizes are waited for before the game goes on. Off: it did not fix wrong sizes and made frames slower. | Slower (109 ms a frame against 90 in one run). |
| `VICTORY_BVH_SIZE_ANSWER` | 0 = off | on (not set), with the ray-tracing builder running | *Advanced.* With RAY TRACING on, the size of each compacted ray-tracing structure is written for the game when it asks, so it never reads an old size and copies over neighbouring structures. 0 leaves the builder's own answers. | Not measured. |
| `VICTORY_BVH_SIZE_COPY` | 1 = on | off (not set) | *Advanced.* The game's copies of those ray-tracing structure sizes are done on the card after the builder stored them, instead of taking the bytes game memory held before. | Not measured. |
| `VICTORY_HW_RT_REFIT` | 0, 1 (0 = off) | 1 (on, with hardware ray tracing) | *Advanced.* With hardware ray tracing on, moving objects' ray-tracing structures are updated each frame instead of rebuilt from scratch. 0 forces full rebuilds, to test a ray-tracing problem. | Not measured. |
| `VICTORY_LDS_FIRST_INIT` | 0 = off | on (not set) | *Advanced.* In the water's volumetric light, the first thread of a tile always sets up its shared values. 0 does it only as the console does, which left dark slabs on the water near the horizon, rocks and hulls. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None. |
| `VICTORY_LENT_HEAP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* GPU jobs of the game's ray-tracing structure builder that come without their own table of resources borrow the game's largest one. 0 drops such jobs, as before. | Not measured. |
| `VICTORY_LOW_EARLY_MB` | a number of MB | 3200 MB with the ray-tracing builder (VICTORY_BVH_BUILDER=1), 0 otherwise | *Advanced.* Address space reserved at start for the ray-tracing structure builder, before the game fills it. Without it the builder found no room and reflections broke or flickered. | Reserving costs no memory until used. |
| `VICTORY_MEMORY_NEAR` | 0 = off | on (not set) | *Advanced.* Shaders that walk the game's ray-tracing structures reuse the memory page an earlier read found instead of looking it up again. The data is the same; 0 is for measuring the lookups. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | On is faster; not measured. |
| `VICTORY_MEMORY_NO_WAIT` | 0, 1 (1 = on) | off (not set) | *Advanced.* When ray-tracing memory read by address is checked for changes while another thread is already checking it, the check is put off to a later draw instead of waiting. Memory never taken still waits. | Not measured; meant to cut waiting. |
| `VICTORY_RAYMISS_KEEP` | 0, 1 (1 = on) | off (not set: the program is left out) | *Advanced.* Without ray tracing, the reflections' 'missed everything' program gave nearly every ray the sky's light, a white grain on floors seen at a low angle. It is left out by default (water keeps its own). 1 runs it again. | None measured. |
| `VICTORY_RT_FAULT_KEEP` | 0 = off | on (not set) | *Advanced.* For ray tracing: memory pages that rays found missing are recycled under a budget. 0 uses the old one-time budget of 2,048 pages. | Not measured. |
| `VICTORY_RT_FAULT_MB` | a number of MB | 1024 MB | *Advanced.* For ray tracing: how much memory may hold pages that rays found missing and that are then brought in for the next frame. | Higher uses more memory. |
| `VICTORY_RT_RESOLVE` | 1 = on | off (not set) | *Advanced.* Runs the game's ray-tracing resolve shaders even when ray tracing is off. Without ray tracing they shade nothing and only clog the shader compiler, so they are left out by default. | Slower: more shaders to build. |
| `VICTORY_RT_SKIP_DEAD` | 1 = on | off (not set) | *Advanced.* With ray tracing off: skips compute passes that only feed or trace ray-tracing structures (skinning and hair for them, probe and reflection traces), since every ray misses anyway. Ignored with ray tracing on. | Faster (less GPU); not measured. |
| `VICTORY_RT_SKIP_GATHER_COPY` | 1 = on | off (not set) | *Advanced.* With ray tracing off: also skips the primary probe gather/copy pass. Ignored with ray tracing on. | Faster (less GPU); not measured. |
| `VICTORY_SHADOW_RAYS_LIT` | 1 = on | off (not set) | *Advanced.* With ray tracing off, shadow rays miss as other rays do. Off by default: on made a grid of white dots on walls, skin and clothes in the shade. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None. |
| `VICTORY_WATER_VOLUME_PORTALS` | 1 = on | off (not set) | *Advanced.* Gives one more water-lighting shader the wide translation, as a trial. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_HW_RT_LIFT` | 0 = off | on (not set) | With hardware ray tracing on: 0 makes every ray miss while the rest of the hardware path keeps running, to tell whether a crash comes from building the ray-tracing structures or from tracing rays. Changing it makes the shaders build again, so expect stutters until they are rebuilt. |

</details>

<details><summary><b>Memory and VRAM</b> (80 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_KEEP_RAM_GB` | a number of GB | off (not set) | Keeps at least that many GB of the game's memory in RAM, so Windows does not push it out to the page file when the PC runs low (which made the game run at half speed for minutes). Other programs are paged out instead; a number too large for the PC is refused and logged. | Avoids long slowdowns when RAM runs low; leaves less RAM for other programs. |
| `VICTORY_VRAM_BUDGET_MB` | a number of MB (2048 at least) | the budget Windows gives (not set) | The most video memory the game aims to use. A lower value leaves room on the card for other programs (browser, recording, Discord) and keeps a small card from overfilling; textures may load later. Also in F1: MEMORY > VIDEO MEMORY LIMIT. | Set below your card's size if you get stutters or out-of-memory crashes with other apps open; higher than the card does not help. |
| `VICTORY_ALIAS_TARGETS` | 1 = on | off (not set) | *Advanced.* Short-lived render targets share the same physical card memory. Off because it left block artifacts in the picture. | Uses less VRAM, but shows block artifacts. |
| `VICTORY_ALLOCATOR_TRIM` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* The memory the program records drawing commands into is renewed every so often, so memory one heavy loading frame took is given back. Without it about 2.3 GB of RAM stayed held in one measurement. | Uses less RAM. |
| `VICTORY_ALLOCATOR_TRIM_S` | seconds, 5 to 3600 | 30 seconds | *Advanced.* With VICTORY_ALLOCATOR_TRIM on: how old that command memory gets before it is renewed, and how long idle lists are kept. | Not measured. |
| `VICTORY_BUDGET_PACK` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* Small per-list buffers for the game's indirect drawing share 64 KB blocks instead of each taking a whole buffer of its own (602 of them held 37 MB in one area). | Uses less memory. |
| `VICTORY_BURY_LAG` | a number of submissions; 0 = none | 64 (16 on PCs with 32 GB of RAM or less) | *Advanced.* How many submissions later than needed a freed GPU object is really let go (about two frames). This stopped device losses caused by page faults in memory that was still in use. | 0 risks crashes (device lost); higher keeps freed memory a little longer. |
| `VICTORY_CARD_BUFFERS_MB` | a number of MB | by the card's memory: 18% of it (512-2048 MB) up to 12 GB, 2048 MB on 16 GB cards, a quarter (at most 8192 MB) on 20 GB and more | *Advanced.* The most card memory the copies of game buffers may take. Buffers that do not fit stay in PC memory, where the CPU does more work for them. | Higher moves work off the CPU and uses more VRAM. |
| `VICTORY_CARD_CPU_FILE` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* The PC-side copies of the game's GPU buffers are kept in temporary files in the cache's cpu-mirrors folder instead of in private memory. This lowers how much memory the game commits from Windows; the files are deleted when the game closes. | Less committed RAM; cached file pages still use RAM and can cause disk activity. |
| `VICTORY_CARD_CPU_HEAP` | 1 = on | off (not set) | *Advanced.* The PC side of two-sided buffer copies is kept in the program's own pageable memory instead of memory shared with the card. victory.exe uses a file-backed way for this instead (VICTORY_CARD_CPU_FILE=1). | Uses less of the shared GPU memory. |
| `VICTORY_CARD_ROOM_FOR_BUFFERS` | 0 = off | on (not set) | *Advanced.* The texture queue keeps room on the card for buffer copies that are not made yet, so they are not turned down when the world loads. Without it, frames went from about 240 to 370-470 ms in one test. | On is faster. |
| `VICTORY_CARD_ROOM_FOR_TARGETS_MB` | a number of MB (at most 8192); 0 = none | 3072 MB (2560 MB on cards with 8 GB or less) | *Advanced.* Card memory the texture queue leaves free for render targets the game has not made yet. Given back once the targets stop growing (see VICTORY_CARD_ROOM_FOR_TARGETS_SETTLE_MS). | Higher can delay textures while the world loads; lower risks running out of VRAM. |
| `VICTORY_CARD_ROOM_FOR_TARGETS_SETTLE_MS` | a number of ms; 0 = keep it all run | 20000 ms | *Advanced.* Once render targets have not grown by 64 MB for this long, the room kept for them goes back to textures. | 0 left thousands of textures waiting for room in one test. |
| `VICTORY_CARD_WINDOWS_IDLE_MS` | a number of ms; 0 = the default | 0 (five minutes while the PC has RAM free) | *Advanced.* How long a piece of game memory kept on the card may sit unused before its card room goes to the next one. | Not measured. |
| `VICTORY_CARD_WINDOWS_LATE` | a number of frames (1 = 2 frames); 0 = off | off (not set) | *Advanced.* Pieces of game memory (vertices, indices, constants) get card room only after being used in this many frames, the most used first, instead of whichever comes first. | Not measured. |
| `VICTORY_CARD_WINDOWS_MB` | a number of MB; 0 = none | by the card's memory: 5120 MB at 20 GB and more, 2560 MB above 12 GB, 9% (at most 1024 MB) from 8 GB, none below | *Advanced.* The most game memory (vertices, indices, constants) copied to the card, so draws read it there instead of over the bus. Textures keep priority for the room. | More uses more VRAM; draws read it faster from the card. |
| `VICTORY_CARD_WINDOWS_PERCENT` | 50 to 97 (percent) | 91 at 20 GB and more, 89 above 12 GB, 80 otherwise | *Advanced.* The share of the card's memory budget up to which such game memory may go to the card. | Higher uses more VRAM. |
| `VICTORY_COMMIT_FLOOR_MB` | a number of MB; 0 = off | 4096 MB | *Advanced.* The driver's shader compiles are put off while they would leave less than this much commit (RAM plus what the pagefile can still give). The driver ends the game when it runs out of memory while compiling. | Higher means fewer out-of-memory crashes, but more shaders wait. |
| `VICTORY_COMMIT_GROWTH` | 0 = off | on (not set) | *Advanced.* Counts how much Windows can still grow the pagefile as free memory. 0 counts only the current limit; then the program thought memory was short with 23 GB of RAM free and held textures back. | 0 can cause late textures and stutter. |
| `VICTORY_DSTORAGE_BUFFER_BUDGET` | a number of MB, 0 = no limit | 256 MB | *Advanced.* The most RAM all loading workers together keep in spare buffers. Higher reuses more; 0 has no limit, which can hold over a gigabyte on PCs with many cores. | Higher uses more RAM. |
| `VICTORY_DYNAMIC_SLOTS` | a number of slots | 393,216 on NVIDIA (at most 524,288) | *Advanced.* How many descriptor slots the program keeps for its own tables. Too few and draws were dropped when a new area streamed in (see-through patches on the character, a ghosted picture). | Not measured. |
| `VICTORY_EXACT_POOL_MB` | a number of MB; 0 = no reuse | 320 MB (256 MB with 32 GB of RAM or less, 64 MB under 24 GB) | *Advanced.* The most memory kept for reusing the program's freed exact-copy buffers. Smaller on PCs with little RAM, where it filled the memory the card may share. | Higher uses more RAM. |
| `VICTORY_FETCH_STEPDOWN` | 0 = off | on (not set) | *Advanced.* When memory is short, the buffer for fetching what shaders wrote steps down in size, and if none can be made the fetch is skipped and the game goes on. 0 ends the game when the usual 16 MB buffer cannot be made. | Not measured. |
| `VICTORY_FILE_BACKED_PAGES` | 1 = on, 0 = off | off (not set) | *Advanced.* For running under Wine: the game's physical memory pool is kept in files on disk instead of the page file. 1 uses the folder named in victory.toml or the cache's physical-pages folder. | Not measured. |
| `VICTORY_HEAP_WINDOWS_USED` | 0 = off | on (not set) | *Advanced.* Game memory read only through the heap counts as used, so it can get card room. 0 left such memory in PC memory (1,140 MB in one report). | Not measured. |
| `VICTORY_HOST_TEXTURE_SWEEP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* When the PC's RAM runs low, copies of textures the game no longer has in memory are let go after 1 to 5 seconds instead of being kept for 10 minutes. 0 keeps them by the video memory rule alone. | Uses less RAM when RAM is tight (one 64 GB PC held 5.2 GB of such copies). |
| `VICTORY_IDLE_RECLAIM` | 0, 1 (0 = off) | 1 (on) | *Advanced.* When memory is under pressure, idle drawing lists and oversized fetch buffers are let go. 0 keeps them, for comparing runs or finding a compatibility problem. | Uses less memory when memory is short. |
| `VICTORY_KEEP_FREED` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Video memory the program freed is kept for a while when there is room, instead of being given back at once. A shader reading slightly past its data then reads harmless leftovers instead of crashing the card (device lost). 0 gives it back at once. | Uses more VRAM and RAM (up to 85% of the card's budget, five minutes when 12 GB of RAM is free); avoids crashes. |
| `VICTORY_LAZY_VIEWS` | 1 = on | off (not set) | *Advanced.* Game memory the game maps for streaming is only really mapped by Windows when something touches it. An earlier take on the same idea as SOFT VIEWS; it ran at 2 fps in a test. | Slower in a test run (2 fps). |
| `VICTORY_LIBRARY_TRIM` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Once no shader has loaded for ten seconds, the shader library file's pages are let go from the game's memory; Windows keeps them in its file cache. 0 leaves them until Windows takes them. | Uses less RAM (one run held 1.3 GB of the file). |
| `VICTORY_LIST_LAZY` | 0, 1 (1 = on) | off (not set) | *Advanced.* A game drawing list that was sent keeps no list of the program's own until the game reuses it. Lists the game keeps around then hold no memory. | Less memory; not measured. |
| `VICTORY_LIST_POOL_IDLE_S` | a number of seconds | 30 s in victory.exe (from VICTORY_ALLOCATOR_TRIM); never otherwise | *Advanced.* After how many seconds a reused drawing list nobody took is destroyed with its memory. Spikes leave spare lists behind. | Lower frees memory sooner. |
| `VICTORY_LOWSPEC_ADAPTIVE` | 0, 1 (1 = on) | off (not set) | *Advanced.* For low-memory PCs: spare buffers made ahead of time are trimmed while RAM (under about 2 GB free) or video memory (over 80% used) runs short. Only unused spare buffers are affected. | Less RAM and VRAM when short; buffers may then be made during play instead. |
| `VICTORY_LOWSPEC_SNAPSHOT_MB` | a number of MB (at most 512) | not set (512 MB plus one oversized buffer may be kept) | *Advanced.* For low-memory PCs: a strict limit on the RAM kept in spare snapshot buffers between submissions. | Less RAM; more memory requests to Windows during play. |
| `VICTORY_LOW_SPARE_MB` | a number of MB, 0 = none | 512 MB | *Advanced.* Address space below 4 GB kept free from the start for the game's own early reservations. Without it, frame generation's libraries could fill that space first and the game stopped before its window opened. | None (address space only, not RAM). |
| `VICTORY_MAP_LEAN` | 0 = off | on (not set) | *Advanced.* When the game changes its memory mappings, only the Windows calls actually needed are made. Streaming models in waits on these calls. | On is faster streaming (less CPU in Windows). |
| `VICTORY_MAP_ONCE` | 1 = on | off (not set) | *Advanced.* Handles all the ranges of one of the game's mapping calls under a single lock instead of one lock per range. A test of a faster way. | Not measured. |
| `VICTORY_MAP_RUNS` | 1 = on | off (not set) | *Advanced.* Shows a run of consecutive memory pages through one Windows view instead of one view per page, cutting the number of Windows calls. A test. | Not measured. |
| `VICTORY_MAP_THREADS` | a number from 1 to 32, auto | 1 in victory.exe, 8 otherwise | *Advanced.* How many threads change the game's memory mappings side by side. With SOFT VIEWS on (as in victory.exe) one thread is used whatever this says. | Not measured. |
| `VICTORY_MEMORY_CARD_MB` | a number of MB | 4096 MB | *Advanced.* The most video memory used for copies of game memory that ray tracing and other shaders read by address. Lower it on small cards if video memory overflows with ray tracing on. | Lower uses less VRAM; more of that data stays in slower system memory. |
| `VICTORY_NOT_ZEROED` | 0, 1, 2 | 0 (all new memory zeroed) | *Advanced.* Skips clearing new video memory where the game overwrites it before use anyway: 1 for textures the game fills, 2 also for render targets and depth buffers. Never for memory shaders write freely. | Aims to cut stalls when memory is made (2.4 s in the first world frame of one run); not on by default. |
| `VICTORY_OWNERLESS_VIEWS` | a number (0 = keep all) | 1048576 | *Advanced.* How many records of texture views with nothing behind them are kept. Kept forever, they grew to 16.7 GB of RAM after 70 minutes and the frame rate fell by half. | 0 lets RAM grow without end in long sessions and slows the game. |
| `VICTORY_PLACED_NORMAL` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Clears the leftover bytes the game leaves in its view descriptions, so the same view is not recorded again and again. Without it, long play leaked gigabytes of RAM and the frame time doubled (slowdown, white picture, stuttering sound). | 0 leaks RAM and slows the game in long sessions. |
| `VICTORY_POOL_FULLEST` | 0, 1 (0 = off) | 1 (on) | *Advanced.* New textures are placed in the fullest memory block with room, so sparse blocks empty out and are given back. 0 uses the first block with room, as before. | Uses less VRAM: blocks held 9.3 GB with up to 1.9 GB free before. |
| `VICTORY_PRELUDE_POOL` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The small setup lists that run before drawing lists are shared from a pool and given back after use, instead of each list keeping its own for good (over 1,100 were alive in a 25-minute run, each about 2.9 MB of driver memory). | Uses less RAM. |
| `VICTORY_REMAP_SAME` | 0 = off | on (not set) | *Advanced.* A memory mapping that already shows the right pages at the right addresses is left alone instead of being made again. | On saves CPU; not measured. |
| `VICTORY_RESIDENCY_HIGH` | 1 = on | off (not set) | *Advanced.* Gives the card memory used every frame (buffers, render targets, depth) the highest priority to stay on the card when video memory runs out, so plain textures are moved to PC memory first. Measured worse than VICTORY_RESIDENCY_PRIORITY on an 8 GB card. | Not measured as a gain; some runs stepped into 40% slower frames. |
| `VICTORY_RESIDENCY_PRIORITY` | 1 = on | off (not set) | *Advanced.* When the card runs out of video memory, Windows moves textures to PC memory before render targets and other memory the card writes every frame. Can help a lot on 8 GB cards with plenty of RAM; on a 16 GB RAM laptop a tester got a crash (device removed) with it on. | Faster on 8 GB cards past their memory budget (3.4 to 14.9 fps in one test); risky with little RAM. |
| `VICTORY_RESIDENT_LATER` | 1 = on | off (not set) | *Advanced.* New card memory is made ready in the background and only waited for when something is about to use it, instead of right where it is created. | Not measured. |
| `VICTORY_ROOM_REAL` | 0 = off | on (not set) | *Advanced.* When deciding if there is room for new textures, the card's real memory use is checked so free gaps in texture blocks are not counted as room when the card is at its budget. 0 goes back to the older count, which could overfill the card and push memory into PC RAM. | Fewer crashes and stutters near the VRAM limit; textures may load later. |
| `VICTORY_SAMPLED_EVICT` | 1 = on | 0 (off) in victory.exe, off otherwise | *Advanced.* Lets go of textures that no shader has read for a while to free video memory. Turned off in victory.exe because textures it let go flickered on foliage. | Uses less VRAM; can cause flicker. |
| `VICTORY_SAMPLED_MARKS` | 1 = on | 1 (on) in victory.exe, 0 otherwise | *Advanced.* Shaders mark which texture slots they actually read, so textures nobody uses can be let go to free video memory. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Saves VRAM together with the other memory settings; not measured alone. |
| `VICTORY_SECTION_WINDOW` | 0 = off | on (not set) | *Advanced.* Loaded game data is written through one long-lived window onto memory, instead of a new Windows view for each write. | On is faster loading (less waiting on a Windows lock). |
| `VICTORY_SLOT_EVICT` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* When video memory runs short, textures that are idle are let go even if a slot still shows them, until use drops back under a lower line. Part of the memory settings that keep 8 GB cards from overfilling. | Uses less VRAM. |
| `VICTORY_SLOT_EVICT_ASIDE` | 0 = off | on (not set) | *Advanced.* The search for textures to let go runs on its own thread instead of the submitting thread. It took up to 104 ms a second on the submitting thread on big scenes. | Faster (less CPU on the main thread). |
| `VICTORY_SLOT_EVICT_KEPT` | 0 = off | on (not set) | *Advanced.* Texture eviction counts memory kept for buffer copies and render targets, the same way the texture queue does. Without it textures could wait forever and flicker black on 8 GB cards. | Fewer black textures on small cards. |
| `VICTORY_SLOT_EVICT_LOW_PERCENT` | a percent (40 to the start line less 1) | the start line less 10 (75%) | *Advanced.* With VICTORY_SLOT_EVICT: eviction goes on until video memory use is under this percent of the budget. | Lower frees more VRAM; textures may reload more. |
| `VICTORY_SLOT_EVICT_MB` | a number of MB (16 to 2048) | 256 MB | *Advanced.* With VICTORY_SLOT_EVICT: the most texture memory let go in one sweep. | Higher frees VRAM faster; more reloads. |
| `VICTORY_SLOT_EVICT_PERCENT` | a percent (50 to 97) | 85% | *Advanced.* With VICTORY_SLOT_EVICT: eviction starts when video memory use goes above this percent of the budget. | Lower keeps more VRAM free; textures may reload more. |
| `VICTORY_SOFT_VIEWS` | copies, pool, 1 (both), 0 = off | copies (on) in victory.exe, off otherwise | *Advanced.* Memory the game maps at two addresses is kept as copies in our own records instead of as Windows views. Windows views froze the game at cutscene cuts. pool and 1 also do it for the game's own mapping calls. Also in F1: MEMORY > SOFT VIEWS (NO CUT FREEZES). | ON avoids freezes. It uses a little more RAM. |
| `VICTORY_SPARE_BLOCKS` | a number of blocks (2 to 64) | 64 | *Advanced.* How many empty 64 MB texture blocks are kept for reuse while the card has room. 64 blocks are 4 GB, counted against the PC's memory commit. | Lower uses less memory; may make more allocations. |
| `VICTORY_SPARE_SCALE` | 1 = on | off (not set) | *Advanced.* Caps the number of kept empty texture blocks by the card's memory budget. | Less memory kept on small cards; not measured. |
| `VICTORY_SWEEP` | 0 = off | on (not set) | *Advanced.* Once a second, lets go of copies, staging buffers and texture copies that nothing uses any more. 0 keeps everything. | 0 uses much more memory. |
| `VICTORY_SWEEP_AHEAD` | 1 = on | off (not set) | *Advanced.* The memory sweep runs while card work is still in flight, instead of first waiting until the card is idle. | Fewer stutters from the sweep's wait; not measured. |
| `VICTORY_SWEEP_EVERY_MS` | a number of milliseconds | 15000 ms | *Advanced.* How often the sweep that waits for the card runs while memory is not short (every 1.5 s when it is). Each such sweep made a frame stutter; 1500 was the old value. | Higher: fewer stutters. |
| `VICTORY_SWEEP_PRESS_BY_ROOM` | 0 = off | on (not set) | *Advanced.* Memory counts as short for the sweep when textures are being held back for room, not only by the card's raw use. Without it, textures could wait up to 32 s in a cutscene. | Textures arrive sooner when VRAM is full. |
| `VICTORY_TEXTURE_KEEP` | 0, 1 (older rules) | on (not set: keep up to 10 minutes) | *Advanced.* While the card has room, idle texture copies are kept for up to ten minutes instead of a few seconds. 0 or 1 go back to older rules that let idle textures go sooner, so they had to be uploaded again. | Uses more VRAM while there is room; fewer re-uploads. |
| `VICTORY_TEXTURE_KEEP_FREE_MB` | a number of MB (0 to 8192) | 512 MB | *Advanced.* How much of the card's memory budget first uploads of textures leave free. A run that filled its 8 GB card to the budget had the driver refuse work and end the game. More free space makes the sweep drop textures the scene uses. | Higher is safer on small cards; textures may reload more. |
| `VICTORY_TEXTURE_ROOM_PERCENT` | a percentage, 50 to 97 | not set: the video memory budget less 768 MB or 5% (at least 90% of it); 80 with frame generation on, 86 with it ready | *Advanced.* How much of the video memory Windows gives the game may be filled with textures. Lower leaves more room for frame generation, render targets and other programs, but textures may load later. | Lower uses less VRAM; textures may show blurry for longer. |
| `VICTORY_TEXTURE_SOFT_MB` | a number of MB (0 = none) | 3000 MB in victory.exe, none otherwise | *Advanced.* Past this much texture memory, textures idle for a while are let go down to it. Unlike VICTORY_TEXTURE_BUDGET_MB it never refuses a new texture. | Keeps texture memory in check; textures may reload more. |
| `VICTORY_TEXTURE_SWEEP` | 0 = off, whole | on (not set) | *Advanced.* Idle copies of textures are let go so their memory can be used again. 0 keeps all of them; whole looks at every texture at each sweep instead of a part. | 0 uses much more VRAM; whole uses more CPU. |
| `VICTORY_TITLE_SPARE_MB` | a number of MB, 0 = none | 8192 MB | *Advanced.* Address space kept free from the start for the game's 6.5 GB memory heap. On some PCs the space was taken by others first and the game crashed. | None (address space only, not RAM). |
| `VICTORY_UPLOAD_SPACE` | 0 = off | on (not set) | *Advanced.* Reserves address space for upload memory first thing at start. Without it the space could fill up and the game ended with 'Failed to allocate upload buffer' at the first ray-traced frame. | None worth noting; 0 risks that crash. |
| `VICTORY_WAIT_RESIDENT` | 0, textures | on (not set) | *Advanced.* New card memory is made ready and waited for before anything can use it. textures: only texture memory is waited for (buffer waits were most of the waiting time). 0: none; that caused device losses (crashes). | textures waits less (an RTX 3080 waited 60 s in total on all); 0 risks crashes. |
| `VICTORY_WATCH_LARGE_XMEM` | 0 = off | on (not set) | *Advanced.* Large blocks the game takes from its heap are reserved so Windows can report which pages were written, which the graphics side uses to know what to copy. 0 keeps them on the plain heap. | Not measured. |
| `VICTORY_WINDOWS_BAR_MB` | a number of MB (0 = off) | 4096 MB if shared memory is small or the card has 14 GB or more; 3072 MB with under 24 GB of RAM; else 0 | *Advanced.* How much of the game's memory windows is put in card memory the CPU writes over the bus (resizable BAR), instead of PC memory shared with the card. Lowered shared memory use and an out-of-memory crash on a 16 GB PC. | Card took 26 ms a frame instead of 29 in one capture; uses VRAM. |
| `VICTORY_XMEM_OWN_SEARCH` | 0 = off | on (not set) | *Advanced.* The game's big memory reservations are placed by our own quick search of free space, not by Windows' search. Windows' search once held a lock for 27 s and froze the whole PC. | On avoids long freezes at start. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_FRAMEGEN_ROOM_RESERVE` | 1 = on | set by victory.exe when frame generation is on or ready; off otherwise | An internal mark victory.exe sets with frame generation: the video memory held back for it is kept, and the texture limit is capped at 80% if no frame generation turns out to be available. Setting VICTORY_TEXTURE_ROOM_PERCENT yourself removes it. |
| `VICTORY_RT_HEAP_MB` | a number of MB, above 2199 and at most 24576 | the game's own 2199 MB | Series X only: makes the game's render-target memory bigger, so a full-size 3840x2160 scene fits (it otherwise stops at its out-of-memory check). 8000 ran on an RTX 5090; 12000 upset the game. Only for the known retail build. |
| `VICTORY_SCENE_POOL_MB` | a number of MB, above 710 and below 4096 | the game's own 710 MB | Series X only: makes the game's scene memory pool bigger, needed with VICTORY_RT_HEAP_MB for a full-size 3840x2160 scene. Only for the known retail build. |

</details>

<details><summary><b>Shaders and pipelines</b> (112 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_CLEAR_SHADERS` | 1 = clear at this start | off (not set) | Deletes the translated shaders and built pipelines before the game starts, so they are made again (settings, saves, logs and the patched game images are kept). Use it if the picture is broken after an update. The F1 menu's restart sets it; it works only as a variable present when victory.exe starts, not from victory-settings.txt. Also in F1: TOOLS > CLEAR SHADER CACHE. | Stutters until shaders are built again (or preloaded). |
| `VICTORY_EARLY_ALL` | 1 = on | off (not set) | Every shader the game creates is built at once, asked for before or not, so the driver's cache holds it for later runs. | Longer start; fewer shader stutters in later runs. |
| `VICTORY_PRELOAD` | 1 = preload at this start | off (not set); the first start of a new victory.exe preloads anyway | Builds every shader and known pipeline before the game starts, so it stutters far less while you play; it can take a long time. The F1 menu's restart sets it; it works only as a variable present when victory.exe starts (or use `victory play --preload`). Also in F1: TOOLS > PRELOAD SHADERS. | Fewer stutters afterwards; a long wait first. |
| `VICTORY_PRELOAD_JOBS` | a number of threads | not set: all CPU threads for translating, about two thirds of them for building pipelines | How many threads (and pipeline-building processes) a shader preload uses at once. Lower it if the preload makes the PC run out of memory or unusable. | More threads finish the preload sooner but use more RAM and CPU. |
| `VICTORY_AMBIENT_ASIDE` | 1 = on | off (not set) | *Advanced.* The light estimate's shaders are built on a thread of their own and the estimate is left out until they are ready. For first starts with an empty shader cache, where building them held the game long enough to trip its 30-second watchdog. | Not measured. |
| `VICTORY_CHARACTER_WAIT` | 1 = on | off (not set) | *Advanced.* Draws of characters wait for their shader to be built, as full-screen passes do, instead of being skipped once the frame's time is spent. With an empty shader cache a character's body could be missing for seconds. | Frames can be held longer while shaders build. |
| `VICTORY_CLAMP_EARLY` | 1 = on | off (not set) | *Advanced.* The program's two small shaders for the game's indirect draws are built at start, before the shader workers begin, so building them later cannot hold the game past its 30-second watchdog with an empty shader cache. | Not measured. |
| `VICTORY_CODE_TABLE_AFTER` | 1 = on | off (not set) | *Advanced.* Where a translated shader's table of constants starts. Off by default: when on was the default it cost an RTX 3080 Ti 76-224 ms of card time a frame instead of 18-19. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Slower on some cards (see above). |
| `VICTORY_COMPILE_MEMORY` | 0 = off | on (not set) | *Advanced.* Driver shader compiles start only while enough memory is left for them (guessed at first, then learned); when free memory is low they go one at a time. victory.exe keeps it on: without it the warm-up's 8 compile processes ran at once on 16 GB PCs. | 0 gained only within noise (16.2 against 15.7 fps) and risks memory crashes. |
| `VICTORY_COMPUTE_AHEAD` | a number | no limit (not set) | *Advanced.* With VICTORY_COMPUTE_FIRST: compute shaders jump ahead only while fewer than this many are being built. | Not measured. |
| `VICTORY_COMPUTE_FIRST` | 1 = on | off (not set) | *Advanced.* Compute shaders the game is waiting for are built before graphics ones, quickest first; the long ray-tracing ones keep their place. For empty shader caches, where the world stayed black for minutes behind slow builds. | Not measured. |
| `VICTORY_COMPUTE_KEEP` | a number of workers; 0 = off | 0 (off) | *Advanced.* Compute shaders nothing asked for yet may use all shader workers but this many, so one the game is waiting for finds a free worker. | Not measured. |
| `VICTORY_D3D12_BACKGROUND` | 0 = off | on (not set: Windows decides) | *Advanced.* 0 switches off the driver's background work of compiling shaders again for minutes after they were made. An experiment: frames were faster once those threads stopped, but whether the card is slower with the shaders it then keeps is not known. | Not measured beyond one test. |
| `VICTORY_DESERIALIZE_COMPUTE` | 1 = on | off (not set) | *Advanced.* Loads compute shaders the console saved, instead of the game building them itself. Off: loaded, many came from console code that cannot be translated, and the scene stayed grey behind the interface. | Not measured. |
| `VICTORY_DXC` | a file or folder path | beside dxil.dll, then the program's folder, then System32 | *Advanced.* Where dxcompiler.dll is loaded from, for compiling the program's own helper shaders. | None. |
| `VICTORY_EARLY_DEPTH` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* Pixels hidden behind others are dropped before they are coloured, as on the console. It also fixes glass behind hair taking the hair's place. Changing it makes shaders be translated again. Also in F1: ADVANCED > EARLY DEPTH TEST. | Faster when on; off is only for tests. Stutters after a change while shaders are rebuilt. |
| `VICTORY_F16_NEAREST` | 1 = on | off (not set) | *Advanced.* Rounds 16-bit float results in shaders as the console does, instead of as the PC card does (one step lower on NVIDIA). Exact but untried in play, and adds work to every such operation. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Slightly more GPU work; not measured. |
| `VICTORY_FILTER_3D` | 1 = on | off (not set) | *Advanced.* Colour-grading lookups (3D textures) are filtered in the shader instead of by the card. An experiment for runs where colour grading came out banded with green and magenta fringes. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_FIRSTLANE_OWN` | 1 = on | off (not set) | *Advanced.* A shortcut that lets some shaders the translator refuses through, reading a value from its own half of the console's 64-wide group. Exact only in some cases. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_FIRST_HALF` | 0 = off | on (not set) | *Advanced.* Lets shaders that read a half-finished interpolated value (e.g. some deferred lighting) translate on a second try instead of being dropped. 0 refuses them. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_GROUP_SYNC` | 2, 1, 0 | 2 (every barrier waits) | *Advanced.* Which shader barriers wait for the whole group of threads. 1 waits only where every thread gets there; 0 never waits (wrong results; only to test whether a barrier hangs the card). Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Lower values are for tests; 0 breaks the picture. |
| `VICTORY_HELD_FRAME_MS` | a number of ms | 20000 ms while every draw waits for its shader (the default); else off | *Advanced.* How long the game may go without showing a frame before waits for shaders stop, so a cold shader cache does not trip the game's 30-second watchdog. | Not measured. |
| `VICTORY_HELPER_OWN` | 0 = off | on (not set) | *Advanced.* A detail of how edge pixels in shaders read shared values; on matches the console better. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None. |
| `VICTORY_HOLD_DROPPED` | 0, 1 (1 = on) | off (not set) | *Advanced.* When draws are skipped because their shaders are not built yet, keeps the last complete frame on screen instead of showing the incomplete one (for up to VICTORY_HOLD_DROPPED_MS). Useful if you see black or half-drawn frames while shaders are still being built. | Not measured. |
| `VICTORY_HOLD_DROPPED_MS` | a number of milliseconds | 2000 ms (only with VICTORY_HOLD_DROPPED=1) | *Advanced.* With VICTORY_HOLD_DROPPED on, the longest time incomplete frames are held back in a row. After that they are shown with what they have until a complete frame comes. | None. |
| `VICTORY_KEEP_OLD_SHADERS` | 1 = on | off (not set) | *Advanced.* After an update that changes how shaders are translated, the old shader cache is normally deleted at the start (it only takes disk space). With 1 it is kept, for example to go back to an older build. | None (uses disk space). |
| `VICTORY_LDS_BOUNDS` | 0 = off | on (not set) | *Advanced.* Reads and writes outside a shader's own shared memory are dropped, as on the console. Without these bounds the frame rate halved in a test (RTX 5080). Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Off is much slower. |
| `VICTORY_LDS_BOUNDS_EXEMPT` | shader IDs (16 hex digits), all, or 0 | the face shaders | *Advanced.* Shaders that are not held to the shared-memory bounds. By default the face shaders: held to them, cutscene faces were not drawn but for the eyes and teeth. all exempts everything; 0 none. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | all is about half the frame rate. |
| `VICTORY_LDS_INIT_HOIST` | 0 = off | on (not set) | *Advanced.* Starting values of shared counters are also stored at the start of the shader, a step that lets more shaders translate exactly. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_LDS_LAST_RESORT` | 1 = all, shader IDs, 0 = none | only the ray-tracing structure builder's shader | *Advanced.* Shaders that get a last-resort translation when nothing else works. The default keeps ray tracing working. 1 (every refused shader) cost 3.6 fps and left garbage in window reflections. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | 1 is slower (3.6 fps in a test). |
| `VICTORY_LDS_LOOP_ATOMICS` | 0 = off | on (not set) | *Advanced.* Shared counters updated inside loops go without making the two halves of a console thread group wait for each other. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | On is faster; not measured. |
| `VICTORY_LDS_MESH_FREE` | 1 = on | off (not set) | *Advanced.* Mesh shaders are not held to the shared-memory bounds. Held to them, some characters could stand in their default pose (arms out). Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_LDS_WRITE_ONLY_OK` | 1 = on | off (not set) | *Advanced.* Brings back an older shortcut for shaders that only write shared memory in some places. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_LIBRARY_HANDLE` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Keeps the saved shader library file open while it is in use. Without this, saving the library in the same run could corrupt what was loaded from it (pages read as zeros). 0 closes it, as before. | None. |
| `VICTORY_LIBRARY_KEEP_MB` | a number of MB (0 = never) | 1024 MB | *Advanced.* When the saved shader library on disk grows past this size, it is rebuilt at the end of a run with only what is still used. Old builds' shaders pile up otherwise (one library held 4.78 GB, of which 986 shaders were used). | Keeps the cache file smaller; less disk and RAM. |
| `VICTORY_LIBRARY_LOADS` | a number, or never | no limit (not set) | *Advanced.* The most shaders loaded from the saved library at once. never loads nothing from it and builds every shader again, to tell slow loads from slow builds. | never is much slower (every shader is built again); a test. |
| `VICTORY_LIBRARY_LOAD_HOLD` | 0, 1 (1 = on) | off (not set) | *Advanced.* A shader load waits while the library is being saved, instead of running beside the save. Most slow loads logged overlapped a save. | Not measured. |
| `VICTORY_LIBRARY_LOCK` | 0, 1 (1 = on) | off (not set) | *Advanced.* 1 lets only one shader library call run at a time, as before. Off, the shader builder threads use the library side by side. | 1 is slower: the builder threads made shaders one at a time. |
| `VICTORY_LIBRARY_MAP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The saved shader library file is mapped into memory and saved through a mapping. 0 reads and writes it through ordinary buffers, as before. | Uses less RAM while saving (about 1.3 GB less for a large library). |
| `VICTORY_LIBRARY_SAVE_AFTER_LOADS` | 0, 1 (1 = on) | off (not set) | *Advanced.* A save of the shader library made while new shaders are still being built waits for a moment when no shader is loading. | Not measured. |
| `VICTORY_LIBRARY_SAVE_BUSY_S` | a number of seconds | 180 seconds | *Advanced.* While many new shaders are being built (a new area, a cutscene), the shader library is saved at most this often. Each save writes the whole library and holds new shaders back while it runs. | Lower means more saves during bursts and more stutter (one save froze the game 15 s); 20 was the old value. |
| `VICTORY_LIBRARY_SAVE_MADE` | a number of shaders (0 = off) | 0 (off) | *Advanced.* On a nearly empty shader cache (under 64 MB at start), also saves the library during a burst once this many new shaders were added, so a crash early on does not lose them all. | Not measured. |
| `VICTORY_LIBRARY_SAVE_QUIET` | a number of milliseconds | 0 (off) | *Advanced.* A timed save of the shader library waits until no shader has loaded for this long. The save at exit does not wait. | Not measured. |
| `VICTORY_LIBRARY_SAVE_S` | a number of seconds | by size: 20 s up to 256 MB, longer for larger libraries (6 min at 4.78 GB) | *Advanced.* How long the shader library waits after a save before saving again during play. A fixed number overrides the size rule. | Lower writes more to disk during play (a large library rewrote 4.78 GB every 20 s). |
| `VICTORY_LIBRARY_SAVE_TIMER_S` | a number of seconds (5 to 3600) | off (not set) | *Advanced.* Also saves the shader library every so many seconds on its own thread, so the last shaders of a burst are not lost if the game ends without a normal exit. | Not measured. |
| `VICTORY_LIBRARY_SHARDS` | a number from 2 to 16 | 1 (off) | *Advanced.* Spreads shader loads over several read-only copies of the library so they do not all wait on one. A test for slow loads. | Not measured on its own; meant to cut long load waits. |
| `VICTORY_LIBRARY_STATIC_SAMPLERS` | 0, 1 | not set (only shaders whose texture filters are in fixed places use the library) | *Advanced.* Which shaders with built-in texture filters may be loaded from the saved library. Loaded wrongly, the NVIDIA driver used the wrong filter: posterized light with green and magenta fringes. 1 stores them all (the old way); 0 stores none. | 0 rebuilds more shaders each start; not measured. |
| `VICTORY_LIBRARY_STORE_LATER` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A shader built while the library is being saved is used at once and stored after the save. 0 makes it wait for the save, as before. | Faster: fewer stalls during saves (a large save takes seconds). |
| `VICTORY_LOOPS_WAVE` | 1 (default), 2, 0 | 1: console 64-wide compute shaders | *Advanced.* Which compute shaders have their loops left by each half of a split console thread group together. 2 does it for every compute shader, 0 for none (water tiles could go missing). Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_MADE_ASIDE` | 0, 1 (1 = on) | off (not set) | *Advanced.* Some helper GPU programs are made on a thread of their own at first use, so the thread asking never waits in the driver. One run that waited was killed by the game's watchdog. | Not measured. |
| `VICTORY_MED3_CLAMP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* When translating shaders, a 'middle of three values' with two fixed numbers is written as a simple clamp. The result is exactly the same. Changing it makes every shader be translated again. | Slightly cheaper shaders (GPU); not measured. Changing it rebuilds the shader cache. |
| `VICTORY_MEMORY_FLOOR_MB` | a number of MB (0 = off) | 1024 MB | *Advanced.* While the PC has less free RAM than this, the graphics driver builds shaders one at a time. The driver's shader compiler can use gigabytes and ends the game if it runs out of memory. | Slower shader building when RAM is low; avoids out-of-memory crashes. |
| `VICTORY_MESH_LINK` | 1 = on | off (not set) | *Advanced.* Links mesh shaders whose output is too big for the card with the pixel shader they feed. An experiment. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_MESH_OUTPUT_STRICT` | 1 = on | off (not set) | *Advanced.* Refuses mesh shaders whose output passes the card's 32 KB limit instead of sending them anyway. For testing whether one hangs the card. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured: a test. |
| `VICTORY_MINMAX_NONZERO` | 0, 1 (0 = off) | 1 (on) | *Advanced.* When translating shaders, a check for two zeros in a max or min is left out where one side is a fixed number that is not zero. The result is exactly the same. Changing it makes every shader be translated again. | Slightly cheaper shaders (GPU); not measured. Changing it rebuilds the shader cache. |
| `VICTORY_PIPELINE_ASKED_WORKERS` | a number from 0 to 8 | 0 | *Advanced.* Extra shader builder threads that only build what a draw is waiting for (full-screen passes first). One pass had waited over 3 minutes behind slow shaders holding every builder. | Fewer long waits for missing shaders on a fresh cache; uses more CPU. |
| `VICTORY_PIPELINE_BOOK` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* Writes down every shader combination the game creates, so they can all be built ahead of play (victory warm), once per change of the program or the graphics driver. | None in play; makes shader preloading possible, which removes stutter. |
| `VICTORY_PIPELINE_BOOST` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A shader builder thread working on a shader a draw is waiting for runs at the game's priority while the draw waits. Builders otherwise run at the lowest priority. | Shorter waits for missing shaders. |
| `VICTORY_PIPELINE_COMPUTE_WAIT` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A compute job waits until its shader is built instead of being skipped. Some run only once per scene; skipped, the picture could stay wrong for minutes (an old room blended over the screen). | A one-time hitch when a new shader is met, instead of a broken picture. |
| `VICTORY_PIPELINE_COMPUTE_WAIT_MS` | a number of milliseconds | 3000 ms | *Advanced.* How much waiting for compute shaders a frame may do before later compute jobs fall back to the normal budget. Keeps a first run from freezing so long that the game's watchdog ends it. | Higher allows longer hitches on a fresh cache. |
| `VICTORY_PIPELINE_FAST_CORES` | a CPU logical processor number | off (not set) | *Advanced.* A shader known to take 10 seconds or more to build is built on the fast cores from this processor number upward (for CPUs with fast and slow cores). | Not measured. |
| `VICTORY_PIPELINE_HITS_FIRST` | 0, 1 (1 = on) | off (not set) | *Advanced.* Of the shaders known to be slow, the quickest are built first, so fast cache loads do not wait behind long builds. | Not measured on its own; loads waited 12 to 21 s behind builds without it. |
| `VICTORY_PIPELINE_KEEP_FREE` | a number of builder threads | 0 (off) | *Advanced.* Shaders built ahead of time may use all builder threads but this many, so a shader a draw asks for always finds a free builder. | Not measured. |
| `VICTORY_PIPELINE_LOWEST` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Shader builder threads run at the lowest priority, below all the game's threads, except while a draw waits for them. 0 runs them just below normal, as before. | Keeps the game smoother while shaders build in the background. |
| `VICTORY_PIPELINE_MOST_DROPPED` | 0, 1 (1 = on) | off (not set) | *Advanced.* Of the shaders requested, the one the most draws were skipped for is built first. On a fresh cache the world's main shaders could wait behind hundreds of others while the screen stayed black. | Not measured. |
| `VICTORY_PIPELINE_NOW_FIRST` | 0, 1 (1 = on) | off (not set) | *Advanced.* Shaders asked for by this frame or the one before are built first, before older requests of scenes already left. | Not measured. |
| `VICTORY_PIPELINE_PREFETCH` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Shaders known from earlier runs are started as soon as the game creates its first shader, before it asks for each. 0 starts them only when the game creates them. | Fewer missing shaders while loading. |
| `VICTORY_PIPELINE_QUICK_FIRST` | 0, 1 (1 = on) | off (not set) | *Advanced.* When the next shader to build is a compute one, the quickest known compute shader goes first, so quick ones do not wait behind builds of 20 seconds or more. | Not measured. |
| `VICTORY_PIPELINE_SLOW` | 0, 1 | not set (limit on a fresh cache, lifted once a saved library serves the run) | *Advanced.* Limits shaders known to take long, that no draw asked for yet, to a quarter of the builder threads. 1 keeps the limit with a warm cache too; 0 builds in the order the game creates them. | Without the limit a fresh cache ran the first 90 s of the world at 0.5 to 1.6 s a frame. |
| `VICTORY_PIPELINE_SLOW_FIRST` | 0, 1 (1 = on) | off (not set) | *Advanced.* Of the slow shaders, the longest are built first, those of 10 s or more at normal priority, so one that takes minutes is not started last. | Not measured. |
| `VICTORY_PIPELINE_SLOW_QUIET` | 0, all, or a fraction such as 3/4 | 0 (a quarter of the builders) | *Advanced.* How many builder threads may build slow shaders while the game asks for nothing else. | Higher builds the slow ones sooner in quiet moments; uses more CPU. |
| `VICTORY_PIPELINE_WAIT_ALL` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Every draw waits for its shader to be built (up to 10 s a frame) instead of being skipped after half a second. Skipped draws made whole stands of trees vanish for a second. 0 skips them. | A hitch when a new shader is met instead of missing objects; preload shaders to avoid both. |
| `VICTORY_PIPELINE_WAIT_FREE` | 0, 1 (1 = on) | off (not set) | *Advanced.* A draw waits only for a shader a builder can work on now; if all builders are busy, its draws are skipped at once. Full-screen passes still wait. | Fewer long frames on a fresh cache (2 to 3 fps without it in one case), with more missing objects. |
| `VICTORY_PIPELINE_WAIT_MS` | a number of milliseconds | 500 ms | *Advanced.* How long a frame may wait in total, over all threads, for shaders that are not built yet before draws are skipped. | Higher gives longer hitches and fewer missing objects. |
| `VICTORY_PIPELINE_WAIT_SHARED` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The frame's waiting budget for shaders is shared by all threads. 0 gives each thread its own, which let five threads wait 2.5 s in one frame. | Faster: shorter hitches while shaders build. |
| `VICTORY_PIPELINE_WORKERS` | a number from 1 to 64 | three quarters of the CPU's threads, 2 to 24 (at most 8 on PCs with little RAM) | *Advanced.* How many threads build shaders. They run below the game's own threads. | More builds a fresh cache faster but uses more CPU and RAM. |
| `VICTORY_PRELOAD_USED_MIN` | a number of pipelines | 1000 | *Advanced.* A preload builds only the pipelines earlier runs used when their list holds at least this many; a shorter list (a run that ended at the menu or crashed) means every known pipeline is built instead. | None in game; changes how long a preload takes. |
| `VICTORY_QUAD_DIVERGENT` | 0 = off | on (not set) | *Advanced.* Lets shaders that compare neighbouring pixels inside branches translate. 0 refuses them, which dropped every draw with such a shader: about a quarter of the game's shaders. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None; 0 breaks the picture. |
| `VICTORY_RAW_HIGH` | 1 = on | off (not set) | *Advanced.* Lets some compute shaders whose memory addresses cannot be fully traced translate instead of being refused. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_RAW_VIEWS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Keeps a raw copy of every buffer view, for shaders that pick buffers by a number they compute. Needs a card that takes very large view tables. 0 makes such shaders read the game's views directly, as before. | Not measured. |
| `VICTORY_RAW_VIEW_CLAMP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Raw buffer views are cut to the size of the buffer behind them. 0 uses the size the game asked for without checking. | Not measured. |
| `VICTORY_RDNA_FLOAT` | a number (bit set), 0 = none | all | *Advanced.* On AMD Radeon cards only: some console float operations are written as the card's own single instruction. No effect on NVIDIA cards. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None on NVIDIA; faster on an RX 7900 XTX (18.4 to 17.6 ms). |
| `VICTORY_ROOT_CACHE` | 0 = off | on (not set) | *Advanced.* Pipelines with the same layout share one compiled layout object instead of each making its own. | Faster pipeline creation, less memory. |
| `VICTORY_SAFE_SINGLE_WAVE` | 0 = off | on (not set) | *Advanced.* Some 64-thread compute shaders get an exact translation instead of an approximate one that broke sums and shared results. 0 was a test while foliage flickered. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_SAMPLER_ORDER` | 0 = off | on (not set) | *Advanced.* Texture samplers are given to the driver in the same order every run, so the driver's own shader cache finds pipelines again. 0 makes them in whatever order comes, so pipelines get rebuilt every start. | Faster starts, fewer stutters; 0 brings shader rebuilds. |
| `VICTORY_SCREEN_EARLY` | 1 = on | off (not set) | *Advanced.* Full-screen passes are queued for building as soon as the game creates them, not only when first drawn, so they do not wait behind thousands of other shaders. Can stop the game's 30-second watchdog from closing it during long shader builds. | Fewer long waits on an empty shader cache. |
| `VICTORY_SCREEN_WAIT_MS` | a number of milliseconds (0 = like other passes) | 10000 ms | *Advanced.* How long a draw over the whole screen waits for its shader to be built before it is skipped for that frame. Kept under the game's 30-second watchdog. | Lower: fewer long stalls, more skipped draws while shaders build. |
| `VICTORY_SCREEN_WAIT_ONCE` | 1 = on | off (not set) | *Advanced.* A full-screen pass whose wait ran out once is not waited for again; its draws are skipped until the shader is built. In one run most such second waits ran out anyway. | Shorter loading stalls on an empty shader cache. |
| `VICTORY_SHADER_OPT` | 0 = none, a number (bit set) | 447 (every clean-up but one) | *Advanced.* Which clean-up steps run over each translated shader. All are exact; 0 or fewer steps are for telling a translation fault from a clean-up fault. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | 0 makes shaders slower; not measured. |
| `VICTORY_STRICT_JOINS` | 1 = on | off (not set) | *Advanced.* Refuses shaders where a value the translator cannot express is quietly taken as zero. About 40 shaders (vehicle paint, foliage) then stop drawing; used to count them. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured: a test. |
| `VICTORY_THREAD_TICKET` | 0 = off | on (not set) | *Advanced.* Shaders whose console thread groups span several of the card's groups take their thread numbers from a shared counter. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_TRANSLATE_JOBS` | a number, or auto | no limit (not set) | *Advanced.* How many shaders the background builders translate at once. auto: your processor count less 14 (the console's threads), at least 1. The game's own threads are never held back. | Lower leaves more CPU to the game while shaders build; they finish later. |
| `VICTORY_UNIFORM_LOADS` | 1 = on | off (not set) | *Advanced.* Treats some memory reads every thread does alike as shared, saving a wait between the two halves of a console thread group. Untried in play. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_VMEM_ALIGN4` | 0 = off | on (not set) | *Advanced.* Shader buffer reads and writes round their addresses down to 4 bytes, as the console does. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | None. |
| `VICTORY_WARMUP_RESTART` | a number of seconds | not set (the first start preloads shaders instead) | *Advanced.* On the first start of a new victory.exe: instead of preloading every shader before the game starts, the game runs that many seconds once a scene is drawing, then restarts. | Shaders built while playing cause stutters during the warm-up. |
| `VICTORY_WARM_BAD` | 0 = try them again | not set: pipelines that crashed a worker before are skipped | *Advanced.* Pipelines that crashed a building process in an earlier preload are skipped; 0 tries them again (as `victory warm --again` does). | None in game; can make a preload longer. |
| `VICTORY_WAVE_DEEP_SKIPS` | 0 = off | on (not set) | *Advanced.* One of the ways the translator tries for shaders written for the console's 64-wide groups before an approximate one. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_FOLDED` | 1 = first, 0 = never | as a last resort (not set) | *Advanced.* Runs two console threads in each card thread for 64-wide shaders. By default only where every other exact way failed; 1 tries it first; 0 never. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_FOLDED_SKIP` | a comma list of shader names (empty = none) | lightAtlas (not set) | *Advanced.* Shaders whose names contain one of the texts are not folded. The default skips the particle light atlas, which cost 13 to 124 ms of card time a frame indoors folded. | The default is faster. |
| `VICTORY_WAVE_LOCAL` | 0 = off, idiom | on (not set) | *Advanced.* Lets each half of a console 64-wide group work on its own as a last resort. This is exact for some shaders and approximate for others; idiom allows only the exact ones. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_OWN_BITS` | 0 = off | on (not set) | *Advanced.* Lets the game's light loops translate exactly without the two halves of a console group exchanging values. 0 refuses them as before. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_PAIR` | 0 = off | on (not set) | *Advanced.* The two halves of a console 64-wide group meet to exchange values where a shader needs it. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_PAIR_NOT` | shader IDs (hex), comma-separated | none (not set) | *Advanced.* Shaders kept out of the WAVE_PAIR form, for ones whose halves still get out of step. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_WIDE` | 1 = everywhere, 0 = never | only listed shaders and as a fallback (not set) | *Advanced.* The wide translation, which puts group barriers inside branches and loops. 1 uses it for every split shader (it lost the card in tests); 0 never. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | 1 can crash the card. |
| `VICTORY_WAVE_WIDE_FALLBACK` | 0 = off | on (not set) | *Advanced.* Shaders that would otherwise be dropped are tried in the wide translation first. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_WAVE_WIDE_FALLBACK_SKIP` | shader ID prefixes, comma-separated; empty = none | the reflection shaders | *Advanced.* Shaders that never get the wide fallback. By default the reflection shaders: with it they put garbage colours (green floors, glitter in windows) on glossy surfaces. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_DEFRAG` | 0 = off | on (not set) | 0 leaves the game's memory-defragmenting compute shader out (its work is dropped), to compare a run with one where it runs. Changing it makes the shaders build again, so expect stutters until they are rebuilt. |
| `VICTORY_DRIVER_CACHE` | 0 = off | on (not set) | 0: this run does not use the driver's own shader cache, so shaders are built really cold. For tests; needs Windows developer mode. The cache is not cleared. |
| `VICTORY_LIBRARY_DIR` | a folder path | off: the pipelines folder of the cache | Keeps the built-pipeline library file in a folder shared by several cache folders, so each driver compile is paid once (benches and A/B runs). |
| `VICTORY_LOOSE_COMPUTE` | 0, 1 (1 = on) | off (not set) | Builds compute shaders the game loads from its own cached parts. Off, the game falls back to its full shaders, which translate far better (3% of draws dropped instead of 29% in one session). |
| `VICTORY_LOOSE_PIPELINES` | 0, 1 (1 = on) | off (not set) | When the game asks to load a compute shader from its own cached parts, 1 tries to build it from them. Off, the call fails and the game uses its fallback, as always. |
| `VICTORY_WAVE_FOLDED_ONLY` | a comma list of shader names | off (not set) | For finding which shader does what: only shaders whose names contain one of the texts get the 64-lane folding on 32-lane cards. |

</details>

<details><summary><b>Textures</b> (93 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_PAINTED_EVERY` | a number of frames (0 to 120, 0 = off) | 0 (off) | How often to look again at textures the game redraws without saying so (screens, dynamic signs). Without it such a texture could show an old picture for seconds. Smaller numbers show changes sooner. Also in F1: LIGHTING > REPAINTED TEXTURES. | Costs CPU time: every frame is the most expensive. |
| `VICTORY_TEXTURE_NO_WAIT` | 1 = on | 1 (on) in victory.exe, off otherwise | A texture that is still loading is shown with whatever has arrived instead of the game waiting for all of it. A texture may look blurry or arrive a frame later. Also in F1: MEMORY > TEXTURE NO WAIT. | Fewer stalls: waits of up to 3.7 s were seen while the world streamed in. |
| `VICTORY_AHEAD_ADMIT` | 1 = on | off (not set) | *Advanced.* With early texture uploads on (VICTORY_UPLOAD_AHEAD, on in victory.exe), holds those uploads back while the game's submitting thread spends much of its time waiting for the card: fewer bytes on their way at once, and the upload jobs spaced apart. Made because a separate upload queue slowed the card's main work on an RTX 4070. | Not measured. |
| `VICTORY_AHEAD_ADMIT_GAP_MS` | a number of ms | 33 ms | *Advanced.* With VICTORY_AHEAD_ADMIT=1, while the card is found busy: the least time between two early texture upload jobs. | Not measured. |
| `VICTORY_AHEAD_ADMIT_MB` | a number of MB | 16 MB | *Advanced.* With VICTORY_AHEAD_ADMIT=1, while the card is found busy: the most MB of early texture uploads on their way at once (96 MB otherwise). Uploads past it are done with the frame's own work, as without early uploads. | Not measured. |
| `VICTORY_AHEAD_ADMIT_WAIT_PCT` | 0 to 100 (percent) | 25% | *Advanced.* With VICTORY_AHEAD_ADMIT=1: how much of the last second the submitting thread must spend waiting for the card before the card counts as busy and the upload limits apply. | Not measured. |
| `VICTORY_ALIAS_COPY` | 0 = off, 1 = single-level textures only | on (not set: all kinds) | *Advanced.* When the game uses one piece of memory as two different textures, what shaders wrote into one is copied into the other, so it is not read as black (sky light, light probes, bounced light). 0 turns it off and those reads come out black; 1 limits it to textures of one level and one layer, as first made. | Not measured. |
| `VICTORY_ALIAS_DIRECT` | 1 = on | off (not set) | *Advanced.* Those copies between two textures sharing memory go texture to texture without a buffer between when the formats allow it (one copy instead of two). In a play run that was 81 copies a frame, 8.4 ms of card time. The picture should not change. | Could save GPU time; not measured. |
| `VICTORY_BAKE_EXACT` | 0 = off | on (not set) | *Advanced.* When the game bakes skin and decorations into textures of its own, the textures it reads are taken exactly as game memory holds them at that moment. Without it, coloured specks could be baked onto a face for a whole scene. | Not measured. |
| `VICTORY_BAKE_SETTLE` | 0 = off | on (not set) | *Advanced.* Before such a bake reads game memory, the card's work still running is finished first. Without it skin showed colour noise like TV static. | Not measured. |
| `VICTORY_BAKE_SOURCES` | 0 = off | on (not set) | *Advanced.* Before a decoration bake draws, only the textures it actually uses are uploaded right away. 0 uploads the whole world's indexed textures instead (see VICTORY_BAKE_TEXTURES_MS), which could stall for up to 1.5 s. | On avoids stalls of up to 1.5 s at bakes. |
| `VICTORY_BAKE_TEXTURES_MS` | a number of ms | 0 (with VICTORY_BAKE_SOURCES on); 1500 with it off | *Advanced.* How long the full texture upload pass may run just before a decoration bake. | Higher values can stall the frame. |
| `VICTORY_COMMITTED_QUERY` | 1 = the old way | off (not set) | *Advanced.* 1 asks Windows whether the game's memory is there with a slow call (up to 8.8 ms a question), as before. That made the texture pass take 208-264 ms a frame when the card was full. | 1 is much slower. |
| `VICTORY_COPY_OVER_TITLE` | 0, title | zeros (not set) | *Advanced.* The first copy into a game texture: the parts it does not write start as zeros. title takes what game memory holds there, which can be another texture's bytes (specks on faces); 0 does neither. | Not measured. |
| `VICTORY_DUE_INDEX` | 1 = on | off (not set) | *Advanced.* The texture upload queue is kept sorted by when each entry is due, so each pass looks only at those due instead of all 25,000-33,000. | Faster in one A/B on an RTX 3060: less lock time, longest frame 640 to 269 ms. |
| `VICTORY_EARLY_TEXTURES_MS` | a number of ms; 0 = never | 12 ms | *Advanced.* How many ms of each frame the texture pass may spend uploading textures that shaders pick by number, before any shader has asked for them (from before the world's first frame). | Not measured. |
| `VICTORY_EXACT_NO_WAIT` | 0 = off | on (not set) | *Advanced.* Before a bake, a texture whose memory Windows is remapping is read at once, waiting only if part of it is missing. Waiting made texture refreshes take 866 ms a frame in one cutscene. | On is much faster in cutscenes. |
| `VICTORY_FACE_HEADROOM_MB` | 0 to 512 MB | 256 MB | *Advanced.* Room kept in the texture budget for the first upload of textures that draw black until uploaded (faces), so the ordinary queue cannot spend it all first. | Not measured. |
| `VICTORY_FULL_CARD_PASS` | 0 = off | on (not set) | *Advanced.* When the card is full, textures that need new card memory are put aside for about four seconds (or until there is room), so the pass goes on to textures it can update. 0 looks at the same ones again every pass. | Not measured. |
| `VICTORY_FULL_FINGERPRINT` | 1 = on | off (not set) | *Advanced.* To notice changed textures, all of a texture's memory is hashed instead of three parts of it. Catches a streamed-in variant (another shirt in the same memory) that the parts miss. | More CPU (hashes all of each texture). |
| `VICTORY_GONE_NEUTRAL` | 0 = off | on (not set) | *Advanced.* A texture the game streamed out shows a neutral texture, and goes first in the queue when its memory comes back. 0 shows black until the pass gets to it again (shirts, walls and faces stayed black). | Not measured. |
| `VICTORY_GPU_DETILE` | 1 = on, alt = 20 s on, 20 s off in turn | off (not set) | *Advanced.* Textures are rearranged from the console's memory layout on the graphics card instead of the CPU. | Moves texture work from the CPU to the GPU. |
| `VICTORY_HEAP_LOOK_QUIET` | 1 = on | off (not set) | *Advanced.* When the heap pass looks at a slot for a draw, the look itself does not mark the slot to be looked at again next pass. | Not measured. |
| `VICTORY_HEAP_RECHECK` | 0 = off | on (not set) | *Advanced.* Textures that shaders pick by number are looked at again after their upload, to catch later changes. | Not measured. |
| `VICTORY_HEAP_SPREAD` | 0 = the old way | on (not set) | *Advanced.* The slots looked at again without a write are spread over passes, each at every sixteenth. 0 looks at all of them every sixteenth pass, about 115 ms at once. | 0 causes a hitch every sixteenth frame. |
| `VICTORY_HEAP_TEXTURES` | 0 = off | on (not set) | *Advanced.* Textures that shaders pick by a computed number are made and uploaded within a budget per frame, most recently written first. 0 turns this off. | Not measured. |
| `VICTORY_HELD_LEVELS` | 0 = off | on (not set) | *Advanced.* A texture the game places in memory is read, kept and uploaded from the first detail level it shows, not whole. The larger levels' memory is usually another texture's. | Less memory and fewer needless uploads. |
| `VICTORY_KEEP_SHOWN` | 0, 1, 2, checked | checked | *Advanced.* What a texture slot shows while its new texture is still loading. 0: nothing, then plain gray. 1: the old texture if it is the same kind. 2: any old texture of the same shape. checked: like 1, but only when the texture really moved, which avoids rainbow noise or another character's texture showing for a moment. | None. |
| `VICTORY_KEEP_VIEWS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A texture slot given a different view of the same texture keeps showing the old view until the new one is made. 0 empties it at once, as before. | None. |
| `VICTORY_LARGE_TEXTURE_FIRST` | 0, 1 (1 = on) | off (not set) | *Advanced.* When a batch of textures is brought up to date on several threads, the largest one is started first. Nothing sent to the card is reordered. | Not measured. |
| `VICTORY_LAZY_TEXTURES` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The program's copy of a game texture is made when the texture is first used. 0 makes it as soon as the game creates the texture, as before. | Uses less VRAM for textures never drawn; not measured. |
| `VICTORY_LAZY_TWINS` | 0, 1 (1 = on) | off (not set) | *Advanced.* The color copy kept beside some depth textures is made only when something first needs it. | Not measured. |
| `VICTORY_LEVELS_MIN_KB` | a number of KB | 1024 KB (1 MB) | *Advanced.* With VICTORY_LEVELS_ON_DEMAND, the smallest texture whose detail levels get video memory only as the game loads them. Smaller textures are made the normal way. | Not measured. |
| `VICTORY_LEVELS_ON_DEMAND` | 0, 1, auto | 0 (off) in victory.exe; auto otherwise (on for cards with up to 8 GB) | *Advanced.* Texture copies take video memory level by level, only for the detail levels the game has actually loaded, instead of all levels at once. Off in victory.exe because foliage flickered with it. | Uses much less VRAM (2.2 to 3 GB of unloaded levels in one run); off by default for picture reasons. |
| `VICTORY_MAPPED_BY_PAGE` | 0, 1 (1 = on) | off (not set) | *Advanced.* How much of a streamed texture has arrived is measured page by page instead of one sample per 64 KB block. | 1 is slower: page by page kept one pass at 90 to 160 ms a frame. |
| `VICTORY_MAPPED_BY_VIEWS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* How much of a streamed texture has arrived is read from the program's own records of mapped pages first. 0 asks Windows for every 64 KB, as before. | Faster (less CPU); not measured on its own. |
| `VICTORY_NEUTRAL_ALL_KINDS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Cube, volume and 1D textures that are not loaded yet show a plain gray stand-in, like flat textures do, instead of reading as black. 0 shows them black, as before. | None. |
| `VICTORY_PARTIAL_WRITTEN` | 0, 1 (1 = on) | off (not set) | *Advanced.* A seen write to a partly loaded texture makes it read again the next frame, instead of only every 30th frame. | Not measured. |
| `VICTORY_PLACED_COPIED` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A texture view placed over memory the program copied a texture into reads that texture, as on the console. Without it a character's make-up, stubble and beard were missing or showed another texture, different every launch. | None. |
| `VICTORY_PLACED_FILLER` | 0, 1 (1 = on) | off (not set) | *Advanced.* 1 keeps the unused filler bytes of the game's texture descriptions when telling textures apart, as before. Off, two views of one texture that differ only there share one copy instead of two. | 1 uses more VRAM (duplicate texture copies). |
| `VICTORY_PLACED_FOLD` | 0, 1 (1 = on) | off (not set) | *Advanced.* Treats buffer views of one buffer at different offsets as one kind. Off by default: with it on, characters' clothing and caps swapped to other variants for single frames. | Not measured. |
| `VICTORY_PLANE_ASIDE` | 0, 1 (1 = on) | off (not set) | *Advanced.* The small helper programs that convert some depth textures are made on a thread of their own, so the drawing thread never waits in the driver; such textures stay as they are until it is made. | Not measured. |
| `VICTORY_PLANE_PIN` | 0, 1 (1 = on) | off (not set) | *Advanced.* 1 always takes the memory-mapping lock before reading CPU-written image planes, as before. Off, it reads first without the lock and only retries with it if a page is missing. | 1 is slower: about 4.9 ms a frame of waiting in one test. |
| `VICTORY_PLANE_SAME` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Simple image planes the CPU writes (single-level 8-bit textures) are uploaded again only when they changed. 0 uploads them for every list that uses them, every frame. | Faster (less CPU): uploads took about 19 ms and 25 MB a frame in one cutscene. |
| `VICTORY_POOL_SMALL` | 0, 1 (0 = off) | 0 (off) in victory.exe; on otherwise | *Advanced.* Textures of 64 KB or less are packed at 4 KB steps instead of 64 KB steps. Off in victory.exe because trees flashed in and out with it. | Uses much less VRAM: about 800 MB less and 10 to 13 fps on an RTX 2060 (Series S); off for picture reasons. |
| `VICTORY_POOL_SMALL_APART` | 0, 1 (0 = off) | 1 (on) | *Advanced.* With VICTORY_POOL_SMALL, small textures get memory blocks of their own, never shared with larger ones. Mixed, house walls came out black. | None measured. |
| `VICTORY_PRELUDE_RECHECK` | 0, 1 (0 = off) | 1 (on) | *Advanced.* With VICTORY_PRELUDE_UPLOADS, a texture upload is checked again when its list is sent, in case the program wrote the texture after the list was recorded. 0 skips that check, as before. | Not measured. |
| `VICTORY_PRELUDE_UPLOADS` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* Whether a texture needs uploading is decided when its drawing list is sent, not when the list was recorded, so the upload carries the newest bytes. Without it, videos could show an old picture and streamed textures one frame late. | Not measured. |
| `VICTORY_QUEUE_BATCH` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The pass that brings texture slots up to date tells the texture queue its results in batches, taking the queue's lock once per batch. 0 takes it for each slot, as before. | Less CPU waiting; not measured on its own. |
| `VICTORY_QUEUE_BATCH_MAX` | a number from 1 to 4096 | 64 | *Advanced.* How many texture queue changes are gathered before its lock is taken. | Higher takes the lock less often; not measured. |
| `VICTORY_QUEUE_HOST_TEXTURES` | 0, 1 (0 = off) | 0 (off) in victory.exe; on otherwise | *Advanced.* Whether textures the card itself draws into are put in the texture update queue. They never need an update, so leaving them out lets the queue reach other textures sooner. | 0 means less queue work (most slots taken in one cutscene had nothing to do). |
| `VICTORY_QUEUE_MARKS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Threads can see which slots the texture queue holds without taking its lock, so they only lock it when something changes. 0 takes the lock every time. | Faster: other threads waited 33 to 44 s for that lock in a 150 s run before. |
| `VICTORY_QUICK_MIRROR` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A resource slot already made from its record is recognised without taking a lock. 0 takes the lock, as before. | Not measured. |
| `VICTORY_RECHECK_SOON` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A texture found changed without notice is looked at again the next frame, instead of four frames later. | Not measured. |
| `VICTORY_REFRESH_LOCKLESS` | 0, 1 (1 = on) | off (not set) | *Advanced.* A texture's memory is first read without the memory-mapping lock, and the read is kept only if no remap happened meanwhile. | Not measured. |
| `VICTORY_REUPLOAD_WHEN_FULL` | 0 = off | on (not set) | *Advanced.* Textures that already have a copy on the card keep being updated even while the card has no room for new ones. 0 stops those updates while the card is full. | Not measured. |
| `VICTORY_RIPE_BLOCKS` | a number of blocks (0 = none) | 0 in victory.exe, 12 otherwise | *Advanced.* How many 64 MB texture memory blocks are made ahead so a new texture never lands in a block the card may not see yet. Added against device losses (crashes); victory.exe turns it off. | Uses more VRAM when above 0. |
| `VICTORY_SHARED_ZEROS` | 0 = off | on (not set) | *Advanced.* Textures that start as zeros are cleared from one shared zero buffer on the card instead of a new upload buffer each time. | Faster (less CPU and bus traffic). |
| `VICTORY_SHOW_AFTER` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* A texture new to a slot is shown only after its upload has finished on the card. Showing it at once caused device losses (crashes) on new textures. | Fewer crashes; a new texture may show a frame later. |
| `VICTORY_SHOW_NEW_LATER` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* A newly made texture is shown in a slot only once all card work started before it has finished; until then the slot keeps its old texture. Prevents crashes from the card reading a texture still being set up. | Fewer crashes; new textures may appear a moment later. |
| `VICTORY_SMALL_COPY_KB` | a number of KB (16 at least) | 256 KB | *Advanced.* With VICTORY_SMALL_WHEN_FULL: the largest size a texture made from its small levels may take, for want of room on the card. | Higher uses more VRAM when the card is full. |
| `VICTORY_SMALL_WHEN_FULL` | 0 = off | on (not set) | *Advanced.* When the card has no room for a new texture, it is made from its smaller, blurrier levels instead of waiting. Waiting showed black surfaces or wrong textures in long sessions. | Fewer black or wrong textures on full cards; textures may look blurry until room frees. |
| `VICTORY_STAGED_ASK_ALL` | 1 = on | off (not set) | *Advanced.* Asks Windows whether every staged texture's memory is mapped, as before, instead of the quicker check. | Slower (more CPU). |
| `VICTORY_STAGING_POOL` | 0 = follow VICTORY_TEXTURE_POOL | on (not set) | *Advanced.* Texture uploads take their staging memory from a shared pool. Without it, each upload made its own buffer and waited for it, which was much slower on a 16 GB PC. | Faster, fewer stutters. |
| `VICTORY_STALE_TEXTURES` | 0, overlap | start rule (not set) | *Advanced.* When the game writes a new texture view, which older views of the same memory count as out of date. 0: never; overlap: wherever they overlap (the older rule). | Not measured; changes can show wrong textures. |
| `VICTORY_STREAM_NOTICE` | 0 = off | on (not set) | *Advanced.* When loaded data lands in memory, the graphics side is told, so a texture copied from those pages before the data arrived is copied again. 0 may leave textures showing old data. | Not measured. |
| `VICTORY_SWEEP_UNMAPPED` | 0 = off | on (not set) | *Advanced.* Copies of textures the game has streamed out are let go first, whatever the card's use. | Uses less VRAM. |
| `VICTORY_TABLED_REREAD` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* A texture slot read again through a table later in the same frame is taken out of the upload queue then too, instead of waiting 8 frames for the queue's pass. | Less CPU; textures update sooner. |
| `VICTORY_TABLED_TEXTURES` | 1 = on | off (not set) | *Advanced.* Keeps texture slots that draws read through tables in the queue of textures picked by index, as before. | Not measured. |
| `VICTORY_TEXBACK_FULL_OVERWRITE` | 1 = on | off (not set) | *Advanced.* When a texture the card wrote is copied back for the game's CPU to read (the ocean's wave maps, which boats float on), the old bytes are skipped where one image covers the whole texture. | Less CPU; not measured. |
| `VICTORY_TEXBACK_SAME` | 1 = on | off (not set) | *Advanced.* When such a texture is copied back for the game's CPU, only the bytes that differ are written into the game's memory. | Not measured. |
| `VICTORY_TEXSPK_PASS_MS` | a number of milliseconds (1 to 1000; 0 = off) | 8 ms in victory.exe, off otherwise | *Advanced.* The most time per frame that all texture upload passes may take together; the rest waits for the next frame. A texture may appear a frame or more later during heavy streaming. | Faster: 39.4 to 47.0 fps walking through the world in one test (RTX 4090). |
| `VICTORY_TEXTURE_AWAY_MS` | a number of milliseconds (0 = at once) | 3000 ms | *Advanced.* How long a texture's memory must stay unmapped before its slot is cleared. The game moves textures by unmapping and remapping them; clearing at once made faces, posters and sleeves go black for up to 2 s. | Higher keeps memory a little longer. |
| `VICTORY_TEXTURE_BACK` | 1, 0, or a list like 256x256f41,... | the four water texture kinds (not set) | *Advanced.* Which kinds of textures the card writes are copied back into the game's memory for its CPU to read. The default kinds are the ocean's height and displacement maps: without them boats sank. 0: none. | About a megabyte copied per such list; 0 is a little faster but boats sink. |
| `VICTORY_TEXTURE_BUDGET_MB` | a number of MB | no limit (not set) | *Advanced.* A hard limit on the memory used for the game's textures; new textures are refused past it. At 5000 it turned a whole room black. VICTORY_TEXTURE_SOFT_MB is the safer limit. | Uses less VRAM; textures go missing (black) when too low. |
| `VICTORY_TEXTURE_CATCHUP` | 0 = off | 1 (on) in victory.exe, on otherwise | *Advanced.* When thousands of textures are waiting (a scene's first minutes), the texture pass gets three times the bytes and time per frame until the backlog drains, while there is room on the card. | Textures load sooner after a scene change; more work per frame meanwhile. |
| `VICTORY_TEXTURE_COPY` | 1 = on | off (not set) | *Advanced.* Reads textures through a slower Windows kernel copy instead of in place. Kept only to test an old cause of device losses; both test runs with it crashed. | Slower: about twice the cost per MB. |
| `VICTORY_TEXTURE_FILL` | 0 = off | on (not set) | *Advanced.* A texture refresh that finds part of its memory missing still fills the upload buffer with what is there. Without it, good texture levels were uploaded as zeros (black textures). | None worth noting; 0 can show black textures. |
| `VICTORY_TEXTURE_FIRST_UPLOAD_MB` | a number of MB (0 to 512) | 128 MB | *Advanced.* Extra room allowed past the normal texture line for textures that have never been shown yet (they draw black until uploaded). 0 keeps the strict line. | A little more VRAM; fewer black surfaces. |
| `VICTORY_TEXTURE_FIRST_UPLOAD_WINDOW_MB` | a number of MB | the card's free headroom (not set) | *Advanced.* How much may be spent on first uploads of textures within one time window, so a whole frame of faces cannot be uploaded at once. | Not measured. |
| `VICTORY_TEXTURE_FIRST_UPLOAD_WINDOW_MS` | a number of milliseconds | 5000 ms | *Advanced.* The length of that time window for first uploads of textures. | Not measured. |
| `VICTORY_TEXTURE_GUARD` | 0 = off | on (not set) | *Advanced.* Textures in the game's mapped memory are watched for writes and only re-checked when written. 0 re-checks every one at every check, as before (51 ms a frame in one test). | Faster (less CPU). |
| `VICTORY_TEXTURE_HOT` | 0 = off | on (not set) | *Advanced.* A texture that changed without a seen write is checked every frame for a while. Without it, videos and the loading animation flickered between old and new pictures. | A little more CPU; no flicker in videos. |
| `VICTORY_TEXTURE_ONCE` | 0 = off | on (not set) | *Advanced.* An upload buffer used only once is filled without setting up write watching for it. | Less CPU. |
| `VICTORY_TEXTURE_POOL` | 0 = off | 1 (on) in victory.exe, on otherwise | *Advanced.* The game's textures and their upload buffers are cut from big 64 MB blocks made once, instead of each having its own allocation. Without it the world went about forty seconds without textures on load. | Faster texture loading. |
| `VICTORY_TEXTURE_SAME` | 0 = off | on (not set) | *Advanced.* A texture whose memory has not changed since its last upload is not uploaded again. Half of a frame's repeated uploads were identical. | Faster (less CPU and bus traffic). |
| `VICTORY_TEXTURE_STAGE_MB` | a number of MB | by the card's memory: 96 MB (6 GB or less), 192 MB, 256 MB (over 12 GB), 384 MB (20 GB or more) | *Advanced.* How many MB of textures may be uploaded per frame. Higher drains a big backlog of textures in fewer frames. | Higher: textures load sooner, more work per frame. |
| `VICTORY_TEXTURE_STAGE_MS` | a number of milliseconds | 24 ms in victory.exe, 250 ms otherwise | *Advanced.* The most time one texture upload pass may take; the rest waits for the next frame. Uploading 192 MB at once once took 1.6-2.2 s a frame. | Lower: fewer long frames, textures load more slowly. |
| `VICTORY_TEXTURE_TURN_SPREAD` | 1 = on | off (not set) | *Advanced.* Spreads the periodic checks of big textures more evenly over the frames, so one frame does not get most of the work. | Not measured. |
| `VICTORY_UNORDERED_NOW_KB` | a number of KB (0 = none) | 1024 KB | *Advanced.* Textures up to this size get their copy on the card as soon as a view of them is written, not later. | Not measured. |
| `VICTORY_UPLOAD_AHEAD` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* First uploads of new textures run on a copy queue of their own as soon as they are made, so they are not black or grey for a frame or two. | Textures show sooner; on an RTX 4070 a separate copy queue slowed some passes. |
| `VICTORY_UPLOAD_GUARD` | 0 = off | on (not set) | *Advanced.* An upload of a texture from game memory that would land after the program itself wrote that texture is left out. Without it a face sometimes showed noise for a whole scene. | None worth noting. |
| `VICTORY_WIDE_TEXTURES` | 0 = off | on (with 4 or more logical processors) | *Advanced.* A submission's textures are checked and prepared on several threads. | Faster (about 5 ms a frame less on the main thread). |

</details>

<details><summary><b>Sending work to the GPU</b> (91 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_ASYNC_SUBMIT` | 0, 1 | off (not set) | *Advanced.* Work for the card is prepared and sent from a thread of this program, in order. Frame generation needs this or THIN LISTS; victory.exe has THIN LISTS on, which already does this, so it matters only with THIN LISTS off. Also in F1: ADVANCED > ASYNC SUBMIT (FRAME GEN WITHOUT THIN). | Only needed with THIN LISTS off. |
| `VICTORY_BIND_CACHE` | 0 = off | on (not set) | *Advanced.* Render targets that are already bound are not bound again for the next draw. 0 binds them every time. | Not measured. |
| `VICTORY_CARD_AWAKE` | 1 = on, turns = on and off in turn | off (not set) | *Advanced.* Keeps the graphics card's clocks up between submissions by running a tiny compute job, so the card does not slow down in the short idle gaps of a frame. Not used in victory.exe: in the game it was slower and it held a menu back. | Slower in the game: 17.4 fps against 19.0 on an RTX 4070 Ti SUPER. |
| `VICTORY_CARD_STEPS` | 0, 1, 2 | 2 in victory.exe, 0 otherwise | *Advanced.* Steps that made the CPU wait for the card are done on the card, in order: 1 does constant buffers, 2 also the game's buffer copies. Only with RELAY stage 2. Lower it if the picture breaks. Also in F1: ADVANCED > CARD STEPS. | 2 is faster (less CPU waiting). |
| `VICTORY_CARD_STEPS_JOIN` | a number of bytes; 0 = off | off (not set) | *Advanced.* With CARD STEPS: reads from one buffer copy that lie at most this many bytes apart are joined into one copy. | Not measured. |
| `VICTORY_CARD_STEPS_LEARN` | 1 = on | off (not set) | *Advanced.* With CARD STEPS: learns which memory pages the game writes late and makes submissions that read them wait. Fixes skinned characters and the boat throwing vertices off (stretched triangles) a few times a second in cutscenes. | No cost measured (within the runs' spread). |
| `VICTORY_CLOSE_LEAN` | 0, notes, or any other value | 0 (off) | *Advanced.* What a list leaves out when it closes: notes leaves out copying its log-only notes; any other value also leaves out moving its scratch buffers back to their usual state. | Not measured. |
| `VICTORY_COMING_AT_SUBMIT` | 1 = on | off (not set) | *Advanced.* The texture and buffer pass that runs beside a list's recording is waited for when the list is submitted, instead of when it is closed. | Not measured. |
| `VICTORY_CUT_WAITING` | 1 = on | off (not set) | *Advanced.* Joined submissions are cut before the first part that must wait for earlier work, so the parts in front go to the card without waiting. Only with RELAY stage 2. | Not measured. |
| `VICTORY_CUT_WAITS` | 0 = off | on (not set) | *Advanced.* The game's lists are cut at their waits for values in memory and run part by part, as on the console. 0 holds whole lists, as before, where two lists could wait for each other and run in the wrong order. | Not measured. |
| `VICTORY_CUT_WRITES` | 1 = on | off (not set) | *Advanced.* A list is cut right after each value the game writes at the end of its work, so other queues can see it as soon as the card gets there, as on the console. Off because every such write then becomes a submission of its own. | More submissions. |
| `VICTORY_FRESH_OPEN` | 0 = off | on (not set) | *Advanced.* The empty list each game list gets at submission is left open for the game's next reset, instead of closed and reset again. The card runs the same either way. | Not measured. |
| `VICTORY_GROUP_WAITS` | named, ended | all (not set) | *Advanced.* Which of the game's barrier groups wait for all earlier shader writes: all of them, only those that name shader writes, or only those that end them. | Not measured. |
| `VICTORY_HEAP_PASS_ASIDE` | 0 = off | on (not set) | *Advanced.* The pass over the heap's buffer views runs on a thread of its own while the game records, instead of 12-17 ms on a recording thread with submissions waiting. | On is faster. |
| `VICTORY_HEAP_SYNC` | 0 = off, all | on (not set) | *Advanced.* The game's descriptor records are brought over to the card's heap at each submission, and new table records are left to the draws that use them. all mirrors every new record at once, as at first (120-600 ms a frame); 0 does no syncing. | all is much slower. |
| `VICTORY_HEAP_SYNC_ASIDE` | 0 = off | on (not set) | *Advanced.* That heap sync runs on a thread of its own beside the rest of a submission's preparation, instead of in front of it (13 ms a frame of the submitting thread). | On is faster. |
| `VICTORY_HEAP_SYNC_AT_SUBMIT` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* The game's graphics records (descriptor heaps) are brought up to date while its work waits in line to be sent, instead of the sending thread doing it later. Change it only to test a problem. | Faster: the sending thread waited 2.7 to 5.8 ms a frame for this without it. |
| `VICTORY_HEAP_SYNC_EARLY` | a number of ms; 0 = none | 4 ms | *Advanced.* How long the heap sync thread waits for a submission before doing a round of its own, so less is left for the frame's first submission. | Not measured. |
| `VICTORY_HEAP_SYNC_FIRST` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* The update of the game's graphics records (descriptor heaps) for a submission starts first, before the rest of the submission is planned, so it overlaps that work. Change it only to test a problem. | Faster (less CPU waiting on the sending thread). |
| `VICTORY_HELPERS_RAISED` | 0, 1 (1 = on) | 1 (on) | *Advanced.* Runs the helper threads that the frame waits for at a raised priority, ahead of the game's own threads. Turning it off puts them back to normal priority. | Faster on CPUs with few cores: 8.6 to 9.6 fps measured on a 6-core i5-12400F (less CPU waiting). |
| `VICTORY_HELPER_PRIORITY` | a thread priority from -2 to 2 (1 = above normal) | 1 (above normal) in victory.exe; not set otherwise (helpers still run above normal) | *Advanced.* The priority of the program's threads that each frame waits for. Above normal keeps the game's own threads from crowding them out. The game's audio decoder runs at the same level so sound does not stutter on 8-core CPUs. | Faster: in a cutscene the worst second went from 74.8 to 63.8 ms. |
| `VICTORY_INDIRECT_BATCH` | 0, 1, 2, 3 (0 = off) | 2 in victory.exe, 1 otherwise | *Advanced.* Draws whose size the card works out itself are checked and sent in batches instead of one at a time. Higher stages batch more (3 is untested beyond 2). Lower it if parts of the picture go missing. Also in F1: ADVANCED > INDIRECT BATCH. | Faster (less CPU and fewer GPU waits): a test frame went from 84.6 to 75.3 ms. |
| `VICTORY_INDIRECT_CARD_BUDGET` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The safety limit on how much indirect work a drawing list may do is kept in video memory. 0 keeps it in memory the CPU sees, as before. | Meant to be faster (each check no longer crosses the PCIe bus); not measured. |
| `VICTORY_INDIRECT_MERGE` | 0, 1 (1 = on) | off (not set) | *Advanced.* Joins back-to-back indirect draws that need nothing different into one call to the card. A test; the log counts how many could be joined even when off. | Not measured. |
| `VICTORY_INDIRECT_REST` | 0, 1 (1 = on) | off (not set) | *Advanced.* When one indirect draw asks for more than its list's safety limit has left, 1 makes it use up the rest so every later draw in that list is skipped too. Off, only the oversized one is skipped and later valid draws still run. | None. |
| `VICTORY_INDIRECT_WIDE` | 0, 1, force | on for NVIDIA and AMD cards (not set) | *Advanced.* Lets the game's very large tile-lighting jobs run in full (over 65,535 groups) on cards that can. Cut at 65,535, the lowest part of the picture or, at 4K, streaks and blocks on faces kept old lighting. 0 cuts them; force allows it on other cards too. | None measured; 0 leaves lighting work undone. |
| `VICTORY_INDIRECT_WINDOW` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* Indirect draws that read one record after another from the same buffer are checked a window of records at a time, instead of with a separate GPU job before each draw. | Faster (fewer GPU switches between drawing and compute; thousands of draws a frame). |
| `VICTORY_JOIN_LISTS` | a number of lists | 48 | *Advanced.* With VICTORY_JOIN_PARTS above 1, the most drawing lists handed to the card in one joined piece. | Not measured. |
| `VICTORY_JOIN_PARTS` | a number; 8 or 1 (off) in F1 | 8 in victory.exe, 1 (off) otherwise | *Advanced.* How many parts of the game's work are sent to the card as one. 8 sends fewer, bigger pieces. Also in F1: ADVANCED > JOIN PARTS. | 8 uses less CPU. |
| `VICTORY_LATE_FILLS` | 0, 1 (1 = on) | off (not set) | *Advanced.* A submission whose small data fills are on pages the game writes late is sent at once; a helper thread does those fills just before the card runs it, as on the console, instead of the submission waiting. | Aims to cut waits where the card sat idle; not on by default. |
| `VICTORY_LATE_WAIT` | 0, 1, 2, 3 (0 = off) | 3 (with the relay, which is on) | *Advanced.* Lets submissions go to the card without waiting for each to finish, so the CPU and the card work at the same time. Higher stages wait in fewer cases. 0 waits for every submission. | Faster: without it the CPU and card took turns (in one run 194 ms of a 446 ms frame was waiting). |
| `VICTORY_LATE_WAIT_LISTS` | a number of lists | 256 | *Advanced.* The most drawing lists in flight on the card before the program stops to settle them. Each holds descriptor slots and upload memory until then. | 128 stopped the CPU for 92 to 103 ms a frame with the card idle; lower is slower. |
| `VICTORY_LATE_WAIT_WRITES` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Submissions that write a value the game may watch can stay in flight too. 0 settles them as soon as they are sent so the game is told at once. | 0 is slower (more waiting); not measured. |
| `VICTORY_LAZY_PRELUDE` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The small setup list that runs before a drawing list is made only when the list first needs one. 0 makes one with every list, as before. | Fewer objects held (half as many per list). |
| `VICTORY_LEARN_FORGET` | a number (0 = never) | 8 | *Advanced.* The program learns which memory the game writes late (which made skinned characters and the boat throw stretched triangles) and handles those reads later. This is how many times such a page must be found unchanged before it is forgotten. | Not measured. |
| `VICTORY_LIST_POOL` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Drawing lists that have run are used again. 0 makes each new and throws it away, as before. | Not measured. |
| `VICTORY_LIST_PRIORITY` | a thread priority from -2 to 2 | not set (as VICTORY_HELPER_PRIORITY; below normal when kept on one X3D cache die) | *Advanced.* The priority of the threads that translate the game's drawing lists. | Lowering them below normal made each list call about 5% slower in one test. |
| `VICTORY_LIST_VIEWS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A drawing list makes each resource view its tables hold once. 0 makes it again for every table. | Not measured. |
| `VICTORY_MESH_REST` | off, bind, draw | bind on Intel cards, off on others | *Advanced.* A workaround for Intel Arc cards, which hung when a mesh shader stayed set while other work was recorded: a plain shader is set in its place first. draw also draws one invisible point, for drivers that need it. | A few extra shader binds a frame; logged. |
| `VICTORY_NARROW_BARRIERS` | 0, 1 (1 = all), or a comma list of place, groups, legacy, sync | off (not set) | *Advanced.* The waits between pieces of GPU work cover only what is actually used instead of everything. The list form turns on single parts, to find which one breaks the picture. Also in F1: ADVANCED > NARROW GPU BARRIERS. | Can be faster. Turn it off if the picture breaks. |
| `VICTORY_OFF_LINE` | 0, 1 (1 = on) | off (not set) | *Advanced.* With split submission (VICTORY_SUBMIT_SPLIT=1), some descriptor writes move from the preparing thread to the sending thread. | About 1.7 ms shorter frames where it came from (i9-12900K + RTX 4090); not measured here. |
| `VICTORY_PARK_TABLES` | 0, 1 (1 = on) | off (not set) | *Advanced.* With VICTORY_SHARED_TABLES=1, a shared resource table is kept for the frame's later drawing lists instead of being given back as soon as its first list has run. | Not measured. |
| `VICTORY_PASSES_HOT` | a number of microseconds (0 = off) | 1 in victory.exe, 0 (off) otherwise | *Advanced.* Wakes the helper threads at the start of each submission, and lets an idle one stay awake this long waiting for the next job instead of sleeping. Large values keep CPU cores spinning. | Faster with 1: the longest frame went from 525 to 145 ms on one route. Large values can slow busy CPUs. |
| `VICTORY_PLACED_FILLS` | 0, 1 (1 = on) | off (not set) | *Advanced.* A small data fill that reads what a copy just wrote takes it straight from the card, instead of the submission waiting until the card's earlier work is done. Also in F1: ADVANCED > CONSTANTS AFTER PLACED COPIES. | Faster on some PCs: on an RTX 3060 the median frame went from 192.6 to 100.8 ms. A test. |
| `VICTORY_PLACED_ORDER` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A buffer copy inside a drawing list only holds back the card-side steps that come after it in order, and a submission is split behind it, instead of the whole submission waiting. 0 checks the whole submission, as before. | Faster: whole submissions stood 40 to 60 ms waiting before. |
| `VICTORY_PLACED_READS` | 0, 1 (1 = on) | off (not set) | *Advanced.* A small data fill that reads only what an earlier copy in the list writes is done on the card from the copy's source, instead of the submission waiting for the card. | Aims to cut waits (9 to 14 ms of every frame in the opening boat cutscene); not on by default. |
| `VICTORY_PORT_CBV` | 1 = on | off (not set) | *Advanced.* Shaders read the game's constant data where it is, instead of from a copy made at every submission. An experimental renderer port. Changing it makes the shaders build again, so expect stutters until they are rebuilt. | Not measured. |
| `VICTORY_QUERIES` | 0, 1 (1 = on) | off (not set) | *Advanced.* The game's visibility checks (occlusion queries) are measured on the card. Off, every check answers 'visible', which is safe but lets the game draw hidden objects. | Not measured. |
| `VICTORY_QUIET_WAITS` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* A full GPU wait is left out when nothing that writes was recorded since the last one. The game often asks for two or three waits in a row with nothing between. | Faster: part of the set that took a 1440p route from 15.7 to 17.4-18.4 fps. |
| `VICTORY_READY_ONCE` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A resource table a drawing list reads again, with nothing changed since, is left as it is. 0 goes through every entry again at every draw. | Less CPU; not measured on its own. |
| `VICTORY_RELAY` | 0, 1, 2 (0 = off) | 2 | *Advanced.* Sends the game's drawing work to the card from a separate thread and lets work stay in flight. Higher stages are faster. On some PCs they can show broken triangles: lower it if they do. Also in F1: ADVANCED > RELAY (SPEED, TRIANGLES). | 2 has the least CPU time. |
| `VICTORY_RELAY_COPY` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* The results the card computed are fetched back over the card's separate copy queue instead of waiting behind the drawing work. Keeps the program from standing still while the card finishes a frame. | Faster (less waiting on the CPU side). |
| `VICTORY_ROOT_SAME` | 1 = on | off (not set) | *Advanced.* A draw that binds the same buffer views as the draw before reuses the earlier lookup instead of looking them up again. | Less CPU; not measured. |
| `VICTORY_ROOT_SRV_DIRECT` | 1 = on | off (not set) | *Advanced.* Goes back to binding some of the game's buffers without a size limit. Off by default because a shader reading past a buffer's end then reached freed memory and the device was removed (crash). | Not measured; risks crashes. |
| `VICTORY_RYZEN_PREP` | 1 = on | off (not set) | *Advanced.* Two opt-in CPU shortcuts when preparing work for the card: large snapshot copies use streaming stores (on CPUs with AVX), and buffer slots are split between threads differently. Meant for AMD Ryzen CPUs. | Not measured here. |
| `VICTORY_SAME_RECORDS` | 0 = off | on (not set) | *Advanced.* When the game copies descriptor records onto the same values they already hold, nothing is written. 0 always writes. | Less CPU. |
| `VICTORY_SAME_TABLES` | 1 = on | off (not set) | *Advanced.* With VICTORY_SHARED_TABLES: when there are no free descriptor slots left, a draw reuses an identical table another list made this frame instead of being dropped. Can save draws in heavy flashes of light. | Not measured. |
| `VICTORY_SEND_FREE_FIRST` | 1 = on | off (not set) | *Advanced.* A submission that must wait for earlier card work is split: its first lists, which need nothing from that work, go to the card at once so the card does not sit idle. | Can keep the card busier; not measured as a gain. |
| `VICTORY_SEND_PASS_ASIDE` | 1 = on | off (not set) | *Advanced.* Same as VICTORY_SEND_PASS_AWAY: the small compute pass that writes changed words is created on its own thread, so its creation cannot block the game while the shader cache is empty. | Avoids a possible long stall on first start. |
| `VICTORY_SEND_PASS_AWAY` | 1 = on | off (not set) | *Advanced.* The small compute pass that writes changed words on the card is created on its own thread. Created on the submitting thread, it waited over 30 s in one run with an empty cache and the game's watchdog ended the run. | Avoids a possible long stall on first start. |
| `VICTORY_SETTLE_UNLOCKED` | 1 = on | off (not set) | *Advanced.* When the game waits for earlier work, the wait no longer holds the submission lock, so the submitting thread can go on meanwhile. | Less CPU waiting; not measured. |
| `VICTORY_SHAPE_CACHE` | 1 = on | off (not set) | *Advanced.* Each translating thread keeps its own copy of known view shapes instead of all reading one shared table under a lock. Two test runs were about 9% faster in the median, but not consistently. | Possibly less CPU; not proven. |
| `VICTORY_SHARED_TABLES` | 1 = on | off (not set) | *Advanced.* A descriptor table made fresh by one list is reused by the frame's other lists that ask for the same one. | Fewer descriptor slots used; not measured. |
| `VICTORY_SLOTS_BITMAP` | 1 = on | off (not set) | *Advanced.* Uses a faster bitmap search for free descriptor slots. Off because with it, draws on the character could pick up another draw's descriptors (blocky, see-through patches). | Not measured; breaks the picture. |
| `VICTORY_SLOT_HOLDS` | 0 = off | on (not set) | *Advanced.* A descriptor slot keeps the scratch memory it points at alive until the slot is reused. Added after a crash from a shader reading freed scratch memory. | Fewer crashes; a little more memory. |
| `VICTORY_SPANS_QUICK` | 0 = off | 1 (on) in victory.exe, on otherwise | *Advanced.* Skips needless bookkeeping when the game writes descriptor slots. Saved 4 of 16 ms of waiting in a test. | Faster (less CPU). |
| `VICTORY_SPLIT_WAITS` | 0 = off | on (not set) | *Advanced.* A submission is held list by list at the game's waits instead of whole. Holding whole submissions made the game's queues wait for each other, about 2.5 s every frame. | Faster; 0 is extremely slow. |
| `VICTORY_SUBMIT_CORE` | 0, 1, ccd1 | 1 (not set) | *Advanced.* On AMD processors with 3D V-Cache on one half: where the thread that sends work to the card runs. 1: its own core on the V-Cache half; ccd1: its own core on the other half; 0: shares the cores. | Not measured. |
| `VICTORY_SUBMIT_CORE_ALONE` | 1 = on | off (not set) | *Advanced.* On other CPUs with 6 or more cores and two threads per core: one whole core is reserved for the thread that sends work to the card. Not shown to help yet (within noise on a Ryzen laptop). | Not measured as a gain. |
| `VICTORY_SUBMIT_DEPTH` | a number (1 or more) | 64 | *Advanced.* How many submissions may wait in the queue when the game hands one over; about two frames of the game's work. | Not measured. |
| `VICTORY_SUBMIT_PRIORITY` | -2 to 2 (Windows thread priority) | above normal, or highest when the thread has its own core | *Advanced.* The Windows priority of the thread that sends work to the card. | Not measured. |
| `VICTORY_SUBMIT_SPLIT` | 1 = on | off (not set) | *Advanced.* Preparing a submission and sending it are done by two threads, so the next one is prepared while this one is sent. Works only with the relay at stage 2, VICTORY_RELAY_COPY=1 and VICTORY_SEND_OWN on. | Faster in another fork (about 1.7 ms a frame); not measured here. |
| `VICTORY_SYNC_FINE` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* Descriptor record updates are split into smaller jobs for the helper threads, so the submission waits less for them. | Faster (less CPU waiting). |
| `VICTORY_SYNC_IN_PLACE` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* Changed descriptor records are read and compared where they are, instead of copied first through the kernel and then compared. | Faster (less CPU). |
| `VICTORY_TABLE_SAME` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* Entries of the game's descriptor tables that have not changed since they were last read are left as they are instead of being gone through again at every draw. Change it only to test a problem. | Faster (less CPU work per draw). |
| `VICTORY_TEAM_FAST` | 1 = on | off (not set) | *Advanced.* Fills that only wait for earlier card work are made by a helper thread, and the card waits for them instead of the game's thread. Needs the relay at stage 2 and VICTORY_RELAY_COPY=1. A fill may then read a value a frame early. | Less CPU waiting; not measured. |
| `VICTORY_THIN` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* The game's drawing calls are recorded and translated on this program's own threads. Frame generation needs this or ASYNC SUBMIT. Also in F1: ADVANCED > THIN LISTS. | Usually faster. |
| `VICTORY_THIN_BAKE` | 0, 1, 2 | 2 | *Advanced.* How lists that bake decorations onto characters are translated: 1 and 2 translate them in order with the game's calls. With 0, blocks of coloured noise could be baked into clothes for a whole scene. | Not measured. |
| `VICTORY_THIN_COALESCE` | 1 = on | off (not set) | *Advanced.* A state call repeated right after itself is left out of the recorded list. | Not measured. |
| `VICTORY_THIN_THREADS` | a number of threads (1 to 32) | half the logical processors, 2 to 8 | *Advanced.* How many threads translate the game's drawing calls with THIN LISTS on. | Not measured; too many can crowd an 8-thread CPU. |
| `VICTORY_UAV_FOLD` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* The GPU waits that one game call asks for are folded into one, and left out when nothing that writes has run since the last full wait. | Faster (less GPU waiting). |
| `VICTORY_VIEW_BYTES` | 0 = off | on (not set) | *Advanced.* Buffer views that do not line up with their copy's elements get a copy of their own bytes. 0 leaves them empty. | None worth noting; 0 can break the picture. |
| `VICTORY_VIEW_COPY` | 0 = off | on (not set) | *Advanced.* Descriptors are made in a private spot and copied whole into place, so the card never reads one half written. Made in place they caused device losses (crashes). | None worth noting; 0 risks crashes. |
| `VICTORY_VIEW_EXTENT` | 0 = off | on (not set) | *Advanced.* A buffer view is brought up to date in the exact copy its slot shows. | None worth noting. |
| `VICTORY_VIEW_INLINE` | 0 = off | on (not set) | *Advanced.* Constant buffer views and views of placed memory are stored whole in their records instead of as table entries. | Less CPU; not measured. |
| `VICTORY_VIEW_THREADS` | a number of threads (1 to 16) | 4 for views, 6 for records | *Advanced.* How many threads make descriptors (texture and buffer views) for the card. | Not measured. |
| `VICTORY_WAIT_ASK` | 1 = on | off (not set) | *Advanced.* Before checking a value the game waits for, Windows is asked whether the memory is there, as before. Spent a lot of the submitting thread's time. | Slower (more CPU). |
| `VICTORY_WAIT_FORCE` | 0 = off | on (not set) | *Advanced.* At each frame's present, any work still held back by the game's waits is run. 0 keeps it held, for tests; a wait never met then stops the game for good. | None worth noting; 0 can hang the game. |
| `VICTORY_WAIT_SHARE` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* A full GPU wait of the game is left out when the call before it was also a full wait with only bindings in between. Only with THIN LISTS. | Faster (less GPU waiting). |
| `VICTORY_WAIT_SPIN` | a number of microseconds (0 to 2000) | 0 (off) | *Advanced.* The thread a frame waits for stays awake this long waiting for its helper threads instead of sleeping, since waking takes 50 microseconds or more. | Can save a few ms a frame; uses more CPU. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_ASYNC_QUEUE` | plan | off (not set) | Only plans: logs how much of the game's work could go to a second (compute) queue beside the main one. Nothing runs differently; a real second queue is not built. |

</details>

<details><summary><b>Copies and buffers</b> (126 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_AHEAD_GAP_KB` | a number of KB | 8192 KB (8 MB) | *Advanced.* When the program asks Windows which of the game's memory was written, ranges closer together than this are asked about as one. Change only to test. | Not measured (512 KB gave the same frame rate in one test). |
| `VICTORY_ASK_EARLY` | a number of ms (no number: 2) | off (not set) | *Advanced.* A helper thread asks Windows a little at a time, between submissions, which of the game's memory was written, so each submission finds less to ask. Off because in a test the submissions' own asking got no cheaper. | No gain measured. |
| `VICTORY_ASK_FIRST` | 1 = on | off (not set) | *Advanced.* With VICTORY_ASK_ONCE on: a submission's question to Windows about written memory starts on a thread of its own as soon as the submission begins, beside its other preparation, instead of later on the thread a frame waits for. | Not measured. |
| `VICTORY_ASK_HOLD_ALL` | 1 = the old way | off (not set: each asking holds only its own pages) | *Advanced.* 1 makes each check of written memory hold all memory, so checks on different threads wait for one another, as in older builds. | 1 is slower (more CPU waiting). |
| `VICTORY_ASK_ONCE` | 0 = off | on (not set) | *Advanced.* Each submission asks Windows once, at its start, which of the game's memory changed, instead of once per group of copies (2,644 times a frame before). 0 asks per range, as before. | On is faster (less CPU): 375-450 ms a frame against 573-647 in the run that turned it on. |
| `VICTORY_BUFFERS_AHEAD` | a number of buffers (at most 16384) | 4096 (512 on PCs with under 24 GB of RAM) | *Advanced.* How many buffers are made ahead, ready for the game's buffers to take. Fewer on PCs with little RAM, where these spare buffers filled the memory Windows lets the card share. | More uses more memory; fewer may mean waits when buffers run out. |
| `VICTORY_BUFFER_POOL` | 0, 1 | on with 24 GB of RAM or more, off below | *Advanced.* Upload and shared buffers up to a certain size are cut from 64 MB blocks instead of each being made on its own (about 1 ms each, up to 22 ms while Windows pages). Off on PCs under 24 GB of RAM because the blocks filled the memory the card may share. 1 also reuses freed buffers after 100 ms. | On is faster (less waiting on the CPU); uses more RAM. |
| `VICTORY_CARD_ALL` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* Every game buffer's copy gets a second side, however small, so preparing one submission never changes what work already sent to the card is still reading. | Faster: part of the set that took a native 1440p bench from 15.7 to 17.4-18.4 fps. |
| `VICTORY_CARD_BATCH` | 0 = off | on (not set) | *Advanced.* Several hash and compare passes over a buffer copy on the card are sent as one batch, instead of one pass per range. | Not measured. |
| `VICTORY_CARD_BUFFERS` | 0 = off | on (not set) | *Advanced.* Copies of the game's big buffers live in the card's own memory instead of PC memory the card reads over the bus. Changes go up before each submission, and what shaders wrote is found on the card. 0 keeps every copy in PC memory. Takes a restart. | On is much faster on the GPU (one list went from 50.5 to 4.5 ms); uses more VRAM. |
| `VICTORY_CARD_BUFFERS_MIN_KB` | a number of KB (F1: 64, 1024) | 64 KB in victory.exe | *Advanced.* The smallest game buffer whose copy goes to the card's memory and whose changes are checked on the card instead of the CPU. 64 covers every game buffer. Overrides VICTORY_CARD_BUFFERS_MIN_MB. Also in F1: ADVANCED > CARD COMPARES FROM (KB). | 64 uses less CPU, a little more VRAM. |
| `VICTORY_CARD_BUFFERS_MIN_MB` | a number of MB | 0.5 MB on cards up to 12 GB, 1 MB above (VICTORY_CARD_BUFFERS_MIN_KB, 64 KB in victory.exe, overrides it) | *Advanced.* The smallest game buffer, in MB, whose copy goes to the card's memory. Never under half a MB. | Lower uses less CPU, more VRAM. |
| `VICTORY_CARD_FORWARD` | 1 = on | off (not set) | *Advanced.* A copy done on the card that has not come back to game memory yet is passed on to the other copy that needs it, on the card, so the next submission does not wait for it. | Not measured. |
| `VICTORY_CARD_HASH_LEN` | 0 = whole buffer | on (not set) | *Advanced.* The card's change checks of a small buffer's copy cover only the buffer's own bytes, not the padding up to 64 KB. 0 checks the whole padded buffer. | Not measured. |
| `VICTORY_CARD_REHASH_RUNS` | 0, 1 | 1 (on) in victory.exe, off otherwise | *Advanced.* After changes are sent up to buffer copies on the card, the pieces to check again are hashed in runs of touching pieces, in one pass, instead of one pass per range sent (514 passes a frame in one run). | Fewer GPU passes. |
| `VICTORY_CBV_ONCE` | 1 = on | off (not set) | *Advanced.* Constant views of the same bytes share one copy instead of each making its own. | Not measured. |
| `VICTORY_COPIES_IN_PLACE` | 0 = off | on (not set) | *Advanced.* The game's buffer copies are done on the card at their place in the list, in the order the game recorded them. 0 does them all at submission on the CPU, as before, in another order than the game's. | Not measured. |
| `VICTORY_COPY_ASK` | 1 = on | off (not set) | *Advanced.* Before copying into game memory, checks that the destination's memory is there and skips the copy if not. | Not measured. |
| `VICTORY_COPY_BESIDE` | 1 = on | off (not set) | *Advanced.* The game's own memory copy functions are taken over, so writes into watched memory go around the guards without a fault and a protection change each (590 faults a frame in one run). | Not measured. |
| `VICTORY_DECLARE_ONCE` | 0 = off | on (not set) | *Advanced.* Memory a list's shaders write is declared once until the list next writes game memory, instead of thousands of times a frame. | Not measured. |
| `VICTORY_DIRECT_WRITES` | 0 = off | on (not set) | *Advanced.* What shaders wrote goes back into game memory with a direct Windows call instead of a slower one that cost about 2 ms per piece (1.2-1.9 s a frame). | On is much faster. |
| `VICTORY_EXACT_BACK` | 0 = off | on (not set) | *Advanced.* What shaders wrote goes back into game memory run by run of changed bytes, not as the whole stretch from the first changed byte to the last. | Not measured. |
| `VICTORY_FAULT_ASK` | 1 = the old way | off (not set) | *Advanced.* 1: a write fault on watched game memory asks Windows whether the address is writable before trying again, as before. | Not measured. |
| `VICTORY_FAULT_UNLOCKED` | 0 = off | on (not set) | *Advanced.* A write fault on watched game memory opens the block without taking the shared lock. Under the lock, 252 of 281 ms in the fault handler were spent waiting for it. | On is faster (less CPU waiting). |
| `VICTORY_FILL_TITLE` | 1 = on | off (not set) | *Advanced.* Small fills and copies of memory the game itself wrote since go ahead without waiting for earlier GPU work. That wait was about 30 ms of a 130 ms frame. Risk: a value a shader really writes there can be read as it was before. | Can be faster; may show wrong data. |
| `VICTORY_FLUSH_SIFT` | 0 = off | on (not set) | *Advanced.* With very many memory refreshes at once, those known to copy nothing are sifted out on all threads before Windows is asked about the rest. 0 asks about all of them, as before. | Not measured. |
| `VICTORY_FORWARD_PLACED` | 1 = on | off (not set) | *Advanced.* Fills that read only bytes an earlier copy of the same submission put there take those bytes directly, instead of waiting for GPU work that may write the copy's destination. | Not measured. |
| `VICTORY_FRONT_SIFT` | 0 = off | on (not set) | *Advanced.* With very many memory refreshes in front of a submission, those known to copy nothing are sifted out on all threads before Windows is asked about the rest. | Not measured. |
| `VICTORY_GPU_RO_SKIP` | 0 = off | on (not set) | *Advanced.* Ranges of memory that shaders only read are left out of what shaders are declared to write, so they are not checked for changes. | Not measured. |
| `VICTORY_GUARD_ASK` | 1 = on | off (not set) | *Advanced.* 1 always asks Windows whether watched memory is a mapped view, instead of trusting what the program already knows. | Not measured. |
| `VICTORY_GUARD_HOLES` | 0 = the old way | on (not set) | *Advanced.* Memory ranges that start in a part not mapped right now are still watched, judged by the first part that is there. 0 looks at the first address only; then such ranges were copied whole every refresh (570 MB a frame in one run). | 0 is much slower. |
| `VICTORY_GUARD_HOT` | a number of ms | off (not set) | *Advanced.* A block of memory the game writes again and again is left unguarded for this long, so it does not fault on every write. Nothing is missed: it is copied at each refresh while open. | Not measured. |
| `VICTORY_GUARD_REST` | microseconds; 0 = off | 3000 microseconds | *Advanced.* A block the game just opened by writing is left open this long before it is guarded again, since the game usually keeps writing it. | Not measured. |
| `VICTORY_HEAP_HOOKS` | 1 = on | off (not set) | *Advanced.* The game's writes into its descriptor heap are hooked when it loads, so each write says which slots it changed, instead of the heap being watched and compared block by block. | Not measured. |
| `VICTORY_INPLACE` | 0, 1, 2, 3 (0 = off) | 0 (off) | *Advanced.* Lets the card use some of the game's memory directly instead of keeping a copy of it: 1 for memory outside buffers, 2 for buffers too, 3 and up only where the copy would otherwise sit in system memory. Experimental; do not combine 2 with the relay (on by default). | Not measured; locks the used pages in RAM (up to VICTORY_INPLACE_MB). |
| `VICTORY_INPLACE_MB` | a number of MB | 4096 MB (only with VICTORY_INPLACE) | *Advanced.* The most game memory used in place at once with VICTORY_INPLACE. Using memory in place locks it into RAM, also parts the game never touched. | Higher can use more RAM. |
| `VICTORY_INPLACE_VIEW` | 0, 1, 2 (0 = off) | 0 (off) | *Advanced.* Lets the card use the game's mapped-page memory directly where its copy would otherwise sit in system memory: 1 for memory outside buffers, 2 for buffers too. Experimental. | Not measured. |
| `VICTORY_JOIN_COPIES` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* Small back-to-back buffer copies of the game are done as one, so the same bytes move with far fewer calls into Windows. | Faster (less CPU): up to about 14,000 fewer system calls a frame. |
| `VICTORY_KEEP_SNAPSHOTS` | 0, 1 (1 = on) | off (not set) | *Advanced.* Keeps the before-picture of each buffer copy between submissions and retakes only what changed, to find what shaders wrote with much less copying. Off by default because an unseen shader write could later overwrite newer game data. | Could save much CPU copying (over 1 GB a frame without it); uses RAM (VICTORY_KEEP_SNAPSHOTS_MB). Not on by default. |
| `VICTORY_KEEP_SNAPSHOTS_MB` | a number of MB | 256 MB (only with VICTORY_KEEP_SNAPSHOTS) | *Advanced.* The most RAM the kept snapshots of VICTORY_KEEP_SNAPSHOTS may take. 768 ran a PC out of memory in 27 seconds. | Higher uses more RAM. |
| `VICTORY_KNOWN_HOLES` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Remembers which areas of the game's memory are reserved but unmapped, instead of asking Windows about each of them every time the program checks for changes. | Faster (less CPU): about 111 ms a frame of all threads' time was spent waiting without it. |
| `VICTORY_LAND` | 0, 1 (0 = off) | 1 (on) | *Advanced.* What the card's shaders wrote is merged back into the game's memory on a few threads in one pass. 0 merges it piece by piece on one thread, as before. | Faster (less CPU): landing took 58 to 60 ms of a 104 ms frame before. |
| `VICTORY_LAND_ANYTIME` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Shader results are written back through the program's own view of memory even while the game is mapping memory, which it does almost all the time while the world streams. 0 writes through the game's addresses then. | Faster: the frame went from 105 to 140 ms without it. |
| `VICTORY_LAND_BEFORE_REMAP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Before the game maps different memory pages under an address, GPU work still writing there is finished first, so its results land on the right pages. 0 turns it off, to test what it changes. | Not measured. |
| `VICTORY_LAND_BESIDE` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Shader results for the game's mapped pages are written through the program's own view of those pages, so the change watchers do not need to change memory protection. | Faster (less CPU); not measured on its own. |
| `VICTORY_LAND_CAPTURE` | 0, 1 (1 = on) | off (not set) | *Advanced.* The card's check of what a submission's shaders wrote also captures the changed pieces at once, so they need no second fetch from the card. Only with the relay on. | Aims to cut CPU waiting (18 ms of a 57 ms frame waited for fetches in one run); not on by default. |
| `VICTORY_LAND_CAPTURE_MB` | a number of MB (4 to 2048) | 128 MB (only with VICTORY_LAND_CAPTURE) | *Advanced.* The size of the buffer VICTORY_LAND_CAPTURE captures into; pieces beyond what fits are fetched as before. | Higher uses more VRAM. |
| `VICTORY_LAND_ECHO` | 0 = off | on (not set) | *Advanced.* What shaders wrote and was copied back to game memory is not sent up to the card again as if the game had written it. 0 sends it again, as before. | On is faster (less copying over the bus). |
| `VICTORY_LAND_SKIP` | 0, 1 (1 = on) | off (not set) | *Advanced.* Pieces an earlier fetch already holds unchanged are left out when shader results are copied back. Counted in the log either way. | Not measured. |
| `VICTORY_LAND_TAKEN` | 0, 1 (0 = off) | 1 (on) | *Advanced.* After shader results are copied back, the matching copy is marked up to date, so the next refresh does not copy and upload the same 64 KB again. 0 re-sends them, as before. | Faster: about 900 blocks a frame less to copy and upload. |
| `VICTORY_LAND_THREADS` | a number of threads (1 to 16) | a quarter of the CPU's threads, 1 to 4 | *Advanced.* How many threads copy shader results back into the game's memory (VICTORY_LAND). | Not measured. |
| `VICTORY_LAZY_COMPARE_MB` | a number of MB (0 = off) | 64 MB in victory.exe, off otherwise | *Advanced.* For buffer copies in video memory at least this large, the card checks after each submission only the pieces written lately plus a rolling sweep, instead of every piece, to find what shaders wrote. | Faster (less GPU): the big constants heap alone cost about 2.2 GB of reads a frame. |
| `VICTORY_LAZY_HOT` | a number of checks | 64 | *Advanced.* With VICTORY_LAZY_COMPARE_MB, how many checks a piece found written stays checked every time before it is left to the sweep. | Not measured. |
| `VICTORY_LAZY_NARROW` | 0, 1 (1 = on) | 1 in victory.exe, off otherwise | *Advanced.* With VICTORY_LAZY_COMPARE_MB, only the lately written parts of a big buffer count as possibly being written by GPU work in flight, so reads of the rest need not wait. | Faster (less CPU): about 5.5 ms a frame of planning saved. |
| `VICTORY_LAZY_SWEEP` | a number of pieces | 128 | *Advanced.* With VICTORY_LAZY_COMPARE_MB, how many skipped pieces each check sweeps in turn, so new writes are found within one sweep. | Not measured. |
| `VICTORY_LIGHT_REFRESH` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The quicker way of checking which of the game's memory changed before copies are refreshed: unchanged memory is known without asking Windows again. 0 uses the old way. Several other settings need it. | Faster (less CPU): the old way spent about 94 ms a frame of all threads' time, mostly waiting. |
| `VICTORY_MEMORY_OWNED` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The program's own memory whose writes it reports itself is not asked about again through Windows' write watch. 0 asks Windows, as before. | Not measured. |
| `VICTORY_NEW_BATCH` | 0, 1 (1 = on) | off (not set) | *Advanced.* When many copies are refreshed together, the record of what changed is read once for all of them instead of once per copy. | Not measured. |
| `VICTORY_OPEN_ONE_VIEW` | 0, 1 (0 = off) | 1 (on) | *Advanced.* When the game writes memory that is mapped at several addresses, only the address written through is opened for writing, not all of them. 0 opens them all, as before. | Faster (less CPU): 586 write traps a frame opened 880 blocks before. |
| `VICTORY_PAGE_PARTS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A refresh copies only the 4 KB parts of a page that Windows says were written, not the whole 64 KB around them. 0 copies the whole 64 KB, as before. | Faster: less copying and uploading (most of 114 MB a frame was such padding). |
| `VICTORY_PAGE_WRITES` | 0, 1, guards, slots, all | guards (not set) | *Advanced.* What happens when game memory is written by a path the change watchers do not see (such as streaming): guards marks the copies under it as changed, slots marks textures picked by index due for upload, 1 does both, all also covers plain reads, 0 only counts. | slots and all can flood the texture queue; not measured. |
| `VICTORY_PICKED_MB` | a number of MB | 32 MB | *Advanced.* With VICTORY_PICKED_WRITES, how much of the buffers shaders may write through views they pick themselves is checked each frame, in turn. | Higher checks more per frame (more GPU work). |
| `VICTORY_PICKED_WRITES` | 0, 1, 2 | 0 (off) | *Advanced.* Finds buffers that shaders write through views they pick themselves, which otherwise never reached the game's memory and were overwritten with older bytes. 1 protects what is found from being overwritten; 2 also copies it back to the game. | Not measured. |
| `VICTORY_PLACED_CONSTANTS` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Small data a drawing list reads right after a buffer copy earlier in the same list is snapshotted on the card, so it sees what the copy wrote. Only with buffer copies done on the card (VICTORY_COPIES_IN_PLACE, on by default). | Not measured. |
| `VICTORY_PORT_CBV_PLACE` | 0, 1 (0 = off) | 1 (on, only matters with VICTORY_PORT_CONSTANTS=1) | *Advanced.* With the constants heap used in place, small data buffers in it are given to the card where they are instead of being copied. | Not measured. |
| `VICTORY_PORT_CONSTANTS` | 0, 1 (1 = on) | off (not set) | *Advanced.* The game's small graphics heap is used by the card directly where it lies in memory, instead of as copies. A test. Also in F1: ADVANCED > CONSTANTS HEAP IN PLACE. | Measured much slower in one test (2.6 to 3.3 fps against 18.5 to 18.9 off: the card read it over the bus). Turn it off if the picture breaks. |
| `VICTORY_QUICK_FIND` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Each drawing thread remembers its last answers to which buffer copy holds an address, instead of searching the shared list each time. | Faster: the search was 7% of the drawing threads' time. |
| `VICTORY_RANGE_LOCK` | 0, 1 (1 = on) | off (not set) | *Advanced.* Reads of game memory wait only for memory remaps that touch the same addresses, instead of for every remap. While the world streams, remaps happen most of the time. | Aims to cut waiting (up to 550 ms a frame summed over threads at scene changes in another fork); not on by default. |
| `VICTORY_RANGE_MEMO` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Each buffer copy remembers more of the ranges it already took whole, so a range asked for again is not read again. 0 remembers only the last and the longest. | Faster: some 60 MB a frame were being read again from game memory without it. |
| `VICTORY_READBACK_POOL` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Buffers used to read textures back from the card (water heights boats float on, exposure readings) are pooled and kept mapped instead of made each time. | Not measured; 0 is for comparisons. |
| `VICTORY_READ_BACK_POOL` | 0, 1 (1 = on) | off (not set) | *Advanced.* Read-back buffers for the game's texture-to-buffer copies are reused from a pool instead of made new each time. | Saves a couple of buffer creations a frame; not measured. |
| `VICTORY_REFRESH_AHEAD` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The buffer copies a submission's shaders write are brought up to date together on several threads before its steps, instead of one by one. | Faster: 580 copies a frame took 3.4 to 6.5 ms on one thread before. |
| `VICTORY_REFRESH_FRONT` | 0, 1 (1 = on) | on in victory.exe (needed by VICTORY_JOIN_PARTS=8); off otherwise | *Advanced.* Everything a submission refreshes is brought up to date in one go before its steps, instead of in groups where the steps ask for it. | No gain on its own (17.1 ms of refreshes a frame without, 18.3 with); needed for joined parts. |
| `VICTORY_REFUSED_KEEP` | 0, 1 (0 = off) | 1 (on) | *Advanced.* A memory range Windows refused to report changes for is not asked about again for a while. 0 asks every time, as before. | Less CPU; not measured. |
| `VICTORY_ROOT_TAILS` | 1 = on | off (not set) | *Advanced.* Within a list, a buffer copy already brought up to date for an earlier draw is not brought up to date again for later draws that read the same part. | Less CPU; not measured. |
| `VICTORY_ROOT_UAV_MB` | a number of MB | no limit (not set) | *Advanced.* Caps how much of a buffer is updated and copied back when a shader writes into it without a stated size. Without a limit the rest of the buffer is covered. | Not measured; a low limit can break the picture. |
| `VICTORY_ROOT_VIEW_MB` | a number of MB | no limit (not set) | *Advanced.* Caps how much of a buffer is kept up to date when a shader reads it without a stated size. A 1 MB cap once caused meshes without bodies and exploded triangles. | Not measured; a low limit breaks the picture. |
| `VICTORY_SAFE_COPY` | 0 = off | on (not set) | *Advanced.* Copies between the game's memory and the program's own are done directly, with a guard against missing pages, instead of through Windows kernel calls. 0 goes back to the kernel copies. | Faster (much less CPU); 0 is slower. |
| `VICTORY_SCRATCH_ANY_SIZE` | 0 = off | on (not set) | *Advanced.* A command list's first small scratch buffer may be a kept 4 MB one instead of a new one of its own size. | Less CPU. |
| `VICTORY_SCRATCH_AT_LANDING` | 0 = off | on (not set) | *Advanced.* Scratch buffers go back to the shared pool as soon as their work has run on the card, not only when the list is reset. | Less memory. |
| `VICTORY_SCRATCH_POOL` | 0 = off | on (not set) | *Advanced.* Command lists share their 4 MB scratch buffers through a pool instead of each keeping its own. Before, about 57 such buffers were made and freed every frame. | Faster (less CPU), less memory. |
| `VICTORY_SCRATCH_SHARED` | 0 = off | on (not set) | *Advanced.* Scratch memory is of a kind the card can fill itself, so the CPU need not wait for the card before filling small constant buffers. 0 uses plain upload memory and makes the CPU wait. | Faster (less CPU waiting). |
| `VICTORY_SCRATCH_WB` | 0, 1 | on for NVIDIA cards, off for others (not set) | *Advanced.* Pooled scratch buffers use CPU-cached memory instead of write-combined memory. On by default for separate NVIDIA cards. | Not measured. |
| `VICTORY_SEND_BAR` | 1 = on | off (not set) | *Advanced.* Work sent to the card is written straight into the card's memory over the bus. Saves card time but costs the submitting thread more; it cost 7-8% on a 16 GB PC. | Slower in most tests (more CPU). |
| `VICTORY_SEND_BESIDE` | 1 = on | off (not set) | *Advanced.* Large pieces of a submission are copied on helper threads while the main thread records the list that sends them. | Not measured. |
| `VICTORY_SEND_CHANGED` | 1 = on | off (not set) | *Advanced.* Only the exact words the game changed are sent to the card's copy of a buffer, instead of whole 64 KB pages. Off since a test run lost a room's indirect light and showed exploded geometry with it. | Less data sent; broke the picture in a test. |
| `VICTORY_SEND_KEEP_SECONDS` | a number of seconds (0 to 600) | 10 | *Advanced.* How long the program remembers how much send memory was in use, so that under memory pressure it keeps enough for the busiest recent frames. 0 trims it down further. | Higher keeps more memory; lower may cause reallocations. |
| `VICTORY_SEND_OWN` | 0 = off | on (not set) | *Advanced.* Each submission's data for the card is taken as it was when the submission was prepared, so a later frame's data cannot leak into it. 0 goes back to the older way. | Not measured; 0 can show wrong values. |
| `VICTORY_SEND_WB` | 1 = on | off (not set) | *Advanced.* Send buffers use CPU-cached memory instead of write-combined upload memory. Off because big cached buffers can push other data out of the CPU cache. | Not measured. |
| `VICTORY_SMALL_COPY` | a number of bytes (0 = all by one method) | 1024 bytes | *Advanced.* Copies smaller than this use a method that is faster for small pieces. | Faster (less CPU). |
| `VICTORY_SNAPSHOT_POOL` | a number of buffers | 1024 | *Advanced.* How many snapshot buffers are kept for reuse. With only 8 kept, getting fresh memory took 11% of the submitting thread. | Higher: less CPU, a little more RAM. |
| `VICTORY_SNAP_BESIDE` | 1 = on | off (not set) | *Advanced.* A submission's snapshots are taken on helper threads while the main thread updates the card's copies. | Not measured. |
| `VICTORY_STORE_BESIDE` | 1 = on | off (not set) | *Advanced.* When the game writes into memory the program watches, the write is done for it and the game goes on, instead of reopening the whole block. Fewer protection changes, which cost about 5 microseconds each. | Less CPU; not measured in play. |
| `VICTORY_TAKE_PARTS` | 0 = off | on (not set) | *Advanced.* Of a memory page already taken before, only the parts written since are copied, where known. 0 copies the whole page. | Less CPU. |
| `VICTORY_UAV_POOL` | 0 = off | on (not set) | *Advanced.* Command lists share scratch buffers on the card through a pool instead of making new ones. | Less CPU; 0 is for comparisons. |
| `VICTORY_UNDER_THREADS` | a number of threads (1 to 16) | 6 | *Advanced.* How many threads merge the game's newer bytes under what the card wrote. | Not measured. |
| `VICTORY_UNDER_WIDE` | 0 = off | on (not set) | *Advanced.* Pages compared when merging what shaders and the game both wrote are checked on several threads instead of only the thread that sends work. | On is faster (less time on the sending thread). |
| `VICTORY_UNDER_WORDS` | 0 = off | on (not set) | *Advanced.* The game's bytes that go in under the card's writes are sent as whole words, not byte runs. By bytes, a submission could stand 4 to 14 ms of a frame waiting. | Faster. |
| `VICTORY_UNIFIED_ALIAS` | 0 = off | on (not set) | *Advanced.* With VICTORY_UNIFIED_BACK: small buffer pieces that another copy also holds are still copied back to the game's memory. They carry what faces are skinned with. | None worth noting; 0 can break faces. |
| `VICTORY_UNIFIED_ALIAS_MAX` | a number of bytes | 1048576 (1 MB) | *Advanced.* With VICTORY_UNIFIED_ALIAS: copies smaller than this are checked for other holders. | Not measured. |
| `VICTORY_UNIFIED_BACK` | all, or a comma list of: unknown, gpu-ro, wc, coherent, noncoherent, cpu-only | all (not set) | *Advanced.* Which kinds of game memory get what shaders wrote copied back for the game's CPU. Leaving kinds out saved about 1 fps, but together with other copy-back switches it pulled faces and hair to a point on every card; off for that in victory.exe. Ignored with hardware ray tracing. | About 1 fps faster in one release; broke faces. |
| `VICTORY_UNWATCHED_FRAMES` | a number of frames | 1 (every frame) | *Advanced.* How often game memory that cannot be watched for writes is copied whole. Every 120 frames once made streamed geometry draw garbage and the card stop answering. | Higher saves about 30 ms a frame of CPU but breaks the picture and can crash. |
| `VICTORY_UPLOAD_LOW` | 0 = off | on (not set) | *Advanced.* Upload memory the game's shaders read by address is placed at low addresses the console's 40-bit shaders can reach. 0 takes it from the normal heap, where shaders read zeros. | None worth noting; 0 breaks ray tracing. |
| `VICTORY_UPLOAD_POOL_MB` | a number of MB (0 = no pool) | 1024 MB, or 128 MB with under 24 GB of RAM | *Advanced.* How much upload memory is kept for reuse by copies. Without a pool every copy made its own buffer and waited for it (9.3 s of waits in 5 minutes). | Faster; higher uses more memory. |
| `VICTORY_UPLOAD_QUEUE` | 0 = off, 1 = all, or a number of MB | off (not set) | *Advanced.* Buffer uploads go through the card's copy queue. 1 sends every upload; a larger number only uploads of at least that many MB. | Not measured. |
| `VICTORY_VIEW_GUARD` | 0 = off | on (not set) | *Advanced.* All views of a watched memory page are watched together, so writes through another view are seen. | Not measured. |
| `VICTORY_WC_BAR` | 1, 2 | off (not set) | *Advanced.* A game buffer in write-combined memory gets one copy in card memory the CPU can write over the bus (resizable BAR), instead of two. 1 follows the copy-back size rule; 2 the original rule. Takes the same risks as SKIP BIG COPY-BACKS. | Less RAM; not measured. |
| `VICTORY_WC_NO_BACK` | 1 = on | 1 (on) in victory.exe, off otherwise | *Advanced.* What shaders write into big buffers stays on the card instead of being copied back to the PC every frame. Ignored with hardware ray tracing. Also in F1: MEMORY > SKIP BIG COPY-BACKS. | Faster. Turn it off only to test whether part of the picture is missing. |
| `VICTORY_WC_NO_BACK_MIN_BYTES` | a number of bytes | not set (VICTORY_WC_NO_BACK_MIN_KB decides) | *Advanced.* Like VICTORY_WC_NO_BACK_MIN_KB in bytes, and takes its place. Set to 1024 together with other copy-back switches it pulled faces and hair to a point on every card. | Lower: faster, more risk of a broken picture. |
| `VICTORY_WC_NO_BACK_MIN_KB` | a number of KB (0 = all) | 1024 KB in victory.exe, 0 otherwise | *Advanced.* With SKIP BIG COPY-BACKS: only buffers at least this big keep their shader writes on the card. With every buffer left, cutscenes went near black (small results like exposure came back stale). | Lower: faster, more risk of a broken picture. |
| `VICTORY_WC_NO_BACK_PC` | 1 = on | off (not set) | *Advanced.* SKIP BIG COPY-BACKS' size rule also takes copies kept in PC memory. Part of the set that pulled faces and hair to a point. | Faster; broke faces. |
| `VICTORY_WC_PIECES` | 1, 2 | off (not set) | *Advanced.* With VICTORY_UNIFIED_BACK: the copy-back size rule also takes the write-combined parts of mixed buffers (2: of any buffer). Part of the set that pulled faces and hair to a point. | Faster; broke faces. |
| `VICTORY_WIDE_BACK` | 0 = off | 1 (on) in victory.exe, on otherwise | *Advanced.* Snapshots and compares of what shaders may write run on several threads instead of one. On one thread they took 86 ms a frame in a test. | Faster (less CPU time per frame). |
| `VICTORY_WIDE_CHUNK` | a number (1 to 256) | 1 | *Advanced.* How many buffer refreshes go to a helper thread at a time. | Not measured. |
| `VICTORY_WIDE_FILLS` | 0 = off | on (with 4 or more logical processors) | *Advanced.* A submission's small upload fills (7,000 to 12,000 a frame) are done on several threads. | Faster (about 5 ms a frame less on the main thread). |
| `VICTORY_WIDE_MERGE` | 1 = on | off (not set) | *Advanced.* What shaders wrote is merged into the game's memory on several threads. Not used with the relay, which victory.exe runs. | Not measured. |
| `VICTORY_WIDE_REFRESH` | 0, 1 | on with 4 or more logical processors | *Advanced.* Buffer copies of a submission are brought up to date on several threads instead of one (45-50 ms a frame on one). | Faster (less CPU time per frame). |
| `VICTORY_WIDE_SPIN` | a number of microseconds | 0 (off) | *Advanced.* Helper threads stay awake this long after each job instead of sleeping, on cores the game's threads want. | Can cut wake-up delays; uses more CPU. |
| `VICTORY_WIDE_THREADS` | a number of threads (1 to 32) | three eighths of the logical processors, 2 to 8 | *Advanced.* How many helper threads are kept for copying and comparing buffers. | More can help loading scenes; they compete with the game's own threads. |
| `VICTORY_WINDOWS_OWN` | 1 = on | off (not set) | *Advanced.* Memory windows get a second copy so work in flight reads the bytes it was prepared with. | Uses much more RAM (3.3 GB in one capture). |
| `VICTORY_WINDOW_GROW` | 1 = on | off (not set) | *Advanced.* A memory window covers only what was asked for and grows when more is. A changed window's copies may lag a frame behind each other meanwhile. | Less RAM; not measured. |
| `VICTORY_WINDOW_KB` | a number of KB (a power of two, 64 to 4096) | 4096 KB | *Advanced.* The grid memory windows are cut on. Smaller windows end nearer to what is read, but the same memory may then lie in several windows. | Can use less RAM; not measured. |
| `VICTORY_WINDOW_REACH_KB` | a number of KB (multiple of 64, up to 4096; 0 = none) | 2048 KB | *Advanced.* How far past its 4 MB cell a window may reach for reads without a set length. Too short, vehicle bodies drew triangles to their origin without normals or texture coordinates. | Higher uses a little more RAM. |
| `VICTORY_WINDOW_TAILS` | 1 = on | off (not set) | *Advanced.* A window for reads without a set length starts at the read instead of at the cell's start. Only pays together with VICTORY_WINDOW_KB below 4096. | Less RAM; not measured. |
| `VICTORY_WINDOW_TAKE` | 1 = on | off (not set) | *Advanced.* A draw uses a longer window of its cell that is already there instead of making the cell's own. | Not measured. |
| `VICTORY_WRITE_SKIP` | 0 = off | on (not set) | *Advanced.* Buffers a shader can only read are not snapshotted and compared after it ran. 0 does that for every such buffer (3.97 GB a frame in one test). | Faster (much less CPU). |

</details>

<details><summary><b>Window, display and frame pacing</b> (27 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_ADVISOR` | 0, 1 | 0 (off) | A line at the top of the screen says what holds the frame rate back (the card, the CPU, or shaders still being built) and what may help. F2 turns it on or off while playing. It is also shown for one minute on the first start of a new build. Also in F1: DISPLAY AND INFO > WHAT LIMITS FPS (F2). | Negligible. |
| `VICTORY_ADVISOR_FIRST` | 0 = never | on (not set) | On the first start of each new build, the WHAT LIMITS FPS line is shown for one minute to explain what the game is doing. 0 stops that. | None. |
| `VICTORY_DARK_TITLE` | auto, 1 = always dark, 0 = leave alone | auto (follows the Windows app theme) | The colour of the game window's title bar. By default it follows the Windows light or dark app theme; 1 always makes it dark, 0 leaves it as Windows draws it. | None. |
| `VICTORY_FPS_LINE` | 0, 1 | 1 (on) | The line at the top of the screen with the frame rate and how long each frame takes. Changes at once. Also in F1: DISPLAY AND INFO > FPS AT THE TOP. | Negligible. |
| `VICTORY_FRAME_INTERVAL_MS` | ms, 0 to 1000; 0 = no wait | not set (victory.exe paces by FRAME RATE CAP) | The time between frames, in place of the game's own: 16.667 for 60 fps, 0 for no wait. Overrides the F1 FRAME RATE CAP; use it for a cap the menu does not offer. | Lower allows more fps; a cap never raises fps. |
| `VICTORY_FULLSCREEN` | 0 or unset = window, 1 = on, stretch | off (not set) | 1 fills the screen with a borderless window, keeping the picture's shape (black bars where the screen's shape differs). stretch fills the whole screen. Off is a normal window you can move and resize. Also in F1: DISPLAY AND INFO > FULLSCREEN (NO BORDER). | No real difference. |
| `VICTORY_FULLSCREEN_BARS` | 0 = off | on (not set) | In fullscreen, a black window fills the bars beside or above a picture that does not match the screen's shape. 0 shows the desktop there instead. | None. |
| `VICTORY_FULLSCREEN_RES` | WIDTHxHEIGHT, e.g. 2560x1440 | the screen's size | The screen size fullscreen fits the picture into, if Windows reports the wrong one. | None. |
| `VICTORY_ICON` | game, 0, or a .ico or .png file path | game (the game's own logo) | The window and taskbar icon: the game's logo from your installation, 0 for the plain Windows icon, or a picture file of your own. | None. |
| `VICTORY_KEEP_AWAKE` | 0 = off | on (not set) | Keeps the screen on while the game runs. Controller input does not count as activity for Windows, so the display could otherwise turn off mid-game. 0 leaves it to your power plan. | None. |
| `VICTORY_MENU_FPS` | 1000 (no cap), 120, 60, 30, or any number 1 to 1000 | 1000 (no cap) | The frame rate cap saved by the F1 menu: the most frames per second shown. 30 is what the console runs at. Also in F1: PICTURE > FRAME RATE CAP. | A cap never raises fps; one the PC always reaches keeps pacing even and the card cooler and quieter. |
| `VICTORY_PACE` | a number of display refreshes (0 to 64), or auto | 0 (off: each frame shown as soon as it is ready) | Shows every frame for exactly this many refreshes of your display, for even pacing on screens without G-SYNC or FreeSync (at 240 Hz, 8 is 30 fps). auto starts near 30 fps and adjusts to what the PC keeps up with. The game is held to that rate. | Caps the frame rate; smoother pacing (94% of frames exactly on time at 8 in one test). |
| `VICTORY_PANEL` | 0, 1 | 0 (off) | The panel of numbers in the top corner: frame times, card and memory use, what was skipped or waited for. F3 shows or hides it while playing. Also in F1: STATS PANEL > STATS PANEL (F3). | Negligible. |
| `VICTORY_TEARING` | 0 = off | on (not set, where Windows allows it) | Frames are shown as soon as they are ready instead of at the screen's next refresh. On a G-SYNC or FreeSync screen nothing tears; on others a frame may tear. 0 waits for the refresh. | On is faster: about 2 fps more for a window in front; 0 rounds frame times up to whole refreshes. |
| `VICTORY_UI_PCT` | a percent (50 or more) | by window height (117% at 1080p, 95 to 275%) | The size of the F1 menu and the F3 stats panel, in percent. | None. |
| `VICTORY_WINDOW_MAX` | WIDTHxHEIGHT, e.g. 1920x1080 | the screen's work area | The largest size of the game window. The window is shrunk to fit, keeping its shape; the game still draws at its own resolution. | None. |
| `VICTORY_COMPOSER_ASIDE` | 1 = on | off (not set) | *Advanced.* The pass that lays the game's two display layers over each other is built on a thread of its own, so showing a frame never waits for the driver; until it is ready only the first layer is shown. | Not measured. |
| `VICTORY_DISPLAY_MODE` | WxH (640x360 to 7680x4320) | 3840x2160 | *Advanced.* The display size the console reports to the game, as a TV it is plugged into would. Not the window size. | Not measured. |
| `VICTORY_DISPLAY_REFRESH` | 61 to 240 (Hz) | 60 Hz only (not set) | *Advanced.* Adds this refresh rate to the display modes the game is offered. The game looks for a 120 Hz mode to allow 120 Hz frame timing. | Not measured. |
| `VICTORY_DPI_AWARE` | 0 = off | on (not set) | *Advanced.* Lets the game see the screen's real pixels on high-DPI, 4K and ultrawide displays, instead of sizes scaled by Windows. Set 0 only if the window is sized or placed wrongly. | None. |
| `VICTORY_FOLD_FORCE_MS` | a number of ms; 0 = off | off (not set) | *Advanced.* A frame stuck this long behind work that is not ready (a driver building shaders for 20-49 s with an empty cache) is shown without it, so the game's 30-second watchdog does not end the game. That frame lacks the skipped draws. | Not measured. |
| `VICTORY_FRAME_INTERVAL_DRAWS` | a number of draws (e.g. 500) | off (not set) | *Advanced.* With a frame interval set (VICTORY_FRAME_INTERVAL_MS or the FRAME RATE CAP), it applies only to frames of that many draws or more; other frames (intro animation, videos) keep the game's 30 fps pacing. 500 stopped repeated frames in the opening animation and videos. | Not measured. |
| `VICTORY_FRAME_INTERVAL_US` | microseconds, 1000 to 1000000 | 1000 (no cap) in victory.exe; otherwise the game's own 33333 (30 fps) | *Advanced.* The time between frames, which caps the frame rate (16667 = 60 fps, 1000 = no cap); the game is told the matching rate. victory.exe sets it from the F1 FRAME RATE CAP row. Also in F1: PICTURE > FRAME RATE CAP. | A cap never raises fps; one the PC always reaches keeps pacing even and the card cooler. |
| `VICTORY_PRESENT_ASIDE` | 0, 1 (1 = on) | off (not set) | *Advanced.* Hands the call that shows each frame to a thread of its own. The NVIDIA driver holds that call until the card finishes the frame. | No gain measured: the driver keeps its lock while it waits. |
| `VICTORY_PRESENT_QUEUE` | 0, 1 (1 = on) | off (not set) | *Advanced.* The window's frames are shown from a GPU queue of their own: each frame is drawn into a stand-in, then copied and shown by a separate thread, so the drawing thread does not wait for the driver's present. Also turns on VICTORY_PRESENT_ASIDE. | Not measured. |
| `VICTORY_SUBMIT_FRAMES` | a number (0, 1, ...) | 1 | *Advanced.* How many frames may still be queued when the game presents one. 1: the previous frame is sent, this one may not be yet; 0: both are. | Not measured. |
| `VICTORY_TITLE_FPS` | a number 0 to 1000, or off | not set: the rate that matches the frame rate cap | *Advanced.* The frame rate the game itself is told, instead of the one matching the frame rate cap. 0 is the game's own 'no limit'; off leaves the game's rate as it is and changes only the frame clock. | Not measured. |

</details>

<details><summary><b>Input and controls</b> (26 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_CONTROLS` | keyboard, gamepad, dualsense, empty = auto | auto (not set) | Which input the game reads. Auto shows controller prompts (keyboard ones when mouse and keyboard is on); keyboard makes the game always see keyboard and mouse with keyboard prompts; gamepad and dualsense are controllers only, dualsense reading a PS5 controller directly. Also in F1: CONTROLS > CONTROLS. | None. |
| `VICTORY_DUALSENSE` | 0 = off, 1 = always, unset = auto | auto (not set) | Reading PlayStation controllers (DualSense and DualShock 4) directly. Auto reads them only while no Xbox-style controller is connected; 1 reads them alongside; 0 never. | None. |
| `VICTORY_GENERIC_PADS` | 0 = off | on (not set) | Reads generic USB and Bluetooth controllers that are neither Xbox nor PlayStation pads (no-name "USB Gamepad" pads, Logitech in DirectInput mode, Switch Pro Controller). 0 ignores them. | None. |
| `VICTORY_HID_PADS` | 0 = off | on (not set) | Reads a Stadia controller (USB or Bluetooth), which Windows does not show as an Xbox pad. 0 does not look for one. | None. |
| `VICTORY_IME_ENGLISH` | 0, 1 (1 = on) | off (not set) | Uses an English keyboard layout in the game window, so another language's input method does not take the keys. Also in F1: CONTROLS > ENGLISH KEYBOARD. | None. |
| `VICTORY_MAP_DRAG_INVERT` | 1 = on | off (not set) | Reverses the direction the map moves when you drag it with the mouse. | None. |
| `VICTORY_MAP_DRAG_SENS` | a number from 0.05 to 50 | 2.5 | How fast the map moves when you drag it with the mouse (with MOUSE AND KEYBOARD on). | None. |
| `VICTORY_MENU_MOUSE` | 0 = off | on (not set) | With MOUSE AND KEYBOARD on, the mouse works in the game's own menus and map (pointing, clicking, dragging the map). 0 turns that off. | None. |
| `VICTORY_MENU_PAD` | 1, menu | off (not set) | Controller access to the F1 menu. 1: pressing both sticks (L3+R3) opens it, and the D-pad and A/B work in it. menu: the controller works only inside the menu once it is open. Kept across restarts. | None. |
| `VICTORY_MNK` | 1 = on | off (not set) | Play with keyboard and mouse, with keyboard prompts in the game. The keys are set in KEY BINDINGS and saved in bindings.ini. Also in F1: CONTROLS > MOUSE AND KEYBOARD. | None. |
| `VICTORY_MNK_BINDINGS` | a file path | %LOCALAPPDATA%\victory\bindings.ini (written with the default keys the first time mouse and keyboard is on) | The file with the mouse and keyboard bindings and sensitivity. Name another file to keep several sets of keys. F1's KEY BINDINGS edits this file. Also in F1: CONTROLS > KEY BINDINGS. | None. |
| `VICTORY_MOUSE_CAPTURE` | 1 = on | off (not set) | Keeps the mouse inside the game window and hides the pointer while you play. Also in F1: CONTROLS > MOUSE CAPTURE. | None. |
| `VICTORY_MOUSE_INVERT_Y` | 1 = on | off (not set) | Inverts up and down for mouse look. | None. |
| `VICTORY_MOUSE_SENS` | a number | 0.0015 with MOUSE AND KEYBOARD, 0.06 otherwise | Mouse look speed. With MOUSE AND KEYBOARD on: camera turn per mouse count (0.00005 to 0.05; the [ and ] keys change it while playing). With only mouse capture: right-stick push per pixel moved. | None. |
| `VICTORY_PAD_BUTTONS` | 12 button numbers, comma-separated (A, B, X, Y, LB, RB, LT, RT, View, Menu, LS, RS; 0 for none), plus 4 for a D-pad sent as buttons | not set: the layout for the pad's maker | The button layout of a generic USB pad (a no-name controller). `victory pads` shows which numbers your pad sends. Use it if buttons are mixed up on such a pad. | None. |
| `VICTORY_VEHICLE_AUTO_CENTER` | 1 = on | off (not set) | 1 swings the camera back behind a vehicle you drive. Off leaves the camera where you turned it. F8 switches it while playing. Also in F1: CONTROLS > VEHICLE AUTO-CENTER. | None. |
| `VICTORY_WHEEL_SCROLL_INVERT` | 1 = on | off (not set) | Reverses the mouse wheel in the game's menus, the map's zoom and the selection wheels. | None. |
| `VICTORY_WHEEL_SENS` | a number from 0.0005 to 0.1 | 0.008 | How fast the mouse moves the selection in the game's selection wheels (e.g. the weapon wheel), with MOUSE AND KEYBOARD on. | None. |
| `VICTORY_GAMEPAD_SHIM` | 1 = on | off (not set) | *Advanced.* Reads Xbox-style controllers through Microsoft's installed GameInput instead of the usual Windows XInput. Try it if a controller is not seen. | None. |
| `VICTORY_MOUSE_FLOOR` | a number from 0 to 0.95 | 0.25 | *Advanced.* When the mouse stands in for the right stick (mouse capture on, MOUSE AND KEYBOARD off): the least stick push once the mouse moves, so small moves get past the game's dead zone. | None. |
| `VICTORY_MOUSE_STICK` | 0 = off | on (not set) | *Advanced.* With mouse capture on and MOUSE AND KEYBOARD off, the mouse moves the stand-in controller's right stick and its buttons pull the triggers. 0 turns that off. | None. |
| `VICTORY_MOUSE_WARP` | 1 = on | off (not set) | *Advanced.* With mouse capture (and MOUSE AND KEYBOARD off), puts the pointer back in the middle of the window after each move, so turning does not stop at the window's edge. | None. |
| `VICTORY_NATIVE_MOUSE` | 0 = off | on (with MOUSE AND KEYBOARD) | *Advanced.* With MOUSE AND KEYBOARD on, the mouse turns the camera directly (1:1 aiming) instead of through a stand-in stick. 0 turns that off. | None. |
| `VICTORY_ONE_PAD` | 0 = off | on (not set) | *Advanced.* The game sees one controller that is always there, fed by the keyboard and every real controller. This stops the controller-disconnected screen when a pad is switched on, and a pad listed twice counting as two players. 0 shows each pad separately. | None. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_MENU_KEY_BINDINGS` | none (not a setting) | not set | The internal name of the KEY BINDINGS button in the F1 menu. It stores nothing; the keys are saved in bindings.ini. |
| `VICTORY_PROMPTS` | none | no effect | No longer used: button prompts now follow CONTROLS and MOUSE AND KEYBOARD only. The name is still kept from the environment at a start. |

</details>

<details><summary><b>Audio</b> (4 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_DSP_GAIN` | a number | 2 | Loudness of the reverb and of speakers in the world (TVs, phone calls) that the console's audio chip makes. Raise it if TVs and calls sound too quiet next to the rest, lower it if too loud. | None. |
| `VICTORY_DSP_CONVOLVE` | 0 = off | on (not set) | *Advanced.* Computes the console audio chip's reverb and the sound of speakers in the world (TVs, phone calls). With 0 these are silent. Change only to test an audio problem. | Off saves a little CPU; not measured. |
| `VICTORY_XMA_PRIORITY` | -2 to 2 | 1 (above normal) | *Advanced.* Priority of the audio decoding thread. Above normal keeps sound from lagging and stuttering on 8-core CPUs; 0 puts it at normal on CPUs with many cores. | Lower can make audio stutter on CPUs with few cores. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_AUDIO_CAPTURE` | a .wav file path | off (not set) | Records the game's own sound (48 kHz stereo) into that WAV file, nothing else from the PC. Only in builds with diagnostics. |

</details>

<details><summary><b>Game and console behaviour</b> (26 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_MENU_CONSOLE` | series-x, series-s | series-x | Which Xbox the game believes it runs on, as saved by the F1 menu. Series X has more detail, longer view distance and larger textures; Series S is the cut-down version. Also in F1: PICTURE > CONSOLE. | Series S is much lighter on GPU, CPU, RAM and VRAM; use it on 8 GB cards or slower PCs. |
| `VICTORY_SKIP_BINK` | 1 = movies that play once, all = every movie | off (not set) | Skips the game's videos. 1 skips logos and intros; all also skips looping videos such as menu backgrounds, which then stay dark. | None. |
| `VICTORY_ALLOW_MODDED` | 1 = on | off (not set) | *Advanced.* Lets the 1440p picture and the DLSS/FSR upscaling patches be applied to a game executable that is not the known retail build (for example a modded copy). Without it, such a copy is refused with a message instead of being patched. | None. |
| `VICTORY_CACHE_CORES` | 1 = on | off (not set) | *Advanced.* On processors with two parts, one with a larger cache (such as AMD X3D chips), keeps the whole game on the larger-cache part. Off: on a 9950X3D it lost about a third of the frame rate in cutscenes; only a boat scene gained about 9%. | Slower in most scenes in that test. |
| `VICTORY_CLZERO_ASK` | 1 = on | off (not set) | *Advanced.* When emulating console-only CPU instructions, ask Windows about the memory every time instead of remembering its answers. Remembering saved many seconds of CPU per frame. | 1 is much slower. |
| `VICTORY_EFFICIENCY_MODE` | 1 = allow | off (not set) | *Advanced.* By default Windows may not slow the game down (lower clock, slow cores) while its window is in the background, e.g. while you stream or use another window. 1 lets Windows decide. | 1 can make the game slower in the background. |
| `VICTORY_FAST_CORES` | 0, 1, 2, 3 | 1 | *Advanced.* Which of this program's threads ask Windows for the fastest CPU cores: 0 none; 1 the threads a frame waits for; 2 also the threads they share work with; 3 also background workers. | Not measured. |
| `VICTORY_LATE_WAITS` | 0, 1 (1 = on) | off (not set) | *Advanced.* 1 brings back the old behaviour where the game's wait for an event that already happened slept on to the next timer tick. | Off is faster: sleeping cost about 17 ms of a 730 ms frame. |
| `VICTORY_PATCH_CLZERO` | 0 = off | on (not set) | *Advanced.* Replaces the game's memory-clearing loops that use a console-only CPU instruction (clzero) with plain code the first time they run, instead of emulating them every time (25,000 times a second in a test). | On is faster (less CPU). |
| `VICTORY_PATCH_SSE4A` | 1 = on | off (not set) | *Advanced.* Replaces two AMD-only CPU instructions in the game's code with plain ones the first time they run, instead of emulating them every time. Off because on Intel CPUs it can rarely end the run. | Faster (less CPU), but can crash on Intel. |
| `VICTORY_PATCH_WAITS` | 0 = off | on (not set) | *Advanced.* Replaces the game's AMD-only wait instructions with a plain pause the first time they run, instead of emulating them every time. | On is faster (less CPU). |
| `VICTORY_PROCESS_PRIORITY` | normal or 0 | above normal (not set) | *Advanced.* The game runs above normal priority so busy programs (a build, a virus scan) do not starve its loading thread. normal keeps the priority it was started with. | Normal can slow loading when other programs are busy (40-60 s instead of 28-33 s in a test). |
| `VICTORY_QUEUE_WAIT` | 0, 1 (0 = off) | 1 (on) | *Advanced.* The game's GPU queues wait for the signals the game tells them to, as on the console. 0 runs every submission as soon as it is made, as before. | None measured. |
| `VICTORY_READ_BACK` | 0, 1 (0 = off) | 1 (on) | *Advanced.* Copies the small images the game reads back from the card every frame (such as exposure readings) into the game's buffers. 0 leaves them unmade, so the game reads a buffer nobody wrote. | None measured. |
| `VICTORY_REMAP_SYNC` | 1 = on | off (not set) | *Advanced.* Before each of the game's page-mapping operations, everything already queued for the card is sent first and the game waits until it is. Another fork used it against device losses (crashes) when entering the open world; the code says it is the first thing to try if the device is lost at the world's entry. | Slower: in that fork the game's streaming threads waited up to 41 ms a frame with it. |
| `VICTORY_SKIP_CPU_CHECK` | 1 = skip | off (checked) | *Advanced.* Xbox Series games need a CPU with AVX2; without it the start stops with a message. 1 skips that check, for example under a CPU emulator. | None. |
| `VICTORY_STARTUP_PRIORITIES` | a number of seconds | off (not set) | *Advanced.* Raises the game's lowest-priority threads only for the first seconds of the run, while it loads, and keeps every game thread at normal priority at most for the whole run. | Not measured. |
| `VICTORY_STREAM_PRIORITY` | 0 = off | on (not set) | *Advanced.* The game's streaming thread, which it runs below normal priority, is lifted above normal while it maps and sends loads, so models stream in on time. | On helps streaming; 0 can make models arrive late. |
| `VICTORY_THREAD_DIMENSIONS` | 0 = off | on (not set) | *Advanced.* Compute work the game sizes in threads is run as threads, as on the console. 0 takes the counts as groups, which ran some passes up to 64 times too often and broke ray-tracing structures. | None worth noting; 0 is slower and wrong. |
| `VICTORY_TITLE_AFFINITY` | fast, free, keep | fast | *Advanced.* Where the game's threads run. fast puts the cores the game asks for on your fastest cores first (matters on CPUs with fast and slow cores); free lets Windows choose; keep uses the numbers the game asks for as they are. | fast helps on hybrid CPUs; no change where all cores are alike. |
| `VICTORY_TITLE_PATCHES` | 0 = none | on (applied) | *Advanced.* On the known build, without DLSS or frame generation, the game is patched to keep its own upscaler on Series S instead of FSR 4 (faster). 0 leaves those patches out. | On is faster on Series S without DLSS (about 31 against 28.5 fps in one measurement). |
| `VICTORY_TITLE_PRIORITIES` | 0 = as the game sets them | raised (not set) | *Advanced.* The game's idle and lowest-priority threads (its streaming thread among them) are raised to below normal, so other programs and our own workers do not starve loading. 0 keeps the game's own priorities. | 0 can make loading late (1.1 s on average in a test). |
| `VICTORY_TITLE_SLOW_SPREAD` | 1 = on | off (not set) | *Advanced.* On CPUs with fast and slow cores: game worker groups that land on slow cores may run on any slow core instead of a fixed few. | Faster in a test on a Core Ultra 7 265KF (frame time about 5% lower). |
| `VICTORY_TITLE_WATCHDOG` | 1 = leave the game's watchdog alone | off: the watchdog is quieted | *Advanced.* The game ends itself, looking like a crash, when its frames stop for 30 seconds; victory.exe tells that watchdog to quit, so a long stall on a slow PC (shader builds, streaming) is not a crash. 1 leaves the game's watchdog as it is. | None. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_SKIP_TO_IIS` | 1, or all | off (not set) | Turns on the game's own -skipToIIS start switch: the scenes marked for it (the opening scenes) play at 100 times speed, so they run through in a moment; all speeds up every scene. For tests. |
| `VICTORY_WARMUP_MARK` | a file path | not set | Internal: the file written when the warm-up restart is done. Nothing in victory.exe sets it now; without it the restart happens without a mark. |

</details>

<details><summary><b>Files, folders and saves</b> (28 settings)</summary>

| Setting | Values | Default | What it does | Performance |
| --- | --- | --- | --- | --- |
| `VICTORY_CACHE_DIR` | a folder path | %LOCALAPPDATA%\victory\cache (or the cache folder under VICTORY_HOME) | Where translated shaders, pipelines and the patched game images are kept. Move it to another drive if C: is full (VICTORY_HOME moves everything at once). With a folder named here, shaders of an older version are not deleted and the first-start preload runs only when its pipelines are missing. | None. |
| `VICTORY_DATA_DIR` | a folder path | %LOCALAPPDATA%\victory\data (or VICTORY_HOME\data) | Where your game saves are kept. Set it to keep saves on another drive. Set it as a Windows environment variable. | None. |
| `VICTORY_FIDELITYFX_DIR` | a folder path | found automatically: %LOCALAPPDATA%\victory\amd-fidelityfx (where victory get-fsr puts them), or a fidelityfx folder beside victory.exe | The folder with AMD's FidelityFX files used for FSR 3 (and experimental FSR 4) frame generation. Only needed if you keep those files somewhere else; without them victory.exe offers once to download them (about 30 MB). | None. |
| `VICTORY_GAME_DIR` | a folder path | not set | The folder of your own copy of the game, for Play-VIctory.cmd and the developer tools (which otherwise read it from victory.toml). | None. |
| `VICTORY_HOME` | a folder path | %LOCALAPPDATA%\victory | The folder for everything of ours: settings, logs, shader caches, saves and downloads. Useful when C: is full (e.g. setx VICTORY_HOME D:\victory). Set it as a Windows environment variable, not in the settings file, which lives in this folder. | None. |
| `VICTORY_SHADER_CACHE_DAYS` | a number of days | off (not set: nothing removed) | Removes translated shaders not used for that many days from the shader cache. A cache kept across many versions reached 2.7 GB. | Saves disk space; removed shaders are built again if needed. |
| `VICTORY_STREAMLINE_DIR` | a folder path | found automatically: %LOCALAPPDATA%\victory\nvidia-sdk\Streamline\bin\x64 (where victory get-dlss puts them), or beside victory.exe | The folder with NVIDIA's Streamline, DLSS and frame generation files. Only needed if you keep them somewhere else. | None. |
| `VICTORY_ARCHIVE_CHECK` | 0 = skip the check | on (checked) | *Advanced.* Before the known game build starts, its .rpf archives are checked: each must be beside the executable and start as a valid archive. A missing or damaged one (for example from a resumed download) stops the start with a message naming it; 0 skips this check. | None. |
| `VICTORY_CONFIG` | a file path | victory.toml | *Advanced.* Which config file (victory.toml) names the game, cache and save folders, for the developer tools and runs that do not set them otherwise. | None. |
| `VICTORY_DSTORAGE_BUFFERS` | 0 = off | on (not set) | *Advanced.* Each loading worker keeps a few of its read buffers for the next read instead of getting fresh memory every time. Loading data is the same either way. | On is faster loading (less memory work for Windows). |
| `VICTORY_DSTORAGE_HALF` | 1 = on | off (not set) | *Advanced.* A loading queue sends itself off when half full, as PC DirectStorage does. Off by default because the game fills its load lists only after queuing them all, and early sending loaded data into the wrong place. | Not measured; on can break loading. |
| `VICTORY_DSTORAGE_IO` | one, handles, overlapped, direct, windows | handles | *Advanced.* How game files are read while loading: one = one file handle for all workers; handles = one per worker; overlapped = one handle read in parallel; direct = one per worker, skipping the Windows file cache; windows = experimental PC DirectStorage. | Not measured. |
| `VICTORY_DSTORAGE_POLL_WAIT_US` | a number of microseconds (0 to 2000) | 0 (off) | *Advanced.* When the game checks a load that is not finished, wait up to this long for it, so a load finishing just after is seen at once instead of a millisecond later. | Not measured. |
| `VICTORY_DSTORAGE_PRIORITY` | -2 to 2 | -1 (below normal) | *Advanced.* Priority of the loading workers' threads. Below normal lets the threads each frame waits for run first while a scene streams in (they waited 9.5 ms a frame at normal in a crowded cutscene). | -1 helps frame times while streaming; higher can slow frames. |
| `VICTORY_DSTORAGE_RETRIES` | a number | 12 (about 1.5 s) | *Advanced.* How many times a load into game memory that Windows refuses for a moment is tried again before the request fails. | Not measured. |
| `VICTORY_DSTORAGE_STAGING_MB` | a number of MB | 256 MB | *Advanced.* The least room for loads in progress, however little the game asks for (it asks for 32 MB), so large chunks do not hold back the other loading workers. | Higher uses more RAM. |
| `VICTORY_DSTORAGE_STAGING_NEXT` | 1 = on | off (not set) | *Advanced.* When a large load does not fit in the room for loads, let a smaller one start instead of holding every worker back, and free a load's room as soon as its file data is read. | Not measured. |
| `VICTORY_DSTORAGE_WORKERS` | a number | the processors the frame's threads do not use | *Advanced.* How many threads unpack game data while loading. By default as many as the processors not used by the threads each frame waits for. | More can load faster but compete with the game for CPU. |
| `VICTORY_FILE_BUFFERED` | 0 = off | on (not set) | *Advanced.* Game files opened for reading go through the Windows file cache and read-ahead, instead of the unbuffered reads the game asks for (about 80,000 small reads at loading). The data is the same. | On is faster loading. |
| `VICTORY_READ_BOUNCE` | 1 = on | off (not set) | *Advanced.* Large file reads (64 KB or more) go through a buffer of ours and are then copied into game memory. A fix for a PC (Ryzen, Windows 10) where big reads left runs of zeros and the game stopped about 2 s into the start. | A little slower loading; not measured. |
| `VICTORY_SKIP_FILE_CHECK` | 1 = skip | off (checked) | *Advanced.* Before the known build starts, the game files it needs are checked; a missing one stops the start with a message naming it (the game would otherwise stop later without saying why). 1 skips this check. | None. |

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_MENU_ARGS` | launcher options | set by victory.exe at every start | Internal: the options the F1 menu uses to start the game again (SAVE AND RESTART NOW, preload, clear cache). Not meant to be set by hand. |
| `VICTORY_MENU_CWD` | a folder path | set by victory.exe at every start | Internal: the folder the launcher was started in, so a restart from the F1 menu starts from the same place. Not meant to be set by hand. |
| `VICTORY_MENU_EXE` | a file path | set by victory.exe at every start | Internal: the game executable the F1 menu's restart starts again. Not meant to be set by hand. |
| `VICTORY_MENU_FILE` | a file path | set by victory.exe to the settings file | Where the F1 menu saves its settings. victory.exe sets it on every start; players do not set it. |
| `VICTORY_MENU_PLAY` | a file path | set by victory.exe at every start | Internal: the launcher the F1 menu runs to restart the game. Without it the menu restarts its own program, or asks you to start the launcher again yourself. Not meant to be set by hand. |
| `VICTORY_SAVE_DATA` | a folder path (set by the program) | set by the program | Not a setting: the program sets it at start to the folder of the running game's saves, for the save export and import tools. |
| `VICTORY_SAVE_SHARE` | a folder path (set by the program) | set by the program | Not a setting: the program sets it at start to the Saves folder next to the game, where EXPORT SAVE and IMPORT SAVE work. |

</details>

<details><summary><b>Logs and diagnostics</b> (104 settings)</summary>

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_ASYNC_LOG` | 1 = on | off (not set) | Writes a log line each time the game starts, finishes and hands back one of its background (async) system calls, and names calls that stay pending too long. For tracking down hangs. |
| `VICTORY_ASYNC_LOG_MS` | a number of milliseconds | 5000 ms | With VICTORY_ASYNC_LOG=1: how long a background call may stay pending before the log names it. |
| `VICTORY_BARRIER_STATS` | 1 = on | off (not set) | Logs the program's GPU barriers by kind, and how many of the game's waits for earlier shader writes were provably unneeded. |
| `VICTORY_BENCH_CSV` | a file path | not set | Writes every frame's number, time since start, frame time and draw count to a new CSV file at that path, for benchmarks. The file must not exist yet. |
| `VICTORY_BOOK` | 0 = off | on whenever VICTORY_D3D12_DRED or VICTORY_SLOT_CHECK is on | Keeps a record of every card memory allocation, so a device loss (driver reset) report can name what was at the faulting address. 0 keeps none. Decoding is for AMD cards; on others nothing is named. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_BVH_TRACE` | 1 = on | off (not set) | Logs the ray-tracing structure copies whose size never arrived or was stale, and copies that landed on top of others. |
| `VICTORY_CALL_STATS` | 1 = on | off (not set) | Counts the game's drawing calls by kind and how long they take, for the log. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CAPTURE` | a folder path | off (not set) | Saves shown frames as PNG files (frame 1, 2, 4, 8 and so on, at half size) in that folder, to check what reaches the screen. Only in builds with diagnostics; a normal build says nothing is captured. |
| `VICTORY_CAPTURE_AHEAD` | 1 = on | off (not set) | With frame capture (VICTORY_CAPTURE), saved frames are written by a thread once the frame is done, instead of the present waiting for the card at every saved frame. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CAPTURE_FRAMES` | frame numbers, comma-separated | not set | With VICTORY_CAPTURE set to a folder, these frames are saved as pictures and their draws are logged. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CAPTURE_ON_REQUEST` | 1 = on | off (not set) | With VICTORY_CAPTURE, the next frame is saved whenever a file named next-frame.request appears in the capture folder (looked for four times a second). Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CAPTURE_WORLD` | any value = on | off (not set) | With VICTORY_CAPTURE, saves frames counted from the first world frame (the first of 500 draws or more): the 2nd, 6th, 30th and 80th after it. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CAPTURE_WORLD_ALSO` | frame numbers, comma-separated | not set | With VICTORY_CAPTURE_WORLD: more frames to save, counted from the first world frame. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CAPTURE_WORLD_SECONDS` | from,to[,every] | not set | With VICTORY_CAPTURE_WORLD: also saves every 'every'th frame (1 if not given) from 'from' to 'to' seconds after the first world frame, so a cutscene shot is caught at the same time in every run. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CARD_ACCOUNTING` | 1 = on | off (not set) | When the card first runs out of room for textures, and every 5 seconds after, logs which waiting texture slots have what on the card. |
| `VICTORY_CARD_BREAKDOWN` | any value = on | off (not set) | Adds a breakdown of the card's memory by kind to the once-a-second memory log line. |
| `VICTORY_CARD_METER` | 0 = off | on (not set) | Times each list of work on the card (two timestamps a list) and adds the card's time by kind of work to the frame-rate log line. On in every build. |
| `VICTORY_CARD_METER_PIPELINES` | 1 = on | off (not set) | Also times the card's work shader by shader inside the game's lists. |
| `VICTORY_CARD_SPANS` | 1 = on | off (not set) | Measures, with the card's own timestamps, how long the card works on each submission, for the log. |
| `VICTORY_CENSUS_INLINE` | 1 = on | off (not set) | The texture census for the log is taken in one go while holding the textures' lock, as before, instead of in small pieces on its own thread. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CENSUS_S` | a number of seconds; 0 = never | 60 seconds | How often the texture census for the log is taken. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_CPU_LOG` | 1 = on | off (not set) | Once a second, logs how long each thread spent copying game memory and on the heap pass, by CPU core, and the share on the fast cores. |
| `VICTORY_CRASH_SAVE` | &lt;rva>:&lt;length>,... in hex | off (not set) | On a crash, writes those ranges of the game's memory to crash-&lt;rva>.bin files in the cache folder, for debugging. Only in builds with diagnostics. |
| `VICTORY_D3D12_DEBUG` | 1 = on | off (not set) | Turns on the Direct3D 12 debug layer, whose messages then appear in the log and in GPU error reports. Needs the Windows graphics tools. |
| `VICTORY_D3D12_DRED` | 1, light, faults | off (not set) | Records data for a device loss (driver reset): 1 everything (slow), light which list and command it stopped in, faults only the faulting address (cheap enough to play with). Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_D3D12_GBV` | 1 = on | off (not set) | With the D3D12 debug layer on (VICTORY_D3D12_DEBUG), turns on GPU-based validation: bad descriptor indices become messages naming the command instead of GPU faults. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_DESC_WHY` | 1 = on | off (not set) | Prints why the shader translator treats a resource read the way it does. For translator developers. |
| `VICTORY_DSTORAGE_LOG` | a file path | off (not set) | Writes a timed record of every loading request, status update, opened file and memory-mapping cost to this file. For studying loading and streaming. |
| `VICTORY_DSTORAGE_STUCK_MS` | a number of milliseconds, 0 = off | 0 (off) | Once a second, logs every loading command older than this and the stage it is stuck in. For finding loads that hang. |
| `VICTORY_DSTORAGE_TRACE` | 0, 1, 2 | 0 (off) | Loading trace: 1 logs every batch and every request whose memory changed when it should not have; 2 logs every request. |
| `VICTORY_DUMP_RAW` | 1 = on | off (not set) | With target dumps on, also writes the raw bytes of targets up to 1500 pixels wide. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_DUMP_READS` | 1 = on | off (not set) | With target dumps on, also saves textures the card wrote in an earlier frame that shaders read. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_DUMP_TARGETS` | 1 = on | off (not set) | With VICTORY_CAPTURE and VICTORY_CAPTURE_FRAMES, saves every texture those frames draw into as a PNG. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_DUP_CENSUS` | a number of seconds | off (not set) | Once, that many seconds after the start, logs how much game memory is held in more than one copy. It reads about 4 GB on one thread. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_FACE_WATCH` | 1 = on | off (not set) | Logs a line a frame about the buffers the face programs write, to find cutscene mouths and brows that never move. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_FAULT_BOOK` | a file path | not set | Records the game's write faults on watched memory for 40 frames at set times into files named after this path. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_FAULT_BOOK_AT` | seconds after start, comma-separated | 150,210,270 | With VICTORY_FAULT_BOOK: when to record. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_FETCH_CHECK` | 1 = on | off (not set) | Checks whether pieces fetched back from the card were caught half-written, and counts them in the frame-rate log line. |
| `VICTORY_FILL_WAIT_CHECK` | 1 = on | off (not set) | Logs whether the waits before fills of constants changed the bytes filled, to find waits that are not needed. |
| `VICTORY_FOLD_DUMP` | a folder path | off (not set) | With VICTORY_WAVE_WHY: saves the rewritten shader code as text to this folder. For translator developers. |
| `VICTORY_FRAME_SAMPLES` | 1 = on | off (not set) | Logs the time between presents, every frame, with the frame-rate line. |
| `VICTORY_FSR_FRAMEGEN_DEBUG` | 1 = on | off (not set) | Draws FSR 3 frame generation's tear and pacing lines over the picture. |
| `VICTORY_GAMEPAD_LOG` | 1 = on | off (not set) | Logs once per controller slot which way the controller was read, to tell a controller that does not work from one that is not seen at all. |
| `VICTORY_GPU_RO_CHECK` | 1 = on | off (not set) | Checks that no shader ever writes the memory ranges assumed read-only, and warns if one does. Turns VICTORY_GPU_RO_SKIP off. |
| `VICTORY_GPU_TIMES` | 1 = on | off (not set) | Times every noted GPU command, summed by shader, for a report every five seconds, without changing how work is sent. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_GPU_TIMING` | 1 = on | off (not set) | Each list of a submission runs and is timed on its own, with slow ones logged command by command. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_HW_RT_WHY` | 1, 2 | off (not set) | Logs why ray-tracing loops in shaders could or could not be moved to the card's RT cores; 2 says more. |
| `VICTORY_IMAGE_HOLD` | name=offset:bytes=value, ... | off (not set) | Holds values in the game's memory still (e.g. the world clock) ten times a second, so test runs compared with each other show the same scene. For testing only. |
| `VICTORY_IMAGE_WATCH` | name=offset:bytes, ... | off (not set) | Logs chosen values from the game's memory once a second, e.g. its own streaming counters, to compare two runs. |
| `VICTORY_INPLACE_PROBE` | 0, 1, 2 | 0 (off) | Tests what this PC's graphics driver allows for using memory in place, and writes a census of which game memory could be used that way to the log (30 and 150 seconds in). 2 also briefly opens a part of the game's own memory. |
| `VICTORY_INPLACE_PROBE_MB` | a number of MB (at most 1024) | 64 MB | How much memory the VICTORY_INPLACE_PROBE test uses. |
| `VICTORY_LAND_READS` | 0, 1 (1 = on) | off (not set) | Counts whether the CPU reads what shaders wrote back into game memory before the card writes it again, and logs which ranges are never read (input for VICTORY_LAND_LEAVE). |
| `VICTORY_LIST_PUT_CHECK` | 0, 1, 2 | 0 (off) | 1 logs the first time a drawing list's write position or limit is not zero where it should be, with the game code that called; 2 also sets them back to zero. |
| `VICTORY_LIST_SLOTS` | a comma list of shader hash prefixes | none (not set) | For frame listings: after a draw by one of the named pixel shaders, lists which textures it can pick and what the game and the program hold there. For texture bugs. |
| `VICTORY_LOG` | error, warn, info, debug, trace, or a filter | info | How much is written to the log. debug and trace write much more, but only in diagnostics builds; the normal release logs info and above. |
| `VICTORY_LOG_FILE` | a file path | a new file in %LOCALAPPDATA%\victory\logs at every start (victory.exe keeps the 10 newest) | The file every log line is also written to. victory.exe names a new one for each start itself, so setting it has no effect there; it is for starting the game in other ways. |
| `VICTORY_LOG_SYNC` | 1 = on | off (not set) | Log lines are written at once by the thread that logs them, as before, instead of being handed to a separate writer thread (which drops lines when it falls behind). |
| `VICTORY_LOOSE_PSO_TRACE` | 0, 1 (1 = on) | off (not set) | Logs the game's requests to load shaders from its own cached parts, matched with the programs they belong to. |
| `VICTORY_LOOSE_PSO_TRACE_LIMIT` | a number of records (1 to 32768) | 1024 | With VICTORY_LOOSE_PSO_TRACE, how many records are logged for each kind of request. |
| `VICTORY_MEMORY_DUMP` | a folder path | off (not set) | When a file named go appears in this folder, the ray-tracing memory as the card holds it is written out there, to study offline. |
| `VICTORY_MEMORY_MAP` | 0, 1 (0 = off) | 1 (on, diagnostics builds only) | In diagnostics builds, walks the whole address space for a memory map line in the log. 0 leaves the walk out. |
| `VICTORY_MEMORY_REPORT` | 0, 1 | not set (the line is logged only while some copy had to stay in system memory) | A log line every 5 seconds on where the program's buffers were placed and which copies stay in system memory and why. 1 always logs it; 0 never. |
| `VICTORY_MEMORY_TRACE` | 0, 1 (1 = on) | off (not set) | Logs the game process's RAM use with the memory placement report every 5 seconds. |
| `VICTORY_MEM_PROBE` | a number of seconds | off (not set) | Every so many seconds, measures how fast the CPU reads and writes memory the card also sees, against plain memory, and logs it. For a slowdown some runs show a few minutes in. |
| `VICTORY_MENU_NO_DLSS_NOTE` | none | not a setting | Internal: the message victory.exe shows when something was turned off because DLSS is off (frame generation, or a Series S size that needs DLSS). Never saved or read as a setting. |
| `VICTORY_PAD_LOG` | 1 = on | off (not set) | Logs every button change of a Stadia controller with its raw codes, to check the button layout. |
| `VICTORY_PIPELINE_DROP_LOG` | 0, 1 (0 = off) | 1 (on) | Logs which shaders a frame's skipped draws were waiting for (at most 4 lines a second). |
| `VICTORY_POKE` | &lt;rva>:&lt;byte>,... in hex | off (not set) | Debugging aid: writes those bytes into the game's memory twice a second. Only in builds with diagnostics. |
| `VICTORY_POOL_STATS` | 0, 1 (1 = on) | off (not set) | Logs every five seconds how full the texture memory blocks are and how textures are spread across them. |
| `VICTORY_POP_ALL` | 0, 1 (1 = on) | off (not set) | With VICTORY_POP_WATCH and VICTORY_POP_FOLDER, saves a small picture of every frame watched, not only those around a texture pop. |
| `VICTORY_POP_FOLDER` | a folder path | off (not set) | With VICTORY_POP_WATCH, saves the three pictures around each frame where a texture popped (at most 200 times, 640 pixels wide) into this folder. |
| `VICTORY_POP_WATCH` | time ranges in seconds, e.g. 60-90,200-230 | off (not set) | During these times after start, every shown frame is read back and compared with its neighbours to count and log textures that pop: black, gray or wrong for a frame, or changing suddenly. |
| `VICTORY_PRESENT_TRACE` | a file path | off (not set) | Writes one line per shown frame to this file with exact timings, to study frame pacing. |
| `VICTORY_PROCESS_HEAPS` | 0, 1 (1 = on) | off (not set) | Adds the process's Windows heaps (in use, committed, free but kept) to the memory line in the log. |
| `VICTORY_PROCESS_MEMORY` | 0, 1 (0 = off) | 1 (on) | Every five seconds, logs what holds the game process's memory (the game, the program, the driver, files). 0 leaves the line out. |
| `VICTORY_PROFILE` | from,to,ms,file (several separated by ;) | off (not set) | Samples where the busiest threads spend their time between two times (in seconds) and writes the counts to a file. For finding what makes frames slow. |
| `VICTORY_QUEUE_CENSUS` | 0, 1 (1 = on) | off (not set) | Counts in the log how much work the game sends to each of its GPU queues (compute, copy), which all run on one queue here. |
| `VICTORY_QUEUE_GAPS` | 0, 1 (1 = on) | off (not set) | Logs why the GPU queue sat empty between frames (nothing sent, still recording, waiting on a fence or a value). |
| `VICTORY_REFRESH_CHECK` | 0, 1 (1 = on) | off (not set) | After each refresh of a copy, samples game memory and logs blocks that changed without any notice (where the card would read old bytes). |
| `VICTORY_RELAY_TIMING` | 1 = on | off (not set) | Writes log lines with how long the relay thread waited for the card and for its locks when those waits are slow. For finding where a frame's time goes. |
| `VICTORY_REMAP_TIMING` | 1 = on | off (not set) | Logs slow page-mapping operations of the game: how long they waited for locks and how long the mapping took. |
| `VICTORY_SHADER_CAPS` | 1 = on | off (not set) | A pipeline the driver refuses, although the card supports everything it asks for, is tried once more straight from the driver and the result logged. For bug reports from cards we do not have. |
| `VICTORY_SHADER_LOOP_LIMIT` | a number | 1048576 | How many times a translated shader loop may run before it is left (diagnostics builds only). A much lower limit shows whether runaway loops make frames slow. Changing it makes the shaders build again, so expect stutters until they are rebuilt. |
| `VICTORY_SHADER_SAVE` | a folder path | off (not set) | Saves each shader the game uses, as the game gave it and as translated, into that folder under the hash crash reports name it by. Also used by the developer shader tools. |
| `VICTORY_SLOT_CHECK` | 1 = on | off (not set) | A thread walks the descriptor heap and logs slots that point at freed memory, before a crash happens. Decodes AMD descriptors only. |
| `VICTORY_STACKS` | seconds, comma-separated | off (not set) | Prints where every thread is at the given times after the start, to find what the game waits on. |
| `VICTORY_STACKS_AT_KILL` | 1 = on | off (not set) | When the game ends itself on purpose (its watchdog, 30 s after frames stop), prints where every other thread was stuck. |
| `VICTORY_STREAMLINE_LOG` | a folder path (0 = off) | off (not set) | Writes NVIDIA Streamline's own verbose log (DLSS and frame generation) into that folder. |
| `VICTORY_SUBMISSION_TIMING` | 1 = on | off (not set) | Logs the time each phase of a slow submission (10 ms or more) took. |
| `VICTORY_THIN_REPEAT` | 1 = on | off (not set) | Diagnostics builds only: counts how much of each translated list repeats word for word from one to three frames before, to see what reusing lists could save. Only counts. |
| `VICTORY_TIMELINE` | a file path, or seconds,frames,file | off (not set) | Records a timeline of a few frames (all threads' work and waits) as a Chrome trace file plus a text summary, from 60 s into the run by default. |
| `VICTORY_TIMELINE_AT` | a number of seconds | 60 | With VICTORY_TIMELINE: how many seconds into the run the recording starts. |
| `VICTORY_TIMELINE_FRAMES` | a number of frames (1 to 60) | 3 | With VICTORY_TIMELINE: how many frames are recorded. |
| `VICTORY_TIMELINE_STALL` | a number of seconds (0 = never) | 10 | With VICTORY_TIMELINE: if no frame comes for this long while recording, what was recorded so far is written out (for hangs). |
| `VICTORY_TIMER_LOG` | 1 = on | off (not set) | Logs the game's own timers once a second (frame time, limiter, game time steps), to check whether game time keeps to real time at any frame rate. Works in every build. |
| `VICTORY_TRAIL` | 0 = off | on (not set) | Keeps a short list of the program's recent actions on the card and writes it to the log if the graphics device is lost (a crash). 0 keeps nothing. |
| `VICTORY_UNIFIED_STATS` | 1 = on | off (not set) | Counts shader-written bytes by kind of memory for the log. |
| `VICTORY_UPCOPY_CHECK` | 1 = on | off (not set) | Checks on the card whether data sent up is older than what the card holds, and logs any buffer where that happens. |
| `VICTORY_VOICE_LOG` | a number of milliseconds | off (not set) | Every so many milliseconds, a log line per playing sound stream (diagnostics builds only). For audio problems. |
| `VICTORY_WALLS_TRACE` | 1, 2 | off (not set) | Logs what the game was given while deciding whether the camera is in a room (for missing-walls bugs); 1 also logs failed file reads, 2 every file read. |
| `VICTORY_WATCH` | &lt;rva>,... in hex | off (not set) | Debugging aid: logs a value in the game's memory whenever it changes (checked every 5 ms). Only in builds with diagnostics. |
| `VICTORY_WAVE_WHY` | 1 = on | off (not set) | Prints why a shader keeps the console's 64-wide groups and which translation it got. For translator developers. |
| `VICTORY_XMA_DUMP` | a folder path | off (not set) | Saves the data of the first 32 sound streams to this folder, to test the audio decoder outside the game (diagnostics builds only). |
| `VICTORY_XMEM_SECTIONS` | 1 = on | off (not set) | Logs when the game's shared memory blocks are made and freed. |

</details>

<details><summary><b>Tests and developer tools</b> (143 settings)</summary>

For logs and tests:

| Setting | Values | Default | What it does |
| --- | --- | --- | --- |
| `VICTORY_A` | none | not a setting | Not a setting: a name used only inside the program's own tests. |
| `VICTORY_AB` | seconds,NAME[,NAME...] (up to 8 switch names) | off (not set) | For measuring: every so many seconds the named switches change to the next on/off combination while the game runs, and each phase's frame times go to the log, so one run compares both sides in the same scene. Only in diagnostics or A/B test builds, not in the release victory.exe. |
| `VICTORY_ACCEPTANCE` | 1 = on | off (not set) | Only for a developer test of the buffer pool: with 1 the test fails unless pooled buffers are made at least five times as fast as single ones. |
| `VICTORY_AUDIO_CAPTURE_OF` | a process number (set internally) | not set | Not a setting: set by the program itself for the helper process that records the game's sound when VICTORY_AUDIO_CAPTURE names a .wav file. |
| `VICTORY_B` | none | not a setting | Not a setting: a name used only inside the program's own tests. |
| `VICTORY_BARRIER_TEST` | groups, indirect, both, cycle | off (not set) | Timing experiment: leaves out some of the game's waits between pieces of GPU work (groups, indirect or both), or cycles through those modes. Without the waits a shader may read unfinished data, so the picture can break. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_BARRIER_TEST_SECS` | a number of seconds | 90 seconds | With VICTORY_BARRIER_TEST=cycle: how long each mode runs. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_BCPACK_CASES` | a folder path | not set | Reference texture data for a developer test of the texture unpacker. |
| `VICTORY_BCPACK_TABLES` | a file path | not set | Format tables for a developer test of the texture unpacker. |
| `VICTORY_BENCH_CAPTURE` | 1 = on | off (not set) | Only for a developer measurement test of what saving GPU results costs the card; not read by the game. |
| `VICTORY_BENCH_CHUNKS` | a folder path | not set | Folder of saved data chunks for a developer benchmark of the game-data unpacker. Not used by the game. |
| `VICTORY_BENCH_CS` | a file path | not set | Only for a developer measurement test: times another shader source from that file; not read by the game. |
| `VICTORY_BENCH_FILE` | a file path | not set | Only for developer measurement tests: a big file to read past Windows' cache; not read by the game. |
| `VICTORY_BENCH_HOLES` | 0 = no holes | on (not set) | Only for a developer measurement test of memory refreshes; not read by the game. |
| `VICTORY_BENCH_LOAD` | a number of threads | 0 | Only for a developer measurement test: that many busy threads run beside it; not read by the game. |
| `VICTORY_BENCH_N` | a number of runs | 3 | Only for a developer measurement test of the card: how many runs of each way; not read by the game. |
| `VICTORY_BENCH_S` | a number of seconds | 5 or 30, depending on the test | Only for developer measurement tests of the card: how long each runs; not read by the game. |
| `VICTORY_BENCH_THREADS` | a number of threads | 4 | Only for a developer measurement test of the card: how many threads make memory blocks; not read by the game. |
| `VICTORY_BENCH_WARP` | any value = on | off (not set) | Only for developer measurement tests: runs them on Windows' software renderer instead of the graphics card; not read by the game. |
| `VICTORY_BLOCK_WAY` | a test mode name | not set | Only for a developer measurement test of the card that runs one way per process; not read by the game. |
| `VICTORY_BUILD` | none | set when the program is built | Not a setting: the build name compiled into the program (shown in the stats panel and used to know a build's first start). |
| `VICTORY_BUILD_NAME` | a name | the git tag | Only when compiling the program: the build name to use instead of one made from the git tag. Not read by the game. |
| `VICTORY_BVH_QUARANTINE` | 1 = on | off (not set) | A check for the ray-tracing builder: what it writes stays in the program's copies and never reaches game memory. Not a way to play: the game then gets none of its results back. |
| `VICTORY_C` | none | not a setting | Not a setting: a name used only inside the program's own tests. |
| `VICTORY_CACHE_BVH_NO_HIT_KEY_CHILD` | none | not a setting | Not a setting: set internally by a developer test of the shader cache key. |
| `VICTORY_CACHE_KEY_CHILD` | none | not a setting | Not a setting: set internally by a developer test of the shader cache key. |
| `VICTORY_CHECK_DEGRADE` | 1 = on | off (not set) | Only for the upscaler and frame generation self-check: goes on with upscaling and frame generation off when the asked frame count is too high. |
| `VICTORY_CHECK_FG_CAP_2` | 1 = on | off (not set) | Only for the frame generation self-check: pretends the card allows at most 2x. |
| `VICTORY_CHECK_MOTION` | 1 = on | off (not set) | Only for the upscaler self-check: the test picture moves. |
| `VICTORY_CHECK_SKIP_EVALUATE` | 1 = on | off (not set) | Only for the upscaler self-check: leaves out the upscaling call itself. |
| `VICTORY_CHECK_SPLIT_TOKEN` | 1 = on | off (not set) | Only for the upscaler self-check: upscaling and frame generation use separate frame numbers, as older builds did. |
| `VICTORY_CHECK_SR_ASYNC` | 1 = on | off (not set) | Only for the upscaler self-check: upscaling work is sent without waiting for it. |
| `VICTORY_CHECK_SR_INIT_FAIL` | 1 = on | off (not set) | Only for the frame generation self-check: makes upscaling fail to start on purpose. |
| `VICTORY_CHECK_TEARDOWN` | 0 = leave out | on (not set) | Only for the upscaler self-check: 0 leaves out shutting Streamline down at the end. |
| `VICTORY_CONSOLE_DXC` | a file path | not set | Path of a shader compiler for a developer comparison test. Not used by the game. |
| `VICTORY_COPY_MODE` | plain, none | guarded (not set) | How the program's copies of game memory run: guarded (normal), plain, or not at all. For timing only; none breaks the picture. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_D3D12_WARP` | 1 = on | off (not set) | Runs the game on Windows' software renderer instead of the graphics card, so a shader's bad memory access becomes a crash report instead of a GPU fault. Only in diagnostics builds, not in the release victory.exe. |
| `VICTORY_DESERIALIZE_DUMP` | a folder path | not set | Writes the descriptions of console shaders the game loads to files in that folder, for development. |
| `VICTORY_DIFF_ONLY` | a test case name | not set | Runs only the named case of a developer shader comparison test. |
| `VICTORY_DISPLAY_PROFILE_TEST_IMAGE` | a file path (the retail game executable) | off (not set) | Only for the program's own tests: names the retail game executable that the 1440p and memory patch tests check against. Not a game setting. |
| `VICTORY_DS_EXPECT_LIMITS` | 1 | not set | Used only by a developer test of the loading code. |
| `VICTORY_DUMP_MATCH` | &lt;folder>;&lt;text>\|&lt;text>... | off (not set) | Developer tool for `victory translate`: saves the shader containers whose name or hash matches one of the texts into the folder, as the game has them. |
| `VICTORY_DUMP_PSO` | a folder path | not set | Writes the first calls of two unknown console shader methods to files in that folder, for development. |
| `VICTORY_DXIL` | a file path to dxil.dll | the newest Windows SDK's | Which dxil.dll checks translated shaders in `victory translate --validate` and the tests. Not used by the game. |
| `VICTORY_EMIT_DUMP` | a folder path | off (not set) | Developer tool for `victory translate` and the shader tests: writes translated shaders (with --list) and the first validator failures into that folder. |
| `VICTORY_EMIT_OUT` | a folder path | off (not set) | Developer tool for `victory translate`: writes each translated shader's DXIL into that folder, to inspect with dxc. |
| `VICTORY_EXIT_CHILD` | set by a test | not set | Used only by a developer test. |
| `VICTORY_FAIL_DUMP` | a folder path | off (not set) | Developer tool for `victory translate`: saves the first 3 shaders of each translation failure reason into that folder, to work on them offline. |
| `VICTORY_FENCE_WAIT_MS` | a number of ms | no limit (not set) | A wait for the card gives up with an error after this many ms. For finding waits nothing ever ends; can break the game. |
| `VICTORY_FFX_DLL` | a file path | not set | Only for a developer test: names the game's FidelityFX upscaler DLL; not read by the game. |
| `VICTORY_FRAMEGEN_CYCLE` | a number of presents | off (not set) | Switches frame generation between 2x, 4x, off and 6x every that many presents, as the menu would, to test switching. |
| `VICTORY_FSR_PATH` | 1 = on | off (not set) | For comparing upscalers on Series S: the game's own FidelityFX upscaling at VICTORY_DLSS_MODE's size, without DLSS. On Series X without DLSS it is left out. |
| `VICTORY_GPU_LOAD_MS` | a number of ms | off (not set) | Makes the game's own GPU timing (which otherwise reads almost nothing) say the card took this many ms a frame. For testing how the game reacts. |
| `VICTORY_H` | none | not a setting | Not a setting: a fragment of a test name (it checks that VICTORY_Home in any letter case is kept). It does nothing. |
| `VICTORY_HEAP_HOOKS_STRICT` | 1 = on | off (not set) | With VICTORY_HEAP_HOOKS: a write into the heap that no hook caught stops the game, to find missing hooks. |
| `VICTORY_HEAP_WINDOWS` | a file path | not set | A file of code bytes from your own copy of the game that developer tests compare against. |
| `VICTORY_HOST_LOCK_CHILD` | set internally | not set | Used only by a developer test. |
| `VICTORY_HOST_MAX_WAVE` | a number of lanes, e.g. 32 | off (not set) | Developer tool for `victory translate`: translates shaders as for a GPU whose waves have at most that many lanes. |
| `VICTORY_HOST_RDNA` | 1 = on (0 = off in replay) | off: only detected AMD RDNA cards | Translates shaders as for an AMD RDNA card. In a game run, 1 forces it on any card; in `victory translate` and replays it picks the AMD form for offline tests. |
| `VICTORY_HOST_WAVE` | a number of lanes, e.g. 32 | 64 in replays, not set otherwise | Developer tool for `victory translate` and shader replays: translates shaders as for a GPU whose waves have at most that many lanes. |
| `VICTORY_HOT_AB` | a file path | off (not set) | Names a file of VICTORY_NAME=value lines that is re-read once a second while the game runs, so some settings can be switched mid-run and their frame times compared in the log. Only some settings follow it. |
| `VICTORY_HOT_TEST_NONE` | none (not a setting) | off (not set) | A name used only inside an automated test of VICTORY_HOT_AB. It does nothing in the game. |
| `VICTORY_HOT_TEST_X` | none (not a setting) | off (not set) | A name used only inside an automated test of VICTORY_HOT_AB. It does nothing in the game. |
| `VICTORY_HOT_TEST_Y` | none (not a setting) | off (not set) | A name used only inside an automated test of VICTORY_HOT_AB. It does nothing in the game. |
| `VICTORY_INPUT_RECORD` | a file path | off (not set) | Records controller and keyboard input to a file, to replay a route later with VICTORY_INPUT_REPLAY. For repeatable test runs. |
| `VICTORY_INPUT_REPLAY` | a file path | off (not set) | Plays back input recorded with VICTORY_INPUT_RECORD, for unattended test and benchmark runs. |
| `VICTORY_KEYS` | seconds:key, ... (e.g. 5:Enter) | off (not set) | Presses keys at set times after the start, with or without focus. For scripted test runs. |
| `VICTORY_KEYS_FILE` | a file path | off (not set) | Presses keys written to this file while the game runs (a test driver appends lines). For scripted test runs. |
| `VICTORY_KEYS_FROM` | world | from the start of input (not set) | With world, the times in VICTORY_KEYS count from the first frame of the game world instead of from the start. |
| `VICTORY_KNOWN_SHADERS` | a file path | not set | A saved shader cache that a developer test reads. |
| `VICTORY_LAND_LEAVE` | a file path | off (not set) | A file listing game memory ranges whose GPU writes are never copied back, made from a VICTORY_LAND_READS census. A wrong list shows old data in the game. |
| `VICTORY_MEMBENCH_STRICT` | 0, 1 (1 = on) | off (not set) | For the memory benchmark test only: fails the test if memory that should be let go under pressure stays held. |
| `VICTORY_MENU` | none | not a setting | Not a setting: the beginning of the VICTORY_MENU_... names the F1 menu saves its own choices under. |
| `VICTORY_MENU_OPEN` | 0, 1 (1 = on) | off (not set) | Opens the F1 menu as soon as the game starts. For tests and screenshots of the menu. |
| `VICTORY_MESH_TEST` | skip, scissor, keep:&lt;hex digits>[:&lt;hex digits>] | off (not set) | An experiment for finding which mesh draws hang the card: skip draws none, scissor draws each as one pixel, keep draws only meshes whose shader hash ends in the given digits. |
| `VICTORY_NAME` | none (not a setting) | not set | Not a real setting: a placeholder for any setting name in documentation and in the format of VICTORY_HOT_AB files. |
| `VICTORY_NEW` | none | not a setting | Not a setting: a made-up name used in a test of `--set`. It does nothing. |
| `VICTORY_NONE_SUCH` | none (not a setting) | not set | A name used only inside an automated test, as one that is never set. It does nothing in the game. |
| `VICTORY_PAD` | none | not a setting | Not a setting: the beginning of the VICTORY_PAD_... names (such as VICTORY_PAD_BUTTONS) that `victory pads` reads from victory-settings.txt. |
| `VICTORY_PAD_SECONDS` | a number of seconds | 20 | How long a developer test prints a PlayStation controller's input. |
| `VICTORY_PAIRS` | vs+ps,... (shader name parts) | off (not set) | Developer tool for `victory translate`: shader pairs (vertex+pixel) to check together. |
| `VICTORY_PC_DXC` | a file path (dxc.exe) | not set (the newest Windows SDK's dxc.exe) | The PC shader compiler used by developer tests that compare translated shaders. Not used in play. |
| `VICTORY_POOL_HOOKS` | 1 | not set | Named in the code for hooks of the game's memory pools, but nothing in this build reads it. |
| `VICTORY_PORT_DESCRIPTORS` | 1 | not set | Named only in a code comment about another project's renderer port; nothing in this build reads it. |
| `VICTORY_PORT_JOURNAL` | none (not read) | not set | Not read by this build. It is the name another fork used for what VICTORY_HEAP_SYNC_AT_SUBMIT does here. |
| `VICTORY_PROBE` | a folder path | not set | A developer tool that tries the shaders in a folder on the card. |
| `VICTORY_READ_WATCH` | none (not read) | not set | Not read by this build: it is named only in a note about an earlier diagnostic run that found where the game reads water textures. |
| `VICTORY_RECORD` | a folder path | off (not set) | Records everything needed to replay one or more frames on the card into this folder (for victory replay and bug hunting). When to capture is set by VICTORY_RECORD_AT. |
| `VICTORY_RECORD_ALWAYS` | 0, 1 (1 = on) | off (not set) | With VICTORY_RECORD, records drawing lists from the start instead of only shortly before the capture, for lists recorded long before they run. |
| `VICTORY_RECORD_AT` | seconds, or f followed by a frame number | not set (when a file named go appears in the folder) | With VICTORY_RECORD, when the capture is taken: seconds after start, or at a frame number (f1200). Creating a file named go in the folder also works. |
| `VICTORY_RECORD_FRAMES` | a number of frames | 1 | With VICTORY_RECORD, how many frames are captured. |
| `VICTORY_REF_PS` | a file path | not set | A compiled pixel shader file used by a developer test of the shader translator. Not used in play. |
| `VICTORY_REF_VS` | a file path | not set | A compiled vertex shader file used by a developer test of the shader translator. Not used in play. |
| `VICTORY_RELAUNCHED_FROM` | set internally | not set | Not a setting: set by the program when it restarts itself (e.g. SAVE AND RESTART NOW), so the new copy waits for the old one to close. |
| `VICTORY_REPLAY_GBV` | set = on | off (not set) | For the frame replay tool only: turns on the graphics driver's GPU-based validation, which checks every shader access. Very slow. |
| `VICTORY_REPLAY_KEEP` | a file path | off (not set) | For the frame replay tool only: a file listing resource numbers; only those get their recorded contents loaded. |
| `VICTORY_REPLAY_LEAN` | 1 = on | off (not set) | For the frame replay tool only: with VICTORY_REPLAY_KEEP, only the resources in that file are created at all (to replay a few commands on another vendor's card). |
| `VICTORY_REPLAY_PEEK` | set = on | off (not set) | For the frame replay tool only: shows extra detail where a replay diverges from the recording. |
| `VICTORY_REPLAY_STEPS` | a number | off (not set) | For the frame replay tool only: runs the replay's setup in small steps, each waited for and logged, to find the step another card stops at. |
| `VICTORY_REPLAY_VENDOR` | a vendor id in hex (1002 = AMD) | off (not set) | For the frame replay tool only: replays on the first graphics card of that vendor instead of the card the frame was recorded on. |
| `VICTORY_REQUIRE_HW_GPU` | 1 | not set | Makes developer tests fail instead of skip when no suitable graphics card is found. |
| `VICTORY_SAVE_CHILD` | a folder path (set by a test) | not set | Used only by a developer test of game saves. |
| `VICTORY_SAVE_OP` | set by a test | not set | Used only by a developer test of game saves. |
| `VICTORY_SAVE_STOP` | a step number (set by a test) | not set | Used only by a developer test that stops a save halfway, to check saves survive a crash. |
| `VICTORY_SCRATCH_E2E_CHILD` | set by a test | off (not set) | Not a setting: used internally by one automated test. |
| `VICTORY_SHADER_CENSUS` | a file path | off (not set) | Developer tool: counts what each translated shader contains and appends the counts to that file. |
| `VICTORY_SHADER_ONLY` | shader hashes (16 digits), comma-separated | off (not set) | Developer tool for `victory shader`: looks only at the shaders with these hashes (the ones a log names). |
| `VICTORY_SHADER_SOURCE_HASH` | set by the build | set by the build | Not a setting: a value fixed when the program is built, used to key the shader cache. |
| `VICTORY_SHADER_SWITCHES` | set by the build | set by the build | Not a setting: a list fixed when the program is built of the switches the shader translator reads. |
| `VICTORY_SKIP_PIPELINES` | comma list of shader hashes | off (not set) | Diagnostics builds only: draws with the named shaders are skipped, to find which shader breaks the picture. |
| `VICTORY_SLOT_ORDER_COUNT` | none | not read | Not a setting: only named in a code comment as a counter that was left out when a change was ported. Setting it does nothing. |
| `VICTORY_TEST_D3D_DEBUG` | set = on | off (not set) | Not a setting for players: runs the frame recorder's automated test under the Direct3D debug layer. |
| `VICTORY_TEST_DEBUG_LAYER` | 1 = on | off (not set) | Not a setting for players: turns on the Direct3D debug layer for a single GPU test run alone. |
| `VICTORY_TEST_DRIVER_PSO_OOM` | set by a test | off (not set) | Not a setting: used internally by one automated test to run itself in a separate process. |
| `VICTORY_TEST_DYNAMIC_SLOTS_CHILD` | set by a test | off (not set) | Not a setting: used internally by one automated test to run itself in a separate process. |
| `VICTORY_TEST_FENCE_FAULT` | signal | not set | Set by a developer recovery-test script for a special test build. Not read by the game. |
| `VICTORY_TEST_HOST_TEXTURE_OOM` | set by a test | off (not set) | Not a setting: used internally by one automated test to run itself in a separate process. |
| `VICTORY_TEST_IDLE_DRIVER_RETRY` | set by a test | off (not set) | Not a setting: used internally by one automated test to run itself in a separate process. |
| `VICTORY_TEST_LOAD` | a number of threads | off (not set) | Not a setting for players: a test starts that many busy threads to load the CPU. |
| `VICTORY_TEST_PAGE_DIR` | a folder path | off (not set) | Not a setting for players: the folder on disk some memory tests put their files in. |
| `VICTORY_TEST_PENDING_SAMPLED_COPY` | set by a test | off (not set) | Not a setting: used internally by one automated test to run itself in a separate process. |
| `VICTORY_TEST_PLACE` | 1 = on | off (not set) | Not a setting for players: lets one test place the test process on CPU cores. |
| `VICTORY_TEST_PSO_DIR` | a folder path | off (not set) | Not a setting for players: a folder of dumped shaders that one optional test translates. |
| `VICTORY_TEST_REFUSE_MB` | a number of MB | not set | Acts as if Windows refused the game's first memory reservation of this size, to test the recovery. Only for tests. |
| `VICTORY_TEST_ROUNDS` | a number | 120 | Not a setting for players: how many rounds one memory test runs. |
| `VICTORY_TEST_TITLES` | folder paths separated by ; | not set | Other Xbox Series games used by developer tools to test platform code. |
| `VICTORY_TILES_TEST_CARD` | 1 = on | off (not set) | Not a setting for players: runs the tiled-texture tests on the graphics card instead of the software adapter. |
| `VICTORY_TITLE_PATCH` | &lt;rva>:&lt;old hex>:&lt;new hex>,... | off (not set) | Developer tool: extra byte patches to the game's code before it starts. The old bytes must match, so another build is refused. |
| `VICTORY_TRANSLATE_ONLY` | shader hash prefixes, comma-separated | off (not set) | Developer tool for `victory translate`: translates only the shaders with these hashes. |
| `VICTORY_TRANSLATOR` | set by the build | set by the build | Not a setting: a value fixed when the program is built that identifies the shader translator; a new one clears the shader cache. |
| `VICTORY_TRAP_LOG` | a file path | not set | Used only by a developer test of the crash log. |
| `VICTORY_VIEW_LIMIT` | a slot number | off (not set) | Developer tool for `victory translate`: translates shaders as for a GPU whose view heap is capped at that size. |
| `VICTORY_WARM_LIBRARY_THREADS` | 1 to 16 | 8 | With VICTORY_WARM_SHARED=1 only: how many threads store built pipelines into the shared pipeline library. |
| `VICTORY_WARM_SECONDS` | a number of seconds | off (not set) | Developer tool for `victory translate --warm`: stops taking new shaders after that many seconds; what is done stays in the cache. |
| `VICTORY_WARM_SHARED` | 1 = on | off (not set) | `victory warm --used` stores what it builds in the pipeline library file and marks it done without the program's path, so other copies of the program can use it (benches). |
| `VICTORY_WARP` | 1 | not set | Developer tests run on Microsoft's software renderer (WARP) instead of the graphics card. |
| `VICTORY_WINDOWS_BUILD` | a Windows build number, e.g. 19045 | off: the real Windows build | For tests: pretends to be that Windows build, to try the Windows 10 path (the Direct3D 12 runtime check and download). Works only as a variable present when victory.exe starts. |
| `VICTORY_WINDOW_OFFSCREEN` | 1 = on | off (not set) | For background test runs: the game window is kept off every screen, with no taskbar button, and never takes focus. |
| `VICTORY_WRITE_SITES` | a file path | off (not set) | Development tool: names a file of the game's code places that write to watched memory; places in it are patched, and new ones found are written to it. |
| `VICTORY_X` | none | not a setting | Not a setting: the placeholder in `--set VICTORY_X=1`, the example of how to pass any setting on the command line. |
| `VICTORY_XMA_REFERENCE` | a folder path | not set | Reference audio files for a developer test of the audio decoder. |
| `VICTORY_XMA_STREAMS` | a folder path | not set | Saved audio streams for a developer test of the audio decoder. |
| `VICTORY_Y` | none | not set | Not a setting: an example name in a script's help text. |

</details>

## Built from many projects, and from running every one of them

This repository did not come from one place, and the base it stands on today
is the end of a long comparison, not the start of the work.
We built, ran and measured many projects on the same NVIDIA PC: Leonida,
[Marvisak's VIctory](https://github.com/Marvisak/VIctory),
[fxceless's fork](https://github.com/fxceless/victory-fork),
[the 7900 XTX fork](https://github.com/avatarmanz/VIctory-7900XTX),
[Belobug's](https://github.com/Belobug/VIctory-Belobug-AMD),
[DexNom's](https://github.com/DexNom/VIctory),
[CGBJ's cool_fox](https://github.com/codec-d/cool_fox), Kelvaroq's, Neptune,
xcl (another layer for the same title) and then
[foxhound](https://github.com/readmet3xt-lab/foxhound). On each we found what
stopped it on an RTX card, fixed or worked around it, measured the result, and
carried what we learned to the next. Every pull request sent here was built
and run on the same card before it was merged. No single project got here
alone, and choosing the base that runs best was only one result of that work.

### What this fork brings

Not one fix but a long line of them: 22 releases between 2026-11-26 and
2026-11-30, 801 merged pull requests, hundreds of measured runs on the same
RTX PC, and each fault chased towards its cause before the next build. The
headlines first. Every group below opens with a click.

- **One file to play.** Put `victory.exe` beside `game_scarlett_master.exe`
  and double-click it. Nothing to build, nothing written into the game
  folder: settings, saves, caches and logs live under `%LOCALAPPDATA%\victory`.
- **DLSS and frame generation.** DLSS upscaling with its model and mode to
  choose, and DLSS frame generation from 2x to 6x on RTX 50 (2x on RTX 40),
  changed while playing. RTX 20 and 30 cards and cards without DLSS get AMD
  FSR 3 frame generation (2x).
- **Hardware ray tracing (DXR).** The game's ray-traced shadows and lighting
  traced on the card's RT cores with DXR 1.1: all 14 of its ray-query shaders.
  Off by default and still slow: about 9-10 fps at native 1440p on an RTX 5070,
  against 17-18 with it off.
- **The F1 menu and the F3 stats panel.** Every setting in one menu, saved as
  you change it, and a panel with fps, frame time, GPU time, draws, RAM and
  VRAM. See [the F1 guide](#the-f1-menu-every-setting-explained) and
  [every VICTORY_ setting](#every-victory_-setting).
- **Mouse and keyboard**, with key bindings in F1, and **PS4, PS5, Stadia and
  no-name USB pads** beside Xbox ones.
- **Save sharing.** F1 > EXPORT SAVE writes your save as one zip, IMPORT SAVE
  puts someone else's in place. Your own settings are never exported.
- **Faster frames, measured.** On the recorded test route at native 1440p
  (RTX 5070, Series X mode): 15.7 to 17.5-18.4 fps in v2026.11.30.01, with the
  lowest frames at 13-16 fps instead of 9. Ray tracing went from 9-14 fps to
  25+ in play (with DLSS) in v2026.11.29.01.
- **Shaders preloaded, caches kept.** PRELOAD SHADERS builds what the game uses
  before it starts (1,853 pipelines in 125 s in the last test), and an update
  deletes only the cache files it can no longer read.
- **It starts on more PCs.** Windows 10, ultrawide, 16:10 and 1080p-tall
  monitors, two-GPU PCs, repacks with their own `D3D12` folder: each start-up
  crash reported was traced and fixed.
- **801 pull requests from the community, each built and run before it was
  merged**, and merged with its original commits so every contributor keeps
  the credit.

Still open, as the release notes say: 30 fps at native 1440p is not reached
yet (16-18 fps on the test route), 8 GB cards can still run out of video
memory, and with frame generation on some PCs see "a host command list did not
close" after 4-20 minutes.

<details>
<summary><b>Rendering and picture fixes</b></summary>

- **Trees that flickered, faded, flashed or vanished.** Flicker from 64-lane
  compute shaders rewritten the wrong way on 32-lane NVIDIA cards: they are
  now folded exactly where the other rewrites fall short. Fading trees fixed,
  daylight flashing fixed (memory handling a merge had lost came back), draws
  now wait for their shader instead of being skipped for a second, and trees
  and bushes no longer go missing at a distance.
- **One-frame flashes** (trees blinking, the road changing colour, a shadow
  glitch): a race when freeing texture slots.
- **The picture breaking up while moving** (see-through patches, a ghosted
  double image): draws ran out of descriptor slots as an area streamed in.
  There are now 393,216 instead of 262,144, and on the test walk no draw is
  dropped.
- **Block artifacts** on glass, glossy surfaces and the character: render
  target aliasing is off by default.
- **Heads and faces.** No more broken or missing heads or hair drawn as a cone,
  faces with only eyes and teeth, floating eyes and teeth, or coloured squares
  ("confetti") on faces.
- **Ultrawide monitors**: no seam at about 74% of the screen and no ghosted
  half-head. The output is 2560x1440 on every monitor (`VICTORY_NATIVE_WIDE=1`
  tries the monitor's shape).
- **Water and sky.** Open water without dark blocks around boats, along shores
  and under bridges, no dark tiles along the horizon, the underwater water
  shader translating again, no squares of clear sky in clouds after a cut, and
  no magenta casts on paper or eyes.
- **Textures.** A grey stand-in of the right kind instead of black while a
  texture loads, BC7 colours fixed, no purple blotches on lit paper, no white
  dot grid on shaded walls, skin and clothes, distant buildings no longer
  black, vehicle panels, paint and decals no longer missing, and green or
  black textures on 8 GB cards fixed.
- **Many shader translation fixes** (console instructions lowered,
  32-lane rewrites made exact, texture layouts addressed for both consoles):
  fewer wrong or missing effects.
- **Near console-like texture rendering and lighting** since v2026.11.27.8,
  which cost some fps on purpose.

</details>

<details>
<summary><b>Crashes and start-up failures</b></summary>

- **Windows 10.** It showed a black screen with only the fps line, then closed
  a second after start. Its own Direct3D 12 is too old for the translated
  shaders, so the first start offers Microsoft's newer runtime (about 22 MB,
  signed by Microsoft); `victory.exe get-d3d12` fetches it by hand.
- **0x887E0003, "D3D12 SDK version configuration ... invalid"**: Direct3D 12 is
  loaded only after the exe has picked the version, so a repack's 1.618 or 1.620
  `D3D12` folder works, and so does no folder at all.
- **Monitor shapes.** No crash or white window at start on ultrawide, 4K, 16:10
  or laptop screens, or on monitors with fewer than 1440 lines.
- **"Failed to allocate upload buffer"** after the loading screen: the range
  ray tracing needs is reserved the moment the exe starts.
- **Memory growing until the PC ran out**: the same view no longer becomes a
  new table entry each time it is rewritten.
- **The 6.5 GB reservation refused at start** (os error 8): 8 GB of that range
  is set aside first and given back for a retry. A crash shortly after start on
  some PCs: 512 MB below 4 GB is now kept free for the game.
- **Frame generation crashes**: FSR 3 frame generation with DLSS off closed the
  game a few seconds in, so it now needs DLSS upscaling and the menu says so.
  A driver that refuses DLSS turns DLSS and frame generation off for the run
  instead of crashing. Series S no longer stops at the start with DLAA.
- **Smaller fixes**: fewer errors at command-list close, a small allocation
  failure no longer ends the game, files with a null path no longer crash it,
  one shader failure no longer stops a preload, and many fixes in the loader,
  async calls, task queues, page mapping and audio heap.

</details>

<details>
<summary><b>Speed</b></summary>

- **Less CPU work per frame.** Most of a frame goes to the thread that gets the
  game's work ready for the card, much of it tracking what the game wrote to
  memory. Dozens of pull requests trimmed it: fewer locks, fewer questions to
  Windows (a range it refused was asked about about 385 times a frame), copies
  under 1 KiB 3-4x faster, small copies on several threads, narrower GPU waits,
  card copies compared only where they were written.
- **Indoor slowdowns**: particle light shaders that dropped some rooms to 4-8
  fps run properly on NVIDIA.
- **16 GB PCs**: a setting that switched itself on there and cost 7-8% is off.
- **About 2 fps back with the game window in front**: frames are shown as soon
  as they are ready (`VICTORY_TEARING=0` turns this off).
- **No more 14 fps starts**: a start without frame generation plays at full
  speed, first run included.
- **Long sessions** no longer get slower the longer you play.
- **Series S without DLSS** keeps the game's own upscaler: 28.5 to 30.9 fps in
  the prologue's cell on an RTX 3090 Ti, and its own TAA is +16% on an RTX 3060.
- **Hybrid and V-Cache CPUs**: the game's threads go to the fast cores first.
  The V-Cache placement stays opt-in because it cost 28% on one CPU.
- **The game's own 30 fps frame interval lifted**, with no fps cap by default
  (F1 FRAME RATE CAP sets one).

</details>

<details>
<summary><b>Frame generation and upscaling</b></summary>

- **DLSS Super Resolution** in place of the game's upscaler, with mode and
  model (DLSS MODEL AUTO picks NVIDIA's recommendation for each mode).
- **DLSS frame generation 2x to 6x**, switched while playing when it was on at
  the start or made ready with `-FrameGenReady`. Its swap chain is sized for
  3x-6x on RTX 50, and the card's memory is shared out so it has room on a
  full 12 GB card. Frame generation stuck at one frame a present recovers.
- **AMD FSR 3 frame generation** (2x) for RTX 20 and 30 and cards without DLSS,
  handed the picture without the HUD so HUD and subtitles don't double. AMD's
  files are offered for download where it would be used. FSR 4 frame
  generation on AMD is in as an experiment.
- **MFG Unlocker** (a third-party mod) as an F1 option: downloaded from its own
  GitHub, checked against its author's hashes, and loaded before NVIDIA's
  frame generation.
- **A start notice** says which frame generation runs on your card and, if it
  is off, why. RTX workstation cards are recognised by name.
- **Reflex low latency only while frame generation is on** (+7% with it ready
  but off).
- **Series S picture sizes** in F1: 1920x1080 (DLAA), 1280x720 (the game),
  1113x626, 960x540 and 640x360.
- **The fps line**: frames rendered and, with frame generation, frames shown
  (`FPS: 28.4  FG: 170.4`).

</details>

<details>
<summary><b>Lighting and ray tracing</b></summary>

- **Hardware ray tracing (DXR 1.1)**, `VICTORY_HW_RT=1` or RAY TRACING >
  HARDWARE. Lighting on trees and characters that switched between lit and
  shadowed every frame with it on was fixed before release. The F3 panel says
  which ray tracing runs: hardware, software or off.
- **Software ray tracing much faster**: 25+ fps in play instead of 9-14.
- **Rays that miss what isn't built** (no purple plants), and shadow rays
  without structures counted as blocked, not lit.
- **Light without ray tracing**: LIGHT ESTIMATE, GRAY SHADOW LIFT (live),
  NEUTRAL PROBE LIGHT, REFLECTION ESTIMATE and FOG CAP make up for what ray
  tracing would have lit. See [LIGHTING in the F1 guide](#lighting).
- **Black blobs and white grain**: bad numbers from shaders, which blur and the
  upscaler spread into patches, are scrubbed; no white grain on floors.
- **Water light** (lighting water by its depth) as a switch: it cost about 15
  ms of card time a frame on 32-lane cards and showed dark blocks on some, so
  it is off by default.
- **Mirrors** get the light around them.

</details>

<details>
<summary><b>Memory and VRAM</b></summary>

- **Texture slots no longer in use are given back**, old command allocators are
  replaced and small buffers share card memory: lower RAM and VRAM.
- **A full card**: small texture levels show instead of nothing, failed uploads
  are retried, 512 MB of the card's budget is kept free of texture copies, and
  copies nothing uses are let go on long sessions.
- **8 GB cards**: less memory used, on-screen textures first, render targets
  kept resident first on request (`VICTORY_RESIDENCY_PRIORITY=1`). The Series S
  profile is the way to play on them.
- **PCs short of RAM**: no false memory pressure while the pagefile can still
  grow, finer windows on 16 GB PCs (6.0 to 5.2 GB of the PC's memory held by
  the card), and spare copies kept where they are needed.
- **C: drive full?** `setx VICTORY_HOME D:\victory` moves settings, saves,
  caches, logs and downloads to another drive.
- **VIDEO MEMORY LIMIT** in F1 sets how much VRAM the game aims for.

</details>

<details>
<summary><b>Input, controls and mouse/keyboard</b></summary>

- **Mouse and keyboard**: mouse camera, WASD, left click to shoot, right click
  to aim, F to get in or out (keyboard play uses your bindings), the mouse
  wheel bindable, LT and RT held together on mouse buttons, and map drag and
  zoom with the mouse.
- **Key bindings in F1**: pick a line, press the key. Saved to
  `%LOCALAPPDATA%\victory\bindings.ini` and used at once. While F1 is open the
  mouse is free and does not move the game.
- **Pads**: DualSense and DualSense Edge, DualShock 4 over USB, Bluetooth or
  Sony's adapter, with rumble; Stadia pads; no-name USB pads
  (`victory pads` shows their buttons). Mouse and keyboard no longer hide the
  pad.
- **Button prompts** show Xbox buttons with a pad and keys with mouse and
  keyboard, following the F1 settings.
- **The screen stays on with a pad in hand**: a pad never counted as activity
  to Windows, so a display request is held for the whole run.
- **Windows**: borderless full screen (Alt+Enter too), an English keyboard
  option, mouse capture, the window icon from your own install and a title
  bar that follows the dark or light theme.
- **F1 with the mouse**, and with a pad as an option.

</details>

<details>
<summary><b>Menus, stats panel and tools</b></summary>

- **F1 menu**: saved as you change it, SAVE AND RESTART NOW, SAVE AND CLOSE
  GAME, a description line for each row, a "what limits fps" line, PRELOAD
  SHADERS, CLEAR SHADER CACHE, RESET, EXPORT SAVE and IMPORT SAVE. Restarting
  from it keeps the options the game was started with.
- **F3 stats panel**: frame rate and frame time, frames shown with frame
  generation, GPU time, draws, RAM, VRAM, CPU use, free memory and two-minute
  graphs, gathered on a thread of its own.
- **On main for the next release**: an anti-aliased F1 menu and slimmer F3
  panel, and the menu in pages with presets
  ([the F1 guide](#the-f1-menu-every-setting-explained) describes it).
- **A mods folder**: every DLL in `%LOCALAPPDATA%\victory\mods` is loaded at
  start.
- **Command-line tools**: `victory.exe play --help`, `preload`, `get-dlss`,
  `get-fsr`, `get-d3d12` and `get-mfg`.
- **For testers**: controller recording and replay
  (`VICTORY_INPUT_RECORD`, `VICTORY_INPUT_REPLAY`), frame-time percentiles in
  the log, and many diagnostics switches listed under
  [every VICTORY_ setting](#every-victory_-setting).

</details>

<details>
<summary><b>Startup, shaders and caches</b></summary>

- **PRELOAD SHADERS** (F1, or `victory.exe preload`), with a progress window
  over the game's splash and a real total. It no longer needs two or three
  runs: helpers that ended early are retried, up to 5 rounds.
- **The preload builds everything it should.** A short list left by a crashed
  run made it build 4 pipelines instead of 88,563; fixed. It runs at the first
  start of every new version, with frame generation on or off.
- **Caches across updates**: only the files the new version cannot read are
  deleted (230 MB of old translated shaders in the test), the game's list of
  83,556 known pipelines is kept, and changing a setting remakes only the
  pipelines it affects. `VICTORY_KEEP_OLD_SHADERS=1` keeps the old files.
- **Shorter stalls** while pipelines compile, and a pipeline refused for lack
  of memory is asked for again. The driver finds its saved pipelines again and
  the pause at the first 3D frame is shorter.
- **Two graphics cards**: the game plays on the card your monitor is plugged
  into, and preloads are kept per card.
- **Checks before the game runs**: the package's archives, missing game files
  named, the shader model of the card the game runs on.
- **Faster loading** through the Windows file cache, and the intro movies
  skippable (`VICTORY_SKIP_BINK`).

</details>

<details>
<summary><b>Sound, game systems and Linux</b></summary>

- **Phone calls, TVs and reverb are heard**: the game's audio convolutions are
  computed. XMA audio decoding is faster.
- **DirectStorage, files and system calls**: many fixes so the console calls
  the game makes behave as they do on the console.
- **Linux and Proton**: fixes and docs, NVIDIA's files fetched without
  PowerShell, file-backed memory and compiler fixes for Wine.

</details>

<details>
<summary><b>Releases and launcher</b></summary>

- **22 one-exe releases** so far, each built from a tagged commit, with its
  SHA-256 and notes on what changed, how it was tested (a recorded route
  checked frame by frame) and what is still open. Pull requests that broke
  something in testing were switched off again and listed by name in the
  notes.
- **NVIDIA's and AMD's files come from NVIDIA and AMD**: the first start asks
  once (about 70 MB from NVIDIA, about 30 MB from AMD), checks their
  signatures, and the game still runs if you say no. Their licences don't let
  a repository carry them. `Get-NVIDIA-DLSS.cmd` does the same for a build of
  your own.
- **For builds from source**: `scripts\play-nvidia.ps1` starts with the same
  shader settings as `victory.exe`, so a
  preloaded cache is used. For Steam, add `victory.exe` with
  `play "<path to game_scarlett_master.exe>"` as launch options.
- **Reporting a problem**: every release says which two logs to attach and
  where they are.

</details>

<details>
<summary><b>Project and community</b></summary>

- **Every pull request built and run before it was merged**, and merged with
  its original commits, never squashed, so every contributor keeps the credit.
  The release notes list each one.
- **CI on every pull request and push** (`ci.yml`): clippy with warnings as
  errors on the normal and diagnostics builds, and all tests, including the
  check that nothing from the game is ever committed.
- **Logs asked for** (`needs-logs.yml`): an issue without logs gets a reply
  saying which two to attach and where. The label comes off when the author
  adds them, and an issue that needs logs and gets none is closed after
  12 hours.
- **Scams and game requests removed**: `spam.yml` removes fake "PC port
  download" guides and malware "crash fixes"; `game-requests.yml` removes
  posts asking where to get the game, and says why.
- **Labels from titles** (`title-labels.yml`): `[tags]` at the start of a title
  become labels.
- **Issue forms** for a crash, a graphics problem, performance, a feature
  request and a test report, plus a pull request template and a short
  `CONTRIBUTING.md`.
- **Rules for coding agents** in `AGENTS.md`: search all issues and pull
  requests first, add to an exact duplicate instead of opening a new one,
  accurate labels required, reread the rules on every update of `main`, and
  close your own issues and pull requests that are no longer relevant.
- **Duplicate cleanup**: 43 exact duplicate issues closed and pointed to the
  issue they repeat.

</details>

<details>
<summary><b>Earlier work, before the 2026-11-26 base</b></summary>

Before this fork moved onto its current base, the same work went into the
other codebases above. What carried over is in the groups above; the rest is
in this repository's history and comes over as the current base turns out to
need it.

- **Draws no longer skipped on NVIDIA**: NVIDIA caps the view heap below what
  the game asks for, and thousands of draws a frame were dropped. The pool of
  descriptor slots was reworked until almost none were.
- **Menus, loading screens and subtitles on Series S** (black until then) and
  **faces that move**, made to work on this card.
- **White, hazy rooms explained**: the game's ray tracing ran with its
  structure builder off, so every ray missed. The builder was made to run on
  NVIDIA, and the draws dropped for it went from thousands a frame to one.
- **The intro video without flicker**: its frames came out of order.
- **Memory compares moved to the card**: 11 to about 22 fps on the base of the
  time. The current base itself was chosen by measurement: the same rooms went
  from 15-17 fps to 26-30, at a higher resolution.

</details>

801 pull requests from 261 contributors merged so far (as of 2026-11-30):
[the full list](https://github.com/trustno1-coder/VIctory-NVIDIA/pulls?q=is%3Apr+is%3Amerged).

### The base since 2026-11-26: foxhound

On 2026-11-26 this fork moved onto
[readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound)
(`02fc18a`, GPL-3.0-or-later). On the same PC it ran the same rooms at close to
twice the frame rate of what this fork had, at a higher resolution, so its
tree is now this one's, with its history kept, and this fork's own additions
are on top. What foxhound is and how it got there is in its own README, kept as
[docs/README-nvidia.md](docs/README-nvidia.md); its measurements are in
[docs/findings.md](docs/findings.md).

What foxhound brings:

- the Series X profile at a native 2560x1440;
- DLSS Super Resolution and DLSS Frame Generation through NVIDIA Streamline,
  loaded when the game runs (nothing of NVIDIA's is needed to build);
- an estimate of indirect light and of reflections in place of the title's ray
  tracing, and fewer stalls at scene cuts.

What this fork has on top of it is under
[What this fork brings](#what-this-fork-brings) above.

## Where it stands

Tested on one PC: Windows 11, Ryzen 7 9800X3D, 64 GB RAM, **GeForce RTX 5070
12 GB**; the title's Xbox Series build v1.0.2.1, Series X profile, 2560x1440
output, DLSS Quality. Frame rates are the layer's own count, in the opening
rooms.

| | |
|---|---|
| Opening rooms | mostly 26-30 frames a second rendered (33-38 ms a frame) |
| Frame generation | 2x to 6x on top of that: by Streamline's own count, exactly 2, 4 and 6 frames shown for each one rendered |
| Device losses, crashes | none in the measured runs |
| Before this base (Series S, 720p to 1080p by DLSS) | 15-17 frames a second in the same rooms |

foxhound's own measurements, on an RTX 4070 SUPER, are in its README.

What is known to be wrong:

- **No ray tracing.** The title's own is off (`VICTORY_BVH_BUILDER=1`, or the
  menu's RAY TRACING, turns it on: slow and with a broken picture on this
  base). An estimate stands in for indirect light and reflections.
- **Frame generation needs room in the card's memory.** The layer fills the
  card with textures up to its budget; with frame generation on from the start
  the launcher holds a fifth of the budget back (a little less while it is only
  ready), so a few more textures can come late. Switched on from the menu on a
  full 12 GB card it can still say that memory is past the budget; it then
  runs, perhaps unevenly.
- **Frames are only generated while the game's window has the focus**, and
  about a second passes after a change before they come.
- **The first run of every new build stutters** while the driver compiles
  pipelines (foxhound's README, *Warming up*, says how to make them ahead).
- "SAVE AND RESTART NOW" can leave the old game's process behind without a
  window; it goes when the PC restarts.
- What foxhound lists as wrong (the heat-haze pass left out, hitches in
  cutscenes) applies here too.

## How to run it

You need Windows 10 or 11 (x64), a CPU with AVX2, 32 GB of RAM or more, an
SSD, an NVIDIA GeForce RTX card with a recent driver (RTX 40 or later for frame
generation, with hardware-accelerated GPU scheduling on; more than 2x needs an
RTX 50), [Rust](https://rustup.rs) (the toolchain is pinned), the Visual Studio
Build Tools with "Desktop development with C++", and **your own dump** of the
title's Xbox Series build v1.0.2.1 (the folder with
`game_scarlett_master.exe`).

The translated shaders need a D3D12 runtime and GPU driver that support Shader
Model 6.6 with directly indexed descriptor heaps. Parts of the world drawn with
mesh shaders also require GPU support (`D3D12_OPTIONS7`). GeForce RTX 20 series
and later have this feature. GeForce GTX 10 series cards lack it even with the
Agility SDK installed.

```powershell
git clone https://github.com/trustno1-coder/VIctory-NVIDIA
cd VIctory-NVIDIA
copy victory.example.toml victory.toml      # then set game_dir to your dump's folder, outside this one
.\Get-NVIDIA-DLSS.cmd                        # once: NVIDIA's DLSS and frame generation files, about 70 MB
.\Get-D3D12.cmd                              # once, Windows 10 only: Microsoft's newer Direct3D 12 runtime, about 22 MB
scripts\play-nvidia.ps1 -Exe 'D:\Games\MyDump\game_scarlett_master.exe'
```

The first start builds the layer (a few minutes). `Get-NVIDIA-DLSS.cmd` gets
NVIDIA's files from
[NVIDIA-RTX/Streamline](https://github.com/NVIDIA-RTX/Streamline) into
`nvidia-sdk\` (git-ignored). They are NVIDIA's, under NVIDIA's licences, which
are saved beside them; this repository does not carry them and may not. Nothing
is downloaded unless you run that file; `VICTORY_STREAMLINE_DIR` names another
folder if you have the Streamline SDK already.

`scripts\play-nvidia.ps1` is the launcher for a build of your own; its options:

| Option | What |
|---|---|
| *(none)* | Series X profile, 2560x1440, DLSS Quality, no frame rate cap, frame generation ready but off |
| `-FrameGen`, `-FrameGenX 4` | frame generation on from the start, 2 to 6 frames shown for each one rendered |
| `-Dlss off` / `dlaa` / `balanced` / `performance` | the title's own upscaling, or another DLSS mode |
| `-Fps 60` | a frame rate cap (30 is the title's own) |
| `-SeriesS` | the Series S profile: 1280x720 inside, faster, softer |
| `-Res 1080to1440` / `4k` | scene at 1080p upscaled by the title / the stock 3840x2160 output |
| `-FrameGenReady` | frame generation made ready but off, so the F1 menu can switch it while playing (costs frame rate: ready, frames go through Streamline's swap chain; without it, a change in F1 takes effect at the next start) |
| `-FgType auto` / `dlss` / `fsr` | which frame generation (see the top of this page); FSR 3's DLLs from `VICTORY_FIDELITYFX_DIR`, else `amd-sdk\FidelityFX\bin` here |
| `-Preload` | every shader and the pipelines of earlier runs made before the game starts (once per build or driver; what is done is kept), with a progress window over the title's own splash screen: the step, how far it is, about how long is left, and Skip (or Esc) to start the game at once |
| `-Splash <file or URL>` / `-NoPreloadWindow` | another picture behind the preload's window (a URL is fetched once into `%LOCALAPPDATA%\victory\splash`) / the preload's progress in the console only |
| `-Build diag` | the diagnostics build (slower; captures, timelines, recording time in the F3 panel) |
| `-More @{VICTORY_X='1'}`, `-More VICTORY_X=1` | add or override any switch (the second form where a hashtable cannot be written: PLAY_FRAMEGEN.cmd) |

The script reads F1 settings from `victory-settings.txt` in `VICTORY_HOME`
when set, or in the repository folder by default. Rename that file to restore
the script defaults. To switch to full screen, start the game and run
`.\scripts\fullscreen.ps1` in another window. Alt+Enter toggles borderless
full screen; exclusive full screen isn't used. The launcher prints its
log path at startup. Run `victory.exe config` to see the active save directory.

`Play-MyRig.cmd` (`scripts\play-rig.ps1`) is a wrapper around `victory.exe play`
that checks the PC first (commit room, a game process left behind, fast and slow
cores, the card's memory) and picks the settings for it. Its `-Summary` turns a
run's log into frame rate, stalls and memory numbers, so settings can be compared.
See [docs/rig-launcher.md](docs/rig-launcher.md).

If the menu works but loading a scene closes the game, see the
[Windows memory troubleshooting guide](docs/windows-memory.md). It shows how
to check memory on systems with 32 GB of RAM or GPUs with 8 GB of VRAM.

## How it works, and the findings

- [docs/README-nvidia.md](docs/README-nvidia.md): foxhound's own README
  (set-up by hand, warming up, its switches).
- [docs/troubleshooting.md](docs/troubleshooting.md): common errors and what
  to do about them.
- [docs/architecture.md](docs/architecture.md): the layer's parts.
- [docs/findings.md](docs/findings.md): measurements behind the choices.
- [docs/dlss.md](docs/dlss.md): DLSS and Frame Generation.
- [docs/unified-memory-classes.md](docs/unified-memory-classes.md): copy-back
  by memory class (opt-in switches that skip copying back what the title does
  not read).
- [docs/linux-proton.md](docs/linux-proton.md): building on Linux and first
  runs under Proton (experimental).
- [docs/fork-ray-tracing.md](docs/fork-ray-tracing.md): the title's ray tracing
  and the light estimate.
- [docs/asset-policy.md](docs/asset-policy.md): what may and may not be in this
  repository.
- [docs/crash-addresses.md](docs/crash-addresses.md): the stops seen most often,
  by their address in `crashes.log`, with what is known of each.

## Credits

A tree of other people's work with a little on top; the history is kept.

- **[foxhound](https://github.com/readmet3xt-lab/foxhound)** by
  readmet3xt-lab: the base of this fork since 2026-11-26, and through it:
- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and
  the shader recompiler.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**,
  **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**,
  **[codec-d/cool_fox](https://github.com/codec-d/cool_fox)**,
  **[DexNom/VIctory](https://github.com/DexNom/VIctory)**,
  **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**
  and the others foxhound's README names.
- Everyone who sent pull requests to this fork before the move; that work is
  in the history, on the branch that was `main` until then.
- Testing save sharing (F1 > EXPORT SAVE / IMPORT SAVE) with their own saves, in
  [discussion #520](https://github.com/trustno1-coder/VIctory-NVIDIA/discussions/520):
  [DueTonight](https://github.com/DueTonight) and
  [mikan123pro](https://github.com/mikan123pro).
- NVIDIA Streamline, DLSS and Reflex are NVIDIA's; they are loaded at run time
  from a folder you supply.
- Much of this fork's code was written with
  [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory and foxhound. See [LICENSE](LICENSE); the one file
that is not covered is named in [docs/asset-policy.md](docs/asset-policy.md).
