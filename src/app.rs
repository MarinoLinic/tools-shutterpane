use crate::{
    annotations::{Annotation, HighlightStyle, SelectionRect, TextFont, Tool},
    icons::{self, Icon},
    live_overlay::{LIVE_TOOLS, LiveAnnotationState, LiveOverlayHost},
    overlay::{
        ActivePopover, OverlayMode, OverlayOutcome, OverlayState, PickerColor, StyleTarget,
        TEXT_THEMES, build_synthetic_review_desktop, compact_icon_button, mini_swatch,
        to_color32, toolbar_frame,
    },
    platform,
    recorder_bridge::{
        AudioDeviceList, RecordStartRequest, RecorderEvent, RecordingSession, run_recover,
    },
    render::{FontCache, copy_image_to_clipboard, save_image},
    settings::{
        AUDIO_MODES, AppSettings, DEFAULT_COLOR, DELAY_CHOICES, FPS_CHOICES, HIGHLIGHT, PALETTE,
        TEXT_BG, TEXT_INK, resolve_repo_root, unique_recording_path, unique_screenshot_path,
    },
};
use anyhow::{Context, Result};
use chrono::Local;
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, Order, Rect,
    RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, ViewportBuilder,
    ViewportCommand, WindowLevel, pos2, vec2,
};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const BG: Color32 = Color32::from_rgb(18, 21, 26);
const CARD: Color32 = Color32::from_rgb(26, 30, 37);
const CTRL: Color32 = Color32::from_rgb(37, 43, 52);
const CTRL_HOVER: Color32 = Color32::from_rgb(48, 57, 68);
const BORDER: Color32 = Color32::from_rgb(56, 64, 75);
const INK: Color32 = Color32::from_rgb(242, 245, 249);
const MUTED: Color32 = Color32::from_rgb(169, 180, 193);
const ACCENT: Color32 = Color32::from_rgb(97, 226, 198);
const ACCENT_INK: Color32 = Color32::from_rgb(7, 37, 35);
const CRIMSON: Color32 = Color32::from_rgb(199, 50, 67);
const SAGE: Color32 = Color32::from_rgb(56, 184, 134);
const AMBER: Color32 = Color32::from_rgb(240, 185, 66);

const SIDE_HUD_W: f32 = 56.0;
const SIDE_HUD_H: f32 = 608.0;
const HUD_DRAWER_W: f32 = 248.0;

#[derive(Debug, Clone)]
pub enum LaunchMode {
    AudioDevices,
    CaptureAudio {
        work: PathBuf,
        mode: String,
        owner: u32,
        duration: f64,
        mic_device: Option<String>,
        system_device: Option<String>,
    },
    Hub {
        initial_record_region: Option<SelectionRect>,
        auto_start_tray: bool,
    },
    Tray,
    CaptureQuick {
        preselect_primary: bool,
        record_area: bool,
        result_file: Option<PathBuf>,
    },
    Pin {
        image_path: PathBuf,
        delete_after_load: bool,
    },
    Hud {
        pos: Option<[f32; 2]>,
        region: Option<SelectionRect>,
        side_left: bool,
        has_mic: bool,
    },
    RenderReview {
        scenario: String,
        output: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum CaptureOutcomeFile {
    Cancelled,
    Copied {
        width: u32,
        height: u32,
        preview_png: Option<PathBuf>,
    },
    Saved {
        path: PathBuf,
        width: u32,
        height: u32,
    },
    Pinned {
        width: u32,
        height: u32,
    },
    RecordRegion {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct HudState {
    elapsed: f64,
    phase: String,
    audio_label: String,
    has_mic: bool,
    mic_muted: bool,
    stopping: bool,
}

enum HudCommand {
    Stop,
    ToggleMicMute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordSource {
    Area,
    Desktop,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecentKind {
    Image,
    Video,
}

struct RecentItem {
    path: Option<PathBuf>,
    label: String,
    detail: String,
    kind: RecentKind,
    image: Option<RgbaImage>,
}

struct HudProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    cmd_rx: mpsc::Receiver<HudCommand>,
}

impl HudProcess {
    fn spawn(
        pos: (f32, f32),
        region: Option<SelectionRect>,
        side_left: bool,
        initial: &HudState,
    ) -> Result<Self> {
        let exe = std::env::current_exe().context("Locate Shutterpane executable")?;
        let mut cmd = Command::new(exe);
        cmd.arg("--hud")
            .arg("--pos")
            .arg(format!("{:.1}", pos.0))
            .arg(format!("{:.1}", pos.1));
        if let Some(r) = region {
            cmd.arg("--region")
                .arg(r.x.to_string())
                .arg(r.y.to_string())
                .arg(r.width.to_string())
                .arg(r.height.to_string())
                .arg("--side")
                .arg(if side_left { "left" } else { "right" });
        }
        if initial.has_mic {
            cmd.arg("--has-mic");
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd.spawn().context("Start floating recording HUD")?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (tx, rx) = mpsc::channel();
        if let Some(out) = stdout {
            thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    match line.trim() {
                        "stop" => {
                            let _ = tx.send(HudCommand::Stop);
                        }
                        "toggle_mic_mute" => {
                            let _ = tx.send(HudCommand::ToggleMicMute);
                        }
                        _ => {}
                    }
                }
            });
        }
        let mut hud = Self {
            child,
            stdin,
            cmd_rx: rx,
        };
        hud.update(initial);
        Ok(hud)
    }

    fn update(&mut self, state: &HudState) {
        if let Some(stdin) = &mut self.stdin
            && let Ok(line) = serde_json::to_string(state)
        {
            let _ = writeln!(stdin, "{line}");
            let _ = stdin.flush();
        }
    }
}

impl Drop for HudProcess {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct ActiveRecording {
    shade: Option<platform::RecordingShade>,
    session: Option<RecordingSession>,
    hud: Option<HudProcess>,
    elapsed: f64,
    phase: String,
    source_label: String,
    audio_label: String,
    has_mic: bool,
    mic_muted: bool,
    stopping: bool,
}

impl ActiveRecording {
    fn hud_state(&self) -> HudState {
        HudState {
            elapsed: self.elapsed,
            phase: self.phase.clone(),
            audio_label: self.audio_label.clone(),
            has_mic: self.has_mic,
            mic_muted: self.mic_muted,
            stopping: self.stopping,
        }
    }

    fn push_hud(&mut self) {
        let state = self.hud_state();
        if let Some(hud) = &mut self.hud {
            hud.update(&state);
        }
    }
}

#[derive(Debug, Clone)]
enum StatusLevel {
    Neutral,
    Recording,
    Working,
    Success,
    Error,
}

struct StatusBanner {
    level: StatusLevel,
    text: String,
}

enum BackgroundResult {
    CaptureCompleted {
        outcome: CaptureOutcomeFile,
        image: Option<RgbaImage>,
    },
    SaveCancelled,
    FolderScreenshots(PathBuf),
    FolderRecordings(PathBuf),
    Recovered(Result<PathBuf, String>),
}

pub fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/app-icon.png"))
        .expect("embedded Shutterpane icon")
}

pub fn run(mode: LaunchMode) -> Result<()> {
    match mode {
        LaunchMode::AudioDevices => {
            let devices = crate::audio::list_audio_devices()?;
            println!("{}", serde_json::to_string(&devices)?);
            return Ok(());
        }
        LaunchMode::CaptureAudio {
            work,
            mode,
            owner,
            duration,
            mic_device,
            system_device,
        } => {
            return crate::audio::run_capture_audio(
                &work,
                &mode,
                owner,
                duration,
                mic_device.as_deref(),
                system_device.as_deref(),
            );
        }
        _ => {}
    }
    platform::enable_dpi_awareness();
    if matches!(mode, LaunchMode::Tray) {
        return crate::tray::run_tray();
    }
    let settings = AppSettings::load();
    let fonts = FontCache::load();

    match mode {
        LaunchMode::AudioDevices | LaunchMode::CaptureAudio { .. } | LaunchMode::Tray => {
            unreachable!()
        }
        LaunchMode::Hub {
            initial_record_region,
            auto_start_tray,
        } => {
            #[cfg(windows)]
            if auto_start_tray {
                ensure_tray_running()?;
            }
            let _ = auto_start_tray;
            run_hub(settings, fonts, initial_record_region)
        }
        LaunchMode::CaptureQuick {
            preselect_primary,
            record_area,
            result_file,
        } => run_capture_overlay(settings, fonts, preselect_primary, record_area, result_file),
        LaunchMode::Pin {
            image_path,
            delete_after_load,
        } => run_pin_window(settings, fonts, image_path, delete_after_load),
        LaunchMode::Hud {
            pos,
            region,
            side_left,
            has_mic,
        } => run_hud_window(settings, fonts, pos, region, side_left, has_mic),
        LaunchMode::RenderReview { scenario, output } => {
            let review_settings = AppSettings {
                screenshots_dir: PathBuf::from(r"Captures\Screenshots"),
                recordings_dir: PathBuf::from(r"Captures\Recordings"),
                ..Default::default()
            };
            run_render_review(scenario, output, review_settings, fonts)
        }
    }
}

#[cfg(windows)]
fn ensure_tray_running() -> Result<()> {
    if !crate::tray::is_running() {
        spawn_self_detached(&["--tray".into()]).context("Start Shutterpane in the tray")?;
    }
    Ok(())
}

fn run_hub(
    settings: AppSettings,
    fonts: FontCache,
    initial_record_region: Option<SelectionRect>,
) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([670.0, 772.0])
            .with_min_inner_size([560.0, 560.0])
            .with_title("Shutterpane")
            .with_app_id("shutterpane")
            .with_icon(app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Shutterpane",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx, &fonts);
            Ok(Box::new(ShutterpaneApp::new_hub(
                settings,
                fonts,
                initial_record_region,
            )))
        }),
    )
    .map_err(|err| anyhow::anyhow!(err.to_string()))
}

struct CaptureOverlayApp {
    overlay: OverlayState,
    fonts: FontCache,
    settings: AppSettings,
    outcome_slot: Arc<Mutex<Option<OverlayOutcome>>>,
    presented: bool,
    painted: bool,
    finished: bool,
}

impl eframe::App for CaptureOverlayApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.finished || self.presented {
            return;
        }
        if self.painted {
            platform::show_capture_overlay("Shutterpane Area");
            self.presented = true;
        } else {
            let (vx, vy, vw, vh) = self.overlay.desktop.bounds();
            platform::position_capture_overlay("Shutterpane Area", vx, vy, vw, vh);
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.finished {
            return;
        }
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) {
            self.finished = true;
            *self.outcome_slot.lock().expect("outcome lock") = Some(OverlayOutcome::Cancel);
            platform::hide_owned_window("Shutterpane Area");
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let mut outcome = OverlayOutcome::None;
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| {
                outcome = self.overlay.show_ui(ui, &self.fonts);
            });
        if !self.painted {
            self.painted = true;
            ctx.request_repaint();
        }
        if !matches!(outcome, OverlayOutcome::None) {
            self.overlay.persist_preferences(&mut self.settings);
            let _ = self.settings.save();
            *self.outcome_slot.lock().expect("outcome lock") = Some(outcome);
            self.finished = true;
            platform::hide_owned_window("Shutterpane Area");
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

fn write_capture_result(path: &Path, payload: &CaptureOutcomeFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string(payload)?;
    std::fs::write(path, body)?;
    Ok(())
}

fn apply_preselect_primary(ov: &mut OverlayState) {
    let (px, py, pw, ph) = platform::primary_screen_rect();
    ov.selection = Some(
        SelectionRect {
            x: px,
            y: py,
            width: pw,
            height: ph,
        }
        .clamped(ov.desktop.bounds()),
    );
}

fn save_screenshot(image: &RgbaImage, settings: &AppSettings) -> Result<Option<PathBuf>> {
    let mut folder = settings.screenshots_dir.clone();
    if !settings.screenshot_folder_chosen || !folder.is_dir() {
        let mut picker = rfd::FileDialog::new().set_title("Choose where to save screenshots");
        if folder.is_dir() {
            picker = picker.set_directory(&folder);
        }
        let Some(chosen) = picker.pick_folder() else { return Ok(None) };
        folder = chosen;
    }
    let path = unique_screenshot_path(&folder, "png")?;
    save_image(image, &path)?;
    if !settings.screenshot_folder_chosen || settings.screenshots_dir != folder {
        let mut current = AppSettings::load();
        current.screenshots_dir = folder;
        current.screenshot_folder_chosen = true;
        current.save().context("Screenshot saved, but could not remember the folder")?;
    }
    Ok(Some(path))
}

fn resolve_capture_outcome(
    outcome: OverlayOutcome,
    settings: &AppSettings,
    write_preview: bool,
) -> std::result::Result<CaptureOutcomeFile, (&'static str, anyhow::Error)> {
    match outcome {
        OverlayOutcome::None | OverlayOutcome::Cancel => Ok(CaptureOutcomeFile::Cancelled),
        OverlayOutcome::Copy(image) => {
            copy_image_to_clipboard(&image).map_err(|err| ("Clipboard error", err))?;
            let preview_png = write_preview
                .then(|| {
                    let preview = std::env::temp_dir()
                        .join(format!("shutterpane-preview-{}.png", std::process::id()));
                    save_image(&image, &preview).ok().map(|()| preview)
                })
                .flatten();
            Ok(CaptureOutcomeFile::Copied {
                width: image.width(),
                height: image.height(),
                preview_png,
            })
        }
        OverlayOutcome::QuickSave(image) => {
            let Some(path) = save_screenshot(&image, settings).map_err(|err| ("Save failed", err))?
            else { return Ok(CaptureOutcomeFile::Cancelled) };
            Ok(CaptureOutcomeFile::Saved {
                path,
                width: image.width(),
                height: image.height(),
            })
        }
        OverlayOutcome::SaveDialog(image) => {
            match build_save_dialog(&settings.screenshots_dir).save_file() {
                Some(path) => {
                    save_image(&image, &path).map_err(|err| ("Save failed", err))?;
                    Ok(CaptureOutcomeFile::Saved {
                        path,
                        width: image.width(),
                        height: image.height(),
                    })
                }
                None => Ok(CaptureOutcomeFile::Cancelled),
            }
        }
        OverlayOutcome::Pin(image) => {
            spawn_pin_window(&image).map_err(|err| ("Pin failed", err))?;
            Ok(CaptureOutcomeFile::Pinned {
                width: image.width(),
                height: image.height(),
            })
        }
        OverlayOutcome::RecordRegion(sel) => Ok(CaptureOutcomeFile::RecordRegion {
            x: sel.x,
            y: sel.y,
            width: sel.width,
            height: sel.height,
        }),
    }
}

fn run_capture_overlay(
    mut settings: AppSettings,
    fonts: FontCache,
    preselect_primary: bool,
    record_area: bool,
    result_file: Option<PathBuf>,
) -> Result<()> {
    let desktop = platform::capture_virtual_desktop()
        .context("Capture virtual desktop before opening overlay")?;
    let (vx, vy, vw, vh) = desktop.bounds();
    let scale = platform::system_dpi_scale();
    let mode = if record_area {
        OverlayMode::SelectRecordArea
    } else {
        OverlayMode::Capture
    };
    let mut ov = OverlayState::new(desktop, mode, &settings);
    if preselect_primary {
        apply_preselect_primary(&mut ov);
    }

    let outcome_slot = Arc::new(Mutex::new(None));
    let slot_for_app = Arc::clone(&outcome_slot);
    let fonts_for_app = fonts.clone();
    let settings_for_app = settings.clone();
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_decorations(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_position([vx as f32 / scale, vy as f32 / scale])
            .with_inner_size([vw as f32 / scale, vh as f32 / scale])
            .with_title("Shutterpane Area")
            .with_app_id("shutterpane")
            .with_icon(app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Shutterpane Area",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx, &fonts_for_app);
            Ok(Box::new(CaptureOverlayApp {
                overlay: ov,
                fonts: fonts_for_app,
                settings: settings_for_app,
                outcome_slot: slot_for_app,
                presented: false,
                painted: false,
                finished: false,
            }))
        }),
    )
    .map_err(|err| anyhow::anyhow!(err.to_string()))?;

    settings = AppSettings::load();
    let outcome = outcome_slot
        .lock()
        .expect("outcome lock")
        .take()
        .unwrap_or(OverlayOutcome::Cancel);

    if let OverlayOutcome::RecordRegion(sel) = outcome
        && result_file.is_none()
    {
        return spawn_region_recording(sel);
    }
    match resolve_capture_outcome(outcome, &settings, result_file.is_some()) {
        Ok(payload) => {
            if let Some(rf) = &result_file {
                write_capture_result(rf, &payload)?;
            }
            Ok(())
        }
        Err((prefix, err)) => {
            if let Some(rf) = &result_file {
                write_capture_result(
                    rf,
                    &CaptureOutcomeFile::Error {
                        message: format!("{prefix}: {err}"),
                    },
                )?;
                Ok(())
            } else {
                Err(err)
            }
        }
    }
}

