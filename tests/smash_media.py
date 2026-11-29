import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


base = Path(__file__).resolve().parents[1]
engine = base / "target" / "debug" / ("smash-media.exe" if os.name == "nt" else "smash-media")
gstreamer = "--gstreamer" in sys.argv
backend_environment = os.environ.copy()
if gstreamer:
    backend_environment.update({
        "SMASH_MEDIA_BACKEND": "gstreamer",
        "SMASH_MEDIA_FFMPEG": str(base / "absent-ffmpeg"),
        "STREAM_SMASH_FFMPEG": str(base / "absent-ffmpeg"),
        "SMASH_MEDIA_FFPROBE": str(base / "absent-ffprobe"),
        "STREAM_SMASH_FFPROBE": str(base / "absent-ffprobe"),
    })


def media(*args, check=True):
    return subprocess.run([engine, *args], env=backend_environment, check=check,
                          stdin=subprocess.DEVNULL, timeout=30)


def streams(path):
    result = subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-show_entries",
        "stream=codec_name,codec_type,nb_read_frames", "-of", "json", str(path),
    ], text=True, timeout=30)
    return {stream["codec_type"]: stream for stream in json.loads(result)["streams"]}


with tempfile.TemporaryDirectory(prefix="smash media ") as directory:
    folder = Path(directory)
    media("record", "--test-pattern", "--size", "320x180", "--fps", "30", "--encoder", "cpu",
          "--seconds", "2", "--output-dir", folder)
    source, = folder.glob("*.mkv")
    assert streams(source)["video"]["nb_read_frames"] == "60"
    formats = {
        "mp4": {"video": "h264", "audio": "aac"},
        "mkv": {"video": "h264", "audio": "aac"},
        "webm": {"video": "vp9", "audio": "opus"},
        "m4a": {"audio": "aac"},
        "wav": {"audio": "pcm_s16le"},
    }
    if gstreamer:
        formats.update({"mp3": {"audio": "mp3"}, "flac": {"audio": "flac"}, "ogg": {"audio": "vorbis"}})
    for extension, codecs in formats.items():
        destination = folder / f"変換 テスト.{extension}"
        media("convert", source, destination)
        tracks = streams(destination)
        assert {kind: track["codec_name"] for kind, track in tracks.items()} == codecs, tracks
        if "video" in tracks:
            assert tracks["video"]["nb_read_frames"] == "60", tracks
    remux = folder / "remux.mp4"
    media("convert", source, remux, "--copy")
    assert streams(remux) == streams(source)
    original = remux.read_bytes()
    assert media("convert", source, remux, check=False).returncode != 0
    assert remux.read_bytes() == original
    broken = folder / "broken.mkv"
    broken.write_text("Invalid input")
    failed = folder / "failed.mp4"
    assert media("convert", broken, failed, check=False).returncode != 0
    assert not failed.exists() and not list(folder.glob(".smash-media-*"))

print(f"Standalone recording, {len(formats)} conversion formats, remux, and output protection verified.")
