# Shutterpane User Guide

Shutterpane captures Windows screenshots, annotates regions with vector markup, lets you draw live while recording video, pins reference images above other windows, and writes crash-recoverable MP4 recordings.

## Quick start

1. Run `Shutterpane.exe` (or open Shutterpane from the Start Menu).
2. Press **Print Screen** to open the capture overlay and drag a region.
3. Choose **Copy** (`Ctrl+C`), **Save** (`Ctrl+S`), **Save as...** (`Ctrl+Shift+S`), **Pin** (`Ctrl+P`), or **Record** (`Ctrl+R`).

When Shutterpane opens, it starts a lightweight tray listener in the notification area so `Print Screen` and `Shift+Print Screen` stay ready after you close the hub, just like Lightshot. Only **Exit Shutterpane** in the tray menu closes the background listener.

The hub shows live hotkey status (`Print Screen ready · Running in tray`), a **Start with Windows** checkbox (using `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Shutterpane`), and a **Fix Print Screen** button if another app holds the key. The tray right-click menu also includes **Start with Windows**.

## Screenshot overlay shortcuts

| Shortcut | Action |
| --- | --- |
| `Print Screen` | Open area screenshot overlay (when tray resident is running) |
| `Shift+Print Screen` | Open overlay pre-selected to the primary monitor |
| `V` `P` `L` `A` `R` `O` `H` `T` `B` `N` | Switch tool (Select, Pen, Line, Arrow, Rectangle, Ellipse, Highlight, Text, Redact, Step) |
| `Shift` + drag | Snap Line or Arrow to 45 degrees; constrain Rectangle or Ellipse to 1:1 |
| `Mouse Wheel` | Resize active text font size or stroke width |
| `Ctrl+A` | Select the full desktop |
| `Ctrl+C` | Copy annotated region to clipboard |
| `Ctrl+S` / `Ctrl+Shift+S` | Save timestamped PNG / open Save As dialog |
| `Ctrl+R` | Start recording the selected region |
| `Ctrl+P` | Pin selection as an always-on-top window |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo markup edit |
| `Delete` / `Backspace` | Delete selected mark |
| `Esc` | Commit text, close popover, clear selection, or cancel capture |

### Text labels, colors, and redaction

- Press **T** to place a text label. Pick Segoe UI, Segoe Bold, Georgia, or Consolas from the font menu, or choose one of five ink/background presets. Double-click a label in **Select** (`V`) mode to edit it. Drag the right edge handle to wrap text or the bottom-right corner handle to resize.
- Click the color dot to open the HSV picker. **Apply** sets the current color, **Add** saves a swatch to the front of the palette, and **Reset** restores defaults.
- Press **B** to mask sensitive screenshot pixels. Use **Noise** or **Solid** to replace source pixels in the exported image. **Mosaic** is a visual effect only and is not private. Live recording annotations do not redact video.

## Recording with live annotations

Area and Full Screen recordings launch a compact vertical **Side HUD Rail** beside the recording frame (or pinned inside the right edge when full screen). Windows excludes the rail, its color/style drawer, and the draw-mode border from the recorded video using `WDA_EXCLUDEFROMCAPTURE`.

By default, recording starts in **Interact** mode so clicks pass straight through to your desktop apps while any marks remain visible in both the screen and the MP4.

### Drawing while recording

1. Click any tool icon on the side rail or press **`Ctrl+Shift+D`** to enter **Draw** mode. A thin mint frame marks the active drawing area (hidden from the video).
2. Draw arrows, rectangles, ellipses, freehand pen strokes, highlights, numbered steps, or click **T** to type text labels directly over the live video.
   - `Shift` + drag snaps lines/arrows to 45 degrees and squares/circles to 1:1.
   - `Mouse Wheel` adjusts active text size or stroke width.
   - `Enter` adds a new line inside a text label; `Ctrl+Enter` or clicking outside commits it.
   - `Ctrl+V` pastes text into an active label.
3. Click **Color** or the **size pill** on the rail to open a side drawer for the HSV color picker, font face, text themes, fill opacity, or highlighter style (`Line`, `Box`, `Freehand`).
4. Click **Interact** or press **`Esc`** to pass clicks back to your apps while keeping your marks on screen and in the recording.
5. Use **Undo** (`Ctrl+Z`), **Redo** (`Ctrl+Y`), the **eye icon** to temporarily hide/show marks from the recording, or **Clear all** (`Ctrl+Shift+X`, undoable with `Ctrl+Z`).
6. Click **Stop** on the side rail. Shutterpane hides the live overlay, finalizes audio and video, verifies the MP4 with FFprobe and a full decode, and returns to the hub.

Note: Window-specific recording (`gdigrab -i title=...`) captures only the target window's graphics surface, so live desktop annotations are available for **Area** and **Full Screen** recordings. Window mode displays the compact horizontal Stop pill.

### Audio, devices, mute, and recovery

- Audio defaults to **Off**. Toggle **Mic** and **System** independently in the hub, in the screenshot overlay right before **Record**, or in the area-record bar. Selections persist across sessions.
- Turning **Mic** or **System** on in the hub reveals device dropdowns listing active Windows microphones and playback outputs (defaulting to **Windows default**), with a refresh button. If a saved device is unplugged, its label stays visible as disconnected.
- During recording, click the microphone button on the side rail (or Window recording pill) or press **`Ctrl+Shift+M`** to mute and unmute your mic live without breaking audio/video sync.
- If a requested audio device fails, Shutterpane stops with an error instead of silently recording silence.
- Recordings write fragmented MP4 segments and PCM WAV audio under `.screen-work\<session>` beside the output folder.
- If a recording is interrupted by a crash or power loss, click **Recover...** in the hub and select the retained `capture.json` file to salvage a new verified MP4 without overwriting originals.

## Pinned captures

Press `Ctrl+P` in the overlay to pin the selection above other windows. Scroll the mouse wheel to zoom between 25% and 400%. Right-click to copy, save, reset zoom to 100%, or close. Double-click or press `Esc` to close.

## Print Screen key setup

If Windows opens Snipping Tool instead of Shutterpane when you press **Print Screen**:

- In the installer, check **Disable Windows Snipping Tool on Print Screen so Shutterpane claims the key**.
- Or open **Windows Settings > Accessibility > Keyboard** and turn off **Use the Print screen key to open screen capture**.
- From a source checkout, run `.\install-desktop.ps1 -ClaimPrintScreen`.

## Command-line interface (`screen`)

The portable ZIP and installer include a self-contained `bin\screen.cmd` that uses the bundled Python 3.12 runtime and FFmpeg/FFprobe. No separate installs are required.

```powershell
screen doctor --print-json
screen windows --print-json
screen audio-devices --print-json
screen screenshot --region 0 0 640 360 --output "C:\Captures\region.png" --print-json
screen record --duration 10 --fps 30 --audio both --mic-device "USB Mic" --output "C:\Captures\demo.mp4" --print-json
screen annotate "C:\Captures\screen.png" --spec "C:\Captures\notes.json" --output "C:\Captures\review.png" --print-json
screen recover "C:\Captures\.screen-work\SESSION" -o "C:\Captures\recovered.mp4" --print-json
```

All automated commands refuse to overwrite existing files and return structured JSON with `--print-json`.