pub struct TrayOpenRequest {
    pub desktop: platform::CapturedDesktop,
    pub preselect_primary: bool,
    pub record_area: bool,
    pub result_file: Option<PathBuf>,
}

pub enum TrayCommand {
    Open(TrayOpenRequest),
    Exit,
}

fn spawn_self_detached(args: &[String]) -> Result<()> {
    let exe = std::env::current_exe().context("Locate Shutterpane executable")?;
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn()?;
    Ok(())
}

fn spawn_pin_window(image: &RgbaImage) -> Result<()> {
    let temp_png = std::env::temp_dir().join(format!(
        "shutterpane-pin-{}-{}.png",
        std::process::id(),
        Local::now().timestamp_millis()
    ));
    save_image(image, &temp_png)?;
    let res = spawn_self_detached(&[
        "--pin".to_string(),
        temp_png.to_string_lossy().into_owned(),
        "--temp".to_string(),
    ])
    .context("Launch pinned capture window");
    if res.is_err() {
        let _ = std::fs::remove_file(&temp_png);
    }
    res
}

fn build_save_dialog(initial_dir: &Path) -> rfd::FileDialog {
    let default_name = unique_screenshot_path(initial_dir, "png")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "Screenshot.png".into());
    let mut dialog = rfd::FileDialog::new()
        .set_title("Save screenshot")
        .set_file_name(&default_name)
        .add_filter("PNG image (lossless)", &["png"])
        .add_filter("JPEG image", &["jpg", "jpeg"])
        .add_filter("WebP image", &["webp"]);
    if initial_dir.is_dir() {
        dialog = dialog.set_directory(initial_dir);
    }
    dialog
}

fn spawn_region_recording(sel: SelectionRect) -> Result<()> {
    spawn_self_detached(&[
        "--record-region".to_string(),
        sel.x.to_string(),
        sel.y.to_string(),
        sel.width.to_string(),
        sel.height.to_string(),
    ])
}

fn dispatch_tray_outcome(outcome: OverlayOutcome, settings: AppSettings) -> Result<()> {
    match outcome {
        OverlayOutcome::None | OverlayOutcome::Cancel => {}
        OverlayOutcome::Copy(image) => {
            copy_image_to_clipboard(&image)?;
        }
        OverlayOutcome::QuickSave(image) => {
            thread::spawn(move || {
                if let Err(error) = save_screenshot(&image, &settings) {
                    show_capture_error(error);
                }
            });
        }
        OverlayOutcome::SaveDialog(image) => {
            let initial_dir = settings.screenshots_dir;
            thread::spawn(move || {
                if let Some(path) = build_save_dialog(&initial_dir).save_file()
                    && let Err(error) = save_image(&image, &path)
                {
                    show_capture_error(error);
                }
            });
        }
        OverlayOutcome::Pin(image) => {
            spawn_pin_window(&image)?;
        }
        OverlayOutcome::RecordRegion(sel) => {
            spawn_region_recording(sel)?;
        }
    }
    Ok(())
}

fn show_capture_error(error: anyhow::Error) {
    rfd::MessageDialog::new()
        .set_title("Shutterpane")
        .set_level(rfd::MessageLevel::Error)
        .set_description(format!("{error:#}"))
        .show();
}

struct TrayOverlayApp {
    rx: mpsc::Receiver<TrayCommand>,
    capture_active: Arc<AtomicBool>,
    overlay: Option<OverlayState>,
    pending_result_file: Option<PathBuf>,
    cached_tex: Option<TextureHandle>,
    fonts: FontCache,
    settings: AppSettings,
    prewarmed: bool,
    presentation: OverlayPresentation,
    should_exit: bool,
}

#[derive(PartialEq, Eq)]
enum OverlayPresentation {
    Hidden,
    AwaitingPaint,
    Ready,
    Visible,
}

impl TrayOverlayApp {
    fn close_active_overlay(&mut self, ctx: &egui::Context) {
        platform::hide_owned_window("Shutterpane Capture");
        if let Some(mut state) = self.overlay.take() {
            state.persist_preferences(&mut self.settings);
            let _ = self.settings.save();
            if let Some(tex) = state.take_texture() {
                self.cached_tex = Some(tex);
            }
        }
        self.presentation = OverlayPresentation::Hidden;
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
    }
}

impl eframe::App for TrayOverlayApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.prewarmed {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
            return;
        }
        if self.presentation == OverlayPresentation::Ready {
            self.presentation = OverlayPresentation::Visible;
            platform::show_capture_overlay("Shutterpane Capture");
        }
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                TrayCommand::Exit => {
                    self.should_exit = true;
                    self.overlay = None;
                    self.capture_active.store(false, Ordering::Release);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
                TrayCommand::Open(req) => {
                    let (vx, vy, vw, vh) = req.desktop.bounds();
                    if !platform::position_capture_overlay("Shutterpane Capture", vx, vy, vw, vh) {
                        if let Some(rf) = req.result_file {
                            let _ = write_capture_result_atomic(&rf, &CaptureOutcomeFile::Error {
                                message: "Could not position the capture overlay.".into(),
                            });
                        }
                        self.capture_active.store(false, Ordering::Release);
                        continue;
                    }
                    self.settings = AppSettings::load();
                    let mode = if req.record_area {
                        OverlayMode::SelectRecordArea
                    } else {
                        OverlayMode::Capture
                    };
                    let mut ov = OverlayState::new(req.desktop, mode, &self.settings);
                    if req.preselect_primary {
                        apply_preselect_primary(&mut ov);
                    }
                    if let Some(tex) = self.cached_tex.take() {
                        ov.set_shared_texture(tex);
                    }
                    self.overlay = Some(ov);
                    self.pending_result_file = req.result_file;
                    self.presentation = OverlayPresentation::AwaitingPaint;
                    ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
                    ctx.request_repaint();
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.should_exit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.close_active_overlay(&ctx);
            if let Some(rf) = self.pending_result_file.take() {
                let _ = write_capture_result_atomic(&rf, &CaptureOutcomeFile::Cancelled);
            }
            self.capture_active.store(false, Ordering::Release);
            return;
        }
        let Some(ov) = self.overlay.as_mut() else {
            egui::CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |_| {});
            if !self.prewarmed {
                self.prewarmed = true;
                // eframe shows its first rendered frame. Keep that warm-up offscreen.
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                ctx.request_repaint();
            }
            return;
        };

        let mut outcome = OverlayOutcome::None;
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| {
                outcome = ov.show_ui(ui, &self.fonts);
            });

        if self.presentation == OverlayPresentation::AwaitingPaint {
            // Present on the next pass, after eframe has swapped this frame.
            self.presentation = OverlayPresentation::Ready;
            ctx.request_repaint();
        }

        if !matches!(outcome, OverlayOutcome::None) {
            self.close_active_overlay(&ctx);
            if let Some(rf) = self.pending_result_file.take() {
                let payload = match resolve_capture_outcome(outcome, &self.settings, true) {
                    Ok(p) => p,
                    Err((prefix, err)) => CaptureOutcomeFile::Error {
                        message: format!("{prefix}: {err}"),
                    },
                };
                let _ = write_capture_result_atomic(&rf, &payload);
            } else if let Err(error) = dispatch_tray_outcome(outcome, self.settings.clone()) {
                show_capture_error(error);
            }
            self.capture_active.store(false, Ordering::Release);
        }
    }
}

pub fn run_tray_overlay_host(
    rx: mpsc::Receiver<TrayCommand>,
    capture_active: Arc<AtomicBool>,
    ctx_slot: Arc<Mutex<Option<egui::Context>>>,
) -> Result<()> {
    let settings = AppSettings::load();
    let fonts = FontCache::load();
    let (_vx, _vy, vw, vh) = platform::virtual_screen_rect();
    let scale = platform::system_dpi_scale();

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_decorations(false)
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(false)
            .with_position([-32000.0, -32000.0])
            .with_inner_size([vw.max(1) as f32 / scale, vh.max(1) as f32 / scale])
            .with_title("Shutterpane Capture")
            .with_app_id("shutterpane")
            .with_icon(app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Shutterpane Capture",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx, &fonts);
            *ctx_slot.lock().expect("tray ctx lock") = Some(cc.egui_ctx.clone());
            let prewarm_tex = cc.egui_ctx.load_texture(
                "shutterpane_desktop",
                egui::ColorImage::filled([vw.max(1) as usize, vh.max(1) as usize], Color32::BLACK),
                TextureOptions::NEAREST,
            );
            Ok(Box::new(TrayOverlayApp {
                rx,
                capture_active,
                overlay: None,
                pending_result_file: None,
                cached_tex: Some(prewarm_tex),
                fonts,
                settings,
                prewarmed: false,
                presentation: OverlayPresentation::Hidden,
                should_exit: false,
            }))
        }),
    )
    .map_err(|err| anyhow::anyhow!(err.to_string()))
}

enum PinSaveMsg {
    Done,
    Error(String),
}

struct PinApp {
    image: RgbaImage,
    texture: Option<TextureHandle>,
    zoom: f32,
    size_dirty: bool,
    base_size: Vec2,
    settings: AppSettings,
    save_rx: Option<mpsc::Receiver<PinSaveMsg>>,
}

impl PinApp {
    fn target_size(&self) -> Vec2 {
        vec2(
            (self.base_size.x * self.zoom).clamp(120.0, 1400.0),
            (self.base_size.y * self.zoom).clamp(80.0, 950.0),
        )
    }
}

impl eframe::App for PinApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(rx) = &self.save_rx
            && let Ok(msg) = rx.try_recv()
        {
            self.save_rx = None;
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            if let PinSaveMsg::Error(err) = msg {
                rfd::MessageDialog::new()
                    .set_title("Shutterpane Pin")
                    .set_level(rfd::MessageLevel::Error)
                    .set_description(err)
                    .show();
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.size_dirty {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(self.target_size()));
            self.size_dirty = false;
        }
        if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 1.0 {
            let factor = if scroll > 0.0 { 1.1 } else { 0.9 };
            self.zoom = (self.zoom * factor).clamp(0.25, 4.0);
            self.size_dirty = true;
        }
        let tex = self.texture.get_or_insert_with(|| {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [self.image.width() as usize, self.image.height() as usize],
                self.image.as_raw(),
            );
            ctx.load_texture("shutterpane_pin", img, TextureOptions::LINEAR)
        });
        let tex_id = tex.id();

        let mut close_now = false;
        let mut copy_now = false;
        let mut save_now = false;

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).stroke(Stroke::new(1.5, ACCENT)))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().image(
                    tex_id,
                    rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                let resp = ui.interact(
                    rect,
                    ui.scope_id().with("pin_drag"),
                    Sense::click_and_drag(),
                );
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                if resp.double_clicked() {
                    close_now = true;
                }
                resp.context_menu(|ui| {
                    if ui.button("Copy image").clicked() {
                        copy_now = true;
                        ui.close();
                    }
                    if ui.button("Save As…").clicked() {
                        save_now = true;
                        ui.close();
                    }
                    if ui.button("Reset 100%").clicked() {
                        self.zoom = 1.0;
                        self.size_dirty = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Close pin").clicked() {
                        close_now = true;
                        ui.close();
                    }
                });
                if resp.hovered() {
                    let close_rect = Rect::from_min_size(
                        pos2(rect.right() - 26.0, rect.top() + 6.0),
                        vec2(20.0, 20.0),
                    );
                    let close_resp = ui.interact(
                        close_rect,
                        ui.scope_id().with("pin_close"),
                        Sense::click(),
                    );
                    ui.painter().rect_filled(
                        close_rect,
                        5.0,
                        Color32::from_rgba_unmultiplied(20, 18, 25, 215),
                    );
                    icons::draw(ui.painter(), close_rect.shrink(3.0), Icon::Close, INK);
                    if close_resp.clicked() {
                        close_now = true;
                    }
                }
            });

        if copy_now {
            let _ = copy_image_to_clipboard(&self.image);
        }
        if save_now && self.save_rx.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
            let initial_dir = self.settings.screenshots_dir.clone();
            let image = self.image.clone();
            let (tx, rx) = mpsc::channel();
            self.save_rx = Some(rx);
            let repaint_ctx = ctx.clone();
            thread::spawn(move || {
                let dialog = build_save_dialog(&initial_dir).set_title("Save pinned screenshot");
                let msg = match dialog.save_file() {
                    Some(path) => match save_image(&image, &path) {
                        Ok(()) => PinSaveMsg::Done,
                        Err(err) => PinSaveMsg::Error(format!("Save failed: {err}")),
                    },
                    None => PinSaveMsg::Done,
                };
                let _ = tx.send(msg);
                repaint_ctx.request_repaint();
            });
        }
        if close_now {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

fn run_pin_window(
    settings: AppSettings,
    fonts: FontCache,
    image_path: PathBuf,
    delete_after_load: bool,
) -> Result<()> {
    let image = image::open(&image_path)
        .with_context(|| format!("Load pinned image {}", image_path.display()))?
        .to_rgba8();
    if delete_after_load {
        let _ = std::fs::remove_file(&image_path);
    }
    let scale = platform::system_dpi_scale();
    let w0 = (image.width() as f32 / scale).clamp(160.0, 1100.0);
    let h0 = (image.height() as f32 / scale).clamp(100.0, 800.0);

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Shutterpane Pin")
            .with_decorations(false)
            .with_always_on_top()
            .with_inner_size([w0, h0])
            .with_app_id("shutterpane")
            .with_icon(app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "Shutterpane Pin",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx, &fonts);
            Ok(Box::new(PinApp {
                image,
                texture: None,
                zoom: 1.0,
                size_dirty: false,
                base_size: vec2(w0, h0),
                settings,
                save_rx: None,
            }))
        }),
    )
    .map_err(|err| anyhow::anyhow!(err.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HudDrawer {
    None,
    Color,
    Style,
}

struct HudApp {
    state: Arc<Mutex<HudState>>,
    eof: Arc<AtomicBool>,
    excluded: bool,
    stop_sent: bool,
    has_mic: bool,
    mute_toggle_pending: Arc<AtomicBool>,
    live_state: Option<Arc<Mutex<LiveAnnotationState>>>,
    live_host: Option<LiveOverlayHost>,
    settings: AppSettings,
    drawer: HudDrawer,
    drawer_left: bool,
    rail_anchor_pos: Option<egui::Pos2>,
    last_drawer_open: bool,
    picker: PickerColor,
    prefs_saved: bool,
}

impl HudApp {
    fn persist_live_prefs(&mut self) {
        if self.prefs_saved {
            return;
        }
        if let Some(live) = &self.live_state {
            let st = live.lock().expect("live annotation lock");
            st.persist_preferences(&mut self.settings);
            let _ = self.settings.save();
            self.prefs_saved = true;
        }
    }

    fn sync_drawer_window(&mut self, ctx: &egui::Context) {
        let open = self.drawer != HudDrawer::None;
        if open == self.last_drawer_open {
            if !open
                && let Some(outer) = ctx.input(|i| i.viewport().outer_rect)
            {
                self.rail_anchor_pos = Some(outer.min);
            }
            return;
        }
        let target_w = if open {
            SIDE_HUD_W + HUD_DRAWER_W + 6.0
        } else {
            SIDE_HUD_W
        };
        if let Some(anchor) = self.rail_anchor_pos {
            let x = if self.drawer_left && open {
                (anchor.x - (HUD_DRAWER_W + 6.0)).max(0.0)
            } else {
                anchor.x
            };
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(x, anchor.y)));
        }
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(target_w, SIDE_HUD_H)));
        self.last_drawer_open = open;
        self.excluded = false;
    }
}

