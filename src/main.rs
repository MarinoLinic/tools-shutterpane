#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{Context, Result};
use shutterpane::{
    annotations::SelectionRect,
    app::{self, LaunchMode},
};
use std::{path::PathBuf, process::ExitCode};

fn parse_mode() -> Result<LaunchMode> {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        return Ok(LaunchMode::Hub {
            initial_record_region: None,
            auto_start_tray: true,
        });
    };
    if first == "--no-tray" {
        if let Some(extra) = args.next() {
            anyhow::bail!("Unknown --no-tray option: {}", extra.to_string_lossy());
        }
        return Ok(LaunchMode::Hub {
            initial_record_region: None,
            auto_start_tray: false,
        });
    }
    if first == "--audio-devices" {
        if let Some(extra) = args.next() {
            anyhow::bail!("Unknown --audio-devices option: {}", extra.to_string_lossy());
        }
        return Ok(LaunchMode::AudioDevices);
    }
    if first == "--capture-audio" {
        let mut work = None;
        let mut mode = None;
        let mut owner: Option<u32> = None;
        let mut duration: f64 = 0.0;
        let mut mic_device = None;
        let mut system_device = None;
        while let Some(arg) = args.next() {
            if arg == "--work" {
                work = Some(
                    args.next()
                        .map(PathBuf::from)
                        .context("Provide a folder after --work.")?,
                );
            } else if arg == "--mode" {
                mode = Some(
                    args.next()
                        .context("Provide a mode after --mode.")?
                        .to_string_lossy()
                        .into_owned(),
                );
            } else if arg == "--owner" {
                owner = Some(
                    args.next()
                        .context("Provide a PID after --owner.")?
                        .to_string_lossy()
                        .parse()
                        .context("Invalid PID for --owner.")?,
                );
            } else if arg == "--duration" {
                duration = args
                    .next()
                    .context("Provide seconds after --duration.")?
                    .to_string_lossy()
                    .parse()
                    .context("Invalid seconds for --duration.")?;
            } else if arg == "--mic-device" {
                let s = args
                    .next()
                    .context("Provide a device after --mic-device.")?
                    .to_string_lossy()
                    .into_owned();
                if !s.is_empty() {
                    mic_device = Some(s);
                }
            } else if arg == "--system-device" {
                let s = args
                    .next()
                    .context("Provide a device after --system-device.")?
                    .to_string_lossy()
                    .into_owned();
                if !s.is_empty() {
                    system_device = Some(s);
                }
            } else {
                anyhow::bail!("Unknown --capture-audio option: {}", arg.to_string_lossy());
            }
        }
        return Ok(LaunchMode::CaptureAudio {
            work: work.context("Missing --work for --capture-audio.")?,
            mode: mode.context("Missing --mode for --capture-audio.")?,
            owner: owner.context("Missing --owner for --capture-audio.")?,
            duration,
            mic_device,
            system_device,
        });
    }
    if first == "--tray" {
        if let Some(extra) = args.next() {
            anyhow::bail!("Unknown --tray option: {}", extra.to_string_lossy());
        }
        return Ok(LaunchMode::Tray);
    }
    if first == "--capture" {
        let mut preselect_primary = false;
        let mut record_area = false;
        let mut result_file = None;
        while let Some(arg) = args.next() {
            if arg == "--full" {
                preselect_primary = true;
            } else if arg == "--record-area" {
                record_area = true;
            } else if arg == "--result-file" {
                let path = args
                    .next()
                    .map(PathBuf::from)
                    .context("Provide a result file path after --result-file.")?;
                result_file = Some(path);
            } else {
                anyhow::bail!("Unknown --capture option: {}", arg.to_string_lossy());
            }
        }
        return Ok(LaunchMode::CaptureQuick {
            preselect_primary,
            record_area,
            result_file,
        });
    }
    if first == "--pin" {
        let image_path = args
            .next()
            .map(PathBuf::from)
            .context("Provide an image path after --pin.")?;
        let mut delete_after_load = false;
        for arg in args {
            if arg == "--temp" {
                delete_after_load = true;
            } else {
                anyhow::bail!("Unknown --pin option: {}", arg.to_string_lossy());
            }
        }
        return Ok(LaunchMode::Pin {
            image_path,
            delete_after_load,
        });
    }
    if first == "--hud" {
        let mut pos = None;
        let mut region = None;
        let mut side_left = false;
        let mut has_mic = false;
        let parse_i32 = |raw: Option<std::ffi::OsString>, label: &str| -> Result<i32> {
            raw.with_context(|| format!("Provide {label} after --region."))?
                .to_string_lossy()
                .parse()
                .with_context(|| format!("Invalid {label} for --region."))
        };
        let parse_u32 = |raw: Option<std::ffi::OsString>, label: &str| -> Result<u32> {
            raw.with_context(|| format!("Provide {label} after --region."))?
                .to_string_lossy()
                .parse()
                .with_context(|| format!("Invalid {label} for --region."))
        };
        while let Some(arg) = args.next() {
            if arg == "--pos" {
                let x_raw = args
                    .next()
                    .context("Provide X coordinate after --pos.")?;
                let y_raw = args
                    .next()
                    .context("Provide Y coordinate after --pos.")?;
                let x: f32 = x_raw
                    .to_string_lossy()
                    .parse()
                    .context("Invalid X coordinate for --pos.")?;
                let y: f32 = y_raw
                    .to_string_lossy()
                    .parse()
                    .context("Invalid Y coordinate for --pos.")?;
                pos = Some([x, y]);
            } else if arg == "--region" {
                let x = parse_i32(args.next(), "X")?;
                let y = parse_i32(args.next(), "Y")?;
                let width = parse_u32(args.next(), "width")?.max(1);
                let height = parse_u32(args.next(), "height")?.max(1);
                region = Some(SelectionRect {
                    x,
                    y,
                    width,
                    height,
                });
            } else if arg == "--side" {
                let val = args
                    .next()
                    .context("Provide left or right after --side.")?;
                match val.to_string_lossy().as_ref() {
                    "left" => side_left = true,
                    "right" => side_left = false,
                    other => anyhow::bail!("Unknown --side value: {other}"),
                }
            } else if arg == "--has-mic" {
                has_mic = true;
            } else {
                anyhow::bail!("Unknown --hud option: {}", arg.to_string_lossy());
            }
        }
        return Ok(LaunchMode::Hud {
            pos,
            region,
            side_left,
            has_mic,
        });
    }
    if first == "--record-region" {
        let parse_i32 = |raw: Option<std::ffi::OsString>, label: &str| -> Result<i32> {
            raw.with_context(|| format!("Provide {label} after --record-region."))?
                .to_string_lossy()
                .parse()
                .with_context(|| format!("Invalid {label} for --record-region."))
        };
        let parse_u32 = |raw: Option<std::ffi::OsString>, label: &str| -> Result<u32> {
            raw.with_context(|| format!("Provide {label} after --record-region."))?
                .to_string_lossy()
                .parse()
                .with_context(|| format!("Invalid {label} for --record-region."))
        };
        let x = parse_i32(args.next(), "X")?;
        let y = parse_i32(args.next(), "Y")?;
        let width = parse_u32(args.next(), "width")?.max(1);
        let height = parse_u32(args.next(), "height")?.max(1);
        if let Some(extra) = args.next() {
            anyhow::bail!("Unknown --record-region option: {}", extra.to_string_lossy());
        }
        return Ok(LaunchMode::Hub {
            initial_record_region: Some(SelectionRect {
                x,
                y,
                width,
                height,
            }),
            auto_start_tray: true,
        });
    }
    if first == "--render-review" {
        let scenario = args
            .next()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "hub".to_string());
        let output = args
            .next()
            .map(PathBuf::from)
            .context("Provide an output PNG path for --render-review.")?;
        return Ok(LaunchMode::RenderReview { scenario, output });
    }
    anyhow::bail!("Unknown Shutterpane option: {}", first.to_string_lossy());
}

fn main() -> ExitCode {
    let mode = match parse_mode() {
        Ok(mode) => mode,
        Err(error) => {
            rfd::MessageDialog::new()
                .set_title("Shutterpane")
                .set_level(rfd::MessageLevel::Error)
                .set_description(format!("{error:#}"))
                .show();
            return ExitCode::FAILURE;
        }
    };
    let headless = matches!(mode, LaunchMode::AudioDevices | LaunchMode::CaptureAudio { .. });
    match app::run(mode) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if headless {
                eprintln!("{error:#}");
            } else {
                rfd::MessageDialog::new()
                    .set_title("Shutterpane")
                    .set_level(rfd::MessageLevel::Error)
                    .set_description(format!("{error:#}"))
                    .show();
            }
            ExitCode::FAILURE
        }
    }
}
