"""Link capture smoke test: real engine + FFmpeg + two loopback viewers."""
import contextlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

engine = Path(sys.argv[1]).resolve()
token = "ad" * 32

# Exercise the real loopback HTTP path, not runner/user proxy settings.
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
transient_resets = 0

def fetch(url, status=200, method="GET", headers=None):
    global transient_resets
    request = urllib.request.Request(url, method=method, headers=headers or {})
    for attempt in range(4):
        try:
            with opener.open(request, timeout=4) as response:
                assert response.status == status
                assert response.headers["Cache-Control"] == "private, no-store"
                assert response.headers["Referrer-Policy"] == "no-referrer"
                return response.read()
        except urllib.error.HTTPError as e:
            assert e.code == status, (url, e.code, status)
            return e.read()
        except OSError as error:
            # Hosted Windows occasionally aborts a loopback connection before
            # delivering headers. Retry an idempotent probe, as the player does.
            underlying = getattr(error, "reason", error)
            if os.name != "nt" or getattr(underlying, "winerror", None) not in {10053, 10054} or attempt == 3:
                raise
            transient_resets += 1
            if transient_resets > 8:
                raise RuntimeError("Too many loopback resets; the live response is unstable") from error
            time.sleep(.10)

@contextlib.contextmanager
def fixture(folder, audio=False):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with (folder / "test.log").open("w+b") as log:
        process = subprocess.Popen([
            str(engine), "record", "--test-pattern", "--size", "640x360",
            "--output-dir", str(folder), "--fps", "30", "--quality", "fast",
            "--bitrate", "1800", "--highlights", "10", "--live-link-port", str(port),
        ] + (["--live-link-game-audio"] if audio else []), env={**os.environ, "STREAM_SMASH_LINK_TOKEN": token},
            stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT, text=True)
        try:
            yield process, "http://127.0.0.1:" + str(port)
        except Exception:
            log.flush()
            log.seek(0)
            print(log.read().decode("utf-8", errors="replace"))
            raise
        finally:
            if process.poll() is None:
                process.stdin.write("q\n")
                process.stdin.flush()
                try:
                    process.wait(timeout=12)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            process.stdin.close()
    assert process.returncode == 0, (folder / "test.log").read_text(encoding="utf-8", errors="replace")

def wait_for_segments(root, process):
    expires = time.monotonic() + 20
    while time.monotonic() < expires and process.poll() is None:
        try:
            playlist = fetch(root + "live.m3u8").decode()
            files = re.findall(r"^seg[0-9]+\.m4s$", playlist, re.M)
            if len(files) >= 2:
                return files
        except (AssertionError, OSError):
            pass
        time.sleep(.25)
    raise RuntimeError("The engine did not serve two completed segments")

with tempfile.TemporaryDirectory(prefix="stream-smash live ") as tmp:
    folder = Path(tmp)
    with fixture(folder) as (process, base):
        root = base + "/watch/" + token + "/"
        files = wait_for_segments(root, process)
        # The Windows listener is nonblocking, but an accepted viewer can
        # legitimately wait before sending its first HTTP request bytes.
        with socket.create_connection(("127.0.0.1", int(base.rsplit(":", 1)[1])), timeout=3) as slow:
            time.sleep(.20)
            slow.sendall((f"GET /watch/{token}/ HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").encode("ascii"))
            assert slow.recv(1024).startswith(b"HTTP/1.1 200 OK"), "slow-start viewer was dropped"
        html = fetch(root).decode()
        assert "playsinline controls" in html and "watch.js" in html
        assert b"MediaSource" in fetch(root + "watch.js")
        assert fetch(root + "live.m3u8", method="HEAD") == b""
        assert b"avcC" in fetch(root + "init.mp4")
        assert b"mp4a" not in fetch(root + "init.mp4")
        assert len(fetch(root + "init.mp4", 206, headers={"Range": "bytes=0-1"})) == 2
        for _ in range(2):
            assert b"moof" in fetch(root + files[-1])
        fetch(base + "/", 404)
        fetch(base + "/watch/" + "ab" * 32 + "/live.m3u8", 404)
        fetch(root + "not-a-public-file.mkv", 404)
        fetch(root + "live.m3u8", 404, method="POST")
        assert token not in (folder / "test.log").read_text(encoding="utf-8", errors="replace")
        if os.environ.get("SS_BROWSER_TEST"):
            subprocess.run(["node", os.environ["SS_BROWSER_TEST"], root, "silent"], check=True, timeout=25)
    assert not list(folder.glob(".*.live")), "Temporary live fragments not removed"
    recording, = (file for file in folder.glob("*.mkv") if file.name.startswith("StreamSmash-"))
    probe = subprocess.check_output([
        os.environ.get("STREAM_SMASH_FFPROBE", "ffprobe"), "-v", "error",
        "-show_entries", "stream=codec_type", "-of", "json", str(recording)
    ])
    assert {item["codec_type"] for item in json.loads(probe)["streams"]} == {"video", "audio"}
    try:
        fetch(root)
    except urllib.error.URLError:
        pass
    else:
        raise AssertionError("Expired link still responds")
    active_audio = folder / "game audio only"
    active_audio.mkdir()
    with fixture(active_audio, audio=True) as (process, base):
        root = base + "/watch/" + token + "/"
        for attempt in range(3):
            files = wait_for_segments(root, process)
            try:
                init = fetch(root + "init.mp4")
                media = fetch(root + files[-1])
                break
            except OSError:
                if attempt == 2:
                    raise
                time.sleep(.3)
        assert b"mp4a" in init and b"avcC" in init
        sample = active_audio / "audio-check.mp4"
        sample.write_bytes(init + media)
        wav = subprocess.check_output([
            os.environ.get("STREAM_SMASH_FFMPEG", "ffmpeg"), "-v", "error", "-i", str(sample),
            "-map", "0:a:0", "-t", "0.5", "-ar", "48000", "-ac", "1", "-f", "s16le", "-"
        ])
        import struct
        wave = [n for (n,) in struct.iter_unpack("<h", wav)]
        assert max(wave) > 500, "AAC contains no audible signal"
        mid = wave[2500:21000]
        crossing_hz = sum(a <= 0 < b for a, b in zip(mid, mid[1:])) * 48000 / len(mid)
        assert 425 < crossing_hz < 455, crossing_hz  # known game-only fixture tone
        if os.environ.get("SS_BROWSER_TEST"):
            subprocess.run(["node", os.environ["SS_BROWSER_TEST"], root, "game"], check=True, timeout=30)
    result = subprocess.run([
        str(engine), "record", "--input", str(recording), "--size", "640x360",
        "--fps", "30", "--bitrate", "1800", "--live-link-port", "18717", "--live-link-game-audio",
    ], env={**os.environ, "STREAM_SMASH_LINK_TOKEN": token}, capture_output=True, text=True, timeout=4)
    assert result.returncode != 0 and "explicitly selected DirectShow" in result.stderr
print("Live link: real fMP4, silent fallback, audible game-only synthetic tone, MKV audio kept, two viewers, access and stop verified")
if transient_resets:
    print(f"Recovered from {transient_resets} Windows loopback reset(s)")