impl eframe::App for HudApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.eof.load(Ordering::SeqCst) {
            if let Some(host) = &self.live_host {
                host.hide_and_stop();
            }
            self.persist_live_prefs();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.eof.load(Ordering::SeqCst) {
            if let Some(host) = &self.live_host {
                host.hide_and_stop();
            }
            self.persist_live_prefs();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if !self.excluded {
            self.excluded = platform::exclude_window_from_capture_by_title("Shutterpane HUD");
        }
        let close_req = ctx.input(|i| i.viewport().close_requested());
        let snapshot = self.state.lock().expect("hud state lock").clone();
        if snapshot.stopping {
            if let Some(host) = &self.live_host {
                host.hide_and_stop();
            }
            self.persist_live_prefs();
        }
        let mut stop_clicked = false;
        let mut toggle_mute_clicked = self.mute_toggle_pending.swap(false, Ordering::AcqRel);
        if self.has_mic
            && ctx.input(|i| i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::M))
        {
            toggle_mute_clicked = true;
        }
        if let Some(live_arc) = self.live_state.clone() {
            self.sync_drawer_window(&ctx);
            let mut changed_live = false;
            let mut open_color = false;
            let mut toggle_drawer = None;
            let drawer = self.drawer;
            let drawer_left = self.drawer_left;
            let mut picker = PickerColor::new(self.picker.color().to_array());
            egui::CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    let mut st = live_arc.lock().expect("live annotation lock");
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if drawer_left
                            && drawer != HudDrawer::None
                            && draw_hud_drawer(
                                ui,
                                &mut st,
                                drawer,
                                &mut picker,
                                &mut changed_live,
                                &mut toggle_drawer,
                            )
                        {
                            open_color = true;
                        }
                        let (stop_btn, mute_btn, req_drawer) = draw_side_recording_hud(
                            ui,
                            &snapshot,
                            &mut st,
                            drawer,
                            true,
                            &mut changed_live,
                        );
                        stop_clicked |= stop_btn;
                        toggle_mute_clicked |= mute_btn;
                        if let Some(next_drawer) = req_drawer {
                            toggle_drawer = Some(next_drawer);
                        }
                        if !drawer_left
                            && drawer != HudDrawer::None
                            && draw_hud_drawer(
                                ui,
                                &mut st,
                                drawer,
                                &mut picker,
                                &mut changed_live,
                                &mut toggle_drawer,
                            )
                        {
                            open_color = true;
                        }
                    });
                });
            self.picker = picker;
            if open_color {
                let target_ink = {
                    let st = live_arc.lock().expect("live annotation lock");
                    if st.popover_target == ActivePopover::Fill {
                        if st.style_target() == StyleTarget::Text {
                            st.text_bg_color
                        } else {
                            st.shape_fill_color
                        }
                    } else {
                        st.active_ink()
                    }
                };
                self.picker = PickerColor::new(target_ink);
                self.drawer = HudDrawer::Color;
            } else if let Some(next_drawer) = toggle_drawer {
                if next_drawer == HudDrawer::Color {
                    let mut st = live_arc.lock().expect("live annotation lock");
                    st.popover_target = ActivePopover::Color;
                    self.picker = PickerColor::new(st.active_ink());
                }
                self.drawer = if self.drawer == next_drawer && !open_color {
                    HudDrawer::None
                } else {
                    next_drawer
                };
            }
            if changed_live {
                if let Some(host) = &self.live_host {
                    host.notify_update();
                }
                ctx.request_repaint();
            }
        } else {
            egui::CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    let (stop_btn, mute_btn) = draw_recording_hud_pill(ui, &snapshot);
                    stop_clicked = stop_btn;
                    toggle_mute_clicked |= mute_btn;
                });
        }
        if toggle_mute_clicked && self.has_mic && !self.stop_sent && !snapshot.stopping {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "toggle_mic_mute");
            let _ = out.flush();
        }
        if (stop_clicked || close_req) && !self.stop_sent {
            self.stop_sent = true;
            if let Ok(mut st) = self.state.lock() {
                st.stopping = true;
            }
            if let Some(host) = &self.live_host {
                host.hide_and_stop();
            }
            self.persist_live_prefs();
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "stop");
            let _ = out.flush();
        }
    }
}

fn run_hud_window(
    settings: AppSettings,
    fonts: FontCache,
    pos: Option<[f32; 2]>,
    region: Option<SelectionRect>,
    side_left: bool,
    has_mic: bool,
) -> Result<()> {
    let state = Arc::new(Mutex::new(HudState {
        audio_label: "Off".into(),
        has_mic,
        ..Default::default()
    }));
    let eof = Arc::new(AtomicBool::new(false));
    let mute_toggle_pending = Arc::new(AtomicBool::new(false));
    let state_clone = Arc::clone(&state);
    let eof_clone = Arc::clone(&eof);

    let win_size = if region.is_some() {
        [SIDE_HUD_W, SIDE_HUD_H]
    } else if has_mic {
        [384.0, 48.0]
    } else {
        [340.0, 48.0]
    };
    let mut vp = ViewportBuilder::default()
        .with_title("Shutterpane HUD")
        .with_decorations(false)
        .with_always_on_top()
        .with_resizable(false)
        .with_taskbar(false)
        .with_inner_size(win_size)
        .with_app_id("shutterpane")
        .with_icon(app_icon());
    if let Some([x, y]) = pos {
        vp = vp.with_position([x, y]);
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };

    eframe::run_native(
        "Shutterpane HUD",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx, &fonts);
            let ctx = cc.egui_ctx.clone();
            let (live_state, live_host) = if let Some(reg) = region {
                let st = Arc::new(Mutex::new(LiveAnnotationState::new(reg, &settings)));
                let host = LiveOverlayHost::start(
                    Arc::clone(&st),
                    fonts.clone(),
                    ctx.clone(),
                    has_mic,
                    Arc::clone(&mute_toggle_pending),
                )
                .ok();
                (Some(st), host)
            } else {
                (None, None)
            };
            let initial_picker = PickerColor::new(settings.default_color);
            thread::spawn(move || {
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    match line {
                        Ok(l) => {
                            if let Ok(next) = serde_json::from_str::<HudState>(&l) {
                                *state_clone.lock().expect("hud state lock") = next;
                                ctx.request_repaint();
                            }
                        }
                        Err(_) => break,
                    }
                }
                eof_clone.store(true, Ordering::SeqCst);
                ctx.request_repaint();
            });
            Ok(Box::new(HudApp {
                state,
                eof,
                excluded: false,
                stop_sent: false,
                has_mic,
                mute_toggle_pending,
                live_state,
                live_host,
                settings,
                drawer: HudDrawer::None,
                drawer_left: side_left,
                rail_anchor_pos: pos.map(|[x, y]| pos2(x, y)),
                last_drawer_open: false,
                picker: initial_picker,
                prefs_saved: false,
            }))
        }),
    )
    .map_err(|err| anyhow::anyhow!(err.to_string()))
}

fn run_render_review(
    scenario: String,
    output: PathBuf,
    settings: AppSettings,
    fonts: FontCache,
) -> Result<()> {
    let (w, h, decorations) = match scenario.as_str() {
        "overlay" | "text" | "palette" | "highlight" | "redact" | "live-recording" => {
            (1240.0, 740.0, false)
        }
        "hud" => (SIDE_HUD_W, SIDE_HUD_H, false),
        _ => (670.0, 772.0, true),
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([w, h])
            .with_decorations(decorations)
            .with_title("Shutterpane Review")
            .with_icon(app_icon()),
        ..Default::default()
    };
    let verify = output.clone();
    eframe::run_native(
        "Shutterpane Review",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx, &fonts);
            let mut app = ShutterpaneApp::new_hub(settings, fonts, None);
            app.repo_root = Some(PathBuf::from("."));
            app.review_mode = Some(ReviewCapture {
                scenario: scenario.clone(),
                output: Some(output),
                frames: 0,
            });
            app.tray_status = platform::TrayHotkeyStatus::Active;
            app.run_at_startup = true;
            match scenario.as_str() {
                "overlay" | "text" | "palette" | "highlight" | "redact" => {
                    let desktop = build_synthetic_review_desktop(1240, 740);
                    let mut st = OverlayState::new(desktop, OverlayMode::Capture, &app.settings);
                    st.setup_review_fixture(&scenario);
                    app.review_overlay = Some(st);
                }
                "live-recording" => {
                    let desktop = build_synthetic_review_desktop(1240, 740);
                    let mut st = OverlayState::new(desktop, OverlayMode::Capture, &app.settings);
                    st.selection = Some(SelectionRect {
                        x: 190,
                        y: 120,
                        width: 820,
                        height: 490,
                    });
                    st.doc.push(Annotation::Highlighter {
                        style: HighlightStyle::Line,
                        points: vec![[235.0, 232.0], [560.0, 232.0]],
                        color: [255, 214, 10, 96],
                        stroke: 8.0,
                    });
                    st.doc.push(Annotation::Rect {
                        min: [600.0, 260.0],
                        max: [950.0, 420.0],
                        color: [48, 209, 88, 255],
                        stroke: 3.5,
                        fill: Some([48, 209, 88, 36]),
                    });
                    st.doc.push(Annotation::Arrow {
                        start: [502.0, 338.0],
                        end: [596.0, 326.0],
                        color: [97, 226, 198, 255],
                        stroke: 4.5,
                    });
                    st.doc.push(Annotation::Step {
                        center: [586.0, 260.0],
                        number: 1,
                        color: [255, 59, 48, 255],
                        radius: 15.0,
                    });
                    st.doc.push(Annotation::Text {
                        pos: [235.0, 320.0],
                        max_width: 260.0,
                        fixed_width: false,
                        content: "Live callout while recording".to_string(),
                        color: [255, 255, 255, 255],
                        font: TextFont::default(),
                        font_size: 21.0,
                        bg_color: Some(TEXT_BG),
                    });
                    st.doc.selected = None;
                    app.review_overlay = Some(st);
                    let mut live = LiveAnnotationState::new(
                        SelectionRect {
                            x: 190,
                            y: 120,
                            width: 820,
                            height: 490,
                        },
                        &app.settings,
                    );
                    live.set_tool(Tool::Arrow);
                    app.review_live = Some(live);
                    app.recording = Some(ActiveRecording {
                        session: None,
                        shade: None,
                        hud: None,
                        elapsed: 14.2,
                        phase: "recording".into(),
                        source_label: "Area 820 × 490".into(),
                        audio_label: "Mic".into(),
                        has_mic: true,
                        mic_muted: false,
                        stopping: false,
                    });
                }
                "recording" => {
                    app.record_source = RecordSource::Area;
                    app.recording = Some(ActiveRecording {
                        session: None,
                        shade: None,
                        hud: None,
                        elapsed: 14.2,
                        phase: "recording".into(),
                        source_label: "Area 960 × 540".into(),
                        audio_label: "Off".into(),
                        has_mic: false,
                        mic_muted: false,
                        stopping: false,
                    });
                    app.status = StatusBanner {
                        level: StatusLevel::Recording,
                        text: "Recording Area 960 × 540 · 7 written segments".into(),
                    };
                }
                "hud" => {
                    let mut live = LiveAnnotationState::new(
                        SelectionRect {
                            x: 0,
                            y: 0,
                            width: 960,
                            height: 540,
                        },
                        &app.settings,
                    );
                    live.set_tool(Tool::Arrow);
                    app.review_live = Some(live);
                    app.recording = Some(ActiveRecording {
                        session: None,
                        shade: None,
                        hud: None,
                        elapsed: 14.2,
                        phase: "recording".into(),
                        source_label: "Area 960 × 540".into(),
                        audio_label: "Mic".into(),
                        has_mic: true,
                        mic_muted: false,
                        stopping: false,
                    });
                }
                _ => {
                    app.settings.set_audio_toggles(true, false);
                    app.audio_devices = AudioDeviceList {
                        microphones: vec![
                            crate::recorder_bridge::AudioDevice {
                                id: "mic-1".into(),
                                name: "USB Studio Microphone".into(),
                                is_default: true,
                            },
                            crate::recorder_bridge::AudioDevice {
                                id: "mic-2".into(),
                                name: "Headset Microphone".into(),
                                is_default: false,
                            },
                        ],
                        outputs: vec![crate::recorder_bridge::AudioDevice {
                            id: "out-1".into(),
                            name: "Speakers (Realtek High Definition Audio)".into(),
                            is_default: true,
                        }],
                    };
                    app.audio_devices_loaded = true;
                    app.recent.push(RecentItem {
                        path: None,
                        label: "Screenshot_20261216_120000.png".into(),
                        detail: "960 × 540 px · Copied & saved".into(),
                        kind: RecentKind::Image,
                        image: None,
                    });
                }
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|err| anyhow::anyhow!(err.to_string()))?;
    anyhow::ensure!(verify.is_file(), "Review mode did not save {}", verify.display());
    Ok(())
}

struct ReviewCapture {
    scenario: String,
    output: Option<PathBuf>,
    frames: u8,
}

fn configure_theme(ctx: &egui::Context, fonts: &FontCache) {
    fonts.apply_to_egui(ctx);
    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(10.0, 7.0);
    style.spacing.interact_size.y = 34.0;
    style.interaction.selectable_labels = false;

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.faint_bg_color = CTRL;
    v.extreme_bg_color = Color32::from_rgb(14, 13, 18);
    v.override_text_color = Some(INK);
    v.widgets.noninteractive.bg_fill = CARD;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, INK);
    v.widgets.inactive.bg_fill = CTRL;
    v.widgets.inactive.weak_bg_fill = CTRL;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, INK);
    v.widgets.hovered.bg_fill = CTRL_HOVER;
    v.widgets.hovered.weak_bg_fill = CTRL_HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, INK);
    v.widgets.active.bg_fill = Color32::from_rgb(43, 68, 76);
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    v.selection.bg_fill = Color32::from_rgb(31, 82, 77);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    style.visuals = v;
    ctx.set_global_style(style);
}

