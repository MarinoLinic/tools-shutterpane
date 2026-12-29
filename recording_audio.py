"""Owned, opt-in Windows audio capture, device discovery, and final MP4 mux. No network or installs."""
from contextlib import closing
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

HIDDEN = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
AUDIO_CHOICES = ('none', 'microphone', 'system', 'both')


def list_audio_devices() -> dict:
    """List active Windows capture microphones and playback outputs via WASAPI."""
    if os.name != 'nt':
        raise RuntimeError('Audio device listing requires Windows.')
    powershell = shutil.which('powershell')
    if not powershell:
        raise RuntimeError('Windows PowerShell is required to list WASAPI audio devices.')
    command = [
        powershell, '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', str(Path(__file__).with_name('capture_audio.ps1')),
        '-ListDevices',
    ]
    result = subprocess.run(
        command,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        encoding='utf-8',
        errors='replace',
        timeout=20,
        creationflags=HIDDEN,
    )
    if result.returncode:
        detail = (result.stderr or result.stdout).strip()
        raise RuntimeError(detail or 'Could not list Windows audio devices.')
    data = json.loads(result.stdout)
    if not isinstance(data, dict):
        raise RuntimeError('Unexpected audio device list format.')
    return {
        'microphones': list(data.get('microphones', [])),
        'outputs': list(data.get('outputs', [])),
    }


class AudioCapture:
    def __init__(self, work: Path, mode: str, duration=None, mic_device=None, system_device=None):
        self.work, self.mode = work, mode
        self.process = None
        self.log = None
        self.duration = duration
        self.mic_device = mic_device or None
        self.system_device = system_device or None

    def prepare(self):
        powershell = shutil.which('powershell')
        if not powershell:
            raise RuntimeError('Windows PowerShell is required for optional WASAPI audio.')
        self.work.mkdir(exist_ok=False)
        self.log = (self.work / 'audio.log').open('wb')
        command = [powershell, '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
                   '-File', str(Path(__file__).with_name('capture_audio.ps1')),
                   '-Work', str(self.work), '-Mode', self.mode, '-Owner', str(os.getpid()),
                   '-Duration', str(self.duration or 0)]
        if self.mic_device:
            command += ['-MicDevice', self.mic_device]
        if self.system_device:
            command += ['-SystemDevice', self.system_device]
        try:
            self.process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=self.log,
                                            stderr=self.log, creationflags=HIDDEN)
            deadline = time.monotonic() + 20
            while not (self.work / 'ready').exists():
                if self.process.poll() is not None:
                    raise RuntimeError(self.error() or 'Could not open the selected Windows audio device.')
                if time.monotonic() > deadline:
                    raise RuntimeError('Timed out opening Windows audio devices.')
                time.sleep(.05)
        except BaseException:
            self.stop()
            raise

    def set_mic_muted(self, muted: bool) -> bool:
        if self.mode not in ('microphone', 'both'):
            return False
        sentinel = self.work / 'mic_muted'
        if muted:
            self.work.mkdir(parents=True, exist_ok=True)
            sentinel.touch(exist_ok=True)
        else:
            sentinel.unlink(missing_ok=True)
        return bool(muted)

    def error(self):
        path = self.work / 'error.txt'
        return path.read_text(encoding='utf-8-sig').strip() if path.exists() else ''

    def begin(self):
        (self.work / 'start').touch(exist_ok=False)

    def stop(self):
        if self.process is None:
            if self.log:
                self.log.close()
            return ''
        signal_error = None
        forced = False
        try:
            with closing(self.log):
                try:
                    (self.work / 'stop').touch(exist_ok=True)
                except OSError as exc:
                    signal_error = exc
                try:
                    self.process.wait(timeout=1 if signal_error else 8)
                except subprocess.TimeoutExpired:
                    forced = True
                    # The WASAPI helper runs in this PowerShell process. Use its owned handle.
                    self.process.kill()
                    self.process.wait(timeout=4)
        except (OSError, subprocess.SubprocessError) as cleanup_error:
            if signal_error is None:
                raise
            raise signal_error from cleanup_error
        if signal_error is not None:
            raise signal_error
        return self.error() or ('Audio capture did not stop cleanly.' if forced or self.process.returncode else '')

    def mux(self, executable, video, output, log):
        inputs = [self.work / f'{name}.wav' for name in ('system', 'microphone')
                  if self.mode in (name, 'both')]
        command = [executable, '-hide_banner', '-loglevel', 'error', '-nostdin', '-n', '-i', str(video)]
        for path in inputs:
            command += ['-i', str(path)]
        # Pad even a completely quiet endpoint, keeping the full video duration.
        filters = ('[1:a][2:a]amix=inputs=2:duration=longest:normalize=1,apad[a]'
                   if len(inputs) == 2 else '[1:a]apad[a]')
        command += ['-filter_complex', filters, '-map', '0:v:0', '-map', '[a]', '-c:v', 'copy',
                    '-c:a', 'aac', '-b:a', '192k', '-shortest', '-movflags', '+faststart', str(output)]
        result = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                stderr=log, creationflags=HIDDEN)
        if result.returncode:
            raise RuntimeError('Could not combine captured audio and video; see the retained recording log.')
