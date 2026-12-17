"use strict";
const video = document.querySelector("#screen"), state = document.querySelector("#state"),
      play = document.querySelector("#play"), edge = document.querySelector("#edge"),
      sound = document.querySelector("#sound");
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
let started = false, hasAudio = false;
function report(message) { state.textContent = message; }
function soundLabel() {
    sound.textContent = video.muted ? "ゲーム音をオン" : "消音";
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
video.addEventListener("playing", () => { report("ライブ配信中"); edge.disabled = false; play.textContent = "再生する"; });
video.addEventListener("waiting", () => { if (started) report("映像を受信しています…"); });
video.addEventListener("stalled", () => { if (started) report("接続を待っています…"); });
video.addEventListener("ended", () => report("配信が終了しました"));
video.addEventListener("error", () => { if (started) report("再生できません。SafariやChromeで開き直してください"); });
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
        window.addEventListener("pagehide", () => URL.revokeObjectURL(objectUrl), { once: true });
    }
    void video.play().catch(() => false);
    let manifest, init, mime;
    for (;;) {
        try {
            // Native HLS already requests the playlist. Only inspect the audio track.
            [manifest, init] = await Promise.all([
                native ? null : fetchAsset("live.m3u8"), fetchAsset("init.mp4")
            ]);
            mime = codec(init);
            break;
        } catch (_) { report("配信を待っています…"); await wait(1300); }
    }
    if (native) {
        if (video.error) video.load();
        if (video.paused) video.play().catch(() => { report("再生ボタンを押してください"); });
        return;
    }
    if (!MediaSource.isTypeSupported(mime)) {
        report("このブラウザーでは再生できません。SafariやChromeをお試しください");
        started = false;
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
            const first = pending.length > 1 && resetPosition && (!video.paused || !playingRequested)
                ? fetchAsset(pending[1].name).catch(() => null) : null;
            if (!video.paused || !playingRequested) for (const part of pending) {
                const bytes = first && part === pending[1]
                    ? (await first || await fetchAsset(part.name)) : await fetchAsset(part.name);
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
                        video.play().catch(() => report("再生ボタンを押してください"));
                    }
                }
            }
        } catch (_) { report("映像を再接続しています…"); }
        // Include network time in the polling interval.
        await wait(Math.max(100, 950 - (performance.now() - cycle)));
        try { manifest = await fetchAsset("live.m3u8"); missing = 0; }
        catch (_) {
            if (++missing >= 4) report("配信が終了したか、接続が切れました");
            manifest = "";
        }
    }
}
play.addEventListener("click", () => {
    if (started) { video.play().catch(() => {}); return; }
    started = true;
    report("接続中…");
    void watch().catch(() => { started = false; report("再生できません。もう一度お試しください"); });
});