pub(crate) fn write_capture_result_atomic(path: &Path, payload: &CaptureOutcomeFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let body = serde_json::to_string(payload)?;
    std::fs::write(&tmp, body)?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(crate) struct HubCaptureRequest {
    pub preselect_primary: bool,
    pub record_area: bool,
}

impl HubCaptureRequest {
    pub fn path(pid: u32, seq: u32) -> PathBuf {
        std::env::temp_dir().join(format!("shutterpane-hub-{pid}-{seq}.request"))
    }

    pub fn result_path(path: &Path) -> PathBuf {
        path.with_extension("result")
    }
}

fn try_warm_tray_capture(seq: u32, preselect_primary: bool, record_area: bool) -> Option<BackgroundResult> {
    if !cfg!(windows) {
        return None;
    }
    let pid = std::process::id();
    let req_path = HubCaptureRequest::path(pid, seq);
    let result_path = HubCaptureRequest::result_path(&req_path);
    let _ = std::fs::remove_file(&result_path);
    let body = serde_json::to_string(&HubCaptureRequest {
        preselect_primary,
        record_area,
    })
    .ok()?;
    std::fs::write(&req_path, body).ok()?;
    if !platform::request_tray_hub_capture(pid, seq) {
        let _ = std::fs::remove_file(&req_path);
        return None;
    }
    let pickup_deadline = Instant::now() + Duration::from_secs(1);
    loop {
        if result_path.is_file() {
            break;
        }
        // The tray must remove the request before opening. If this succeeds,
        // the Hub owns the request and a late tray message cannot open it too.
        let tray_stopped = !crate::tray::is_running();
        if (tray_stopped || Instant::now() >= pickup_deadline)
            && std::fs::remove_file(&req_path).is_ok()
        {
            return None;
        }
        if tray_stopped && !result_path.is_file() {
            return Some(BackgroundResult::CaptureCompleted {
                outcome: CaptureOutcomeFile::Error {
                    message: "Shutterpane exited from the tray during capture.".into(),
                },
                image: None,
            });
        }
        thread::sleep(Duration::from_millis(10));
    }
    let raw = std::fs::read_to_string(&result_path);
    let _ = std::fs::remove_file(&result_path);
    let outcome: CaptureOutcomeFile = raw
        .map_err(|err| err.to_string())
        .and_then(|raw| serde_json::from_str(&raw).map_err(|err| err.to_string()))
        .unwrap_or_else(|err| CaptureOutcomeFile::Error {
            message: format!("Invalid capture outcome: {err}"),
        });
    let image = match &outcome {
        CaptureOutcomeFile::Copied {
            preview_png: Some(p),
            ..
        } => {
            let loaded = image::open(p).ok().map(|i| i.to_rgba8());
            let _ = std::fs::remove_file(p);
            loaded
        }
        CaptureOutcomeFile::Saved { path, .. } => image::open(path).ok().map(|i| i.to_rgba8()),
        _ => None,
    };
    Some(BackgroundResult::CaptureCompleted { outcome, image })
}

fn run_capture_child(seq: u32, preselect_primary: bool, record_area: bool) -> BackgroundResult {
    let temp_dir = std::env::temp_dir();
    let result_path = temp_dir.join(format!(
        "shutterpane-capture-{}-{seq}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&result_path);

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(err) => {
            return BackgroundResult::CaptureCompleted {
                outcome: CaptureOutcomeFile::Error {
                    message: format!("Locate Shutterpane executable: {err}"),
                },
                image: None,
            };
        }
    };

    let mut cmd = Command::new(exe);
    cmd.arg("--capture").arg("--result-file").arg(&result_path);
    if preselect_primary {
        cmd.arg("--full");
    }
    if record_area {
        cmd.arg("--record-area");
    }

    let status = match cmd.status() {
        Ok(st) => st,
        Err(err) => {
            let _ = std::fs::remove_file(&result_path);
            return BackgroundResult::CaptureCompleted {
                outcome: CaptureOutcomeFile::Error {
                    message: format!("Launch capture overlay: {err}"),
                },
                image: None,
            };
        }
    };

    let raw = std::fs::read_to_string(&result_path).ok();
    let _ = std::fs::remove_file(&result_path);

    let outcome = match raw {
        Some(text) => match serde_json::from_str::<CaptureOutcomeFile>(&text) {
            Ok(parsed) => parsed,
            Err(err) => CaptureOutcomeFile::Error {
                message: format!("Invalid capture outcome: {err}"),
            },
        },
        None => {
            if status.success() {
                CaptureOutcomeFile::Cancelled
            } else {
                CaptureOutcomeFile::Error {
                    message: format!("Capture overlay exited with code {:?}", status.code()),
                }
            }
        }
    };

    let image = match &outcome {
        CaptureOutcomeFile::Copied {
            preview_png: Some(p),
            ..
        } => {
            let loaded = image::open(p).ok().map(|i| i.to_rgba8());
            let _ = std::fs::remove_file(p);
            loaded
        }
        CaptureOutcomeFile::Saved { path, .. } => image::open(path).ok().map(|i| i.to_rgba8()),
        _ => None,
    };

    BackgroundResult::CaptureCompleted { outcome, image }
}

struct ShutterpaneApp {
    settings: AppSettings,
    fonts: FontCache,
    repo_root: Option<PathBuf>,
    root_hidden: bool,
    capture_in_flight: bool,
    capture_seq: u32,
    pending_initial_region: Option<SelectionRect>,
    review_overlay: Option<OverlayState>,
    review_live: Option<LiveAnnotationState>,
    record_source: RecordSource,
    window_titles: Vec<String>,
    selected_window: String,
    recording: Option<ActiveRecording>,
    status: StatusBanner,
    recent: Vec<RecentItem>,
    bg_rx: Option<mpsc::Receiver<BackgroundResult>>,
    bg_busy: bool,
    pending_close: bool,
    review_mode: Option<ReviewCapture>,
    logo: Option<TextureHandle>,
    tray_status: platform::TrayHotkeyStatus,
    run_at_startup: bool,
    last_tray_poll: Option<Instant>,
    audio_devices: AudioDeviceList,
    audio_devices_loaded: bool,
    audio_devices_rx: Option<mpsc::Receiver<std::result::Result<AudioDeviceList, String>>>,
    audio_devices_error: Option<String>,
}

impl ShutterpaneApp {
    fn new_hub(
        settings: AppSettings,
        fonts: FontCache,
        initial_record_region: Option<SelectionRect>,
    ) -> Self {
        let repo_root = resolve_repo_root();
        let status = if repo_root.is_some() {
            StatusBanner {
                level: StatusLevel::Neutral,
                text: "Ready".into(),
            }
        } else {
            StatusBanner {
                level: StatusLevel::Neutral,
                text: "Screenshots ready · recording engine folder not linked".into(),
            }
        };
        Self {
            settings,
            fonts,
            repo_root,
            root_hidden: false,
            capture_in_flight: false,
            capture_seq: 0,
            pending_initial_region: initial_record_region,
            review_overlay: None,
            review_live: None,
            record_source: RecordSource::Area,
            window_titles: Vec::new(),
            selected_window: String::new(),
            recording: None,
            status,
            recent: Vec::new(),
            bg_rx: None,
            bg_busy: false,
            pending_close: false,
            review_mode: None,
            logo: None,
            tray_status: platform::tray_hotkey_status(),
            run_at_startup: platform::is_run_at_startup_enabled(),
            last_tray_poll: Some(Instant::now()),
            audio_devices: AudioDeviceList::default(),
            audio_devices_loaded: false,
            audio_devices_rx: None,
            audio_devices_error: None,
        }
    }

    fn refresh_audio_devices(&mut self, ctx: &egui::Context) {
        if self.audio_devices_rx.is_some() || self.review_mode.is_some() {
            return;
        }
        let Some(repo_root) = self.repo_root.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.audio_devices_rx = Some(rx);
        self.audio_devices_error = None;
        let repaint = ctx.clone();
        thread::spawn(move || {
            #[cfg(windows)]
            let res = crate::audio::list_audio_devices().map_err(|e| e.to_string());
            #[cfg(not(windows))]
            let res = crate::recorder_bridge::list_audio_devices(&repo_root).map_err(|e| e.to_string());
            let _ = repo_root;
            let _ = tx.send(res);
            repaint.request_repaint();
        });
    }

    fn poll_audio_devices(&mut self) {
        let Some(rx) = &self.audio_devices_rx else {
            return;
        };
        if let Ok(res) = rx.try_recv() {
            self.audio_devices_rx = None;
            self.audio_devices_loaded = true;
            match res {
                Ok(list) => {
                    self.audio_devices = list;
                    self.audio_devices_error = None;
                }
                Err(err) => {
                    self.audio_devices_error = Some(err);
                }
            }
        }
    }

    fn refresh_tray_status(&mut self) {
        if self.review_mode.is_some() {
            return;
        }
        self.tray_status = platform::tray_hotkey_status();
        self.run_at_startup = platform::is_run_at_startup_enabled();
        self.last_tray_poll = Some(Instant::now());
    }

    fn hide_hub(&mut self, ctx: &egui::Context) {
        if !self.root_hidden {
            self.root_hidden = true;
            platform::hide_owned_window("Shutterpane");
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
    }

    fn show_hub(&mut self, ctx: &egui::Context) {
        self.root_hidden = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn trigger_capture(&mut self, ctx: &egui::Context, mode: OverlayMode, preselect_primary: bool) {
        if self.bg_busy || self.capture_in_flight || self.recording.is_some() {
            return;
        }
        let delay = self.settings.capture_delay_secs as u64;
        self.capture_seq = self.capture_seq.saturating_add(1);
        let seq = self.capture_seq;
        let record_area = mode == OverlayMode::SelectRecordArea;
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.bg_busy = true;
        self.capture_in_flight = true;
        // Windows grants foreground permission while this Hub still has focus.
        platform::allow_tray_capture_focus();
        self.hide_hub(ctx);

        let repaint_ctx = ctx.clone();
        thread::spawn(move || {
            platform::flush_desktop_composition();
            if delay > 0 {
                thread::sleep(Duration::from_secs(delay));
            }

            let msg = try_warm_tray_capture(seq, preselect_primary, record_area)
                .unwrap_or_else(|| run_capture_child(seq, preselect_primary, record_area));
            let _ = tx.send(msg);
            repaint_ctx.request_repaint();
        });
        ctx.request_repaint();
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        let mut messages = Vec::new();
        if let Some(rx) = &self.bg_rx {
            while let Ok(msg) = rx.try_recv() {
                messages.push(msg);
            }
        }
        if messages.is_empty() {
            return;
        }
        self.bg_busy = false;
        self.bg_rx = None;
        for msg in messages {
            match msg {
                BackgroundResult::CaptureCompleted { outcome, image } => {
                    self.capture_in_flight = false;
                    self.settings = AppSettings::load();
                    match outcome {
                        CaptureOutcomeFile::Cancelled => {
                            self.show_hub(ctx);
                        }
                        CaptureOutcomeFile::Copied { width, height, .. } => {
                            self.status = StatusBanner {
                                level: StatusLevel::Success,
                                text: format!("Copied {width} × {height} px to clipboard"),
                            };
                            self.push_recent(RecentItem {
                                path: None,
                                label: "Clipboard screenshot".into(),
                                detail: format!("{width} × {height} px"),
                                kind: RecentKind::Image,
                                image,
                            });
                            self.show_hub(ctx);
                        }
                        CaptureOutcomeFile::Saved {
                            path,
                            width,
                            height,
                        } => {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("Screenshot.png")
                                .to_string();
                            self.status = StatusBanner {
                                level: StatusLevel::Success,
                                text: format!("Saved {name}"),
                            };
                            self.push_recent(RecentItem {
                                path: Some(path),
                                label: name,
                                detail: format!("{width} × {height} px"),
                                kind: RecentKind::Image,
                                image,
                            });
                            self.show_hub(ctx);
                        }
                        CaptureOutcomeFile::Pinned { width, height } => {
                            self.status = StatusBanner {
                                level: StatusLevel::Success,
                                text: format!("Pinned {width} × {height} px capture on screen"),
                            };
                            self.show_hub(ctx);
                        }
                        CaptureOutcomeFile::RecordRegion {
                            x,
                            y,
                            width,
                            height,
                        } => {
                            self.start_recording_request(
                                ctx,
                                "desktop",
                                None,
                                Some(SelectionRect {
                                    x,
                                    y,
                                    width,
                                    height,
                                }),
                            );
                        }
                        CaptureOutcomeFile::Error { message } => {
                            self.status = StatusBanner {
                                level: StatusLevel::Error,
                                text: message,
                            };
                            self.show_hub(ctx);
                        }
                    }
                }
                BackgroundResult::SaveCancelled => {}
                BackgroundResult::FolderScreenshots(dir) => {
                    self.settings.screenshots_dir = dir;
                    self.settings.screenshot_folder_chosen = true;
                    let _ = self.settings.save();
                }
                BackgroundResult::FolderRecordings(dir) => {
                    self.settings.recordings_dir = dir;
                    let _ = self.settings.save();
                }
                BackgroundResult::Recovered(Ok(path)) => {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("recovered.mp4")
                        .to_string();
                    self.status = StatusBanner {
                        level: StatusLevel::Success,
                        text: format!("Recovered {name}"),
                    };
                    self.push_recent(RecentItem {
                        path: Some(path),
                        label: name,
                        detail: "Recovered MP4".into(),
                        kind: RecentKind::Video,
                        image: None,
                    });
                }
                BackgroundResult::Recovered(Err(err)) => {
                    self.status = StatusBanner {
                        level: StatusLevel::Error,
                        text: err,
                    };
                }
            }
        }
    }

    fn poll_recording(&mut self, ctx: &egui::Context) {
        let Some(rec) = &mut self.recording else {
            return;
        };
        let mut hud_stop = false;
        let mut hud_toggle_mute = false;
        if let Some(hud) = &rec.hud {
            loop {
                match hud.cmd_rx.try_recv() {
                    Ok(HudCommand::Stop) => hud_stop = true,
                    Ok(HudCommand::ToggleMicMute) => hud_toggle_mute = true,
                    Err(mpsc::TryRecvError::Empty) => break,
                    // Never leave an invisible recorder running if the controls exit.
                    Err(mpsc::TryRecvError::Disconnected) => {
                        hud_stop = true;
                        break;
                    }
                }
            }
        }

        let mut drained = Vec::new();
        if let Some(session) = &rec.session {
            while let Ok(ev) = session.events.try_recv() {
                drained.push(ev);
            }
        }
        let mut clear_recording = false;
        let mut recent_item = None;
        let mut hud_dirty = false;
        for ev in drained {
            match ev {
                RecorderEvent::Started { .. } => {
                    rec.phase = "recording".into();
                    self.status = StatusBanner {
                        level: StatusLevel::Recording,
                        text: format!("Recording {} · 0 segments", rec.source_label),
                    };
                    hud_dirty = true;
                }
                RecorderEvent::Progress {
                    elapsed,
                    completed_fragments,
                } => {
                    rec.elapsed = elapsed;
                    let noun = if completed_fragments == 1 {
                        "segment"
                    } else {
                        "segments"
                    };
                    self.status = StatusBanner {
                        level: StatusLevel::Recording,
                        text: format!("Recording · {} written {noun}", completed_fragments),
                    };
                    hud_dirty = true;
                }
                RecorderEvent::State(state) => {
                    rec.stopping = true;
                    rec.shade = None;
                    rec.phase = state.clone();
                    let label = match state.as_str() {
                        "verifying" => "Checking audio and video…",
                        "publishing" => "Saving verified recording…",
                        _ => "Finalizing recording…",
                    };
                    self.status = StatusBanner {
                        level: StatusLevel::Working,
                        text: label.into(),
                    };
                    hud_dirty = true;
                }
                RecorderEvent::AudioState { mic_muted } => {
                    rec.mic_muted = mic_muted;
                    hud_dirty = true;
                }
                RecorderEvent::Saved { file, warning } => {
                    if let Some(mut s) = rec.session.take() {
                        s.wait_and_cleanup();
                    }
                    let name = file
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Recording.mp4")
                        .to_string();
                    self.status = StatusBanner {
                        level: StatusLevel::Success,
                        text: match warning {
                            Some(w) => format!("Saved {name} ({w})"),
                            None => format!("Saved {name}"),
                        },
                    };
                    recent_item = Some(RecentItem {
                        path: Some(file),
                        label: name,
                        detail: format!("{} · {} fps", rec.source_label, self.settings.fps),
                        kind: RecentKind::Video,
                        image: None,
                    });
                    clear_recording = true;
                }
                RecorderEvent::Failed { error, session } => {
                    if let Some(mut s) = rec.session.take() {
                        s.wait_and_cleanup();
                    }
                    self.status = StatusBanner {
                        level: StatusLevel::Error,
                        text: match session {
                            Some(dir) => format!("{error} (session: {})", dir.display()),
                            None => error,
                        },
                    };
                    clear_recording = true;
                }
                RecorderEvent::Exited(_) => {
                    if rec.session.is_some() {
                        self.status = StatusBanner {
                            level: StatusLevel::Error,
                            text: "Recording bridge stopped unexpectedly.".into(),
                        };
                        clear_recording = true;
                    }
                }
            }
        }
        if hud_toggle_mute && rec.has_mic && !rec.stopping {
            rec.mic_muted = !rec.mic_muted;
            if let Some(session) = &mut rec.session {
                session.set_mic_muted(rec.mic_muted);
            }
            hud_dirty = true;
        }
        if hud_dirty {
            rec.push_hud();
        }
        if let Some(item) = recent_item {
            self.push_recent(item);
        }
        if clear_recording {
            self.recording = None;
            if self.pending_close {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            if !self.capture_in_flight {
                self.show_hub(ctx);
            }
        } else {
            if hud_stop {
                self.stop_active_recording();
            }
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn push_recent(&mut self, item: RecentItem) {
        self.recent.insert(0, item);
        self.recent.truncate(5);
    }

    fn start_recording_request(
        &mut self,
        ctx: &egui::Context,
        source: &str,
        window_title: Option<String>,
        region: Option<SelectionRect>,
    ) {
        if self.recording.is_some() {
            return;
        }
        let Some(repo_root) = self.repo_root.clone() else {
            self.status = StatusBanner {
                level: StatusLevel::Error,
                text: "Recording requires the Screen Tools Python checkout (screen_tools.py).".into(),
            };
            self.show_hub(ctx);
            return;
        };
        let output = match unique_recording_path(&self.settings.recordings_dir) {
            Ok(p) => p,
            Err(err) => {
                self.status = StatusBanner {
                    level: StatusLevel::Error,
                    text: err.to_string(),
                };
                self.show_hub(ctx);
                return;
            }
        };
        let source_label = if let Some(r) = region {
            format!("Area {} × {}", r.width, r.height)
        } else if let Some(t) = &window_title {
            format!("Window: {}", truncate_label(t, 26))
        } else {
            "Primary screen".into()
        };
        let audio_label = AUDIO_MODES
            .iter()
            .find(|(k, _)| *k == self.settings.audio)
            .map(|(_, v)| *v)
            .unwrap_or("Off")
            .to_string();

        let has_mic = self.settings.mic_enabled();
        let has_system = self.settings.system_audio_enabled();
        let mic_device = has_mic
            .then(|| {
                self.settings
                    .mic_device_id
                    .clone()
                    .or_else(|| self.settings.mic_device_name.clone())
            })
            .flatten();
        let system_device = has_system
            .then(|| {
                self.settings
                    .system_device_id
                    .clone()
                    .or_else(|| self.settings.system_device_name.clone())
            })
            .flatten();

        // A selected area can overlap the hub just as a full display can.
        self.hide_hub(ctx);

        let req = RecordStartRequest {
            repo_root,
            output,
            source: source.to_string(),
            window_title,
            region,
            fps: self.settings.fps,
            audio: self.settings.audio.clone(),
            mic_device,
            system_device,
        };
        match RecordingSession::start(&req) {
            Ok(session) => {
                let mut rec = ActiveRecording {
                    session: Some(session),
                    shade: region.and_then(platform::RecordingShade::show),
                    hud: None,
                    elapsed: 0.0,
                    phase: "preparing".into(),
                    source_label: source_label.clone(),
                    audio_label,
                    has_mic,
                    mic_muted: false,
                    stopping: false,
                };
                let live_region = if let Some(r) = region {
                    Some(r)
                } else if source == "desktop" {
                    let (px, py, pw, ph) = platform::primary_screen_rect();
                    Some(SelectionRect {
                        x: px,
                        y: py,
                        width: pw,
                        height: ph,
                    })
                } else {
                    None
                };
                let (hud_pos, side_left) = recording_hud_layout(live_region);
                match HudProcess::spawn(hud_pos, live_region, side_left, &rec.hud_state()) {
                    Ok(hud) => rec.hud = Some(hud),
                    Err(_) => {
                        rec.shade = None;
                        self.show_hub(ctx); // Keep Stop accessible.
                    }
                }
                self.recording = Some(rec);
                self.status = StatusBanner {
                    level: StatusLevel::Working,
                    text: format!("Starting {source_label}…"),
                };
                ctx.request_repaint();
            }
            Err(err) => {
                self.status = StatusBanner {
                    level: StatusLevel::Error,
                    text: format!("Could not start recording: {err}"),
                };
                self.show_hub(ctx);
            }
        }
    }

    fn stop_active_recording(&mut self) {
        if let Some(rec) = &mut self.recording
            && !rec.stopping
        {
            rec.stopping = true;
            rec.shade = None;
            rec.phase = "finalizing".into();
            if let Some(session) = &mut rec.session {
                session.stop();
            }
            rec.push_hud();
            self.status = StatusBanner {
                level: StatusLevel::Working,
                text: "Finalizing recording…".into(),
            };
        }
    }

    fn browse_folder(&mut self, ctx: &egui::Context, for_recordings: bool) {
        if self.bg_busy || self.capture_in_flight {
            return;
        }
        let current = if for_recordings {
            self.settings.recordings_dir.clone()
        } else {
            self.settings.screenshots_dir.clone()
        };
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.bg_busy = true;
        let repaint = ctx.clone();
        thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(if for_recordings {
                "Choose recordings folder"
            } else {
                "Choose screenshots folder"
            });
            if current.is_dir() {
                dialog = dialog.set_directory(&current);
            }
            if let Some(dir) = dialog.pick_folder() {
                let _ = tx.send(if for_recordings {
                    BackgroundResult::FolderRecordings(dir)
                } else {
                    BackgroundResult::FolderScreenshots(dir)
                });
            } else {
                let _ = tx.send(BackgroundResult::SaveCancelled);
            }
            repaint.request_repaint();
        });
    }

    fn start_recovery(&mut self, ctx: &egui::Context) {
        if self.bg_busy || self.capture_in_flight || self.recording.is_some() {
            return;
        }
        let Some(repo_root) = self.repo_root.clone() else {
            self.status = StatusBanner {
                level: StatusLevel::Error,
                text: "Recovery requires the Screen Tools Python checkout.".into(),
            };
            return;
        };
        let work_dir = self.settings.recordings_dir.join(".screen-work");
        let start_dir = if work_dir.is_dir() {
            work_dir
        } else {
            self.settings.recordings_dir.clone()
        };
        let rec_dir = self.settings.recordings_dir.clone();
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.bg_busy = true;
        self.status = StatusBanner {
            level: StatusLevel::Working,
            text: "Choose capture.json to recover…".into(),
        };
        let repaint = ctx.clone();
        thread::spawn(move || {
            let mut manifest_dialog = rfd::FileDialog::new()
                .set_title("Choose retained capture.json")
                .add_filter("Capture session", &["json"]);
            if start_dir.is_dir() {
                manifest_dialog = manifest_dialog.set_directory(&start_dir);
            }
            let Some(manifest) = manifest_dialog.pick_file() else {
                let _ = tx.send(BackgroundResult::SaveCancelled);
                repaint.request_repaint();
                return;
            };
            let Some(session_dir) = manifest.parent().map(Path::to_path_buf) else {
                let _ = tx.send(BackgroundResult::Recovered(Err("Invalid session folder.".into())));
                repaint.request_repaint();
                return;
            };
            let mut out_dialog = rfd::FileDialog::new()
                .set_title("Save recovered recording")
                .set_file_name("recovered-recording.mp4")
                .add_filter("MP4 video", &["mp4"]);
            if rec_dir.is_dir() {
                out_dialog = out_dialog.set_directory(&rec_dir);
            }
            let Some(output_mp4) = out_dialog.save_file() else {
                let _ = tx.send(BackgroundResult::SaveCancelled);
                repaint.request_repaint();
                return;
            };
            let res = run_recover(&repo_root, &session_dir, &output_mp4).map_err(|e| e.to_string());
            let _ = tx.send(BackgroundResult::Recovered(res));
            repaint.request_repaint();
        });
    }

    fn show_hub_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(Margin::same(18)))
            .show(ui, |ui| scroll.show(ui, |ui| {
                // Header strip: brand icon + title + Capture Delay.
                ui.horizontal(|ui| {
                    let logo = self.logo.get_or_insert_with(|| {
                        let icon = app_icon();
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [icon.width as usize, icon.height as usize], &icon.rgba,
                        );
                        ctx.load_texture("shutterpane-logo", image, TextureOptions::LINEAR)
                    });
                    ui.image((logo.id(), vec2(36.0, 36.0)));
                    ui.add_space(4.0);
                    ui.label(RichText::new("Shutterpane").size(20.0).strong().color(INK));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            for &secs in DELAY_CHOICES.iter().rev() {
                                let label = if secs == 0 {
                                    "Now".into()
                                } else {
                                    format!("{secs}s")
                                };
                                let selected = self.settings.capture_delay_secs == secs;
                                if pill_toggle(ui, &label, selected).clicked() {
                                    self.settings.capture_delay_secs = secs;
                                    let _ = self.settings.save();
                                }
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new("Delay").size(12.0).color(MUTED));
                        });
                    });
                });

                ui.add_space(8.0);

                // Hero Capture Bar.
                ui.horizontal(|ui| {
                    let avail = ui.available_width();
                    let primary_w = (avail * 0.62).max(240.0);
                    let secondary_w = (avail - primary_w - 8.0).max(150.0);

                    if hero_button(
                        ui,
                        vec2(primary_w, 54.0),
                        Icon::Crop,
                        "Capture Area",
                        "Print Screen",
                        true,
                    ) {
                        self.trigger_capture(&ctx, OverlayMode::Capture, false);
                    }
                    if hero_button(
                        ui,
                        vec2(secondary_w, 54.0),
                        Icon::Fullscreen,
                        "Full Screen",
                        "Shift + Print Screen",
                        false,
                    ) {
                        self.trigger_capture(&ctx, OverlayMode::Capture, true);
                    }
                });

                ui.add_space(8.0);

                // Background tray & Print Screen hotkey status strip.
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(
                        1.0,
                        match self.tray_status {
                            platform::TrayHotkeyStatus::HotkeyBlocked { .. } => AMBER,
                            _ => BORDER,
                        },
                    ))
                    .corner_radius(9)
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (dot, label) = match self.tray_status {
                                platform::TrayHotkeyStatus::Active => {
                                    (SAGE, "Print Screen ready · Running in tray")
                                }
                                platform::TrayHotkeyStatus::HotkeyBlocked {
                                    snipping_tool_enabled: true,
                                } => (AMBER, "Print Screen held by Snipping Tool"),
                                platform::TrayHotkeyStatus::HotkeyBlocked {
                                    snipping_tool_enabled: false,
                                } => (AMBER, "Print Screen held by another app"),
                                platform::TrayHotkeyStatus::TrayStopped => {
                                    (MUTED, "Background tray stopped")
                                }
                            };
                            let d = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover()).0;
                            ui.painter().circle_filled(d.center(), 4.2, dot);
                            ui.label(RichText::new(label).size(12.2).color(INK));

                            match self.tray_status {
                                platform::TrayHotkeyStatus::HotkeyBlocked { .. } => {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Fix Print Screen")
                                                    .size(11.5)
                                                    .color(ACCENT_INK)
                                                    .strong(),
                                            )
                                            .fill(AMBER)
                                            .min_size(vec2(0.0, 24.0)),
                                        )
                                        .clicked()
                                    {
                                        match platform::claim_print_screen_from_snipping_tool() {
                                            Ok(()) => {
                                                thread::sleep(Duration::from_millis(120));
                                                self.refresh_tray_status();
                                                if matches!(
                                                    self.tray_status,
                                                    platform::TrayHotkeyStatus::HotkeyBlocked { .. }
                                                ) {
                                                    self.status = StatusBanner {
                                                        level: StatusLevel::Working,
                                                        text: "Snipping Tool disabled. Another app still holds Print Screen.".into(),
                                                    };
                                                } else {
                                                    self.status = StatusBanner {
                                                        level: StatusLevel::Success,
                                                        text: "Print Screen claimed and ready.".into(),
                                                    };
                                                }
                                            }
                                            Err(err) => {
                                                self.status = StatusBanner {
                                                    level: StatusLevel::Error,
                                                    text: format!("Could not update Print Screen: {err}"),
                                                };
                                            }
                                        }
                                    }
                                }
                                platform::TrayHotkeyStatus::TrayStopped => {
                                    if ui
                                        .add(
                                            egui::Button::new(RichText::new("Start Tray").size(11.5))
                                                .min_size(vec2(0.0, 24.0)),
                                        )
                                        .clicked()
                                    {
                                        if let Err(err) =
                                            spawn_self_detached(&["--tray".into()])
                                        {
                                            self.status = StatusBanner {
                                                level: StatusLevel::Error,
                                                text: format!("Could not start tray: {err}"),
                                            };
                                        } else {
                                            thread::sleep(Duration::from_millis(250));
                                            self.refresh_tray_status();
                                        }
                                    }
                                }
                                platform::TrayHotkeyStatus::Active => {}
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut startup = self.run_at_startup;
                                if ui
                                    .checkbox(
                                        &mut startup,
                                        RichText::new("Start with Windows").size(12.0).color(MUTED),
                                    )
                                    .changed()
                                {
                                    match platform::set_run_at_startup(startup) {
                                        Ok(()) => {
                                            self.run_at_startup = startup;
                                        }
                                        Err(err) => {
                                            self.status = StatusBanner {
                                                level: StatusLevel::Error,
                                                text: format!("Startup update failed: {err}"),
                                            };
                                        }
                                    }
                                }
                            });
                        });
                    });

                ui.add_space(8.0);

                // Recording Surface Card.
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(10)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        let is_recording = self.recording.is_some();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Screen Recording").size(14.5).strong().color(INK));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_enabled_ui(!is_recording, |ui| {
                                    for (src, label) in [
                                        (RecordSource::Window, "Window"),
                                        (RecordSource::Desktop, "Full Screen"),
                                        (RecordSource::Area, "Area"),
                                    ] {
                                        if pill_toggle(ui, label, self.record_source == src).clicked()
                                        {
                                            self.record_source = src;
                                            if src == RecordSource::Window {
                                                self.window_titles =
                                                    platform::visible_window_titles();
                                                if !self
                                                    .window_titles
                                                    .contains(&self.selected_window)
                                                {
                                                    self.selected_window = self
                                                        .window_titles
                                                        .first()
                                                        .cloned()
                                                        .unwrap_or_default();
                                                }
                                            }
                                        }
                                    }
                                });
                            });
                        });

                        if self.record_source == RecordSource::Window {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Window").size(12.5).color(MUTED));
                                ui.add_enabled_ui(!is_recording, |ui| {
                                    let combo_w = (ui.available_width() - 40.0).max(160.0);
                                    egui::ComboBox::from_id_salt("window_picker")
                                        .width(combo_w)
                                        .selected_text(truncate_label(
                                            if self.selected_window.is_empty() {
                                                "No visible window selected"
                                            } else {
                                                &self.selected_window
                                            },
                                            52,
                                        ))
                                        .show_ui(ui, |ui| {
                                            for title in &self.window_titles {
                                                ui.selectable_value(
                                                    &mut self.selected_window,
                                                    title.clone(),
                                                    title,
                                                );
                                            }
                                        });
                                    let (rr, rresp) =
                                        ui.allocate_exact_size(vec2(30.0, 28.0), Sense::click());
                                    ui.painter().rect_filled(
                                        rr,
                                        6.0,
                                        if rresp.hovered() { CTRL_HOVER } else { CTRL },
                                    );
                                    icons::draw(ui.painter(), rr.shrink(5.0), Icon::Refresh, INK);
                                    if rresp.on_hover_text("Refresh visible windows").clicked() {
                                        self.window_titles = platform::visible_window_titles();
                                        if !self.window_titles.contains(&self.selected_window) {
                                            self.selected_window = self
                                                .window_titles
                                                .first()
                                                .cloned()
                                                .unwrap_or_default();
                                        }
                                    }
                                });
                            });
                        }

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(!is_recording, |ui| {
                                ui.label(RichText::new("FPS").size(12.5).color(MUTED));
                                for &fps in FPS_CHOICES {
                                    if pill_toggle(
                                        ui,
                                        &fps.to_string(),
                                        self.settings.fps == fps,
                                    )
                                    .clicked()
                                    {
                                        self.settings.fps = fps;
                                        let _ = self.settings.save();
                                    }
                                }
                                ui.add_space(12.0);
                                ui.label(RichText::new("Audio").size(12.5).color(MUTED));
                                let mut mic_on = self.settings.mic_enabled();
                                let mut sys_on = self.settings.system_audio_enabled();
                                if audio_toggle_pill(
                                    ui,
                                    if mic_on { Icon::Mic } else { Icon::MicOff },
                                    "Mic",
                                    mic_on,
                                    "Record microphone voice input",
                                ) {
                                    mic_on = !mic_on;
                                    self.settings.set_audio_toggles(mic_on, sys_on);
                                    let _ = self.settings.save();
                                    if mic_on && !self.audio_devices_loaded {
                                        self.refresh_audio_devices(&ctx);
                                    }
                                }
                                if audio_toggle_pill(
                                    ui,
                                    if sys_on { Icon::Speaker } else { Icon::SpeakerOff },
                                    "System",
                                    sys_on,
                                    "Record speaker/headphone loopback audio",
                                ) {
                                    sys_on = !sys_on;
                                    self.settings.set_audio_toggles(mic_on, sys_on);
                                    let _ = self.settings.save();
                                    if sys_on && !self.audio_devices_loaded {
                                        self.refresh_audio_devices(&ctx);
                                    }
                                }
                            });
                        });

                        let show_mic_row = self.settings.mic_enabled();
                        let show_sys_row = self.settings.system_audio_enabled();
                        if show_mic_row || show_sys_row {
                            ui.add_space(6.0);
                            let mut refresh_clicked = false;
                            if show_mic_row {
                                ui.horizontal(|ui| {
                                    ui.add_enabled_ui(!is_recording, |ui| {
                                        ui.allocate_ui_with_layout(
                                            vec2(48.0, 24.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.label(RichText::new("Mic").size(12.0).color(MUTED));
                                            },
                                        );
                                        let combo_w = (ui.available_width() - 38.0).max(160.0);
                                        let current_label = match (
                                            &self.settings.mic_device_id,
                                            &self.settings.mic_device_name,
                                        ) {
                                            (None, _) => "Windows default".to_string(),
                                            (Some(id), saved_name) => self
                                                .audio_devices
                                                .microphones
                                                .iter()
                                                .find(|d| d.id == *id)
                                                .map(|d| {
                                                    if d.is_default {
                                                        format!("{} (Default)", d.name)
                                                    } else {
                                                        d.name.clone()
                                                    }
                                                })
                                                .unwrap_or_else(|| {
                                                    format!(
                                                        "{} (Disconnected)",
                                                        saved_name.as_deref().unwrap_or("Saved mic")
                                                    )
                                                }),
                                        };
                                        egui::ComboBox::from_id_salt("mic_device_picker")
                                            .width(combo_w)
                                            .selected_text(truncate_label(&current_label, 48))
                                            .show_ui(ui, |ui| {
                                                let is_default_sel =
                                                    self.settings.mic_device_id.is_none();
                                                if ui
                                                    .selectable_label(is_default_sel, "Windows default")
                                                    .clicked()
                                                {
                                                    self.settings.mic_device_id = None;
                                                    self.settings.mic_device_name = None;
                                                    let _ = self.settings.save();
                                                }
                                                for dev in &self.audio_devices.microphones {
                                                    let label = if dev.is_default {
                                                        format!("{} (Default)", dev.name)
                                                    } else {
                                                        dev.name.clone()
                                                    };
                                                    let sel = self
                                                        .settings
                                                        .mic_device_id
                                                        .as_deref()
                                                        == Some(dev.id.as_str());
                                                    if ui.selectable_label(sel, label).clicked() {
                                                        self.settings.mic_device_id =
                                                            Some(dev.id.clone());
                                                        self.settings.mic_device_name =
                                                            Some(dev.name.clone());
                                                        let _ = self.settings.save();
                                                    }
                                                }
                                            });
                                        let (rr, rresp) = ui
                                            .allocate_exact_size(vec2(28.0, 26.0), Sense::click());
                                        ui.painter().rect_filled(
                                            rr,
                                            6.0,
                                            if rresp.hovered() { CTRL_HOVER } else { CTRL },
                                        );
                                        icons::draw(ui.painter(), rr.shrink(4.0), Icon::Refresh, INK);
                                        if rresp
                                            .on_hover_text("Refresh audio devices")
                                            .clicked()
                                        {
                                            refresh_clicked = true;
                                        }
                                    });
                                });
                            }
                            if show_sys_row {
                                ui.horizontal(|ui| {
                                    ui.add_enabled_ui(!is_recording, |ui| {
                                        ui.allocate_ui_with_layout(
                                            vec2(48.0, 24.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new("Output").size(12.0).color(MUTED),
                                                );
                                            },
                                        );
                                        let reserve = if show_mic_row { 0.0 } else { 38.0 };
                                        let combo_w = (ui.available_width() - reserve).max(160.0);
                                        let current_label = match (
                                            &self.settings.system_device_id,
                                            &self.settings.system_device_name,
                                        ) {
                                            (None, _) => "Windows default".to_string(),
                                            (Some(id), saved_name) => self
                                                .audio_devices
                                                .outputs
                                                .iter()
                                                .find(|d| d.id == *id)
                                                .map(|d| {
                                                    if d.is_default {
                                                        format!("{} (Default)", d.name)
                                                    } else {
                                                        d.name.clone()
                                                    }
                                                })
                                                .unwrap_or_else(|| {
                                                    format!(
                                                        "{} (Disconnected)",
                                                        saved_name
                                                            .as_deref()
                                                            .unwrap_or("Saved output")
                                                    )
                                                }),
                                        };
                                        egui::ComboBox::from_id_salt("sys_device_picker")
                                            .width(combo_w)
                                            .selected_text(truncate_label(&current_label, 48))
                                            .show_ui(ui, |ui| {
                                                let is_default_sel =
                                                    self.settings.system_device_id.is_none();
                                                if ui
                                                    .selectable_label(is_default_sel, "Windows default")
                                                    .clicked()
                                                {
                                                    self.settings.system_device_id = None;
                                                    self.settings.system_device_name = None;
                                                    let _ = self.settings.save();
                                                }
                                                for dev in &self.audio_devices.outputs {
                                                    let label = if dev.is_default {
                                                        format!("{} (Default)", dev.name)
                                                    } else {
                                                        dev.name.clone()
                                                    };
                                                    let sel = self
                                                        .settings
                                                        .system_device_id
                                                        .as_deref()
                                                        == Some(dev.id.as_str());
                                                    if ui.selectable_label(sel, label).clicked() {
                                                        self.settings.system_device_id =
                                                            Some(dev.id.clone());
                                                        self.settings.system_device_name =
                                                            Some(dev.name.clone());
                                                        let _ = self.settings.save();
                                                    }
                                                }
                                            });
                                        if !show_mic_row {
                                            let (rr, rresp) = ui.allocate_exact_size(
                                                vec2(28.0, 26.0),
                                                Sense::click(),
                                            );
                                            ui.painter().rect_filled(
                                                rr,
                                                6.0,
                                                if rresp.hovered() { CTRL_HOVER } else { CTRL },
                                            );
                                            icons::draw(
                                                ui.painter(),
                                                rr.shrink(4.0),
                                                Icon::Refresh,
                                                INK,
                                            );
                                            if rresp
                                                .on_hover_text("Refresh audio devices")
                                                .clicked()
                                            {
                                                refresh_clicked = true;
                                            }
                                        }
                                    });
                                });
                            }
                            if let Some(err) = &self.audio_devices_error {
                                ui.label(
                                    RichText::new(truncate_label(err, 72))
                                        .size(11.0)
                                        .color(AMBER),
                                )
                                .on_hover_text(err);
                            }
                            if refresh_clicked {
                                self.refresh_audio_devices(&ctx);
                            }
                        }

                        ui.add_space(10.0);
                        // Status banner row.
                        let (dot_color, banner_bg) = match self.status.level {
                            StatusLevel::Neutral => (SAGE, Color32::from_rgb(19, 23, 29)),
                            StatusLevel::Recording => (CRIMSON, Color32::from_rgb(44, 21, 28)),
                            StatusLevel::Working => (AMBER, Color32::from_rgb(38, 32, 22)),
                            StatusLevel::Success => (SAGE, Color32::from_rgb(20, 34, 30)),
                            StatusLevel::Error => (CRIMSON, Color32::from_rgb(48, 22, 26)),
                        };
                        Frame::new()
                            .fill(banner_bg)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(7)
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let d = ui
                                        .allocate_exact_size(vec2(10.0, 10.0), Sense::hover())
                                        .0;
                                    ui.painter().circle_filled(d.center(), 4.2, dot_color);
                                    ui.label(
                                        RichText::new(truncate_label(&self.status.text, 56))
                                            .size(12.5)
                                            .color(INK),
                                    ).on_hover_text(&self.status.text);
                                    if let Some(rec) = &self.recording {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format_elapsed(rec.elapsed))
                                                    .font(FontId::monospace(13.0))
                                                    .strong()
                                                    .color(INK),
                                            );
                                        });
                                    } else {
                                        ui.allocate_space(vec2(
                                            ui.available_width().max(0.0),
                                            0.0,
                                        ));
                                    }
                                });
                            });

                        ui.add_space(10.0);
                        // Recording action buttons.
                        ui.horizontal(|ui| {
                            let rec_label = if self.record_source == RecordSource::Area {
                                "Select Area & Record"
                            } else {
                                "Record"
                            };
                            let can_start = self.recording.is_none()
                                && self.repo_root.is_some()
                                && !self.capture_in_flight;
                            if ui
                                .add_enabled(
                                    can_start,
                                    egui::Button::new(RichText::new(rec_label).color(INK).strong())
                                        .fill(CRIMSON)
                                        .min_size(vec2(164.0, 36.0)),
                                )
                                .clicked()
                            {
                                match self.record_source {
                                    RecordSource::Area => {
                                        self.trigger_capture(
                                            &ctx,
                                            OverlayMode::SelectRecordArea,
                                            false,
                                        );
                                    }
                                    RecordSource::Desktop => {
                                        self.start_recording_request(&ctx, "desktop", None, None);
                                    }
                                    RecordSource::Window => {
                                        let title = self.selected_window.trim().to_string();
                                        if title.is_empty() {
                                            self.status = StatusBanner {
                                                level: StatusLevel::Error,
                                                text: "Choose a visible window first.".into(),
                                            };
                                        } else {
                                            self.start_recording_request(
                                                &ctx,
                                                "window",
                                                Some(title),
                                                None,
                                            );
                                        }
                                    }
                                }
                            }

                            if is_recording && ui
                                .add_enabled(
                                    self.recording.as_ref().is_some_and(|r| !r.stopping),
                                    egui::Button::new("Stop").min_size(vec2(76.0, 36.0)),
                                )
                                .clicked()
                            {
                                self.stop_active_recording();
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(
                                        self.recording.is_none()
                                            && !self.bg_busy
                                            && !self.capture_in_flight
                                            && self.repo_root.is_some(),
                                        egui::Button::new("Recover…").min_size(vec2(92.0, 36.0)),
                                    )
                                    .on_hover_text("Recover an interrupted recording session")
                                    .clicked()
                                {
                                    self.start_recovery(&ctx);
                                }
                            });
                        });
                    });

                ui.add_space(10.0);

                // Save Folders Card.
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        let mut browse_ss = false;
                        let mut browse_rec = false;
                        let mut folder_error = None;
                        folder_row(
                            ui,
                            "Screenshots",
                            &self.settings.screenshots_dir,
                            &mut browse_ss,
                            &mut folder_error,
                        );
                        folder_row(
                            ui,
                            "Recordings",
                            &self.settings.recordings_dir,
                            &mut browse_rec,
                            &mut folder_error,
                        );
                        if let Some(error) = folder_error {
                            self.status = StatusBanner { level: StatusLevel::Error, text: error.to_string() };
                        }
                        if browse_ss {
                            self.browse_folder(&ctx, false);
                        }
                        if browse_rec {
                            self.browse_folder(&ctx, true);
                        }
                    });

                ui.add_space(10.0);

                // Recent Captures Strip.
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Session Captures")
                                    .size(12.5)
                                    .strong()
                                    .color(INK),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("Ctrl+C copy   ·   Ctrl+S save   ·   Ctrl+R record")
                                        .size(11.5)
                                        .color(MUTED),
                                );
                            });
                        });
                        if self.recent.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("No captures this session")
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        } else {
                            ui.add_space(6.0);
                            let mut copy_item: Option<RgbaImage> = None;
                            let mut open_path: Option<PathBuf> = None;
                            let mut reveal_path: Option<PathBuf> = None;
                            for item in self.recent.iter().take(3) {
                                ui.horizontal(|ui| {
                                    let icon_r =
                                        ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover()).0;
                                    icons::draw(
                                        ui.painter(),
                                        icon_r,
                                        match item.kind {
                                            RecentKind::Image => Icon::Crop,
                                            RecentKind::Video => Icon::Play,
                                        },
                                        ACCENT,
                                    );
                                    let name = truncate_middle(&item.label, 32);
                                    ui.label(RichText::new(name).size(12.5).color(INK))
                                        .on_hover_text(&item.label);
                                    if ui.available_width() > 350.0 {
                                        ui.label(RichText::new(&item.detail).size(11.5).color(MUTED));
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if let Some(p) = &item.path {
                                            if ui.button("Folder").clicked() {
                                                reveal_path = Some(p.clone());
                                            }
                                            if ui.button("Open").clicked() {
                                                open_path = Some(p.clone());
                                            }
                                        }
                                        if let Some(img) = &item.image
                                            && ui.button("Copy").clicked()
                                        {
                                            copy_item = Some(img.clone());
                                        }
                                    });
                                });
                            }
                            if let Some(img) = copy_item {
                                let _ = copy_image_to_clipboard(&img);
                            }
                            if let Some(p) = open_path
                                && let Err(error) = platform::open_path(&p)
                            {
                                self.status = StatusBanner { level: StatusLevel::Error, text: error.to_string() };
                            }
                            if let Some(p) = reveal_path
                                && let Err(error) = platform::reveal_in_explorer(&p)
                            {
                                self.status = StatusBanner { level: StatusLevel::Error, text: error.to_string() };
                            }
                        }
                    });
            }));
    }
}

