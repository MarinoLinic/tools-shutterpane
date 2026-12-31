<p align="center">
  <img src="assets/shutterpane.svg" alt="Shutterpane icon" width="88">
</p>

<h1 align="center">Shutterpane</h1>

<p align="center">
  Fast Windows region screenshots, vector markup, live recording annotations, and recoverable MP4 capture.<br>
  Includes a self-contained desktop app, resident Print Screen tray icon, and scriptable <code>screen</code> CLI.
</p>

<p align="center">
  <a href="https://github.com/MarinoLinic/tools-shutterpane/releases/download/v0.2.5/Shutterpane-Setup-0.2.5-x64.exe"><strong>Download Installer (.exe)</strong></a>
  · <a href="https://github.com/MarinoLinic/tools-shutterpane/releases/download/v0.2.5/Shutterpane-0.2.5-windows-x64.zip">Portable ZIP</a>
  · <a href="https://marinolinic.github.io/tools-shutterpane/">Website</a>
  · <a href="docs/GUIDE.md">User Guide</a>
  · <a href="AI_USAGE.md">CLI Docs</a>
  · <a href="https://github.com/MarinoLinic/tools-shutterpane/releases">Releases</a>
</p>

<p align="center">
  <a href="https://github.com/MarinoLinic/tools-shutterpane/actions/workflows/ci.yml"><img src="https://github.com/MarinoLinic/tools-shutterpane/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.0-blue.svg" alt="License: MITNC-1.0"></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-26303d" alt="Windows 10/11 x64">
</p>

![Shutterpane showcase: region capture, live recording markup, and desktop hub](site/assets/shutterpane-showcase.png)

**[New in 0.2.5](CHANGELOG.md):** Fixed a flash and lost keyboard focus when handing off from the Hub to the screenshot or recording-area overlay. The tray reserves captures from request through completion, paints the first frame before showing the overlay once, grants foreground activation so `Esc` works immediately, and ignores repeat capture requests while active.

**[0.2.4](CHANGELOG.md):** Nearly 10x smaller self-contained install with no lost features: installer `68.80 MB -> 9.62 MB`, portable ZIP `93.31 MB -> 10.35 MB`, unpacked app `~229 MB -> 23.19 MB` (`Shutterpane.exe` `9.73 MB -> 5.40 MB` via direct `skrifa`/`tiny-skia` rendering, `opt-level = "z"`, and `lto = "fat"`; custom minimal UCRT64 FFmpeg 8.1 `197.42 MB -> 8.61 MB`; trimmed embeddable Python 3.12 `21.46 MB -> 8.83 MB`). Tracked repo size also dropped `8.87 MB -> 2.41 MB` by removing duplicate PNGs and losslessly recompressing screenshots.

**[0.2.3](CHANGELOG.md):** Faster across the board: native Rust WASAPI audio enumeration and capture (replacing PowerShell/csc startup), warm tray reuse when capturing from the hub, reusable GDI capture buffers with 64-bit BGRA/RGBA swizzle, zero-clone fast lossless PNG saving, incremental live-drawing pixmap reuse, adaptive recording startup (2.5x faster), and single-pass video-only finalize with zero-copy atomic publish.

**[0.2.2](CHANGELOG.md):** Independent **Mic** and **System** audio toggle pills in the hub, screenshot overlay, and area-record bar, active WASAPI microphone and playback device pickers in the hub (plus `screen audio-devices`, `--mic-device`, and `--system-device`), and a live microphone mute button (`Ctrl+Shift+M`) on the recording HUD.

**[0.2.1](CHANGELOG.md):** Shutterpane runs in the background system tray like Lightshot, starts at Windows sign-in via the standard Run key, claims `Print Screen` from Snipping Tool by default, shows live hotkey status with a 1-click **Fix Print Screen** button in the hub, and warns via tray notification if another app holds `Print Screen`.

**[0.2.0](CHANGELOG.md):** Draw arrows, shapes, highlights, numbered steps, and text directly onto Area and Full Screen recordings from a side rail that stays out of the video. Both the installer and portable ZIP bundle Python 3.12 and FFmpeg/FFprobe.

## Features

