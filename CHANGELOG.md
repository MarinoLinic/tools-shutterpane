# Changelog

## 0.2.0 - 2026-12-29

- **Live recording annotations.** Area and Full Screen recordings now show a vertical side HUD rail excluded from the captured video (`WDA_EXCLUDEFROMCAPTURE`). Draw arrows, boxes, ellipses, pen strokes, highlights, numbered steps, and typed text labels directly onto the recorded video via a click-through layered canvas.
- **Interact and Draw modes.** Recording starts in Interact mode so clicks pass through to your apps while marks stay visible. Toggle Draw mode from the side rail or with `Ctrl+Shift+D`, return to Interact with `Esc`, toggle mark visibility with the eye icon, undo/redo edits, and clear all marks with `Ctrl+Shift+X` (undoable).
- **Side drawers for recording style.** Reuse the screenshot overlay's HSV color picker, 8-swatch palette, font selector, 5 paired text themes, fill opacity, and highlighter styles while recording.
- **Self-contained Windows distributables.** Ship a per-user Inno Setup installer (`Shutterpane-Setup-0.2.0-x64.exe`) and portable archive (`Shutterpane-0.2.0-windows-x64.zip`) bundling Python 3.12.10 embeddable, FFmpeg 8.1 / FFprobe, `screen` CLI, user guide, privacy policy, and third-party notices.
- **Bundled runtime resolution.** Installed and portable builds resolve `engine\screen_tools.py`, `runtime\python\python.exe`, and `runtime\ffmpeg\ffmpeg.exe` / `ffprobe.exe` automatically and default recordings to `Videos\Shutterpane`.
- **GitHub Pages presentation site.** Added a zero-CDN static presentation site under `site/` with an interactive browser annotation playground.

## 0.1.0 - 2026-12-20

- Initial public release under MITNC-1.0 with native Rust screenshot capture, vector markup, pixel redaction (`Noise`/`Solid`), pinned captures, resident `Print Screen` tray listener, WASAPI audio capture, fragmented MP4 recovery, and `screen` CLI.
