#!/usr/bin/env node
// Frame times of the panel in the mock host (mock-host.mjs), from one headless Google Chrome over the
// DevTools protocol (no npm packages, no window on screen): how long until it has drawn, then the
// sidebar scrolled, a row dragged and the sidebar's edge dragged, each with its frames' intervals
// (rAF in the panel's iframe) and the main thread's busiest functions (a CPU profile).
//
//   node integrations/codex/dev/perf.mjs --url http://127.0.0.1:8790/ [--size 1280x860] [--dsf 2] [--json out.json]
//
// Coordinates are the panel iframe's CSS px: the sidebar at x 40–200 (the defaults suit 1280×860).

import { spawn } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const arg = (k, d) => { const i = process.argv.indexOf(k); return i > 0 ? process.argv[i + 1] : d }
const url = arg('--url', 'http://127.0.0.1:8790/')
const [W, H] = arg('--size', '1280x860').split('x').map(Number)
const dsf = Number(arg('--dsf', 2))
const CHROME = process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
const port = 9300 + Math.floor(Math.random() * 500)
const profile = mkdtempSync(join(tmpdir(), 'quiet-perf-'))
const chrome = spawn(CHROME, ['--headless=new', '--enable-unsafe-webgpu', '--use-angle=metal', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
  '--no-first-run', '--no-default-browser-check', '--disable-extensions', '--hide-scrollbars', `--window-size=${W},${H}`, 'about:blank'], { stdio: 'ignore' })
const done = (code) => { try { chrome.kill() } catch {} try { rmSync(profile, { recursive: true, force: true }) } catch {} process.exit(code) }
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms))