| | |
| --- | --- |
| [![Shutterpane capture overlay with markup tools and selection actions](site/assets/screenshots/shutterpane-overlay.png)](site/assets/screenshots/shutterpane-overlay.png) | [![Shutterpane live recording markup with excluded side rail](site/assets/screenshots/shutterpane-live-recording.png)](site/assets/screenshots/shutterpane-live-recording.png) |
| **Screenshot markup.** Press **Print Screen**, drag a box, resize with eight handles, and annotate with arrows, freehand pen, shapes, highlights, numbered steps, and styled text labels. Export 1:1 lossless PNGs with `Ctrl+S` or copy with `Ctrl+C`. | **Live recording annotations.** Toggle Draw mode with **`Ctrl+Shift+D`** or click any tool on the side rail. Marks appear live in the MP4 while the rail, drawers, and draw border stay excluded from capture. Press **`Esc`** to pass clicks back to your apps. |
| [![Shutterpane desktop hub](site/assets/screenshots/shutterpane-hub.png)](site/assets/screenshots/shutterpane-hub.png) | [![Shutterpane redaction tool](site/assets/screenshots/shutterpane-redact.png)](site/assets/screenshots/shutterpane-redact.png) |
| **Recoverable MP4 recording.** Capture an area, primary display, or window at 15, 24, 30, or 60 fps. Toggle **Mic** and **System** independently, pick specific WASAPI input/output devices, mute the mic live with **`Ctrl+Shift+M`**, and salvage interrupted sessions from `.screen-work` fragments. | **Redaction and pinned captures.** In screenshots, **Noise** and **Solid** replace covered source pixels (`Mosaic` is visual only). Press **`Ctrl+P`** to pin any selection above other windows and zoom with the scroll wheel. |

Saved screenshots and recordings also share `screen annotate` for crops, timed marks, and point-focused camera zoom:

| Before | With point-focused zoom |
| --- | --- |
| [![Full frame before annotations](site/assets/screenshots/annotation-before.png)](site/assets/screenshots/annotation-before.png) | [![Annotated frame during point-focused zoom](site/assets/screenshots/annotation-zoom.png)](site/assets/screenshots/annotation-zoom.png) |

## Installation

Shutterpane runs on 64-bit Windows 10 (version 2004+) and Windows 11. Both release downloads are self-contained and require no separate Python or FFmpeg install.

