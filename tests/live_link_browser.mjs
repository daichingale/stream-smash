/* Optional, real Chromium smoke test. CHROMIUM may point at Chrome or Edge. */
import {spawn} from 'node:child_process';
import {mkdtemp, readFile, rm} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
const origin = process.argv[2], game = process.argv[3] === "game";
const dir = await mkdtemp(path.join(os.tmpdir(), "ss-watch-test-"));
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const browser = spawn(process.env.CHROMIUM || 'chromium', [
  '--headless', '--remote-debugging-port=0', '--disable-gpu', '--disable-dev-shm-usage',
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
    await evaluate("document.querySelector('#play').click()");
    return evaluate;
  };
  const viewers = await Promise.all([tab(), tab()]);
  for (let i=0; i<75; i++) {
    const result = await Promise.all(viewers.map(e => e(`(()=>{const v=document.querySelector("video"); return {t:v.currentTime, width:v.videoWidth, muted:v.muted, paused:v.paused, state:document.querySelector("#state").textContent, soundDisabled:document.querySelector("#sound").disabled, error:v.error?.message}})()`)));
    if (result.every(r => r.width === 640 && r.t > 0 && !r.muted && !r.paused && r.soundDisabled !== game)) {
      if (game) {
        for (const view of viewers) {
          assert(await view("(()=>{document.querySelector('#sound').click(); return document.querySelector('video').muted})()"));
          assert(await view("(()=>{document.querySelector('#sound').click(); return !document.querySelector('video').muted})()"));
        }
      }
      console.log('Two phone-sized Chromium viewers play real fMP4; game audio enabled:', game, result);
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