impl eframe::App for ShutterpaneApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.review_mode.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
            return;
        }

        if let Some(region) = self.pending_initial_region.take() {
            self.start_recording_request(ctx, "desktop", None, Some(region));
        }

        self.poll_background(ctx);
        self.poll_recording(ctx);
        self.poll_audio_devices();

        if !self.audio_devices_loaded && self.audio_devices_rx.is_none() {
            self.refresh_audio_devices(ctx);
        }

        if !self.root_hidden
            && self
                .last_tray_poll
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(1500))
        {
            self.refresh_tray_status();
        }

        if self.capture_in_flight || (self.root_hidden && self.recording.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Tray captures can update the palette and save directory while the hub is open.
        if self.review_mode.is_none() && ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.settings = AppSettings::load();
            self.refresh_tray_status();
        }

        // Intercept Hub window close while a live recording is running so FFmpeg/WASAPI always finalize safely.
        if self.review_mode.is_none()
            && ctx.input(|i| i.viewport().close_requested())
            && self.recording.as_ref().is_some_and(|r| r.session.is_some())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending_close = true;
            self.stop_active_recording();
        }

        if let Some(scenario) = self.review_mode.as_ref().map(|r| r.scenario.clone()) {
            match scenario.as_str() {
                "overlay" | "text" | "palette" | "highlight" | "redact" => {
                    egui::CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ui, |ui| {
                            if let Some(ov) = &mut self.review_overlay {
                                let _ = ov.show_ui(ui, &self.fonts);
                            }
                        });
                }
                "live-recording" => {
                    egui::CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ui, |ui| {
                            if let Some(ov) = &mut self.review_overlay {
                                let screen = ui.max_rect();
                                let painter = ui.painter_at(screen);
                                // Re-use synthetic desktop painting via a cropped frame look.
                                let img = egui::ColorImage::from_rgba_premultiplied(
                                    [ov.desktop.width as usize, ov.desktop.height as usize],
                                    ov.desktop.pixels.as_raw(),
                                );
                                let tex = ctx.load_texture(
                                    "live_review_bg",
                                    img,
                                    TextureOptions::NEAREST,
                                );
                                painter.image(
                                    tex.id(),
                                    screen,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                let sel_ui = Rect::from_min_max(pos2(190.0, 120.0), pos2(1010.0, 610.0));
                                let veil = Color32::from_rgba_unmultiplied(11, 14, 20, 145);
                                painter.rect_filled(Rect::from_min_max(screen.min, pos2(screen.max.x, sel_ui.top())), 0.0, veil);
                                painter.rect_filled(Rect::from_min_max(pos2(screen.min.x, sel_ui.bottom()), screen.max), 0.0, veil);
                                painter.rect_filled(Rect::from_min_max(pos2(screen.min.x, sel_ui.top()), pos2(sel_ui.left(), sel_ui.bottom())), 0.0, veil);
                                painter.rect_filled(Rect::from_min_max(pos2(sel_ui.right(), sel_ui.top()), pos2(screen.max.x, sel_ui.bottom())), 0.0, veil);
                                if let Ok(composited) = crate::render::composite_selection(
                                    &ov.desktop.pixels,
                                    (ov.desktop.origin_x, ov.desktop.origin_y),
                                    ov.selection.unwrap(),
                                    &ov.doc.items,
                                    &self.fonts,
                                ) {
                                    let ci = egui::ColorImage::from_rgba_unmultiplied(
                                        [composited.width() as usize, composited.height() as usize],
                                        composited.as_raw(),
                                    );
                                    let ctex = ctx.load_texture("live_review_sel", ci, TextureOptions::NEAREST);
                                    painter.image(ctex.id(), sel_ui, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                }
                                painter.rect_stroke(sel_ui, 0.0, Stroke::new(2.0, Color32::from_rgba_unmultiplied(97, 226, 198, 225)), StrokeKind::Inside);
                                // Small "Live drawing · excluded rail" callout pill above the top edge.
                                egui::Area::new(egui::Id::unique("live_review_badge"))
                                    .order(Order::Middle)
                                    .fixed_pos(pos2(sel_ui.left(), sel_ui.top() - 36.0))
                                    .show(&ctx, |ui| {
                                        Frame::new()
                                            .fill(Color32::from_rgba_unmultiplied(20, 25, 33, 238))
                                            .stroke(Stroke::new(1.0, BORDER))
                                            .corner_radius(6)
                                            .inner_margin(Margin::symmetric(10, 4))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new("Recording 820 × 490 px   ·   Draw mode active (Ctrl+Shift+D)")
                                                        .font(FontId::monospace(12.0))
                                                        .color(INK),
                                                );
                                            });
                                    });
                                // Place the actual Side Recording HUD right beside the recording frame.
                                let state = self
                                    .recording
                                    .as_ref()
                                    .map(ActiveRecording::hud_state)
                                    .unwrap_or_default();
                                egui::Area::new(egui::Id::unique("live_review_rail"))
                                    .order(Order::Foreground)
                                    .fixed_pos(pos2(sel_ui.right() + 10.0, sel_ui.top()))
                                    .show(&ctx, |ui| {
                                        if let Some(live) = &mut self.review_live {
                                            let mut changed = false;
                                            let _ = draw_side_recording_hud(
                                                ui,
                                                &state,
                                                live,
                                                HudDrawer::None,
                                                false,
                                                &mut changed,
                                            );
                                        }
                                    });
                            }
                        });
                }
                "hud" => {
                    egui::CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ui, |ui| {
                            let state = self
                                .recording
                                .as_ref()
                                .map(ActiveRecording::hud_state)
                                .unwrap_or(HudState {
                                    elapsed: 14.2,
                                    phase: "recording".into(),
                                    audio_label: "Mic".into(),
                                    has_mic: true,
                                    mic_muted: false,
                                    stopping: false,
                                });
                            if let Some(live) = &mut self.review_live {
                                let mut changed = false;
                                let _ = draw_side_recording_hud(
                                    ui,
                                    &state,
                                    live,
                                    HudDrawer::None,
                                    false,
                                    &mut changed,
                                );
                            } else {
                                let _ = draw_recording_hud_pill(ui, &state);
                            }
                        });
                }
                _ => {
                    self.show_hub_ui(ui);
                }
            }
            if let Some(review) = &mut self.review_mode {
                review.frames = review.frames.saturating_add(1);
                if review.frames == 14
                    && let Some(output) = review.output.take()
                {
                    let close_ctx = ctx.clone();
                    ctx.send_viewport_cmd(ViewportCommand::Screenshot(
                        egui::ScreenshotCallback::new(move |image| {
                            let pixels: Vec<u8> =
                                image.pixels.iter().flat_map(|c| c.to_array()).collect();
                            let [w, h] = image.size;
                            let _ = image::save_buffer(
                                &output,
                                &pixels,
                                w as u32,
                                h as u32,
                                image::ColorType::Rgba8,
                            );
                            close_ctx.send_viewport_cmd(ViewportCommand::Close);
                        }),
                    ));
                }
                if review.frames >= 100 {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            return;
        }

        if !self.root_hidden {
            self.show_hub_ui(ui);
        } else {
            egui::CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |_ui| {});
        }
    }
}