let target
for (let i = 0; i < 100 && !target; i++) { await sleep(100); try { target = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find((t) => t.type === 'page') } catch {} }
if (!target) { console.error('Chrome did not start'); done(1) }
const ws = new WebSocket(target.webSocketDebuggerUrl)
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no })
let seq = 0; const pending = new Map()
ws.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id) } }
const cdp = (method, params = {}) => new Promise((ok, no) => { const id = ++seq; pending.set(id, (m) => m.error ? no(new Error(method + ': ' + m.error.message)) : ok(m.result)); ws.send(JSON.stringify({ id, method, params })) })
const evaluate = async (expression) => (await cdp('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })).result?.value

await cdp('Page.enable'); await cdp('Runtime.enable'); await cdp('Profiler.enable')
await cdp('Emulation.setFocusEmulationEnabled', { enabled: true })
await cdp('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: dsf, mobile: false })
const t0 = Date.now()
await cdp('Page.navigate', { url })
const result = { url, size: `${W}x${H}`, dsf }

// Until the app has drawn: its canvas is up and the status line is empty.
const F = `document.getElementById('f')`
let up = false
while (Date.now() - t0 < 180000 && !(up = await evaluate(`(() => { const d = ${F}?.contentDocument; return !!(d && d.querySelector('canvas') && !d.getElementById('status')?.textContent) })()`))) await sleep(50)
result.drawn_ms = Date.now() - t0
if (!up) { console.error('not drawn:', await evaluate(`${F}?.contentDocument?.getElementById('status')?.textContent`)); done(1) }
await sleep(3000)
result.errors = await evaluate(`${F}.contentWindow.quietErrors || []`)

// The panel's frames: every rAF's time, while recording.
await evaluate(`(() => { const w = ${F}.contentWindow; w.__frames = []; w.__rec = false; const tick = (t) => { if (w.__rec) w.__frames.push(t); w.requestAnimationFrame(tick) }; w.requestAnimationFrame(tick) })()`)
const [fx, fy] = await evaluate(`(() => { const r = ${F}.getBoundingClientRect(); return [r.left, r.top] })()`)
const mouse = (type, x, y, extra = {}) => cdp('Input.dispatchMouseEvent', { type, x: fx + x, y: fy + y, button: 'left', buttons: type === 'mousePressed' ? 1 : 0, clickCount: 1, pointerType: 'mouse', ...extra })

const stats = (ts) => {
  const d = ts.slice(1).map((t, i) => t - ts[i]).sort((a, b) => a - b)
  const q = (p) => d.length ? +d[Math.min(d.length - 1, Math.floor(p * d.length))].toFixed(1) : null
  return { frames: d.length, p50: q(0.5), p90: q(0.9), p99: q(0.99), max: d.length ? +d[d.length - 1].toFixed(1) : null, over33: d.filter((x) => x > 33.4).length }
}

// Self time by function from a CPU profile, top `n`.
const hot = (prof, n = 12) => {
  const self = new Map(); const byId = new Map(prof.nodes.map((x) => [x.id, x]))
  const dt = prof.timeDeltas; let total = 0
  prof.samples.forEach((id, i) => { const node = byId.get(id); const f = node.callFrame; const k = `${f.functionName || '(anon)'} ${f.url.split('/').pop()}:${f.lineNumber}`; self.set(k, (self.get(k) || 0) + (dt[i] || 0)); total += dt[i] || 0 })
  return [...self.entries()].sort((a, b) => b[1] - a[1]).slice(0, n).map(([k, us]) => `${(us / 1000).toFixed(0).padStart(6)} ms ${(100 * us / total).toFixed(1).padStart(5)}%  ${k}`)
}

const measure = async (name, act) => {
  await evaluate(`${F}.contentWindow.__frames = []; ${F}.contentWindow.__rec = true`)
  await cdp('Profiler.start')
  const t = Date.now()
  await act()
  await sleep(300)
  const { profile } = await cdp('Profiler.stop')
  const frames = await evaluate(`(${F}.contentWindow.__rec = false, ${F}.contentWindow.__frames)`)
  result[name] = { ms: Date.now() - t, ...stats(frames), hot: hot(profile) }
  console.error(name, JSON.stringify({ ...result[name], hot: undefined }))
  for (const l of result[name].hot) console.error('   ', l)
}

// --click 'x,y;x,y' first (the sidebar opened, a folder shown), --shot file.png after them
for (const c of (arg('--click', '') || '').split(';').filter(Boolean)) {
  const [x, y] = c.split(',').map(Number)
  await mouse('mouseMoved', x, y, { button: 'none' }); await mouse('mousePressed', x, y); await mouse('mouseReleased', x, y); await sleep(1500)
}
if (arg('--shot')) writeFileSync(arg('--shot'), Buffer.from((await cdp('Page.captureScreenshot', { format: 'png' })).data, 'base64'))
// --cpu N: the main thread N times slower (CDP throttling), to see what a slower computer would feel
if (arg('--cpu')) await cdp('Emulation.setCPUThrottlingRate', { rate: Number(arg('--cpu')) })
const sx = Number(arg('--sidebar-x', 120)), sy = Number(arg('--sidebar-y', 420))
await measure('idle', () => sleep(2000))
await measure('scroll', async () => {
  await mouse('mouseMoved', sx, sy, { button: 'none' })
  for (let i = 0; i < 90; i++) { await cdp('Input.dispatchMouseEvent', { type: 'mouseWheel', x: fx + sx, y: fy + sy, deltaX: 0, deltaY: i < 45 ? 60 : -60, pointerType: 'mouse' }); await sleep(16) }
})
await measure('drag_row', async () => {
  const [x1, y1, x2, y2] = [sx, sy - 120, sx, sy + 160]
  await mouse('mouseMoved', x1, y1, { button: 'none' }); await mouse('mousePressed', x1, y1)
  for (let i = 1; i <= 60; i++) { await mouse('mouseMoved', x1 + (x2 - x1) * i / 60, y1 + (y2 - y1) * i / 60, { buttons: 1 }); await sleep(16) }
  // back where it came from and let go: nothing moves on disk
  for (let i = 59; i >= 0; i--) { await mouse('mouseMoved', x1 + (x2 - x1) * i / 60, y1 + (y2 - y1) * i / 60, { buttons: 1 }); await sleep(16) }
  await cdp('Input.dispatchKeyEvent', { type: 'rawKeyDown', key: 'Escape', windowsVirtualKeyCode: 27 }); await cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Escape', windowsVirtualKeyCode: 27 })
  await mouse('mouseReleased', x1, y1)
})
const ex = Number(arg('--edge-x', 0))
if (ex) await measure('drag_edge', async () => {
  await mouse('mouseMoved', ex, 300, { button: 'none' }); await mouse('mousePressed', ex, 300)
  for (let i = 1; i <= 60; i++) { await mouse('mouseMoved', ex + 80 * Math.sin(i / 60 * Math.PI), 300, { buttons: 1 }); await sleep(16) }
  await mouse('mouseReleased', ex, 300)
})
if (arg('--json')) writeFileSync(arg('--json'), JSON.stringify(result, null, 1))
console.log(JSON.stringify({ ...result, idle: result.idle && { ...result.idle, hot: result.idle.hot.slice(0, 5) } }, null, 1))
ws.close(); done(0)
