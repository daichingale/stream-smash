"""Exercise the GStreamer capture cadence with and without a long input gap."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


root = Path(__file__).resolve().parents[1]
engine = root / "target" / "debug" / ("smash-media.exe" if os.name == "nt" else "smash-media")


with tempfile.TemporaryDirectory(prefix="stream smash cadence ") as temporary:
    folder = Path(temporary)
    for gap in (False, True):
        source = folder / ("gap.mkv" if gap else "source.mkv")
        filters = ["-vf", "select='not(between(t,1,1.5))'", "-fps_mode", "vfr"] if gap else []
        subprocess.run([
            "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=30",
            "-t", "3", *filters, "-c:v", "libx264", "-pix_fmt", "yuv420p", str(source),
        ], check=True, timeout=15)
        recordings = folder / ("gapped" if gap else "regular")
        subprocess.run([
            engine, "record", "--backend", "gstreamer", "--encoder", "cpu", "--quality", "fast",
            "--input", source, "--size", "320x180", "--fps", "60", "--output-dir", recordings,
        ], check=True, timeout=15, stdin=subprocess.DEVNULL,
            env={**os.environ, "STREAM_SMASH_FFMPEG": str(folder / "unavailable")})
        recording, = recordings.glob("*.mkv")
        probe = json.loads(subprocess.check_output([
            "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_frames",
            "-show_entries", "frame=best_effort_timestamp_time", "-of", "json", recording,
        ], text=True, timeout=15))
        timestamps = [float(frame["best_effort_timestamp_time"]) for frame in probe["frames"]]
        intervals = [end - start for start, end in zip(timestamps, timestamps[1:])]
        if gap:
            assert 140 <= len(timestamps) <= 153 and max(intervals) > 0.4, timestamps
        else:
            assert 179 <= len(timestamps) <= 180 and max(intervals) < 0.02, timestamps
        print(f"{len(timestamps)} frames, largest timestamp gap {max(intervals):.3f} s")
