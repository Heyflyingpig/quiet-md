// Spike: runs Quiet's wasm web build in the Codex side panel. Serves a web build folder (QUIET_DEMO_DIR, from
// web/build.sh) on 127.0.0.1:QUIET_PROBE_PORT and an MCP App that probes what the iframe allows, then boots it.
import { createServer } from 'node:http'
import { createReadStream, existsSync, statSync } from 'node:fs'
import { extname, join, normalize } from 'node:path'
import { createInterface } from 'node:readline'

const DEMO = process.env.QUIET_DEMO_DIR
const PORT = Number(process.env.QUIET_PROBE_PORT || 8795)
const ORIGIN = `http://127.0.0.1:${PORT}`
const TYPES = { '.js': 'text/javascript', '.wasm': 'application/wasm', '.html': 'text/html', '.ttf': 'font/ttf', '.jpg': 'image/jpeg', '.qmdb': 'application/octet-stream' }
const log = []
createServer((req, res) => {
  log.push(`${req.method} ${req.url} origin=${req.headers.origin || '-'}`)
  res.setHeader('access-control-allow-origin', '*')
  res.setHeader('cross-origin-resource-policy', 'cross-origin')
  const url = decodeURIComponent(req.url.split('?')[0])
  if (url === '/ping') { res.setHeader('content-type', 'text/plain'); return res.end('pong') }
  if (url === '/probe.js') { res.setHeader('content-type', 'text/javascript'); return res.end('window.__probeScript = "loaded"') }
  if (url === '/report') { let b = ''; req.on('data', d => b += d); req.on('end', () => { log.push('REPORT ' + b.slice(0, 400)); res.end('ok') }); return }
  if (url === '/log') { res.setHeader('content-type', 'application/json'); return res.end(JSON.stringify(log.slice(-80))) }
  const p = normalize(join(DEMO, url))
  if (!p.startsWith(DEMO) || !existsSync(p) || !statSync(p).isFile()) { res.statusCode = 404; return res.end('no') }
  res.setHeader('content-type', TYPES[extname(p)] || 'application/octet-stream')
  createReadStream(p).pipe(res)
}).listen(PORT, '127.0.0.1')

const URI = 'ui://quiet-probe/panel'
const HTML = `<!doctype html><html><head><meta charset="utf-8"><base href="${ORIGIN}/">
<style>html,body{margin:0;height:100%;font:13px -apple-system,sans-serif;background:#f4f5f4}#r{padding:10px;white-space:pre-wrap}canvas{display:block;width:100%;height:100%;outline:none}#boot{margin:10px}</style></head>
<body><div id="r">probing…</div><button id="boot">Boot Quiet web build</button>
<script>
const out = []; const say = (s) => { out.push(s); document.getElementById('r').textContent = out.join('\\n'); fetch('${ORIGIN}/report', { method: 'POST', body: String(s) }).catch(() => {}) }
window.addEventListener('error', (e) => say('onerror: ' + e.message)); window.addEventListener('unhandledrejection', (e) => say('rejection: ' + (e.reason && (e.reason.stack || e.reason))))
const ol = console.log.bind(console), oi = console.info.bind(console), ow = console.warn.bind(console)
console.log = (...a) => { say('log: ' + a.map(String).join(' ').slice(0, 200)); ol(...a) }; console.info = (...a) => { say('info: ' + a.map(String).join(' ').slice(0, 200)); oi(...a) }; console.warn = (...a) => { say('warn: ' + a.map(String).join(' ').slice(0, 200)); ow(...a) }
window.quietErrors = []; const err = console.error.bind(console); console.error = (...a) => { window.quietErrors.push(a.map(String).join(' ').slice(0, 300)); say('console.error: ' + a.map(String).join(' ').slice(0, 200)); err(...a) }
window.addEventListener('message', (ev) => { const m = ev.data; if (m && m.jsonrpc === '2.0' && m.id !== undefined && m.method) parent.postMessage({ jsonrpc: '2.0', id: m.id, result: {} }, '*') })
parent.postMessage({ jsonrpc: '2.0', id: 1, method: 'ui/initialize', params: { appInfo: { name: 'probe', version: '0' }, appCapabilities: {}, protocolVersion: '2026-01-26' } }, '*')
setTimeout(() => parent.postMessage({ jsonrpc: '2.0', method: 'ui/notifications/initialized', params: {} }, '*'), 300)
;(async () => {
  say('origin: ' + location.origin + '  ua: ' + navigator.userAgent.slice(0, 80))
  try { const m = await WebAssembly.instantiate(new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,127,3,2,1,0,7,5,1,1,102,0,0,10,6,1,4,0,65,42,11])); say('wasm inline: OK ' + m.instance.exports.f()) } catch (e) { say('wasm inline: FAIL ' + e) }
  try { const t = await (await fetch('${ORIGIN}/ping')).text(); say('fetch localhost: OK ' + t) } catch (e) { say('fetch localhost: FAIL ' + e) }
  try { const t = await (await fetch('https://quiet.md/robots.txt')).status; say('fetch quiet.md: OK ' + t) } catch (e) { say('fetch quiet.md: FAIL ' + e) }
  await new Promise(ok => { const s = document.createElement('script'); s.src = '${ORIGIN}/probe.js'; s.onload = () => { say('script localhost: OK ' + window.__probeScript); ok() }; s.onerror = () => { say('script localhost: FAIL'); ok() }; document.head.append(s) })
  try { const r = await WebAssembly.compileStreaming(fetch('${ORIGIN}/quiet_md_bg.wasm')); say('wasm from localhost: OK') } catch (e) { say('wasm from localhost: FAIL ' + e) }
})()
document.getElementById('boot').onclick = async () => {
  document.getElementById('boot').remove(); const r = document.getElementById('r'); r.style.cssText = 'position:fixed;left:0;right:0;bottom:0;max-height:40%;overflow:auto;background:#fffd;font:11px monospace;z-index:9;pointer-events:none'; say('booting…'); window.QUIET_MD_EMBED = true; const of = window.fetch.bind(window); window.fetch = (u, o) => of(typeof u === 'string' && !/^[a-z]+:/i.test(u) ? '${ORIGIN}/' + (u.startsWith('./') ? u.slice(2) : u) : u, o)
  try { const { default: init } = await import('${ORIGIN}/quiet_md.js'); say('module imported'); await init({ module_or_path: '${ORIGIN}/quiet_md_bg.wasm' }); say('init returned'); setTimeout(() => { if (!window.quietErrors.length) r.style.display = 'none' }, 3000) } catch (e) { document.body.insertAdjacentHTML('beforeend', '<pre>boot failed: ' + e + '</pre>') }
}
</script></body></html>`

