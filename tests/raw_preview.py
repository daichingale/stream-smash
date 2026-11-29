import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

repo = Path(__file__).resolve().parents[1]
engine = repo / "target" / "debug" / ("stream-smash.exe" if os.name == "nt" else "stream-smash")
backend = os.environ.copy()
if "--gstreamer" in sys.argv:
    backend.update({"SMASH_MEDIA_BACKEND": "gstreamer",
                    "STREAM_SMASH_FFMPEG": str(repo / "missing-ffmpeg")})
with tempfile.TemporaryDirectory(prefix="stream smash preview ") as directory:
    packed = "--bgr24" in sys.argv
    with socket.create_server(("127.0.0.1", 0)) as listener:
        root = Path(directory)
        with (root / "engine.log").open("wb") as log:
            process = subprocess.Popen([
                str(engine), "record", "--test-pattern", "--size", "1280x720", "--fps", "60",
                "--seconds", "9", "--preview-port", str(listener.getsockname()[1]),
                "--preview-size", "640x360", "--preview-fps", "60", "--output-dir", str(root),
                *(["--preview-bgr24"] if packed else []),
            ], env=backend, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
            try:
                listener.settimeout(5)
                connection, _ = listener.accept()
                with connection, connection.makefile("rb") as frames:
                    connection.settimeout(3)
                    frame_bytes = 640 * 360 * (3 if packed else 4)
                    a = frames.read(frame_bytes)
                    b = frames.read(frame_bytes)
                    assert len(a) == len(b) == frame_bytes
                    changed = a != b
                    for _ in range(150):
                        frame = frames.read(frame_bytes)
                        assert len(frame) == frame_bytes
                        changed |= a != frame
                    assert changed
                    started = time.monotonic()
                    for _ in range(120):
                        assert len(frames.read(frame_bytes)) == frame_bytes
                    fps = 120 / (time.monotonic() - started)
                    assert fps > 48, fps
                    time.sleep(1)
                # Close the consumer mid-recording. All recording frames must still arrive.
                assert process.wait(timeout=18) == 0
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
        recording, = root.glob("*.mkv")
        count = subprocess.check_output([
            "ffprobe", "-v", "error", "-count_frames", "-select_streams", "v:0",
            "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0", str(recording),
        ], text=True).strip()
        assert count == "540", (count, (root / "engine.log").read_text(errors="replace"))
        print(f"Received {fps:.1f} fps at 640x360; all {count} frames recorded after preview disconnect.")
