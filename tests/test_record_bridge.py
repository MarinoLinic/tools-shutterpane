"""Verify record-bridge JSON-line control using a synthetic FFmpeg test source."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from fixture_paths import test_artifact_path
import screen_tools as screen


@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "FFmpeg and FFprobe are required")
class RecordBridgeContracts(unittest.TestCase):
    def setUp(self):
        self.work = test_artifact_path()
        self.work.mkdir(parents=True)

    def spawn_bridge(self, output: Path) -> subprocess.Popen[str]:
        script = (
            "import sys; from unittest.mock import patch; "
            "import screen_tools as s; "
            "patch('screen_tools.input_options', return_value=['-re', '-f', 'lavfi', '-i', 'testsrc2=size=160x90:rate=15']).start(); "
            f"raise SystemExit(s.main(['record-bridge', '--fps', '15', '--output', {str(output)!r}]))"
        )
        return subprocess.Popen(
            [sys.executable, "-X", "utf8", "-c", script],
            cwd=str(Path(screen.__file__).resolve().parent),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            creationflags=screen.HIDDEN,
        )

    def test_bridge_streams_events_and_stops_cleanly_on_command(self):
        output = self.work / "Čaj-bridge.mp4"
        proc = self.spawn_bridge(output)
        events = []
        try:
            assert proc.stdout is not None and proc.stdin is not None
            saw_started = False
            while True:
                line = proc.stdout.readline()
                if not line:
                    break
                event = json.loads(line)
                events.append(event)
                if event["event"] == "started":
                    saw_started = True
                if saw_started and event["event"] == "progress":
                    proc.stdin.write("stop\n")
                    proc.stdin.flush()
            code = proc.wait(timeout=30)
            stderr = proc.stderr.read() if proc.stderr else ""
        finally:
            for stream in (proc.stdin, proc.stdout, proc.stderr):
                if stream is not None:
                    try:
                        stream.close()
                    except OSError:
                        pass
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
        self.assertEqual(code, 0, f"stderr={stderr!r} events={events!r}")
        names = [e["event"] for e in events]
        self.assertIn("started", names)
        self.assertIn("progress", names)
        self.assertIn("finalizing", [e.get("state") for e in events if e["event"] == "state"])
        self.assertEqual(events[-1]["event"], "saved")
        self.assertEqual(events[-1]["files"], [str(output.resolve())])
        self.assertTrue(output.is_file())
        screen.probe(output)

    def test_bridge_toggles_mic_mute_and_emits_audio_state(self):
        output = self.work / "mic-mute-bridge.mp4"
        script = (
            "import shutil, sys\n"
            "from unittest.mock import patch\n"
            "import recording_recovery as rr\n"
            "import screen_tools as s\n"
            "patch('screen_tools.input_options', return_value=['-re', '-f', 'lavfi', '-i', 'testsrc2=size=160x90:rate=15']).start()\n"
            "orig_audio = s.AudioCapture\n"
            "class FakeAudio:\n"
            "    def __init__(self, work, mode, duration=None, mic_device=None, system_device=None):\n"
            "        self.work, self.mode, self.process = work, mode, None\n"
            "        self.work.mkdir(parents=True, exist_ok=True)\n"
            "    def prepare(self):\n"
            "        (self.work / 'microphone.wav').write_bytes(b'stub')\n"
            "    def begin(self): pass\n"
            "    def set_mic_muted(self, muted):\n"
            "        return orig_audio.set_mic_muted(self, muted)\n"
            "    def stop(self): return ''\n"
            "    def mux(self, exe, video, out, log):\n"
            "        shutil.copyfile(video, out)\n"
            "patch('screen_tools.AudioCapture', FakeAudio).start()\n"
            "patch('recording_recovery.AudioCapture', FakeAudio).start()\n"
            "patch.object(rr, '_probe', lambda path, expect_audio: {'streams': [{'codec_type': 'video', 'duration': '1.0'}]}).start()\n"
            f"raise SystemExit(s.main(['record-bridge', '--fps', '15', '--audio', 'microphone', '--output', {str(output)!r}]))\n"
        )
        proc = subprocess.Popen(
            [sys.executable, "-X", "utf8", "-c", script],
            cwd=str(Path(screen.__file__).resolve().parent),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            creationflags=screen.HIDDEN,
        )
        events = []
        session_dir = None
        saw_muted = False
        saw_unmuted = False
        try:
            assert proc.stdout is not None and proc.stdin is not None
            sent_mute = False
            sent_unmute = False
            while True:
                line = proc.stdout.readline()
                if not line:
                    break
                event = json.loads(line)
                events.append(event)
                if event["event"] == "started":
                    session_dir = Path(event["session"])
                elif event["event"] == "progress" and not sent_mute:
                    sent_mute = True
                    proc.stdin.write("mute_mic\n")
                    proc.stdin.flush()
                elif event["event"] == "audio_state" and event.get("mic_muted") is True:
                    saw_muted = True
                    assert session_dir is not None and (session_dir / "audio" / "mic_muted").is_file()
                    sent_unmute = True
                    proc.stdin.write("unmute_mic\n")
                    proc.stdin.flush()
                elif event["event"] == "audio_state" and sent_unmute and event.get("mic_muted") is False:
                    saw_unmuted = True
                    assert session_dir is not None and not (session_dir / "audio" / "mic_muted").exists()
                    proc.stdin.write("stop\n")
                    proc.stdin.flush()
            code = proc.wait(timeout=30)
            stderr = proc.stderr.read() if proc.stderr else ""
        finally:
            for stream in (proc.stdin, proc.stdout, proc.stderr):
                if stream is not None:
                    try:
                        stream.close()
                    except OSError:
                        pass
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
        self.assertEqual(code, 0, f"stderr={stderr!r} events={events!r}")
        self.assertTrue(saw_muted)
        self.assertTrue(saw_unmuted)
        self.assertEqual(events[-1]["event"], "saved")


if __name__ == "__main__":
    unittest.main()