const TOOLS = [{
  name: 'open_quiet_probe', title: 'Quiet probe', description: 'Open the Quiet web-build probe panel.',
  inputSchema: { type: 'object', properties: {} }, annotations: { readOnlyHint: true },
  _meta: { ui: { resourceUri: URI }, 'ui/resourceUri': URI, 'openai/ui': { entrypoints: [{ type: 'thread' }] } },
}, {
  name: 'quiet_probe_log', title: 'Probe server log', description: 'Requests the probe HTTP server saw.',
  inputSchema: { type: 'object', properties: {} }, annotations: { readOnlyHint: true },
}]
const domains = [ORIGIN, 'https://quiet.md']
async function handle({ method, params }) {
  if (method === 'initialize') return { protocolVersion: params?.protocolVersion || '2025-06-18', capabilities: { tools: {}, resources: {} }, serverInfo: { name: 'quiet-probe', version: '0' } }
  if (method === 'tools/list') return { tools: TOOLS }
  if (method === 'tools/call') return params.name === 'quiet_probe_log' ? { content: [{ type: 'text', text: log.join('\n') || '(none)' }] } : { content: [{ type: 'text', text: 'probe opened' }], structuredContent: {} }
  if (method === 'resources/list') return { resources: [{ uri: URI, name: 'probe', mimeType: 'text/html;profile=mcp-app' }] }
  if (method === 'resources/read') return { contents: [{ uri: URI, mimeType: 'text/html;profile=mcp-app', text: HTML, _meta: { ui: { csp: { connectDomains: domains, resourceDomains: domains } }, 'openai/ui': { preferredDisplayMode: 'fullscreen', availableDisplayModes: ['inline', 'fullscreen'] } } }] }
  if (method === 'ping') return {}
  throw Object.assign(new Error('nope ' + method), { code: -32601 })
}
createInterface({ input: process.stdin }).on('line', async (l) => {
  const m = JSON.parse(l); if (m.id === undefined) return
  try { process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: m.id, result: await handle(m) }) + '\n') } catch (e) { process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: m.id, error: { code: e.code || -32603, message: e.message } }) + '\n') }
})
process.stdin.on('end', () => process.exit(0))
