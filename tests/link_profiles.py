"""Compare the two studio link profiles on a synthetic loopback stream."""
import os, re, secrets, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.request import build_opener, ProxyHandler

opener = build_opener(ProxyHandler({}))
for size, bitrate in [("1280x720", "1800"), ("960x540", "950")]:
    with tempfile.TemporaryDirectory() as work:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        assert port != 18717
        token = secrets.token_hex(32)
        base = f"http://127.0.0.1:{port}/watch/{token}/"
        def fetch(name):
            with opener.open(base + name, timeout=2) as r:
                return r.read()
        args = [sys.argv[1], "record", "--test-pattern", "--size", size, "--encoder", "cpu",
                "--output-dir", work, "--fps", "30", "--bitrate", bitrate, "--quality", "fast",
                "--seconds", "10", "--live-link-port", str(port), "--live-link-game-audio"]
        with subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              env={**os.environ, "STREAM_SMASH_LINK_TOKEN": token}) as process:
            data = None
            for _ in range(60):
                time.sleep(.2)
                if process.poll() is not None:
                    break
                try:
                    segments = re.findall(r"^seg\d+\.m4s$", fetch("live.m3u8").decode(), re.M)
                    if len(segments) >= 6:
                        data = fetch("init.mp4") + b"".join(fetch(name) for name in segments[1:6])
                        break
                except OSError:
                    continue
            log = process.communicate(timeout=15)[0]
            assert process.returncode == 0 and data, log[-800:]
        sample = Path(work) / "sample.mp4"
        sample.write_bytes(data)
        streams = subprocess.check_output(["ffprobe","-v","error","-show_entries","stream=codec_name,width,height",
                                           "-of","csv=p=0",str(sample)]).decode()
        assert "h264," + size.replace("x", ",") in streams and "aac" in streams, streams
        print(size, "five fragments including audio and init", len(data), "bytes")
