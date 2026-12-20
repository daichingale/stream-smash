/* Optional, real Chromium smoke test. CHROMIUM may point at Chrome or Edge. */
import {spawn} from 'node:child_process';
import {mkdtemp, readFile, rm} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const origin = process.argv[2], game = process.argv[3] === "game";
// Separate browser instances keep both viewers in foreground on Windows.
if (!process.env.SS_ONE_VIEWER) {
  const run = () => new Promise(resolve => {
    const child = spawn(process.execPath, process.argv.slice(1), {
      stdio:"inherit", env:{...process.env, SS_ONE_VIEWER:"1"}
    });
    child.on("exit", code => resolve(code === 0));
  });
  process.exit((await Promise.all([run(),run()])).every(Boolean) ? 0 : 1);
}
const dir = await mkdtemp(path.join(os.tmpdir(), "ss-watch-test-"));
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const browser = spawn(process.env.CHROMIUM || 'chromium', [
  '--headless', '--disable-background-media-suspend', '--disable-background-timer-throttling', '--disable-renderer-backgrounding', '--remote-debugging-port=0', '--disable-gpu', '--disable-dev-shm-usage',
  '--no-first-run', '--no-default-browser-check', `--user-data-dir=${dir}`,
  ...(process.env.SS_ALLOW_NO_SANDBOX === '1' ? ['--no-sandbox'] : []), 'about:blank',
], {stdio:'ignore'});
const close = [];
try {
  let port;
  for (let i=0; i<80; i++) {
    try {
      port = (await readFile(path.join(dir, 'DevToolsActivePort'), 'utf8')).split('\n')[0];
      break;
    } catch { await sleep(100); }
  }
  assert(port, 'Chromium did not start');
  const tab = async () => {
    const details = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, {method:'PUT'})).json();
    const socket = new WebSocket(details.webSocketDebuggerUrl), pending = new Map();
    close.push(socket);
    let id = 0;
    await new Promise((resolve, reject) => {
      socket.onopen = resolve;
      socket.onerror = reject;
    });
    socket.onmessage = event => {
      const message = JSON.parse(event.data), callback = pending.get(message.id);
      if (callback) { pending.delete(message.id); callback(message); }
    };
    const call = async (method, params={}) => await new Promise((resolve, reject) => {
      const n = ++id;
      pending.set(n, reply => reply.error ? reject(Error(JSON.stringify(reply.error))) : resolve(reply.result));
      socket.send(JSON.stringify({id:n, method, params}));
    });
    const evaluate = async expression => (await call('Runtime.evaluate', {expression, returnByValue:true, userGesture:true})).result.value;
    await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
    await call('Page.navigate', {url:origin});
    let point;
    for (let i=0; i<20; i++) {
      point = await evaluate("(()=>{const r=document.querySelector('#play')?.getBoundingClientRect();return r&&[r.x+r.width/2,r.y+r.height/2]})()");
      if (point) break;
      await sleep(100);
    }
    assert(point, 'Play button not found');
    for (let i=0; i<20 && await evaluate("document.readyState") !== "complete"; i++) await sleep(100);
    if (process.env.SS_TEST_RTT) {
      await call('Network.enable');
      await call('Network.emulateNetworkConditions', {offline:false, latency:Number(process.env.SS_TEST_RTT),
        downloadThroughput:500000,uploadThroughput:200000});
    }
    await evaluate(`(()=>{
      const t=performance.now();
      document.querySelector("video").addEventListener("playing",()=>window.firstPlay ??= Math.round(performance.now()-t));
      document.querySelector('#play').click();
    })()`);
    assert(await evaluate("document.querySelector('#cover').classList.contains('busy')"));
    assert(await evaluate("document.documentElement.scrollWidth <= innerWidth"));
    return evaluate;
  };
  const viewers = await Promise.all([tab()]);
  for (let i=0; i<75; i++) {
    const result = await Promise.all(viewers.map(e => e(`(()=>{const v=document.querySelector("video"); return {startupMs:window.firstPlay,t:v.currentTime, width:v.videoWidth, muted:v.muted, paused:v.paused, state:document.querySelector("#state").textContent, soundDisabled:document.querySelector("#sound").disabled, error:v.error?.message}})()`)));
    if (result.every(r => r.width === 640 && r.t > 0 && !r.muted && !r.paused && r.soundDisabled !== game)) {
      if (process.env.SS_TEST_SUSTAIN) {
        const view = viewers[0];
        await view(`window.stalls = 0; document.querySelector('video').addEventListener('waiting',()=>window.stalls++)`);
        await sleep(8000);
        const progress = await view("document.querySelector('video').currentTime") - result[0].t;
        console.log("8s progress", progress, "stalls", await view("window.stalls"));
        assert(progress > 7);
      }
      for (const view of viewers) {
        assert(await view("document.querySelector('#cover').hidden"));
        assert(await view("document.querySelector('#play').click(); document.querySelector('video').paused"));
        if (process.env.SS_TEST_SUSTAIN) {
          const requests = "performance.getEntriesByType('resource').filter(e => e.name.endsWith('live.m3u8')).length";
          await sleep(1800);
          const before = await view(requests);
          await sleep(1200);
          assert.equal(await view(requests), before, "playlist polling continued during pause");
        }
        assert(await view("document.querySelector('#play').click(); !document.querySelector('video').paused"));
        if (process.env.SS_TEST_SUSTAIN) {
          await sleep(1300);
          assert(await view("document.querySelector('#cover').hidden && !document.querySelector('video').paused"));
        }
      }
      if (game) {
        for (const view of viewers) {
          assert(await view("(()=>{document.querySelector('#sound').click(); return document.querySelector('video').muted})()"));
          assert(await view("(()=>{document.querySelector('#sound').click(); return !document.querySelector('video').muted})()"));
        }
      }
      console.log('Phone-sized Chromium viewer plays real fMP4; game audio enabled:', game, result);
      break;
    }
    assert(i !== 74, JSON.stringify(result));
    await sleep(180);
  }
} finally {
  for (const socket of close) socket.close();
  browser.kill();
  await sleep(400);
  await rm(dir, {recursive:true, force:true,maxRetries:5,retryDelay:100});
}
