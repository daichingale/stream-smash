import subprocess
import sys
from pathlib import Path

root = Path(sys.argv[1]).resolve()
def rejected(executable, args, expected=None):
    result = subprocess.run([str(root / executable), *args], capture_output=True, timeout=8)
    assert result.returncode != 0, (executable, result.returncode, result.stderr.decode(errors="replace"))
    assert not result.stdout, (executable, len(result.stdout))
    if expected:
        assert expected in result.stderr.lower(), result.stderr.decode(errors="replace")

rejected("ss-window-capture.exe", ["0", "5", "640", "360", "30"])
rejected("ss-window-capture.exe", ["1", "0", "640", "360", "30"])
rejected("ss-window-capture.exe", ["1", "5", "641", "360", "30"])
rejected("ss-game-audio.exe", ["0"], b"no system audio")
rejected("ss-game-audio.exe", ["4294967296"], b"no system audio")
rejected("stream-smash.exe", ["record", "--window-audio", "--test-pattern"], b"requires --window")
rejected("stream-smash.exe", ["record", "--window", "0:1"], b"active game window")
print("Windows window/audio sources reject invalid selections without yielding capture bytes.")