fn draw_recording_hud_pill(ui: &mut egui::Ui, hud: &HudState) -> (bool, bool) {
    let mut stop_clicked = false;
    let mut toggle_mute_clicked = false;
    let rect = ui.max_rect();
    let right_reserve = if hud.has_mic { 122.0 } else { 84.0 };
    Frame::new()
        .fill(Color32::from_rgb(22, 27, 34))
        .stroke(Stroke::new(1.2, BORDER))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let drag = ui.interact(
                    Rect::from_min_size(rect.min, vec2((rect.width() - right_reserve).max(40.0), rect.height())),
                    ui.scope_id().with("hud_drag"),
                    Sense::click_and_drag(),
                );
                if drag.drag_started_by(egui::PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                }
                let dot = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover()).0;
                ui.painter().circle_filled(
                    dot.center(),
                    5.0,
                    if hud.stopping || hud.phase != "recording" { AMBER } else { CRIMSON },
                );
                ui.label(
                    RichText::new(format_elapsed(hud.elapsed))
                        .font(FontId::monospace(14.0))
                        .strong()
                        .color(INK),
                );
                let status = match hud.phase.as_str() {
                    "verifying" => "Checking video…".to_owned(),
                    "publishing" => "Saving…".to_owned(),
                    _ if hud.stopping => "Finishing…".to_owned(),
                    "recording" if hud.has_mic && hud.mic_muted => format!(
                        "Audio: {}",
                        if hud.audio_label == "Mic + System" { "Sys (mic muted)" } else { "Muted" }
                    ),
                    "recording" => format!("Audio: {}", hud.audio_label),
                    _ => "Starting…".to_owned(),
                };
                ui.label(
                    RichText::new(status)
                        .size(12.0)
                        .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !hud.stopping,
                            egui::Button::new(RichText::new("Stop").color(INK).strong())
                                .fill(CRIMSON)
                                .min_size(vec2(72.0, 32.0)),
                        )
                        .clicked()
                    {
                        stop_clicked = true;
                    }
                    if hud.has_mic {
                        let (mr, mresp) =
                            ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                        let bg = if hud.mic_muted {
                            AMBER
                        } else if mresp.hovered() {
                            Color32::from_rgb(137, 240, 215)
                        } else {
                            ACCENT
                        };
                        ui.painter().rect_filled(mr, 6.0, bg);
                        icons::draw(
                            ui.painter(),
                            mr.shrink(6.0),
                            if hud.mic_muted { Icon::MicOff } else { Icon::Mic },
                            ACCENT_INK,
                        );
                        let tip = if hud.mic_muted {
                            "Unmute microphone (Ctrl+Shift+M)"
                        } else {
                            "Mute microphone (Ctrl+Shift+M)"
                        };
                        if mresp.on_hover_text(tip).clicked() && !hud.stopping {
                            toggle_mute_clicked = true;
                        }
                    }
                });
            });
        });
    (stop_clicked, toggle_mute_clicked)
}

