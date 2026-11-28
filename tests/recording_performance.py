"""Measure one Linux recording run, including the media engine's child processes."""

import argparse
import json
from pathlib import Path
import resource
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path, help="Path to a Linux stream-smash executable")
    parser.add_argument("--seconds", type=int, default=6)
    parser.add_argument("--quality", choices=("fast", "balanced", "detail"), default="balanced")
    args = parser.parse_args()
    if args.seconds < 1:
        parser.error("--seconds must be positive")

    with tempfile.TemporaryDirectory(prefix="stream smash benchmark ") as directory:
        started = time.monotonic()
        subprocess.run(
            [
                str(args.engine.resolve()), "record", "--test-pattern", "--size", "1920x1080",
                "--fps", "60", "--bitrate", "12000", "--seconds", str(args.seconds),
                "--quality", args.quality, "--encoder", "cpu", "--output-dir", directory,
            ],
            check=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, timeout=args.seconds + 40,
        )
        elapsed = time.monotonic() - started
        usage = resource.getrusage(resource.RUSAGE_CHILDREN)
        recording, = Path(directory).glob("*.mkv")
        metadata = json.loads(subprocess.check_output(
            [
                "ffprobe", "-v", "error", "-count_frames",
                "-show_entries", "stream=codec_type,codec_name,width,height,nb_read_frames",
                "-of", "json", str(recording),
            ],
            text=True,
        ))
        video, = (stream for stream in metadata["streams"] if stream["codec_type"] == "video")
        audio, = (stream for stream in metadata["streams"] if stream["codec_type"] == "audio")
        expected_frames = args.seconds * 60
        assert (video["codec_name"], video["width"], video["height"]) == ("h264", 1920, 1080), video
        assert int(video["nb_read_frames"]) == expected_frames, video
        assert audio["codec_name"] == "aac" and int(audio["nb_read_frames"]) > 0, audio
        print(f"1080p60 H.264/AAC, {expected_frames} frames ({args.quality})")
        print(f"Elapsed {elapsed:.2f} s, CPU {usage.ru_utime + usage.ru_stime:.2f} s, "
              f"peak individual process RSS {usage.ru_maxrss / 1024:.1f} MiB")


if __name__ == "__main__":
    main()
