"""Interactive Windows end-to-end test. Opens ONLY two synthetic fixture windows."""
import array
from contextlib import ExitStack
from pathlib import Path
import math
import os
import subprocess as p
import sys
import tempfile
import time

root = Path(sys.argv[1]).resolve()
fixture = Path(sys.argv[2]).resolve()
ffmpeg = os.environ.get("STREAM_SMASH_FFMPEG", "ffmpeg")
def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        proc.wait(timeout=10)

def frequency(samples, hz, rate=44100):
    gain = 2 * math.cos(2 * math.pi * hz / rate)
    prior = last = 0.0
    for v in samples:
        prior, last = last, v + gain * last - prior
    return math.sqrt(max(0, prior**2 + last**2 - gain * prior * last)) / len(samples)

with tempfile.TemporaryDirectory(prefix="stream-smash-window-e2e-") as t, ExitStack() as cleanup:
    directory = Path(t)
    def source(label):
        ref = directory / (label + ".txt")
        proc = p.Popen([str(fixture), label, str(ref)])
        cleanup.callback(stop, proc)
        for n in range(70):
            if ref.exists() and ":" in ref.read_text():
                return ref.read_text().strip()
            if proc.poll() is not None:
                raise RuntimeError("synthetic window or audio failed to start")
            time.sleep(.1)
        raise RuntimeError("synthetic window did not start")
    selected = source("selected")
    excluded = source("excluded")
    assert selected.split(":")[1] != excluded.split(":")[1]
    capture = p.run([
        str(root / "stream-smash.exe"), "record", "--window", selected, "--window-audio",
        "--output-dir", str(directory), "--size", "640x360", "--fps", "30", "--seconds", "5",
        "--bitrate", "1700", "--encoder", "cpu", "--quality", "fast"
    ], input="", capture_output=True, text=True, timeout=32)
    assert capture.returncode == 0, (capture.stdout, capture.stderr)
    video, = directory.glob("*.mkv")
    pix = p.check_output([ffmpeg, "-v", "error", "-ss", "1", "-i", str(video), "-map", "0:v:0",
        "-vf", "format=rgb24,crop=1:1:320:180", "-frames:v", "1", "-f", "rawvideo", "-"], timeout=10)
    assert len(pix) == 3 and pix[2] > pix[0] + 55 and pix[2] > 115, ("not the blue selected window", list(pix))
    wav = p.check_output([ffmpeg, "-v", "error", "-ss", "1", "-i", str(video), "-map", "0:a:0",
        "-t", "2", "-ac", "1", "-ar", "44100", "-f", "s16le", "-"], timeout=10)
    samples = array.array("h", wav)
    assert len(samples) > 70000, len(samples)
    wanted = frequency(samples, 523)
    unwanted = frequency(samples, 907)
    assert wanted > 70 and wanted > unwanted * 10, ("game audio not sufficiently isolated", wanted, unwanted)
    print("Captured selected blue window while red window overlapped; selected 523 Hz signal", wanted, "excluded 907 Hz", unwanted)