fn compact_audio_label(label: &str, mic_muted: bool) -> &'static str {
    if mic_muted {
        return match label {
            "Mic + System" | "Both" => "Sys",
            "Microphone" | "Mic" => "Muted",
            "System audio" | "Sys" => "Sys",
            _ => "Off",
        };
    }
    match label {
        "Microphone" | "Mic" => "Mic",
        "System audio" | "Sys" => "Sys",
        "Mic + System" | "Both" => "Both",
        _ => "Off",
    }
}

fn draw_side_recording_hud(
    ui: &mut egui::Ui,
    hud: &HudState,
    live: &mut LiveAnnotationState,
    drawer: HudDrawer,
    allow_drag: bool,
    changed: &mut bool,
) -> (bool, bool, Option<HudDrawer>) {
    let mut stop_clicked = false;
    let mut toggle_mute_clicked = false;
    let mut toggle_drawer = None;

    toolbar_frame()
        .inner_margin(Margin::symmetric(5, 6))
        .show(ui, |ui| {
            ui.set_width(SIDE_HUD_W - 12.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            ui.vertical_centered(|ui| {
                // Draggable status header: dot + timer + audio badge.
                let (hdr_rect, hdr_resp) =
                    ui.allocate_exact_size(vec2(SIDE_HUD_W - 12.0, 32.0), Sense::click_and_drag());
                if allow_drag && hdr_resp.drag_started_by(egui::PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                }
                let dot_color = if hud.stopping || hud.phase != "recording" {
                    AMBER
                } else {
                    CRIMSON
                };
                ui.painter()
                    .circle_filled(pos2(hdr_rect.center().x, hdr_rect.top() + 5.0), 4.0, dot_color);
                ui.painter().text(
                    pos2(hdr_rect.center().x, hdr_rect.top() + 18.0),
                    Align2::CENTER_CENTER,
                    format_elapsed(hud.elapsed),
                    FontId::monospace(10.5),
                    INK,
                );
                let sub = match hud.phase.as_str() {
                    "verifying" => "Check",
                    "publishing" => "Save",
                    _ if hud.stopping => "End",
                    "recording" => compact_audio_label(&hud.audio_label, hud.mic_muted),
                    _ => "Init",
                };
                ui.painter().text(
                    pos2(hdr_rect.center().x, hdr_rect.top() + 29.0),
                    Align2::CENTER_CENTER,
                    sub,
                    FontId::proportional(9.5),
                    if hud.has_mic && hud.mic_muted { AMBER } else { MUTED },
                );

                ui.add_space(2.0);
                if ui
                    .add_enabled(
                        !hud.stopping,
                        egui::Button::new(RichText::new("Stop").size(10.5).color(INK).strong())
                            .fill(CRIMSON)
                            .corner_radius(CornerRadius::same(5))
                            .min_size(vec2(42.0, 23.0)),
                    )
                    .on_hover_text("Stop recording and save MP4")
                    .clicked()
                {
                    stop_clicked = true;
                }

                // Live microphone mute toggle (enabled only when recording with mic).
                let mute_enabled = hud.has_mic && !hud.stopping;
                let (mr, mresp) = ui.allocate_exact_size(
                    vec2(42.0, 24.0),
                    if mute_enabled { Sense::click() } else { Sense::hover() },
                );
                let (mbg, mfg, micon, mtip) = if !hud.has_mic {
                    (
                        CTRL,
                        Color32::from_rgb(94, 88, 108),
                        Icon::MicOff,
                        "Microphone off for this recording",
                    )
                } else if hud.mic_muted {
                    (
                        if mresp.hovered() && mute_enabled {
                            Color32::from_rgb(248, 204, 102)
                        } else {
                            AMBER
                        },
                        ACCENT_INK,
                        Icon::MicOff,
                        "Microphone muted (Ctrl+Shift+M to unmute)",
                    )
                } else {
                    (
                        if mresp.hovered() && mute_enabled {
                            Color32::from_rgb(137, 240, 215)
                        } else {
                            ACCENT
                        },
                        ACCENT_INK,
                        Icon::Mic,
                        "Mute microphone (Ctrl+Shift+M)",
                    )
                };
                ui.painter().rect_filled(mr, 5.0, mbg);
                icons::draw(ui.painter(), mr.shrink(3.5), micon, mfg);
                if mresp.on_hover_text(mtip).clicked() && mute_enabled {
                    toggle_mute_clicked = true;
                }

                ui.add_space(2.0);
                ui.separator();
                ui.add_space(2.0);

                // Interact / pass-through toggle.
                if compact_icon_button(
                    ui,
                    Icon::Interact,
                    !live.draw_active,
                    !hud.stopping,
                    28.0,
                    "Interact with apps (Esc / Ctrl+Shift+D)",
                ) {
                    live.set_interact_mode();
                    *changed = true;
                }

                for &tool in LIVE_TOOLS {
                    let active = live.draw_active && live.tool == tool;
                    let tip = format!("{} ({})", tool.label(), tool.shortcut());
                    if compact_icon_button(ui, Icon::from(tool), active, !hud.stopping, 28.0, &tip) {
                        if active {
                            live.set_interact_mode();
                        } else {
                            live.set_tool(tool);
                        }
                        *changed = true;
                    }
                }

                ui.add_space(2.0);
                ui.separator();
                ui.add_space(2.0);

                // Color swatch button.
                let ink = live.active_ink();
                let (swatch_rect, swatch_resp) =
                    ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
                ui.painter().rect_filled(
                    swatch_rect,
                    6.0,
                    if drawer == HudDrawer::Color {
                        Color32::from_rgb(35, 75, 73)
                    } else if swatch_resp.hovered() {
                        CTRL_HOVER
                    } else {
                        Color32::TRANSPARENT
                    },
                );
                ui.painter()
                    .circle_filled(swatch_rect.center(), 7.5, to_color32(ink));
                ui.painter()
                    .circle_stroke(swatch_rect.center(), 8.0, Stroke::new(1.1, INK));
                if swatch_resp.on_hover_text("Color palette").clicked() {
                    toggle_drawer = Some(HudDrawer::Color);
                }

                // Size / style drawer button.
                let size_label = if live.style_target() == StyleTarget::Text {
                    format!("{}p", live.font_size.round() as i32)
                } else {
                    format!("{}px", live.stroke.round() as i32)
                };
                let (size_rect, size_resp) =
                    ui.allocate_exact_size(vec2(34.0, 24.0), Sense::click());
                ui.painter().rect_filled(
                    size_rect,
                    6.0,
                    if drawer == HudDrawer::Style || size_resp.hovered() {
                        Color32::from_rgb(53, 64, 78)
                    } else {
                        CTRL
                    },
                );
                ui.painter().text(
                    size_rect.center(),
                    Align2::CENTER_CENTER,
                    size_label,
                    FontId::monospace(10.0),
                    INK,
                );
                if size_resp
                    .on_hover_text("Stroke, font, and fill options")
                    .clicked()
                {
                    toggle_drawer = Some(HudDrawer::Style);
                }

                ui.add_space(2.0);
                ui.separator();
                ui.add_space(2.0);

                if compact_icon_button(
                    ui,
                    Icon::Undo,
                    false,
                    live.doc.can_undo(),
                    26.0,
                    "Undo (Ctrl+Z)",
                ) && live.undo()
                {
                    *changed = true;
                }
                if compact_icon_button(
                    ui,
                    Icon::Redo,
                    false,
                    live.doc.can_redo(),
                    26.0,
                    "Redo (Ctrl+Y)",
                ) && live.redo()
                {
                    *changed = true;
                }
                if compact_icon_button(
                    ui,
                    if live.marks_visible {
                        Icon::Eye
                    } else {
                        Icon::EyeOff
                    },
                    !live.marks_visible,
                    true,
                    26.0,
                    if live.marks_visible {
                        "Hide marks from recording"
                    } else {
                        "Show marks in recording"
                    },
                ) {
                    live.toggle_visibility();
                    *changed = true;
                }
                if compact_icon_button(
                    ui,
                    Icon::ClearAll,
                    false,
                    !live.doc.items.is_empty() || live.text_draft.is_some(),
                    26.0,
                    "Clear all marks (Ctrl+Shift+X)",
                ) {
                    live.clear_all();
                    *changed = true;
                }
            });
        });

    (stop_clicked, toggle_mute_clicked, toggle_drawer)
}

fn draw_hud_drawer(
    ui: &mut egui::Ui,
    live: &mut LiveAnnotationState,
    drawer: HudDrawer,
    picker: &mut PickerColor,
    changed: &mut bool,
    toggle_drawer: &mut Option<HudDrawer>,
) -> bool {
    let mut open_color_for_fill = false;
    toolbar_frame()
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(HUD_DRAWER_W - 22.0);
            ui.spacing_mut().item_spacing = vec2(5.0, 7.0);
            match drawer {
                HudDrawer::Color => {
                    let is_fill = live.popover_target == ActivePopover::Fill;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if is_fill { "Fill color" } else { "Ink color" }).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Reset").clicked() {
                                live.palette = PALETTE;
                                live.color = DEFAULT_COLOR;
                                live.highlight_color = HIGHLIGHT;
                                live.text_ink = TEXT_INK;
                                live.text_bg_color = TEXT_BG;
                                live.text_bg_enabled = true;
                                live.shape_fill_color = [255, 59, 48, 72];
                                let next = match (is_fill, live.style_target()) {
                                    (true, StyleTarget::Text) => TEXT_BG,
                                    (true, _) => live.shape_fill_color,
                                    (false, StyleTarget::Text) => TEXT_INK,
                                    (false, StyleTarget::Highlighter) => HIGHLIGHT,
                                    _ => DEFAULT_COLOR,
                                };
                                live.apply_color(next, is_fill);
                                *changed = true;
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        let cur = picker.color().to_array();
                        for rgba in live.palette {
                            if mini_swatch(ui, rgba, rgba == cur, "Apply color") {
                                live.apply_color(rgba, is_fill);
                                *changed = true;
                                *toggle_drawer = Some(HudDrawer::None);
                            }
                        }
                    });
                    ui.separator();
                    picker.show(ui);
                    ui.horizontal(|ui| {
                        let rgba = picker.color().to_array();
                        let sw = ui.allocate_space(vec2(22.0, 22.0)).1;
                        ui.painter().rect_filled(sw, 5.0, picker.color());
                        ui.monospace(format!("#{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2]));
                        if ui.button("Add").clicked() {
                            let idx = live.palette.iter().position(|v| *v == rgba).unwrap_or(7);
                            live.palette[..=idx].rotate_right(1);
                            live.palette[0] = rgba;
                            live.apply_color(rgba, is_fill);
                            *changed = true;
                            *toggle_drawer = Some(HudDrawer::None);
                        }
                        if ui.button("Apply").clicked() {
                            live.apply_color(rgba, is_fill);
                            *changed = true;
                            *toggle_drawer = Some(HudDrawer::None);
                        }
                    });
                }
                HudDrawer::Style => {
                    let target = live.style_target();
                    ui.label(RichText::new("Style").strong());
                    match target {
                        StyleTarget::Text => {
                            let mut face = live
                                .text_draft
                                .as_ref()
                                .map(|d| d.font)
                                .unwrap_or(live.text_font);
                            let mut cur_sz = live
                                .text_draft
                                .as_ref()
                                .map(|d| d.font_size)
                                .unwrap_or(live.font_size);
                            let mut cur_ink = live
                                .text_draft
                                .as_ref()
                                .map(|d| d.color)
                                .unwrap_or(live.text_ink);
                            let mut cur_bg = if let Some(d) = &live.text_draft {
                                d.bg_color
                            } else {
                                live.text_bg_enabled.then_some(live.text_bg_color)
                            };
                            let mut dirty = false;
                            egui::ComboBox::from_id_salt("live_label_font")
                                .width(150.0)
                                .selected_text(RichText::new(face.label()).font(face.id(13.0)))
                                .show_ui(ui, |ui| {
                                    for font in TextFont::ALL {
                                        if font.available() != font {
                                            continue;
                                        }
                                        let name = RichText::new(font.label()).font(font.id(14.0));
                                        if ui.selectable_value(&mut face, font, name).clicked() {
                                            dirty = true;
                                        }
                                    }
                                });
                            ui.horizontal(|ui| {
                                if ui.button("−").clicked() {
                                    cur_sz = (cur_sz - 2.0).clamp(12.0, 96.0);
                                    dirty = true;
                                }
                                ui.monospace(format!("{}pt", cur_sz.round() as i32));
                                if ui.button("+").clicked() {
                                    cur_sz = (cur_sz + 2.0).clamp(12.0, 96.0);
                                    dirty = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                for &(tip, ink, bg) in TEXT_THEMES {
                                    let (r, resp) =
                                        ui.allocate_exact_size(vec2(34.0, 28.0), Sense::click());
                                    ui.painter().rect_filled(r.shrink(2.0), 5.0, to_color32(bg));
                                    ui.painter().text(
                                        r.center(),
                                        Align2::CENTER_CENTER,
                                        "Aa",
                                        FontId::proportional(13.0),
                                        to_color32(ink),
                                    );
                                    if cur_ink == ink && cur_bg == Some(bg) {
                                        ui.painter().rect_stroke(
                                            r,
                                            6.0,
                                            Stroke::new(1.5, ACCENT),
                                            StrokeKind::Inside,
                                        );
                                    }
                                    if resp.on_hover_text(tip).clicked() {
                                        cur_ink = ink;
                                        cur_bg = Some(bg);
                                        dirty = true;
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                let mut fill_on = cur_bg.is_some();
                                if ui.selectable_label(fill_on, "Fill").clicked() {
                                    fill_on = !fill_on;
                                    cur_bg = fill_on.then_some([
                                        live.text_bg_color[0],
                                        live.text_bg_color[1],
                                        live.text_bg_color[2],
                                        live.text_bg_color[3].max(40),
                                    ]);
                                    dirty = true;
                                }
                                if let Some(mut bg) = cur_bg {
                                    if mini_swatch(ui, bg, false, "Fill color") {
                                        live.popover_target = ActivePopover::Fill;
                                        open_color_for_fill = true;
                                    }
                                    let mut pct = ((bg[3] as f32 / 255.0) * 100.0).round() as u32;
                                    if ui.add(egui::Slider::new(&mut pct, 0..=100).suffix("%")).changed() {
                                        bg[3] = ((pct as f32 / 100.0) * 255.0).round() as u8;
                                        cur_bg = Some(bg);
                                        dirty = true;
                                    }
                                }
                            });
                            if dirty {
                                live.text_font = face;
                                live.font_size = cur_sz;
                                live.text_ink = cur_ink;
                                live.text_bg_enabled = cur_bg.is_some();
                                if let Some(bg) = cur_bg {
                                    live.text_bg_color = bg;
                                }
                                if let Some(d) = &mut live.text_draft {
                                    d.font = face;
                                    d.font_size = cur_sz;
                                    d.color = cur_ink;
                                    d.bg_color = cur_bg;
                                } else if let Some(idx) = live.doc.selected
                                    && let Some(Annotation::Text {
                                        font,
                                        font_size,
                                        color,
                                        bg_color,
                                        ..
                                    }) = live.doc.items.get_mut(idx)
                                {
                                    *font = face;
                                    *font_size = cur_sz;
                                    *color = cur_ink;
                                    *bg_color = cur_bg;
                                }
                                live.notify_style_changed();
                                *changed = true;
                            }
                        }
                        StyleTarget::Shape => {
                            let mut cur_stroke = live.stroke;
                            let mut cur_fill =
                                live.shape_fill_enabled.then_some(live.shape_fill_color);
                            if let Some(idx) = live.doc.selected
                                && let Some(
                                    Annotation::Rect { stroke, fill, .. }
                                    | Annotation::Ellipse { stroke, fill, .. },
                                ) = live.doc.items.get(idx)
                            {
                                cur_stroke = *stroke;
                                cur_fill = *fill;
                            }
                            let mut dirty = false;
                            ui.horizontal(|ui| {
                                if ui.button("−").clicked() {
                                    cur_stroke = (cur_stroke - 1.0).clamp(1.0, 24.0);
                                    dirty = true;
                                }
                                ui.monospace(format!("{}px", cur_stroke.round() as i32));
                                if ui.button("+").clicked() {
                                    cur_stroke = (cur_stroke + 1.0).clamp(1.0, 24.0);
                                    dirty = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                let mut fill_on = cur_fill.is_some();
                                if ui.selectable_label(fill_on, "Fill").clicked() {
                                    fill_on = !fill_on;
                                    cur_fill = fill_on.then_some([
                                        live.shape_fill_color[0],
                                        live.shape_fill_color[1],
                                        live.shape_fill_color[2],
                                        live.shape_fill_color[3].max(48),
                                    ]);
                                    dirty = true;
                                }
                                if let Some(mut fc) = cur_fill {
                                    if mini_swatch(ui, fc, false, "Fill color") {
                                        live.popover_target = ActivePopover::Fill;
                                        open_color_for_fill = true;
                                    }
                                    let mut pct = ((fc[3] as f32 / 255.0) * 100.0).round() as u32;
                                    if ui.add(egui::Slider::new(&mut pct, 5..=100).suffix("%")).changed() {
                                        fc[3] = ((pct as f32 / 100.0) * 255.0).round() as u8;
                                        cur_fill = Some(fc);
                                        dirty = true;
                                    }
                                }
                            });
                            if dirty {
                                live.stroke = cur_stroke;
                                live.shape_fill_enabled = cur_fill.is_some();
                                if let Some(fc) = cur_fill {
                                    live.shape_fill_color = fc;
                                }
                                if let Some(idx) = live.doc.selected
                                    && let Some(
                                        Annotation::Rect { stroke, fill, .. }
                                        | Annotation::Ellipse { stroke, fill, .. },
                                    ) = live.doc.items.get_mut(idx)
                                {
                                    *stroke = cur_stroke;
                                    *fill = cur_fill;
                                }
                                live.notify_style_changed();
                                *changed = true;
                            }
                        }
                        StyleTarget::Highlighter => {
                            let mut style = live.highlight_style;
                            let mut alpha = live.highlighter_alpha;
                            if let Some(idx) = live.doc.selected
                                && let Some(Annotation::Highlighter { style: s, color, .. }) =
                                    live.doc.items.get(idx)
                            {
                                style = *s;
                                alpha = color[3];
                            }
                            let mut dirty = false;
                            ui.horizontal(|ui| {
                                for (mode, name) in [
                                    (HighlightStyle::Line, "Line"),
                                    (HighlightStyle::Box, "Box"),
                                    (HighlightStyle::Freehand, "Freehand"),
                                ] {
                                    if ui.selectable_label(style == mode, name).clicked() {
                                        style = mode;
                                        dirty = true;
                                    }
                                }
                            });
                            let mut pct = ((alpha as f32 / 255.0) * 100.0).round() as u32;
                            if ui
                                .add(egui::Slider::new(&mut pct, 15..=85).suffix("%").text("Opacity"))
                                .changed()
                            {
                                alpha = ((pct as f32 / 100.0) * 255.0).round() as u8;
                                dirty = true;
                            }
                            if dirty {
                                live.highlight_style = style;
                                live.highlighter_alpha = alpha;
                                if let Some(idx) = live.doc.selected
                                    && let Some(Annotation::Highlighter { style: s, color, .. }) =
                                        live.doc.items.get_mut(idx)
                                {
                                    *s = style;
                                    color[3] = alpha;
                                }
                                live.notify_style_changed();
                                *changed = true;
                            }
                        }
                        StyleTarget::None | StyleTarget::Redact => {
                            ui.horizontal(|ui| {
                                for (label, w) in [("Thin", 2.0), ("Med", 4.0), ("Bold", 8.0), ("Wide", 14.0)] {
                                    if ui.selectable_label((live.stroke - w).abs() < 0.8, label).clicked() {
                                        live.stroke = w;
                                        if let Some(idx) = live.doc.selected
                                            && let Some(item) = live.doc.items.get_mut(idx)
                                        {
                                            match item {
                                                Annotation::Pen { stroke, .. }
                                                | Annotation::Line { stroke, .. }
                                                | Annotation::Arrow { stroke, .. } => *stroke = w,
                                                _ => {}
                                            }
                                            live.notify_style_changed();
                                            *changed = true;
                                        }
                                    }
                                }
                            });
                            if ui
                                .add(egui::Slider::new(&mut live.stroke, 1.0..=24.0).suffix(" px"))
                                .changed()
                                && let Some(idx) = live.doc.selected
                                && let Some(item) = live.doc.items.get_mut(idx)
                            {
                                match item {
                                    Annotation::Pen { stroke, .. }
                                    | Annotation::Line { stroke, .. }
                                    | Annotation::Arrow { stroke, .. } => *stroke = live.stroke,
                                    _ => {}
                                }
                                live.notify_style_changed();
                                *changed = true;
                            }
                        }
                    }
                    ui.separator();
                    ui.label(
                        RichText::new("Ctrl+Shift+D draw · Esc interact · Ctrl+Shift+X clear")
                            .size(10.5)
                            .color(MUTED),
                    );
                }
                HudDrawer::None => {}
            }
        });
    open_color_for_fill
}

fn recording_hud_layout(region: Option<SelectionRect>) -> ((f32, f32), bool) {
    let scale = platform::system_dpi_scale().max(1.0);
    let (px, py, pw, ph) = platform::primary_screen_rect();
    let (vx, _vy, vw, _vh) = platform::virtual_screen_rect();
    let p_left = px as f32 / scale;
    let p_top = py as f32 / scale;
    let p_right = (px + pw as i32) as f32 / scale;
    let p_bottom = (py + ph as i32) as f32 / scale;
    let v_left = vx as f32 / scale;
    let v_right = (vx + vw as i32) as f32 / scale;

    let Some(r) = region else {
        return (((p_right - 360.0).max(16.0), p_top + 20.0), false);
    };
    let rx = r.x as f32 / scale;
    let ry = r.y as f32 / scale;
    let rr = r.right() as f32 / scale;
    let (x, side_left) = if rr + 10.0 + SIDE_HUD_W <= v_right {
        let pos_x = rr + 10.0;
        let expand_left = pos_x + SIDE_HUD_W + 8.0 + HUD_DRAWER_W > v_right;
        (pos_x, expand_left)
    } else if rx - 10.0 - SIDE_HUD_W >= v_left {
        (rx - 10.0 - SIDE_HUD_W, true)
    } else {
        ((p_right - SIDE_HUD_W - 12.0).max(p_left + 8.0), true)
    };
    let y = ry.clamp(p_top + 8.0, (p_bottom - SIDE_HUD_H - 8.0).max(p_top + 8.0));
    ((x, y), side_left)
}

fn audio_toggle_pill(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    tooltip: &str,
) -> bool {
    let font = FontId::proportional(12.2);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), INK)
        .size()
        .x;
    let (rect, resp) = ui.allocate_exact_size(vec2(text_w + 34.0, 28.0), Sense::click());
    let bg = if selected {
        if resp.hovered() {
            Color32::from_rgb(137, 240, 215)
        } else {
            ACCENT
        }
    } else if resp.hovered() {
        CTRL_HOVER
    } else {
        CTRL
    };
    let fg = if selected { ACCENT_INK } else { INK };
    let border = if selected || resp.hovered() {
        ACCENT
    } else {
        BORDER
    };
    ui.painter().rect_filled(rect, 6.0, bg);
    ui.painter()
        .rect_stroke(rect, 6.0, Stroke::new(1.0, border), StrokeKind::Inside);
    let ir = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(15.0, 15.0));
    icons::draw(ui.painter(), ir, icon, fg);
    ui.painter().text(
        pos2(rect.left() + 25.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp.on_hover_text(tooltip).clicked()
}

fn pill_toggle(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(12.5)
            .color(if selected { ACCENT_INK } else { INK }),
    )
    .fill(if selected { ACCENT } else { CTRL })
    .stroke(Stroke::new(
        1.0,
        if selected { ACCENT } else { BORDER },
    ))
    .corner_radius(CornerRadius::same(6));
    ui.add(btn)
}

