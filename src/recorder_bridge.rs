use crate::annotations::SelectionRect;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
    thread,
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioDeviceList {
    pub microphones: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

#[derive(Debug, Clone)]
pub enum RecorderEvent {
    Started {
        output: PathBuf,
        session: PathBuf,
    },
    Progress {
        elapsed: f64,
        completed_fragments: u32,
    },
    State(String),
    AudioState {
        mic_muted: bool,
    },
    Saved {
        file: PathBuf,
        warning: Option<String>,
    },
    Failed {
        error: String,
        session: Option<PathBuf>,
    },
    Exited(Option<i32>),
}

#[derive(Deserialize)]
struct RawBridgeMessage {
    event: String,
    output: Option<String>,
    session: Option<String>,
    elapsed: Option<f64>,
    completed_fragments: Option<u32>,
    state: Option<String>,
    mic_muted: Option<bool>,
    files: Option<Vec<String>>,
    warning: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RecordStartRequest {
    pub repo_root: PathBuf,
    pub output: PathBuf,
    pub source: String,
    pub window_title: Option<String>,
    pub region: Option<SelectionRect>,
    pub fps: u32,
    pub audio: String,
    pub mic_device: Option<String>,
    pub system_device: Option<String>,
}

pub struct RecordingSession {
    child: Child,
    stdin: Option<ChildStdin>,
    pub events: mpsc::Receiver<RecorderEvent>,
    stop_sent: bool,
}

impl RecordingSession {
    pub fn start(req: &RecordStartRequest) -> Result<Self> {
        let script = req.repo_root.join("screen_tools.py");
        anyhow::ensure!(
            script.is_file(),
            "Recording engine script missing at {}",
            script.display()
        );
        let mut cmd = python_command(&script);
        cmd.arg("record-bridge")
            .arg("--source")
            .arg(&req.source)
            .arg("--fps")
            .arg(req.fps.to_string())
            .arg("--audio")
            .arg(&req.audio)
            .arg("--output")
            .arg(&req.output);
        if let Some(mic) = &req.mic_device
            && !mic.trim().is_empty()
        {
            cmd.arg("--mic-device").arg(mic);
        }
        if let Some(sys) = &req.system_device
            && !sys.trim().is_empty()
        {
            cmd.arg("--system-device").arg(sys);
        }
        if let Some(title) = &req.window_title {
            cmd.arg("--window-title").arg(title);
        }
        if let Some(region) = req.region {
            cmd.arg("--region")
                .arg(region.x.to_string())
                .arg(region.y.to_string())
                .arg(region.width.to_string())
                .arg(region.height.to_string());
        }
        cmd.current_dir(&req.repo_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn().context("Start Python recording bridge")?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().context("Missing bridge stdout")?;
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut saw_terminal = false;
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(msg) = serde_json::from_str::<RawBridgeMessage>(trimmed) {
                    let ev = match msg.event.as_str() {
                        "started" => RecorderEvent::Started {
                            output: PathBuf::from(msg.output.unwrap_or_default()),
                            session: PathBuf::from(msg.session.unwrap_or_default()),
                        },
                        "progress" => RecorderEvent::Progress {
                            elapsed: msg.elapsed.unwrap_or(0.0),
                            completed_fragments: msg.completed_fragments.unwrap_or(0),
                        },
                        "state" => {
                            RecorderEvent::State(msg.state.unwrap_or_else(|| "finalizing".into()))
                        }
                        "audio_state" => RecorderEvent::AudioState {
                            mic_muted: msg.mic_muted.unwrap_or(false),
                        },
                        "saved" => {
                            saw_terminal = true;
                            let file = msg
                                .files
                                .and_then(|mut f| f.drain(..).next())
                                .map(PathBuf::from)
                                .unwrap_or_default();
                            RecorderEvent::Saved {
                                file,
                                warning: msg.warning,
                            }
                        }
                        "failed" => {
                            saw_terminal = true;
                            RecorderEvent::Failed {
                                error: msg
                                    .error
                                    .unwrap_or_else(|| "Recording failed.".to_string()),
                                session: msg.session.map(PathBuf::from),
                            }
                        }
                        _ => continue,
                    };
                    if tx.send(ev).is_err() {
                        break;
                    }
                }
            }
            if !saw_terminal {
                let _ = tx.send(RecorderEvent::Exited(None));
            }
        });

        Ok(Self {
            child,
            stdin,
            events: rx,
            stop_sent: false,
        })
    }

    pub fn set_mic_muted(&mut self, muted: bool) {
        if self.stop_sent {
            return;
        }
        if let Some(stdin) = &mut self.stdin {
            let line = if muted { "mute_mic\n" } else { "unmute_mic\n" };
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.flush();
        }
    }

    pub fn stop(&mut self) {
        if self.stop_sent {
            return;
        }
        self.stop_sent = true;
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"stop\n");
            let _ = stdin.flush();
        }
    }

    pub fn wait_and_cleanup(&mut self) {
        self.stop();
        let _ = self.child.wait();
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        self.stop();
        for _ in 0..40 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn list_audio_devices(repo_root: &Path) -> Result<AudioDeviceList> {
    let script = repo_root.join("screen_tools.py");
    let mut cmd = python_command(&script);
    cmd.arg("audio-devices")
        .arg("--print-json")
        .current_dir(repo_root);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().context("Run screen_tools.py audio-devices")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    #[derive(Deserialize)]
    struct CliOutput {
        exit_code: i32,
        results: Vec<CliResult>,
    }
    #[derive(Deserialize)]
    struct CliResult {
        #[serde(default)]
        microphones: Vec<AudioDevice>,
        #[serde(default)]
        outputs: Vec<AudioDevice>,
        error: Option<String>,
    }
    if let Ok(parsed) = serde_json::from_str::<CliOutput>(&stdout) {
        if parsed.exit_code == 0 {
            if let Some(first) = parsed.results.into_iter().next() {
                return Ok(AudioDeviceList {
                    microphones: first.microphones,
                    outputs: first.outputs,
                });
            }
        } else if let Some(err) = parsed.results.first().and_then(|r| r.error.as_deref()) {
            anyhow::bail!("{err}");
        }
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    anyhow::bail!("Could not list audio devices: {}", stderr.trim());
}

pub fn run_recover(repo_root: &Path, session_dir: &Path, output_mp4: &Path) -> Result<PathBuf> {
    let script = repo_root.join("screen_tools.py");
    let mut cmd = python_command(&script);
    cmd.arg("recover")
        .arg(session_dir)
        .arg("-o")
        .arg(output_mp4)
        .arg("--print-json")
        .current_dir(repo_root);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().context("Run screen_tools.py recover")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    #[derive(Deserialize)]
    struct CliOutput {
        exit_code: i32,
        results: Vec<CliResult>,
    }
    #[derive(Deserialize)]
    struct CliResult {
        files: Vec<String>,
        error: Option<String>,
    }
    if let Ok(parsed) = serde_json::from_str::<CliOutput>(&stdout) {
        if parsed.exit_code == 0
            && let Some(first) = parsed.results.first()
            && let Some(file) = first.files.first()
        {
            return Ok(PathBuf::from(file));
        }
        if let Some(err) = parsed.results.first().and_then(|r| r.error.as_deref()) {
            anyhow::bail!("{err}");
        }
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    anyhow::bail!("Recovery failed: {}", stderr.trim());
}

fn python_command(script: &Path) -> Command {
    if let Some(custom) = std::env::var_os("SHUTTERPANE_PYTHON") {
        let mut cmd = Command::new(custom);
        cmd.arg("-X").arg("utf8").arg(script);
        return cmd;
    }
    let bundled_candidates = [
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join("runtime").join("python").join("python.exe"))),
        script
            .parent()
            .and_then(Path::parent)
            .map(|root| root.join("runtime").join("python").join("python.exe")),
    ];
    for candidate in bundled_candidates.into_iter().flatten() {
        if candidate.is_file() {
            let mut cmd = Command::new(candidate);
            cmd.arg("-X").arg("utf8").arg(script);
            return cmd;
        }
    }
    #[cfg(windows)]
    {
        if command_exists("py") {
            let mut cmd = Command::new("py");
            cmd.arg("-3.12").arg("-X").arg("utf8").arg(script);
            return cmd;
        }
        let mut cmd = Command::new("python");
        cmd.arg("-X").arg("utf8").arg(script);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("python3");
        cmd.arg("-X").arg("utf8").arg(script);
        cmd
    }
}

#[cfg(windows)]
fn command_exists(name: &str) -> bool {
    let mut cmd = Command::new("where.exe");
    cmd.arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}
