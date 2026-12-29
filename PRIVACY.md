# Privacy Policy

Shutterpane runs entirely on your Windows PC.

- **No network listener or uploads.** The desktop app, system tray resident, live recording overlay, and `screen` CLI do not open listening ports, phone home, collect telemetry, or upload captures.
- **No third-party analytics.** There are no crash reporters, tracking pixels, or external fonts loaded by the app or the presentation website.
- **Audio starts off.** Microphone and system audio capture are disabled by default. Audio is recorded only when you turn on **Mic** and/or **System** before starting a recording (using Windows default devices unless you pick specific endpoints). You can mute the microphone live during recording with `Ctrl+Shift+M` or the HUD mute button.
- **Local storage only.**
  - Preferences (`settings.json`) stay in `%LOCALAPPDATA%\Shutterpane`.
  - Screenshots save to the folder you pick (or stay only in the clipboard when copied).
  - Recordings and retained recovery sessions (`.screen-work\<session>`) stay beside the output MP4 folder until you delete them.
- **Redaction boundaries.** In the screenshot overlay, `Noise` and `Solid` replace the covered source pixels in exported images. `Mosaic` is a visual effect only and can reveal underlying text. Live recording annotations sit above the desktop and do not redact underlying video pixels.
- **System tray listener.** Shutterpane runs `Shutterpane.exe --tray` locally in the background for `Print Screen` and `Shift+Print Screen` via Win32 `RegisterHotKey`, and registers `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Shutterpane` by default so it starts at sign-in. You can toggle **Start with Windows** in the hub or tray menu, exit from the tray, or uninstall at any time from Windows Apps settings or `uninstall-desktop.ps1`.
