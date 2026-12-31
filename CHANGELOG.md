# Changelog

## 0.2.5 - 2026-12-31

- Fixed a flash and lost keyboard focus when handing off from the Hub to the screenshot or recording-area overlay. The tray reserves captures from request through completion, paints the first frame before showing the overlay once, grants foreground activation so Esc works immediately, and ignores repeat capture requests while active.

## 0.2.4 - 2026-12-30

Nearly 10x smaller self-contained distributables with zero removed features:

| Artifact | 0.2.3 | 0.2.4 | Change |
| --- | --- | --- | --- |
| Installer (`.exe`) | 68.80 MB | 9.62 MB | -86.0% (7.15x smaller) |
| Portable (`.zip`) | 93.31 MB | 10.35 MB | -88.9% (9.02x smaller) |
| Unpacked total | ~229 MB | 23.19 MB | -89.9% (~9.9x smaller) |
| `Shutterpane.exe` | 9.73 MB | 5.40 MB | -44.5% |
| `runtime\ffmpeg\` | 197.42 MB | 8.61 MB | -95.6% (22.9x smaller) |
| `runtime\python\` | 21.46 MB | 8.83 MB | -58.9% |
| Git tracked tree | 8.87 MB | 2.41 MB | -72.8% |

- **Direct `skrifa` + `tiny-skia` text rendering.** Removed `resvg`, `usvg`, `fontdb`, duplicate `skrifa 0.49`, `eframe`'s embedded `default_fonts`, and unused `image` `ico` feature; switched `[profile.release]` to `opt-level = "z"` and `lto = "fat"`. Added Linux system font fallback probing in `TextFont::bytes()`.
- **Custom minimal FFmpeg 8.1 build (`tools/build-minimal-ffmpeg.ps1`).** Replaced BtbN's 197.42 MB build with an MSYS2 UCRT64 shared build (`--disable-everything --enable-small --enable-gpl --enable-libx264 --enable-libwebp --enable-zlib`) keeping SIMD assembly and every codec, demuxer, muxer, protocol, and filter used by Shutterpane and its test suite. Wired into `tools/package-release.ps1` and `.github/workflows/release.yml`, with updated `GPL-2.0-or-later`, `x264`, `libwebp`, and `zlib` notices.
- **Trimmed embeddable Python 3.12 runtime.** Removed unused OpenSSL, SQLite, XML, GUI, networking, and stdlib packages from `runtime\python` while keeping `_ctypes.pyd`, `_decimal.pyd`, `_uuid.pyd`, and Central European encodings (`cp1250`, `cp852`). Expanded `package-release.ps1`'s stripped-`PATH` smoke test to verify `doctor`, `windows`, `audio-devices`, all 7 engine imports, `annotate` with zoom, `review`, and `chat-preview` (WebP and MP4).
- **Deduplicated and losslessly recompressed screenshots.** Removed duplicate `docs/screenshots/` copies and `site/assets/app-icon.png`, pointed `README.md` at `site/assets/`, and losslessly recompressed all tracked PNGs (4.06 MB to 1.48 MB, verified bit-for-bit identical RGBA).

## 0.2.3 - 2026-12-30

- **Native Rust WASAPI audio.** Replaced the PowerShell/C# runtime compilation path with direct Win32 COM WASAPI enumeration and capture inside `Shutterpane.exe` (`--audio-devices` and `--capture-audio`). The hub lists audio devices in-process instead of spawning Python and PowerShell, and `screen audio-devices` delegates to `Shutterpane.exe` automatically when present (keeping PowerShell with a content-hashed DLL cache as fallback).
- **Warm hub capture and faster desktop grabs.** Clicking **Capture Area**, **Full Screen**, or **Select Area & Record** in the hub now reuses the resident tray overlay when running instead of spawning a cold child process. Desktop `BitBlt` reuses a thread-local GDI DIB buffer and uses 64-bit pair swizzling for BGRA/RGBA conversion.
- **Zero-clone screenshot export.** Empty selections skip unpremultiplication and use row-by-row slice copy; PNG saving uses fast lossless `Sub` filtering directly from the buffer without cloning (JPEG and lossless WebP avoid cloning too).
- **Incremental live-overlay rendering.** While dragging a new live recording mark, the overlay keeps committed marks cached in a persistent pixmap and composites only the active draft stroke directly into the Win32 layered DIB surface.
- **Faster recording start and finalize.** Replaced the fixed 500 ms startup sleep with an adaptive poll (`588 ms -> 234 ms` on 1080p30 test capture), tightened `record-bridge` polling to 100 ms, combined strict source decode and faststart remux into one FFmpeg pass for untrimmed video-only recordings, and switched same-volume publication to zero-copy atomic rename/link (with cross-volume copy fallback).

## 0.2.2 - 2026-12-29

- **Mic and System audio toggles.** Replaced the 4-way audio dropdown with independent **Mic** and **System** toggle pills in the hub, quick icon toggles beside **Record** in the screenshot overlay, and **Mic** / **System** pills in the area-record bar. Audio still defaults off and persists across sessions.
- **WASAPI audio device picker.** Enabling **Mic** or **System** reveals device dropdowns for active Windows microphones and playback outputs (defaulting to Windows default, with a refresh button and disconnected-device labels). Added `screen audio-devices --print-json` plus `--mic-device` and `--system-device` flags on `record` and `review`.
- **Live microphone mute.** Added a mute/unmute button and global `Ctrl+Shift+M` hotkey on both the side HUD rail and the window-recording pill. Muting writes silence while keeping WASAPI draining packets so audio stays synchronized with video.

## 0.2.1 - 2026-12-29

- **Always-on background tray like Lightshot.** Opening Shutterpane now starts the background tray resident for both installed and portable builds, and closing the hub keeps `Print Screen` active until you choose **Exit Shutterpane** from the tray.
- **Standard Windows startup and default Print Screen claim.** Both the installer and `install-desktop.ps1` register `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Shutterpane` (cleaning up legacy `Startup\Shutterpane.lnk` entries) and disable Windows Snipping Tool's Print Screen override by default.
- **Hotkey status, 1-click fix, and tray warning.** The hub now shows live `Print Screen` status, a **Start with Windows** toggle, and a **Fix Print Screen** button when Snipping Tool or another app holds the key. The tray menu also adds **Start with Windows** and **Fix Print Screen**, and shows a one-time warning balloon if `Print Screen` remains blocked after sign-in.
- **Cleaner packaging cache.** `tools/package-release.ps1` now caches downloaded Python and FFmpeg archives under `%TEMP%\shutterpane-release-cache` instead of inside the repository checkout.

## 0.2.0 - 2026-12-29

- **Live recording annotations.** Area and Full Screen recordings now show a vertical side HUD rail excluded from the captured video (`WDA_EXCLUDEFROMCAPTURE`). Draw arrows, boxes, ellipses, pen strokes, highlights, numbered steps, and typed text labels directly onto the recorded video via a click-through layered canvas.
- **Interact and Draw modes.** Recording starts in Interact mode so clicks pass through to your apps while marks stay visible. Toggle Draw mode from the side rail or with `Ctrl+Shift+D`, return to Interact with `Esc`, toggle mark visibility with the eye icon, undo/redo edits, and clear all marks with `Ctrl+Shift+X` (undoable).
- **Side drawers for recording style.** Reuse the screenshot overlay's HSV color picker, 8-swatch palette, font selector, 5 paired text themes, fill opacity, and highlighter styles while recording.
- **Self-contained Windows distributables.** Ship a per-user Inno Setup installer (`Shutterpane-Setup-0.2.0-x64.exe`) and portable archive (`Shutterpane-0.2.0-windows-x64.zip`) bundling Python 3.12.10 embeddable, FFmpeg 8.1 / FFprobe, `screen` CLI, user guide, privacy policy, and third-party notices.
- **Bundled runtime resolution.** Installed and portable builds resolve `engine\screen_tools.py`, `runtime\python\python.exe`, and `runtime\ffmpeg\ffmpeg.exe` / `ffprobe.exe` automatically and default recordings to `Videos\Shutterpane`.
- **GitHub Pages presentation site.** Added a zero-CDN static presentation site under `site/` with an interactive browser annotation playground.

## 0.1.0 - 2026-12-20

- Initial public release under MITNC-1.0 with native Rust screenshot capture, vector markup, pixel redaction (`Noise`/`Solid`), pinned captures, resident `Print Screen` tray listener, WASAPI audio capture, fragmented MP4 recovery, and `screen` CLI.
