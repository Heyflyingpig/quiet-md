#!/usr/bin/env node
// A stand-in for Codex's thread side panel, for working on the panel in a browser (development only;
// it listens on 127.0.0.1). It runs `quiet mcp --app` over stdio as Codex would, reads ui://quiet/panel
// and frames it the way an MCP Apps host does (a sandboxed srcdoc iframe), then plays the host's part:
// ui/initialize, ui/message into a stand-in composer, ui/update-model-context into a context box,
// tools/call forwarded to the server, tool-input / tool-result to show a document.
//
//   QUIET_BIN=target/release/quiet QUIET_MD_HOME=$(mktemp -d) node integrations/codex/dev/mock-host.mjs --web <web build> [--port 8790]
//
// http://127.0.0.1:<port>/            the host page (?open=<doc path> shows one; ?theme=dark; ?lang=en)
// GET  /log                           what happened, JSON: [{ t, kind, data }] (ui/message, context, tools/call …)
// POST /rpc  {method, params}         a request to the MCP server, answered as it answers (open_in_quiet,
//                                     which starts the desktop app, is answered by the mock unless --forward-open)
// The page's window.hostOpen(path) sends a tool-result naming `path`; window.hostTeardown() asks ui/resource-teardown.

import { spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { createInterface } from 'node:readline'

const arg = (k, d) => { const i = process.argv.indexOf(k); return i > 0 ? process.argv[i + 1] : d }
const port = Number(arg('--port', process.env.PORT || 8790))
const web = arg('--web', process.env.QUIET_WEB_DIR)
const bin = process.env.QUIET_BIN || 'quiet'
const forwardOpen = process.argv.includes('--forward-open')
const origin = `http://127.0.0.1:${port}`
const log = []
const note = (kind, data) => { log.push({ t: Date.now(), kind, data }); if (log.length > 500) log.shift() }

const mcp = spawn(bin, ['mcp', '--app', ...(web ? ['--web', web] : [])], {
  stdio: ['pipe', 'pipe', 'inherit'],
  env: { ...process.env, QUIET_PANEL_ORIGINS: [process.env.QUIET_PANEL_ORIGINS, origin].filter(Boolean).join(',') },
})
mcp.on('exit', (c) => { console.error(`quiet mcp exited (${c})`); process.exit(1) })
const waiting = new Map(); let id = 1
createInterface({ input: mcp.stdout }).on('line', (l) => {
  let m; try { m = JSON.parse(l) } catch { return }
  if (m.id !== undefined && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id) }
  else if (m.method) note('server-notification', m)
})
const ask = (method, params) => new Promise((ok) => { const n = id++; waiting.set(n, ok); mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n') })

const init = await ask('initialize', { protocolVersion: '2025-06-18', capabilities: { extensions: { 'io.modelcontextprotocol/ui': { mimeTypes: ['text/html;profile=mcp-app'] } } }, clientInfo: { name: 'mock-host', version: '0' } })
if (init.error) { console.error('initialize:', init.error); process.exit(1) }
mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n')
const read = await ask('resources/read', { uri: 'ui://quiet/panel' })
const page = read.result?.contents?.[0]
if (!page?.text) { console.error('resources/read ui://quiet/panel:', JSON.stringify(read).slice(0, 400)); process.exit(1) }
note('resource', { mimeType: page.mimeType, _meta: page._meta, bytes: page.text.length })

const HOST = `<!doctype html><meta charset="utf-8"><title>Quiet panel · mock host</title>
<style>
  body { margin: 0; display: flex; height: 100vh; font: 13px/1.45 system-ui, sans-serif; background: #f4f4f5; color: #18181b; }
  #side { width: 340px; flex: none; display: flex; flex-direction: column; gap: 10px; padding: 14px; box-sizing: border-box; overflow: auto; }
  h2 { margin: 6px 0 0; font-size: 12px; text-transform: uppercase; letter-spacing: .04em; color: #71717a; }
  .box { background: #fff; border: 1px solid #e4e4e7; border-radius: 8px; padding: 8px 10px; white-space: pre-wrap; word-break: break-word; min-height: 36px; font: 12px/1.5 ui-monospace, Menlo, monospace; }
  #composer { min-height: 120px; } .sent { border-top: 1px dashed #e4e4e7; margin-top: 6px; padding-top: 6px; color: #52525b; }
  #thread .sent:first-child { border: 0; margin: 0; padding: 0; }
  .chip { display: inline-block; font: 12px system-ui, sans-serif; background: #f4f4f5; border: 1px solid #d4d4d8; border-radius: 6px; padding: 1px 7px; margin: 0 4px 4px 0; white-space: nowrap; }
  iframe { flex: 1; border: 0; border-left: 1px solid #e4e4e7; background: #fff; }
</style>
<div id="side">
  <h2>Composer (drafts)</h2><div id="composer" class="box"></div>
  <h2>Thread (sent)</h2><div id="thread" class="box"></div>
  <h2>Model context</h2><div id="context" class="box"></div>
  <h2>Calls</h2><div id="calls" class="box"></div>
</div>
<iframe id="f" sandbox="allow-scripts allow-same-origin"></iframe>
<script>
const q = new URLSearchParams(location.search), f = document.getElementById('f')
const theme = q.get('theme') || 'light', open = q.get('open')
const $ = (id) => document.getElementById(id)
const record = (kind, data) => fetch('/event', { method: 'POST', body: JSON.stringify({ kind, data }) })
const toApp = (m) => f.contentWindow.postMessage({ jsonrpc: '2.0', ...m }, '*')
const toolResult = (path) => { toApp({ method: 'ui/notifications/tool-input', params: { arguments: { path } } }); toApp({ method: 'ui/notifications/tool-result', params: { content: [{ type: 'text', text: 'Quiet opened at ' + path + '.' }], structuredContent: { path } } }) }
window.hostOpen = (path) => { record('tool-result', { path }); toolResult(path) }
window.hostTheme = (t) => { record('host-context-changed', { theme: t }); toApp({ method: 'ui/notifications/host-context-changed', params: { theme: t } }) }
window.hostTeardown = () => new Promise((ok) => { const id = 'td' + Date.now(); pendingApp.set(id, (r) => { record('teardown-answer', r); ok(r) }); toApp({ id, method: 'ui/resource-teardown', params: {} }) })
const pendingApp = new Map()
let initialized = false
const chip = (c) => { const t = c._meta?.['openai/title']; if (!t) return null; const e = document.createElement('span'); e.className = 'chip'; e.textContent = t; e.title = c.text || ''; return e }
window.addEventListener('message', async (ev) => {
  if (ev.source !== f.contentWindow) return
  const m = ev.data; if (!m || m.jsonrpc !== '2.0') return
  if (m.method === undefined) { const w = pendingApp.get(m.id); if (w) { pendingApp.delete(m.id); w(m) } return }
  const reply = (r) => m.id !== undefined && toApp({ id: m.id, ...r })
  const p = m.params || {}
  switch (m.method) {
    case 'ui/initialize':
      record('ui/initialize', p)
      return reply({ result: { protocolVersion: '2026-01-26', hostInfo: { name: 'mock-host', version: '0' },
        hostCapabilities: { serverTools: {}, openLinks: {}, logging: {}, updateModelContext: { text: {} }, message: { text: {} }, experimental: { 'openai/message': {}, 'openai/modelContext': {} } },
        hostContext: { theme, locale: q.get('lang') || navigator.language, displayMode: 'fullscreen', availableDisplayModes: ['inline', 'fullscreen'], platform: 'desktop' } } })
    case 'ui/notifications/initialized':
      record('initialized', {}); initialized = true
      if (open) setTimeout(() => toolResult(open), 50)
      return
    case 'ui/message': {
      const send = p._meta?.['openai/message']?.send !== false
      const t = (p.content || []).map((c) => c.text || '').join('\\n')
      record('ui/message', { send, text: t, params: p })
      // As Codex shows it: a titled block is one label (its text behind it), untitled text is typed text.
      const into = send ? (() => { const d = document.createElement('div'); d.className = 'sent'; $('thread').append(d); return d })() : $('composer')
      if (!send && into.childNodes.length) into.append('\\n\\n')
      for (const c of p.content || []) into.append(chip(c) || (c.text || ''))
      return reply({ result: {} })
    }
    case 'ui/update-model-context': {
      record('ui/update-model-context', p); $('context').textContent = ''
      for (const c of p.content || []) { const g = c._meta?.['openai/group']?.title || 'Context'; $('context').append(chip({ _meta: { 'openai/title': g }, text: c.text }), '\\n' + (c.text || '')) }
      return reply({ result: {} })
    }
    case 'ui/open-link': record('ui/open-link', p); return reply({ result: {} })
    case 'ui/request-display-mode': record(m.method, p); return reply({ result: { mode: 'fullscreen' } })
    case 'tools/call': {
      const r = await fetch('/rpc', { method: 'POST', body: JSON.stringify({ method: m.method, params: p }) }).then((r) => r.json())
      record('tools/call', { params: p, answer: r.result ?? r.error }); $('calls').textContent += p.name + ' ' + JSON.stringify(p.arguments) + (r.error ? ' → error' : ' → ok') + '\\n'
      return reply(r.error ? { error: r.error } : { result: r.result })
    }
    default:
      record('app-' + (m.id === undefined ? 'notification' : 'request'), m)
      if (m.id !== undefined) { const r = await fetch('/rpc', { method: 'POST', body: JSON.stringify({ method: m.method, params: p }) }).then((r) => r.json()); reply(r.error ? { error: r.error } : { result: r.result }) }
  }
})
fetch('/page').then((r) => r.text()).then((html) => { f.srcdoc = html })
</script>`

const body = async (req) => { let b = ''; for await (const c of req) b += c; return b }
createServer(async (req, res) => {
  const url = req.url.split('?')[0]
  const json = (v) => { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify(v)) }
  if (req.method === 'POST' && url === '/rpc') {
    const { method, params } = JSON.parse(await body(req))
    // open_in_quiet would start the desktop app: answered here unless --forward-open.
    if (method === 'tools/call' && params?.name === 'open_in_quiet' && !forwardOpen) return json({ jsonrpc: '2.0', result: { content: [{ type: 'text', text: `(mock host) would open ${params.arguments?.path} in Quiet` }], structuredContent: {} } })
    return json(await ask(method, params))
  }
  if (req.method === 'POST' && url === '/event') { const { kind, data } = JSON.parse(await body(req)); note(kind, data); return json({}) }
  if (url === '/log') return json(log)
  if (url === '/page') { res.setHeader('content-type', 'text/html; charset=utf-8'); return res.end(page.text) }
  res.setHeader('content-type', 'text/html; charset=utf-8'); res.end(HOST)
}).listen(port, '127.0.0.1', () => console.log(`${origin}/`))
