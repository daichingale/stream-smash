"""Exercise the real RIFE engine with a short video and an audio track."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


repo = Path(__file__).resolve().parents[1]
engine = repo / "target" / "debug" / ("smash-media.exe" if os.name == "nt" else "smash-media")

with tempfile.TemporaryDirectory(prefix="smash AI % ") as temporary:
    work = Path(temporary)
    source = work / "試合 素材.mkv"
    output = work / "滑らか.mp4"
    subprocess.run([
        "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=128x72:rate=30",
        "-f", "lavfi", "-i", "sine=sample_rate=48000", "-t", "0.4",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", source,
    ], check=True, timeout=15)
    absent = str(work / "absent")
    subprocess.run([engine, "interpolate", source, output], check=True, timeout=60, env={
        **os.environ,
        "STREAM_SMASH_FFMPEG": absent, "SMASH_MEDIA_FFMPEG": absent,
        "STREAM_SMASH_FFPROBE": absent, "SMASH_MEDIA_FFPROBE": absent,
    })
    tracks = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-show_streams", "-of", "json", output,
    ], text=True, timeout=15))["streams"]
    video, = (track for track in tracks if track["codec_type"] == "video")
    audio, = (track for track in tracks if track["codec_type"] == "audio")
    assert video["r_frame_rate"] == "60/1" and video["nb_read_frames"] == "24", video
    assert abs(float(video["duration"]) - float(audio["duration"])) < 1 / 60, tracks
    decoded = subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", output, "-f", "rawvideo", "-pix_fmt", "gray", "-",
    ], timeout=15)
    size = 128 * 72
    # An interior generated frame must carry new pixels, not just repeat a neighbor.
    previous, middle, following = (decoded[index * size:(index + 1) * size] for index in (6, 7, 8))
    assert previous != middle and middle != following
    assert not list(work.glob(".smash-media-*"))

print("Real RIFE converted 12 video frames to 24 at 60 fps; AAC duration stayed in sync.")
