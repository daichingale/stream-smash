"use strict";
const video = document.querySelector("#screen"), state = document.querySelector("#state"),
      play = document.querySelector("#play"), edge = document.querySelector("#edge"),
      sound = document.querySelector("#sound");
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
let started = false, hasAudio = false;
const cover = document.querySelector("#cover"), hint = document.querySelector("#hint");
function report(message, busy = false) {
    if (state.textContent !== message) state.textContent = message;
    cover.hidden = !busy;
    cover.classList.toggle("busy", busy);
    if (busy) hint.textContent = message;
}
function soundLabel() {
    sound.textContent = !hasAudio ? "音声なし" : video.muted ? "音をオン" : "消音";
    sound.disabled = !hasAudio;
}
video.defaultMuted = video.muted = false;
video.addEventListener("volumechange", soundLabel);
sound.addEventListener("click", () => { video.muted = !video.muted; soundLabel(); });
edge.addEventListener("click", () => {
    const r = video.seekable.length ? video.seekable : video.buffered;
    if (r.length) video.currentTime = Math.max(r.start(r.length - 1), r.end(r.length - 1) - 1.5);
    video.play().catch(() => {});
});
video.addEventListener("playing", () => { report("ライブ配信中"); edge.disabled = false; play.textContent = "一時停止"; });
video.addEventListener("pause", () => {
    if (started && !video.ended && !video.error) {
        play.textContent = "再生する";
        report("一時停止中");
    }
});
video.addEventListener("waiting", () => { if (started && !video.paused) report("映像を受信中", true); });
video.addEventListener("stalled", () => { if (started && !video.paused && video.readyState < 3) report("再接続中", true); });
video.addEventListener("ended", () => { play.textContent = "再読み込み"; report("配信が終了しました"); });
video.addEventListener("error", () => { if (started) { play.textContent = "再読み込み"; report("再生できません。SafariやChromeをお試しください"); } });
async function fetchAsset(name) {
    if (!/^(live\.m3u8|init\.mp4|seg[0-9]{9,12}\.m4s)$/.test(name)) throw Error("Invalid asset");
    const ctrl = new AbortController();
    const id = setTimeout(() => ctrl.abort(), 4500);
    try {
        const reply = await fetch(name, { cache: "no-store", credentials: "same-origin", signal: ctrl.signal });
        if (!reply.ok) throw Error("No media");
        return name === "live.m3u8" ? await reply.text() : await reply.arrayBuffer();
    } finally { clearTimeout(id); }
}
function codec(buffer) {
    const b = new Uint8Array(buffer), ascii = (i, name) => Array.from(name).every((c, j) => b[i+j] === c.charCodeAt(0));
    let avc = "";
    for (let i = 4; i < b.length - 8; i++) {
        if (!avc && ascii(i, "avcC") && b[i+4] === 1)
            avc = "avc1." + [b[i+5], b[i+6], b[i+7]].map(n => n.toString(16).padStart(2, "0")).join("");
        if (ascii(i, "mp4a")) hasAudio = true;
    }
    if (!avc) throw Error("Missing AVC codec");
    soundLabel();
    return 'video/mp4; codecs="' + avc + (hasAudio ? ',mp4a.40.2"' : '"');
}
function append(sb, bytes, remove) {
    return new Promise((resolve, reject) => {
        const clear = () => { sb.removeEventListener("updateend", done); sb.removeEventListener("error", fail); sb.removeEventListener("abort", fail); };
        const done = () => { clear(); resolve(); };
        const fail = error => { clear(); reject(error); };
        sb.addEventListener("updateend", done);
        sb.addEventListener("error", fail);
        sb.addEventListener("abort", fail);
        try { if (remove) sb.remove(0, remove); else sb.appendBuffer(bytes); }
        catch (error) { fail(error); }
    });
}
async function watch() {
    const native = !!video.canPlayType("application/vnd.apple.mpegurl") &&
        (!window.MediaSource || navigator.vendor === "Apple Computer, Inc.");
    if (!native && !window.MediaSource) {
        report("このブラウザーでは再生できません。SafariやChromeをお試しください");
        started = false;
        play.textContent = "再試行";
        return;
    }
    // Start playback inside the user's click; mobile browsers may require that
    // gesture for sound before the first network segment arrives.
    let ms, opened;
    if (native) {
        video.src = "live.m3u8";
    } else {
        ms = new MediaSource();
        opened = new Promise(resolve => ms.addEventListener("sourceopen", resolve, { once: true }));
        const objectUrl = URL.createObjectURL(ms);
        video.src = objectUrl;
        ms.addEventListener("sourceopen", () => URL.revokeObjectURL(objectUrl), { once: true });
    }
    void video.play().catch(() => {
        if (video.paused && !video.error) {
            play.textContent = "再生する";
            report("再生ボタンを押してください");
        }
    });
    let manifest, init, mime;
    for (let retries = 0;; retries++) {
        try {
            // Native HLS already requests the playlist. Only inspect the audio track.
            [manifest, init] = await Promise.all([
                native ? null : fetchAsset("live.m3u8"), fetchAsset("init.mp4")
            ]);
            mime = codec(init);
            break;
        } catch (error) {
            if (native && video.readyState >= 2) return;
            if (retries >= 5) throw error;
            if (!video.paused) report("配信を待っています", true);
            await wait(Math.min(2500, 400 * (retries + 1)));
        }
    }
    if (native) {
        if (video.error) video.load();
        if (video.paused) report("再生ボタンを押してください");
        return;
    }
    if (!MediaSource.isTypeSupported(mime)) {
        report("このブラウザーでは再生できません。SafariやChromeをお試しください");
        started = false;
        play.textContent = "再試行";
        return;
    }
    await opened;
    const buffer = ms.addSourceBuffer(mime);
    await append(buffer, init, 0);
    let last = -1, playingRequested = false, missing = 0;
    while (ms.readyState === "open" && !video.error) {
        const cycle = performance.now();
        let pending, resetPosition;
        try {
            const available = manifest.split(/\r?\n/).filter(line => /^seg[0-9]{9,12}\.m4s$/.test(line))
                .map(name => ({ name, n: Number(name.slice(3, -4)) })).sort((a,b) => a.n - b.n);
            pending = available.filter(part => part.n > last);
            resetPosition = last < 0 || (pending.length && pending[0].n > last + 1);
            // One independent segment is enough to decode the first frame.
            // Keep a second segment in reserve on slower connections.
            if (resetPosition) pending = pending.slice(-2);
            // Avoid sharing the first fragment's bandwidth with the second.
            if (!video.paused || !playingRequested) for (const part of pending) {
                const bytes = await fetchAsset(part.name);
                if (video.currentTime > 18 && buffer.buffered.length && buffer.buffered.start(0) < video.currentTime - 16)
                    await append(buffer, null, video.currentTime - 12);
                await append(buffer, bytes, 0);
                last = part.n;
                if (resetPosition && buffer.buffered.length) {
                    // Do not block playback on the next download.
                    video.currentTime = buffer.buffered.start(buffer.buffered.length - 1);
                    resetPosition = false;
                    if (!playingRequested) {
                        playingRequested = true;
                        if (video.paused) report("再生ボタンを押してください");
                    }
                }
            }
        } catch (_) { if (!video.paused && video.readyState < 3) report("再接続中", true); }
        // A paused viewer needs no periodic playlist traffic. Resume with a
        // fresh playlist so a long pause cannot request expired segments.
        if (playingRequested && video.paused && !video.error && !video.ended) {
            await new Promise(resolve => {
                const events = ["play", "error", "ended", "emptied"];
                const resume = () => {
                    for (const event of events) video.removeEventListener(event, resume);
                    resolve();
                };
                for (const event of events) video.addEventListener(event, resume);
            });
            if (video.error || video.ended || ms.readyState !== "open") return;
        }
        // Include network time in the polling interval.
        await wait(Math.max(100, 950 - (performance.now() - cycle)));
        try { manifest = await fetchAsset("live.m3u8"); missing = 0; }
        catch (_) {
            if (++missing >= 4) {
                report("配信が終了したか、接続が切れました");
                await wait(Math.min(5000, missing * 500));
            }
            manifest = "";
        }
    }
}
play.addEventListener("click", () => {
    if (started) {
        if (video.error || video.ended) { location.reload(); return; }
        if (video.paused) video.play().catch(() => report("再生ボタンを押してください"));
        else video.pause();
        return;
    }
    started = true;
    play.textContent = "一時停止";
    report("接続中", true);
    void watch().catch(() => { started = false; play.textContent = "再試行"; report("再生できません。もう一度お試しください"); });
});
