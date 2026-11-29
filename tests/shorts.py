"""Check recording markers, clip selection, and the vertical MP4 offline."""
import csv
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

root = Path(__file__).resolve().parents[1]
engine = root / "target" / "debug" / ("stream-smash.exe" if os.name == "nt" else "stream-smash")
gstreamer = "--gstreamer" in sys.argv
backend = os.environ.copy()
if gstreamer:
    backend.update({"SMASH_MEDIA_BACKEND": "gstreamer",
                    "STREAM_SMASH_FFMPEG": str(root / "missing-ffmpeg"),
                    "STREAM_SMASH_FFPROBE": str(root / "missing-ffprobe")})

def run(*args):
    result = subprocess.run(args, env=backend, capture_output=True, timeout=40)
    assert result.returncode == 0, result.stderr.decode(errors="replace")
    return result.stdout

def fixture(file, color, audio):
    sound = ["-f", "lavfi", "-i", "sine=frequency=450"] if audio else []
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"color={color}:s=320x180:r=30",
        *sound, "-t", "8", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-threads", "2", str(file))

with tempfile.TemporaryDirectory(prefix="stream smash shorts ") as directory:
    tmp = Path(directory)
    p = subprocess.Popen(
        [str(engine), "record", "--test-pattern", "--size", "320x180", "--fps", "30",
         "--seconds", "5", "--output-dir", str(tmp)],
        env=backend, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    try:
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline and p.poll() is None:
            line = p.stdout.readline()
            if line.startswith("Media time:") or (" | frames " in line and not line.startswith("N/A")):
                break
        p.stdin.write("mark knockout\nmark match-end\nmark moment\n")
        p.stdin.flush()
        out, err = p.communicate(timeout=15)
        assert p.returncode == 0, err
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    sheet, = tmp.glob("*.markers.csv")
    with sheet.open(encoding="utf-8-sig", newline="") as f:
        rows = list(csv.reader(f))
    assert [row[1] for row in rows[1:]] == ["1", "1", "2"], rows
    assert [row[4] for row in rows[1:]] == ["撃墜", "試合終了", "注目"], rows

    first, second = tmp / "round A.mkv", tmp / "round B.mkv"
    fixture(first, "blue", True)
    fixture(second, "red", False)
    first.with_suffix(".markers.csv").write_text(
        "番号,試合,タイムコード,経過秒,種類\n1,1,00:00:04.000,4.000,撃墜\n2,1,00:00:07.000,7.000,試合終了\n",
        encoding="utf-8-sig")
    audio_clip = tmp / "round B-Highlight-001-Audio.mkv"
    audio_clip.write_bytes(second.read_bytes())
    output = tmp / "縦型.mp4"
    out = run(str(engine), "short", str(output), str(first), str(second))
    assert b"Short: 2 clips, 12.0 seconds" in out, out
    metadata = json.loads(run("ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", str(output)))
    video = next(x for x in metadata["streams"] if x["codec_type"] == "video")
    assert (video["width"], video["height"], video["avg_frame_rate"]) == (720, 1280, "30/1"), video
    assert any(x["codec_type"] == "audio" for x in metadata["streams"])
    assert abs(float(metadata["format"]["duration"]) - 12) < 0.15
    for timestamp, channel in (("2", 2), ("8", 0)):
        pixel = run("ffmpeg", "-v", "error", "-ss", timestamp, "-i", str(output), "-an",
                    "-vf", "format=rgb24,crop=1:1:360:640", "-frames:v", "1", "-f", "rawvideo", "-")
        assert pixel[channel] > 200, pixel
    assert not list(tmp.glob("*.partial.mp4"))
print("Recorded CSV match markers; combined marked and audio-detected clips into a 720x1280 short.")