- **[Per-user Installer (.exe)](https://github.com/MarinoLinic/tools-shutterpane/releases/download/v0.2.5/Shutterpane-Setup-0.2.5-x64.exe)** (9.62 MB) installs into `%LOCALAPPDATA%\Programs\Shutterpane`, starts in the background tray at Windows sign-in, and claims `Print Screen` from Snipping Tool by default (both toggleable in setup or in the hub). Optional desktop shortcut and `screen` CLI PATH entry.
- **[Portable ZIP](https://github.com/MarinoLinic/tools-shutterpane/releases/download/v0.2.5/Shutterpane-0.2.5-windows-x64.zip)** (10.35 MB) runs straight from any folder. Opening `Shutterpane.exe` keeps the tray listener active in the background; toggle **Start with Windows** in the hub or tray menu anytime.

The GitHub release binaries are unsigned, so Windows SmartScreen may show an unknown publisher prompt. Verify your download against the published [SHA256SUMS.txt](https://github.com/MarinoLinic/tools-shutterpane/releases/download/v0.2.5/SHA256SUMS.txt):

```powershell
Get-FileHash .\Shutterpane-Setup-0.2.5-x64.exe -Algorithm SHA256
```

If another app holds **Print Screen**, Shutterpane shows a tray warning and a **Fix Print Screen** button in the hub (or right-click the tray icon).

## Shortcuts

### Screenshot overlay

The Hub uses the resident tray for area capture, full-screen capture, and recording-area selection. If the tray cannot pick up the request, the Hub opens a standalone overlay.

| Shortcut | Action |
| --- | --- |
| `Print Screen` / `Shift+Print Screen` | Area capture / primary monitor pre-selected (tray resident) |
| `V` `P` `L` `A` `R` `O` `H` `T` `B` `N` | Select, Pen, Line, Arrow, Rect, Ellipse, Highlight, Text, Redact, Step |
| `Shift` + drag | Snap Line/Arrow to 45 degrees; constrain Rect/Ellipse to 1:1 |
| `Mouse Wheel` | Resize text font size or stroke width |
| `Ctrl+A` / `Ctrl+C` | Select full screen / copy annotated selection |
| `Ctrl+S` / `Ctrl+Shift+S` | Save timestamped PNG / Save As dialog |
| `Ctrl+R` / `Ctrl+P` | Record selected area / pin selection on screen |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo edit |
| `Delete` / `Backspace` | Delete selected mark |
| `Esc` | Commit text, close popover, clear selection, or cancel |

### Live recording side rail

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+D` | Toggle Draw / Interact (pass-through) mode |
| `Ctrl+Shift+M` | Mute / unmute microphone while recording |
| `V` `P` `L` `A` `R` `O` `H` `T` `N` | Pick live markup tool (while in Draw mode) |
| `Enter` / `Ctrl+Enter` | New line / commit text label |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo live mark |
| `Ctrl+Shift+X` | Clear all marks (undoable) |
| `Esc` | Commit text, clear selection, or return to Interact mode |

Window recording uses the compact horizontal Stop pill because `gdigrab` window capture reads only the target window surface rather than desktop overlays.

## Under the hood

- **Shared vector renderer.** Screenshot export composites 1:1 RGBA crops directly with `skrifa` and `tiny-skia`. Live recording renders the same vector primitives onto a transparent premultiplied BGRA Win32 layered window (`UpdateLayeredWindow`) captured directly by FFmpeg.
- **Excluded capture chrome.** The recording side rail, color/style drawers, and active draw-mode border apply `WDA_EXCLUDEFROMCAPTURE` so controls stay out of the recorded MP4.
- **Shared recording and recovery engine.** Both the Rust desktop app and `screen` CLI drive one Python pipeline (`screen_tools.py`, `recording_recovery.py`, `recording_audio.py`) over `record-bridge`. Recordings write fragmented MP4 segments and PCM WAVs and verify streams with FFprobe and a full decode before publication.
- **Local-only privacy.** No telemetry, no network listeners, no cloud uploads. Preferences live in `%LOCALAPPDATA%\Shutterpane\settings.json`. Read [PRIVACY.md](PRIVACY.md) for details.

## CLI quick start

```powershell
screen doctor --print-json
screen windows --print-json
screen audio-devices --print-json
screen screenshot --region 0 0 640 360 --output "C:\Captures\region.png" --print-json
screen record --duration 10 --fps 30 --audio both --mic-device "USB Mic" --output "C:\Captures\demo.mp4" --print-json
screen annotate "C:\Captures\screen.png" --spec "C:\Captures\notes.json" --output "C:\Captures\review.png" --print-json
screen recover "C:\Captures\.screen-work\SESSION" -o "C:\Captures\recovered.mp4" --print-json
```

Commands keep the caller's working directory and refuse to overwrite existing files. See [AI_USAGE.md](AI_USAGE.md), [ANNOTATIONS.md](ANNOTATIONS.md), [HANDOFFS.md](HANDOFFS.md), and [docs/RECORDING_RECOVERY.md](docs/RECORDING_RECOVERY.md).

## Build from source

Prerequisites: Rust 1.95+, Python 3.12, FFmpeg and FFprobe on `PATH` (optional when running packaged bundles).

```powershell
git clone https://github.com/MarinoLinic/tools-shutterpane.git
cd tools-shutterpane
.\install-desktop.ps1
```

| Task | Command |
| --- | --- |
| Rust lint and unit tests | `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked --lib` |
| Python tests | `py -3.12 -X utf8 -m unittest discover -s tests -v` |
| Build portable ZIP (bundles Python + FFmpeg) | `.\tools\package-release.ps1` |
| Compile per-user Inno Setup `.exe` | `.\tools\build-installer.ps1` |
| Uninstall local checkout install | `.\uninstall-desktop.ps1` |

See [VERIFICATION.md](VERIFICATION.md) for live Windows capture verification and reproducible UI review renders.

## License and third-party notices

Shutterpane source code and icon use the [MITNC-1.0](LICENSE) license. Release bundles also include Python 3.12.10 (`PSF-2.0`), FFmpeg 8.1 (`GPL-2.0-or-later`, with x264, libwebp, and zlib), and Rust dependency notices in `THIRD_PARTY_NOTICES.txt`.
