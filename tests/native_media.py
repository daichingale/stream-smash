import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile


root = Path(__file__).resolve().parents[1]
engine = root / "target" / "release" / ("smash-media.exe" if os.name == "nt" else "smash-media")


with tempfile.TemporaryDirectory(prefix="native media ") as directory:
    work = Path(directory)
    missing = str(work / "missing-backend")
    native_env = {
        **os.environ,
        "PATH": "",
        "SMASH_MEDIA_FFMPEG": missing,
        "SMASH_MEDIA_FFPROBE": missing,
        "STREAM_SMASH_FFMPEG": missing,
        "STREAM_SMASH_FFPROBE": missing,
    }

    def run(*args, **kwargs):
        return subprocess.run([engine, *args], env=native_env, timeout=20, **kwargs)

    frames = [bytes((offset + j) % 256 for j in range(48)) for offset in (16, 32, 48)]
    y4m = work / "試合.y4m"
    y4m.write_bytes(b"YUV4MPEG2 W8 H4 F60000:1001 Ip A1:1 C420jpeg\n"
                    + b"".join(b"FRAME\n" + frame for frame in frames))
    avi = work / "記録.avi"
    run("convert", y4m, avi, check=True)
    pipe = work / "入力.avi"
    run("convert", "-", pipe, input=y4m.read_bytes(), check=True)
    assert avi.read_bytes() == pipe.read_bytes()
    metadata = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-count_frames",
        "-show_entries", "stream=codec_name,r_frame_rate,nb_read_frames",
        "-of", "json", avi,
    ], text=True))
    assert metadata["streams"][0] == {
        "codec_name": "rawvideo", "r_frame_rate": "60000/1001", "nb_read_frames": "3",
    }
    decoded = subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", avi, "-f", "rawvideo", "-pix_fmt", "yuv420p", "-",
    ])
    assert decoded == b"".join(frames)
    y4m.write_bytes(y4m.read_bytes()[:-1])
    broken_avi = work / "broken.avi"
    assert run("convert", y4m, broken_avi).returncode != 0
    assert not broken_avi.exists()

    pcm = b"\x00\x00\x80\xff\xff\x7f\x01\x23\x45"
    fmt = b"fmt " + struct.pack("<IHHIIHH", 16, 1, 1, 48000, 144000, 3, 24)
    data = b"data" + struct.pack("<I", len(pcm)) + pcm + b"\x00"
    source = work / "入力.wav"
    source.write_bytes(b"RIFF" + struct.pack("<I", 4 + len(fmt) + len(data)) + b"WAVE" + fmt + data)
    trimmed = work / "切り出し.wav"
    run("trim-wave", source, trimmed, "1", "2", check=True)
    assert trimmed.read_bytes()[12:36] == fmt
    assert trimmed.read_bytes()[36:] == b"data\x03\x00\x00\x00" + pcm[3:6] + b"\x00"
    original = trimmed.read_bytes()
    assert run("trim-wave", source, trimmed, "0", "1").returncode != 0
    assert trimmed.read_bytes() == original
    invalid = work / "invalid.wav"
    assert run("trim-wave", source, invalid, "2", "4").returncode != 0
    assert not invalid.exists() and not list(work.glob(".smash-media-*"))

print("Native AVI preserved all pixels and frame rate. Native WAV trim preserved exact 24-bit samples.")
