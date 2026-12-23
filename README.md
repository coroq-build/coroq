<p align="center">
  <img src="docs/assets/brand/coroq-logo-hover.gif" width="720" alt="Coroq">
</p>

<p align="center">
  <b>Console compatibility runtime for Windows x64, written in Rust on DirectX 12.</b><br>
  <sub>Fork of Kelvaroq.</sub>
</p>

> [!NOTE]
> Coroq contains no game. It runs only a game you own, from your own lawful copy of its Xbox Series version.
> Coroq never supplies, downloads or changes game files.

**On this page:** [About](#about) · [Highlights](#highlights) · [Requirements](#requirements) · [Install](#install) · [Updates](#updates) · [License](#license)

## About

Coroq runs a game made for the Xbox Series consoles on a Windows PC, from the files of a copy you own. The engine loads
the game's x86-64 executable into its own process and runs it natively, unchanged. It implements on Windows the system
libraries the game calls, carries out the console's Direct3D 12 work with the PC's Direct3D 12, and translates the
game's shaders to DXIL.

Coroq is a fork of Kelvaroq.

Around the engine, the launcher prepares each game, checks the PC and keeps settings, saves and results. An overlay
controls the game while it runs, and a command line tool with a local MCP server gives scripts and AI clients the same
work, always with the player's consent.

**What Coroq is not**

- **Not a game.** The repository and the packages hold nothing from any game: see the asset policy.
- **Not a source of games.** You bring the Xbox Series version of a game you own, in a folder of your PC.
- **Not affiliated** with any console maker or game publisher.

## Highlights

| Area | What it does |
| --- | --- |
| **Engine** | Runs the game's own x86-64 code natively and implements the console's system libraries on Windows. A Direct3D 12 graphics layer, a shader translator from the console's GFX10 code to DXIL, and crash-safe, content-addressed pipeline caches. Ray tracing, DLSS, FSR and XeSS upscaling, frame generation, NVIDIA Reflex and HDR. DLSS 5 is experimental and off by default; it is unofficial on the GeForce RTX 40 series, where it is confirmed on an RTX 4090. Series X and Series S console modes. |
| **Launcher** | A library, then a page per game: its settings, its performance, its saves and its mods. Shaders prepared before play, PC checks (Resizable BAR, memory speed, graphics timeout, storage, conflicting software) and a preset chosen for the graphics card, with its reasons. Saves copied before and after each session. In nine languages. |
| **In game** | **F10** opens the menu: quick settings first, then graphics, display, controls, sound, the overlay and the system, from the keyboard, the mouse or a controller. **F9** shows the FPS in large figures, the time of the last frames, what limits the FPS and the VRAM; pressed again, it shows the details. **F12** takes screenshots. |
| **Command line and MCP** | `coroq-cli` runs the launcher's work without its window, with text, JSON, table or CSV output and documented exit codes. `coroq-cli mcp` is a local MCP server on standard input and output: it opens no network listener, and every change asks the player first and keeps a backup. |
| **Benchmark** | A scripted camera flies the same six zones at noon and at 22:00 on every PC. Three measures (your settings, a fixed graphics card measure, a fixed processor measure), repeated runs, comparisons and setting sweeps. Results stay on your PC. |
| **Diagnostics** | Every error starts with a code and says how to repair it (`coroq-cli explain <code>`). The crash card names the module at fault, and a diagnostics report is a ZIP that stays on your PC until you share it. |

<p align="center">
  <img src="docs/assets/screens/launcher.png" width="820" alt="The launcher, on its Library page">
</p>

<p align="center">
  <img src="docs/assets/screens/f10.png" width="820" alt="The in-game menu, on its Quick settings page">
</p>

<p align="center">
  <img src="docs/assets/screens/f9-advanced.png" width="492" alt="The performance panel, advanced view">
  <img src="docs/assets/screens/f9.png" width="326" alt="The performance panel, simple view">
</p>

<p align="center">
  <sub>The games and figures in these pictures are samples.</sub>
</p>

What each version changes is in the release notes, with the measured figures and the hardware they come from. The
changelog adds the technical detail.

## Requirements

| | Minimum |
| --- | --- |
| **Game** | The Xbox Series version of a game you own, in a folder of this PC. |
| **Windows** | Windows 10 21H2 (build 19044) or later, 64-bit. Windows 11 is recommended. |
| **Processor** | x86-64 with AVX2 (x86-64-v3). 6 cores or more are recommended. |
| **Memory** | 16 GB of RAM is recommended. A game asks for about 34 GB, RAM and paging file together: leave the paging file managed by Windows. |
| **Graphics card** | Direct3D 12 with Shader Model 6.6 and mesh shaders: NVIDIA GeForce RTX 20 series, AMD Radeon RX 6000 series, Intel Arc, or newer. 8 GB of VRAM or more is recommended. |

The launcher checks all of this on its first start, then in **Settings › This PC**, and says what is missing.

Coroq is developed on GeForce RTX cards. Its maintainers have not played on a real AMD Radeon or Intel Arc card yet: if
you have one, tell us how it runs.

## Install

[View all releases](../../releases)

| Platform | Download | Run |
|----------|----------|-----|
| **Windows x64** | [Coroq-x64.7z](../../releases) | Run installer → launch Coroq |

- Coroq's programs are not code-signed, so Windows SmartScreen may ask for confirmation: **More info › Run anyway**.
- After installing, in the launcher, add the folder of your game, apply the recommended settings and press **Play**.

Coroq keeps its settings, logs and reports in `%APPDATA%\Coroq`, and its saves, shader caches and mods in
`%LOCALAPPDATA%\Coroq`.

## Updates

Coroq updates itself. The launcher downloads a new version, usually only the files that changed, checks it against its
published SHA-256 and installs it when you restart the launcher. In **Settings › Updates**, **New versions** can also be
set to **Only tell me** or **Do not check**, and **Go back** returns to the version before, with nothing to download.
Your saves, settings and prepared shaders stay.

## License

Coroq is free software, licensed under the **GNU General Public License v3.0 or later**: see LICENSE.

- Parts of Coroq are derived from other free software projects, listed with their authors and licenses in
  `engine/NOTICE` and `launcher/NOTICE`. Where a part comes from a GPL-3.0-only project, builds that contain it are
  distributed under GPL-3.0.
- Third-party components keep their own licenses: see `THIRD_PARTY.md` and `licenses/` in `engine/`, `launcher/` and
  `bin/`.
- `launcher/research/` is licensed under GPL-2.0-or-later (its LICENSE).
- The BCPack format tables in `engine/crates/coroq-formats/src/bcpack-tables.bin` are not covered by the repository's
  license: see the asset policy.

**Trademarks.** The GPL-3.0 grants no rights to the Coroq name, logo or visual identity (additional terms under
section 7(e), in `NOTICE`). Xbox and Xbox Series are trademarks of the Microsoft group of companies; other names are
trademarks of their owners. Coroq is an independent project, not affiliated with or endorsed by them.
