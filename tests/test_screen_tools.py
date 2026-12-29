import argparse
import contextlib
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from fixture_paths import test_artifact_path
import screen_tools as screen


class CaptureContracts(unittest.TestCase):
    def setUp(self):
        self.work = test_artifact_path()
        self.work.mkdir(parents=True)

    def args(self, **changes):
        values = dict(output=str(self.work/'capture.png'), source='desktop', window_title=None,
                      region=None, print_json=True)
        values.update(changes)
        return argparse.Namespace(**values)

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "FFmpeg required")
    def test_probe_reads_unicode_media_paths(self):
        path = self.work / "Čaj – 東京.mp4"
        screen.subprocess.run(
            ["ffmpeg", "-v", "error", "-n", "-f", "lavfi", "-i",
             "color=size=64x64:duration=0.2", "-c:v", "libx264", str(path)],
            check=True, timeout=30, creationflags=screen.HIDDEN)
        result = screen.probe(path)
        self.assertEqual(result["streams"][0]["codec_type"], "video")
        self.assertEqual(Path(result["format"]["filename"]), path)

    def test_screenshot_never_replaces_existing_file(self):
        path = self.work/'capture.png'
        path.write_bytes(b'keep me')
        out = io.StringIO()
        with patch.object(screen.subprocess, 'run') as run, contextlib.redirect_stdout(out):
            code = screen.run_screenshot(self.args())
        self.assertEqual(code, 1)
        self.assertEqual(path.read_bytes(), b'keep me')
        run.assert_not_called()
        self.assertEqual(json.loads(out.getvalue())['results'][0]['status'], 'failed')

    def test_recording_never_replaces_existing_file(self):
        path = self.work/'capture.mp4'
        path.write_bytes(b'keep me')
        with patch.object(screen.subprocess, 'Popen') as spawn, patch.object(screen, 'AudioCapture') as audio:
            for mode in ('none', 'both'):
                with self.assertRaises(FileExistsError):
                    screen.Recorder('ffmpeg').start(path, 'desktop', audio=mode)
        audio.assert_not_called()
        spawn.assert_not_called()
        self.assertEqual(path.read_bytes(), b'keep me')

    def test_missing_stop_directory_still_releases_owned_audio_helper(self):
        audio = screen.AudioCapture(self.work / 'missing', 'microphone')
        with (self.work / 'audio.log').open('wb') as audio.log:
            audio.process = subprocess.Popen(
                [sys.executable, '-c', 'import time; time.sleep(30)'],
                stdout=audio.log, stderr=audio.log, creationflags=screen.HIDDEN)
            try:
                with self.assertRaises(FileNotFoundError) as failure:
                    audio.stop()
                self.assertEqual(Path(failure.exception.filename), audio.work / 'stop')
                self.assertIsNotNone(audio.process.poll())
                self.assertTrue(audio.log.closed)
            finally:
                if audio.process.poll() is None:
                    audio.process.kill()
                    audio.process.wait(timeout=5)

    def test_default_recording_never_opens_audio_devices(self):
        recorder = screen.Recorder('ffmpeg')
        process = Mock()
        process.poll.return_value = 0
        process.communicate.return_value = (None, None)
        process.returncode = 0
        with patch.object(screen, 'input_options', return_value=[]), patch.object(screen, 'AudioCapture') as audio, patch.object(screen.subprocess, 'Popen', return_value=process), patch.object(screen.time, 'sleep'):
            recorder.start(self.work/'silent.mp4', 'desktop')
            recorder.stop()
        audio.assert_not_called()

    def test_resolve_media_binary_prefers_bundled_runtime_over_path(self):
        import recording_recovery as recovery
        bundle = self.work / 'bundle'
        engine_dir = bundle / 'engine'
        ffmpeg_dir = bundle / 'runtime' / 'ffmpeg'
        engine_dir.mkdir(parents=True)
        ffmpeg_dir.mkdir(parents=True)
        fake_ffmpeg = ffmpeg_dir / ('ffmpeg.exe' if screen.os.name == 'nt' else 'ffmpeg')
        fake_ffmpeg.write_bytes(b'stub')
        fake_module = engine_dir / 'recording_recovery.py'
        with patch.object(recovery, '__file__', str(fake_module)), patch.object(recovery.shutil, 'which', return_value=r'C:\system\ffmpeg.exe') as which:
            self.assertEqual(recovery.resolve_media_binary('ffmpeg'), str(fake_ffmpeg))
            which.assert_not_called()
        with patch.object(recovery, '__file__', str(fake_module)), patch.object(recovery.shutil, 'which', return_value=r'C:\system\ffprobe.exe') as which:
            self.assertEqual(recovery.resolve_media_binary('ffprobe'), r'C:\system\ffprobe.exe')
            which.assert_called_once_with('ffprobe')

    def test_audio_devices_cli_emits_json_contract(self):
        sample = {
            'microphones': [{'id': 'mic-id', 'name': 'USB Mic', 'is_default': True}],
            'outputs': [{'id': 'out-id', 'name': 'Headphones', 'is_default': True}],
        }
        out = io.StringIO()
        with patch.object(screen, 'list_audio_devices', return_value=sample), contextlib.redirect_stdout(out):
            code = screen.main(['audio-devices', '--print-json'])
        self.assertEqual(code, 0)
        payload = json.loads(out.getvalue())
        self.assertEqual(payload['exit_code'], 0)
        result = payload['results'][0]
        self.assertEqual(result['status'], 'inspected')
        self.assertEqual(result['microphones'], sample['microphones'])
        self.assertEqual(result['outputs'], sample['outputs'])

    def test_recorder_forwards_selected_audio_devices(self):
        recorder = screen.Recorder('ffmpeg')
        process = Mock()
        process.poll.return_value = 0
        process.communicate.return_value = (None, None)
        process.returncode = 0
        with patch.object(screen, 'input_options', return_value=[]), \
                patch.object(screen, 'AudioCapture') as audio, \
                patch.object(screen.subprocess, 'Popen', return_value=process), \
                patch.object(screen.time, 'sleep'):
            audio.return_value.process = None
            audio.return_value.stop.return_value = ''
            recorder.start(
                self.work / 'devices.mp4',
                'desktop',
                audio='both',
                mic_device='mic-id',
                system_device='out-id',
            )
            recorder.stop()
        audio.assert_called_once()
        _, kwargs = audio.call_args
        self.assertEqual(kwargs['mic_device'], 'mic-id')
        self.assertEqual(kwargs['system_device'], 'out-id')
        self.assertEqual(recorder.session_data['mic_device'], 'mic-id')
        self.assertEqual(recorder.session_data['system_device'], 'out-id')


if __name__ == '__main__':
    unittest.main()