fn hero_button(
    ui: &mut egui::Ui,
    size: Vec2,
    icon: Icon,
    title: &str,
    subtitle: &str,
    primary: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if primary {
        if resp.hovered() {
            Color32::from_rgb(137, 240, 215)
        } else {
            ACCENT
        }
    } else if resp.hovered() {
        CTRL_HOVER
    } else {
        CARD
    };
    let border = if primary || resp.hovered() {
        ACCENT
    } else {
        BORDER
    };
    let fg = if primary { ACCENT_INK } else { INK };
    let sub_fg = if primary {
        Color32::from_rgb(18, 68, 61)
    } else {
        MUTED
    };

    ui.painter().rect_filled(rect, 10.0, bg);
    ui.painter()
        .rect_stroke(rect, 10.0, Stroke::new(1.0, border), StrokeKind::Inside);

    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), vec2(22.0, 22.0));
    icons::draw(ui.painter(), icon_rect, icon, fg);
    ui.painter().text(
        pos2(rect.left() + 48.0, rect.center().y - 8.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.5),
        fg,
    );
    ui.painter().text(
        pos2(rect.left() + 48.0, rect.center().y + 10.0),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::proportional(11.5),
        sub_fg,
    );
    resp.clicked()
}

fn folder_row(ui: &mut egui::Ui, label: &str, path: &Path, browse_clicked: &mut bool, error: &mut Option<anyhow::Error>) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(86.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
            ui.label(RichText::new(label).size(12.5).color(MUTED));
        });
        let display = truncate_middle(&path.display().to_string(), 46);
        Frame::new()
            .fill(Color32::from_rgb(19, 23, 29))
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(6)
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 162.0).max(100.0));
                ui.add(egui::Label::new(RichText::new(display).size(12.0).color(INK)).truncate())
                    .on_hover_text(path.display().to_string());
            });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Open").clicked() {
                *error = std::fs::create_dir_all(path)
                    .with_context(|| format!("Cannot create {}", path.display()))
                    .and_then(|_| platform::open_path(path)).err();
            }
            if ui.button("Browse…").clicked() {
                *browse_clicked = true;
            }
        });
    });
}

fn format_elapsed(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = text.chars().take(keep).collect();
    format!("{prefix}…")
}

fn truncate_middle(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let head = max_chars / 2 - 1;
    let tail = max_chars - head - 1;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}
