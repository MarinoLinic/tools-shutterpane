# Changelog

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
