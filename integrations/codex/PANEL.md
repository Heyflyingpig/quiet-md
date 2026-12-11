# The Quiet panel: protocol

Quiet itself (the wasm web build) runs in an agent's side panel (Codex's MCP App) and edits the user's
real library. `quiet mcp --app` is the local side: an MCP server on stdio (the CLI's tools, plus the
app's tool and `ui://` resource) and an HTTP server on 127.0.0.1 (a random port) that serves the web
build and is the panel's file system.

## Shape

```
Codex thread ─ MCP stdio ─ quiet mcp --app ─┬─ HTTP 127.0.0.1:<random>  (token, Origin)
     │                                      │     /web/*   the web build (quiet_md.js, wasm, fonts)
     │ ui:// resource (HTML, token)         │     /boot /snapshot /fs/* /changes   the library
     ▼                                      └─ real files: the top-level folders, Quiet's local data
iframe (sandbox origin) ── page JS (MCP Apps bridge: ui/initialize, ui/message, ui/update-model-context)
     └─ Quiet wasm: fdl_core::vfs in memory = a mirror of the real files; its Store is the desktop's Store
```

The panel's `Store` is the same code as the desktop's and the CLI's: versions, link rewrites, metadata
shards, renames all happen there. The server adds what the browser can't: the real write lock, atomic
writes on disk, and a check that nothing changed behind the panel's back.

- **Mirror.** At boot the panel loads a snapshot of every file under the mounts: small text files with
  their bytes, the rest (pictures, history versions, big files) as *remote* entries (path, size) whose
  bytes are read on first use. The vfs then holds the whole tree.
- **Writes.** Every vfs mutation under a mount is sent synchronously (sync XHR) before it returns:
  `put`, `mkdir`, `remove`, `rmdir`, `rename`. Each carries the version token the panel last saw for
  the path (`-` for "absent"); the server refuses (409) when the file on disk differs, and the vfs
  call fails with an error, so the Store's save fails as on the desktop (保存失败: 重试, 另存副本,
  重新载入). A temporary file then rename is applied as such on disk: atomic there too.
- **Lock.** `File::lock` on a lock file under a mount takes the real lock (the same file the desktop
  and the CLI lock) in the server and returns what changed since the panel's cursor; the panel applies
  that before `lock` returns, so everything its Store reads under the lock is the disk as it is.
  `unlock` releases it. A lock the panel forgets is released after 30 s.
- **Changes.** The server watches the mounts (FSEvents, inotify, ReadDirectoryChangesW) and every
  second looks where the watcher saw changes: a file's `stat`, a new folder whole, a known folder's
  list of names. Each lock also looks at its library's `.quiet` whole (what its owner wrote just before
  letting go may not have been told yet). The whole of the mounts is scanned every 30 s, outside the
  state lock (taken in only if nothing changed meanwhile), and every second when there is no watcher or
  it lost track (a whole scan of 17,000 files takes ~60 ms, which every write and lock used to wait for);
  `QUIET_PANEL_TRACE=1` prints each request and each look on stderr. The panel
  long-polls `/changes` and applies them to the vfs. The app's own 2 s look (`refresh_external`,
  `relist`) then does what it does on the desktop: a clean editor takes the new text in.
- Writes outside the mounts stay in memory. Read-only mounts take no writes (the vfs call succeeds,
  nothing is sent: Quiet's preferences can't be changed from the panel).

## Paths and mounts

The panel only sees virtual paths: `/`-separated, absolute. The server maps them to real paths:

| virtual                          | real                                         | mode |
|----------------------------------|----------------------------------------------|------|
| each top-level folder's path, as is on macOS/Linux (Windows: `/C:/…`) | the folder | rw |
| `/tmp/quiet-md` (wasm `local_base`) | Quiet's local data (`device.json`, `locks/`, per-library local state) | rw |
| `/quiet-settings` (the panel's `Store::settings_dir()`) | `Store::settings_dir()`: preferences, shortcuts, themes | ro |

The boot answer lists them; a path outside every mount is refused (403). `..` is refused.

What the snapshot and the rescans list (writes go anywhere in a rw mount):

- a top-level folder: everything but the folders a library never goes into (`fdl_core::shown::skips_dir`:
  `.git`, `node_modules`, build output …; `.quiet` always). `.gitignore` is not applied. Symbolic links
  are not followed or listed.
- Quiet's local data: its top-level files (`device.json`) and, in `libraries/` and `locks/`, only the
  files of these top-level folders (named `<key>.…`, `<library id>.…` or `<library_key>.…`): the local
  data of a test run (the temporary one) holds tens of thousands of other libraries' files.
- the settings: everything.

## The web build

`quiet mcp --app` serves the first of: `--web <dir>`, `QUIET_WEB_DIR`, a build beside the executable
(`../Resources/web` in the macOS app, `web`, `../share/quiet/web`), the one fetched earlier for this version
(`<local data>/web/<version>`). From 0.2.11 the packages carry it, so an installed Quiet needs no download:
`scripts/release.sh` builds it into the macOS app's `Contents/Resources/web` (`WEB_PANEL=0` leaves it out),
`scripts/package-windows.ps1 -Web <dir>` installs it in `web` beside `quiet_md.exe` (required outside CI; the
build comes from a Mac, e.g. the release app's `Resources/web`), and the AppImage and the .deb have it in
`usr/share/quiet/web` (`QUIET_WEB_BUILD`, which CI builds, else `web/build.sh`); it adds about 9 MB to the DMG
and the installer, 10 to the AppImage, 14 to the update zip. Without any (older versions, own builds), it fetches one in the background as the server starts:
`quiet-web-<version>.json` and its `.minisig` from `https://download.quiet.md/web/v<version>/`
(`QUIET_WEB_URL` for another base; plain http only on 127.0.0.1 / localhost), the signature checked with the
update key (`packaging/update-key.pub`) and its trusted comment equal to the file name, then each file it
lists, four at a time, biggest first, checked against its SHA-256, into a temporary folder renamed into place.
The manifest's paths must be plain relative paths. Besides `files` (path → SHA-256) it gives `sizes` (path →
bytes) and `br` (path → bytes of `<path>.br`, a brotli copy beside it, for the files it makes ≥10% smaller):
the copy is fetched instead and unpacked (35 → 11 MB in all, the wasm 26 → 7; R2 doesn't compress
`application/wasm`); a list without them still works (each file whole, no total). `scripts/publish-downloads.sh`
publishes the build with each release (`--web` alone; `web/manifest.py` writes the list). Until it is here
`/web/*` answers 503 and the page shows how far it has got (`/web-status`), and a failure's reason with a
button that tries again (`/web-retry`). `quiet mcp --fetch-web` fetches it and exits (printing the folder);
the desktop app runs that a little after it starts when a Quiet plugin is installed in Codex
(`[plugins."quiet@…"]` in `~/.codex/config.toml`) or Claude, so the panel usually finds it ready. The
plugins themselves have no install step that could run it.

## HTTP

All on `http://127.0.0.1:<port>`. Every route but `/web/*` and `/ping` needs `t=<token>` in the
query (32 hex digits, a random uuid v4 per process, only in the `ui://` resource's HTML). Requests with an
`Origin` header must name an allowed origin: `https://*.oaiusercontent.com`, the server's own origin,
and those in `QUIET_PANEL_ORIGINS` (comma separated, for a development host). Answers carry
`Access-Control-Allow-Origin: <that origin>` and `Access-Control-Expose-Headers: x-cursor, x-token, x-result, x-stamp`.
Panel requests use `POST` with `Content-Type: text/plain` (a CORS simple request, no preflight);
`OPTIONS` is answered anyway. Paths in the query are percent-encoded virtual paths.

| route | what |
|---|---|
| `GET /ping` | `pong` |
| `GET /web/<file>` | the web build (`quiet_md.js`, `quiet_md_bg.wasm`, `fonts/*`); `--web DIR`, else `QUIET_WEB_DIR`, else `../Resources/web` beside the binary |
| `GET /web-status?t=` | the web build: `{"state":"ready"}`, `{"state":"fetching","got":B,"total":B,"files":N,"done":N,"eta":S\|null}` (`total` 0: unknown) or `{"state":"failed","error":"…"}` |
| `POST /web-retry?t=` | fetch it again after a failure; answers as `/web-status` |
| `GET /boot?t=` | JSON `{ "client": "<id>", "cursor": N, "tops": [{"key","path","name"}], "mounts": [{"path","mode":"rw"\|"ro"}], "local": "/tmp/quiet-md", "settings": "/quiet-settings", "platform": "macos", "open": "<doc path or null>", "lang": "zh"\|"en"\|null }` |
| `GET /snapshot?t=` | records (below) for every file and folder under the mounts; `x-cursor: N` |
| `POST /fs/put?t=&c=&p=&base=` | body = the bytes. 200 `x-token: <new>`; 409 (changed: `x-token: <now>`, `-` when absent); 403 |
| `POST /fs/mkdir?t=&c=&p=` | create one folder (its parent exists). 200 |
| `POST /fs/remove?t=&c=&p=&base=` | remove a file. 200, 409 |
| `POST /fs/rmdir?t=&c=&p=&all=0\|1` | remove a folder (`all=1`: with everything in it). 200 |
| `POST /fs/rename?t=&c=&from=&to=&base=` | rename a file or folder; `base` is `to`'s token (`-`: absent, `*`: don't check, for a folder). 200 `x-token`, 409 |
| `GET /fs/read?t=&p=` | a remote entry's bytes. 200, 404 |
| `POST /fs/lock?t=&c=&p=&since=N` | take the lock on file `p` (waits up to 15 s, then 423); body = records changed since `N` (none of this client's own); `x-cursor` |
| `POST /fs/unlock?t=&c=&p=` | release it |
| `GET /changes?t=&c=&since=N` | waits up to 25 s for changes after `N` (not this client's own); records; `x-cursor` |
| `POST /table/<op>?t=&c=&p=…` | a 数据表 file (below) |
| `POST /tool?t=&name=` | body JSON arguments; runs an app-side tool (`open_in_quiet`, …) and answers its JSON (the panel can also call MCP tools through the host) |

`c` is the `client` id from `/boot`: a change a client made is not sent back to it.

### 数据表

The web build has no SQLite: in the panel `fdl_core::table::sqlite` is `sqlite_remote.rs`, whose every
call is a sync request here, and the server runs the desktop's own `table::sqlite` on the real file (one
implementation; SQLite's own locking keeps the desktop, the CLI and the panel apart). A base travels as
`table::wire` JSON (`{ base, dirty }`). Reads: `load` (the base and the rows the file must be told about,
as `load_marked`), `stamp` (`sqlite::stamp`, decimal), `is` (`1`/`0`), `text` (`all_text`), `notes` (the
笔记 cells' paths, JSON array: `rewrite_notes`'s closure runs in the app). Changes, made as a client's
like a put (the others hear of them through `/changes`): `save&base=<stamp>` (body `{ base, dirty }`;
`base=*` writes row by row whatever is there, as the desktop does; a stale stamp: 409 `x-token: <stamp now>`,
nothing written), `create` (body `{ base }`; never over a file), `rewrite` (body JSON `{ old: new }`),
`replace&from=&to=`. A change answers the file's record (its token and size, for the client) with
`x-result: <count>` and `x-stamp`. The app saves over the stamp it read; on a 409 it writes rows anyway
and reads the file again when its change was to the tables' shape.

**Version token**: `<mtime in ns>-<size>` of the file on disk (`-` when absent). The server keeps the
last scan's token per path and compares with a fresh `stat` before every write.

### Records

A run of records, little-endian, no header:

```
u8 kind     0 folder · 1 file with bytes · 2 remote file (bytes via /fs/read) · 3 removed (file or folder)
u32 n, n bytes   the virtual path (UTF-8)
u32 n, n bytes   the version token (empty for folders and removals)
u64 size         the file's size (0 for 0 and 3)
u64 mtime        ms since the epoch (0 for 3)
[size bytes]     only for kind 1
```

Parents come before children. Kind 1 for files up to 512 KB that aren't pictures, media, archives or
databases, outside `.quiet/history/` and `.quiet/trash/` (those are kind 2).

## MCP (stdio), with `--app`

On top of `quiet mcp`'s two tools:

- `open_quiet` (title "Open Quiet"): `{ path? }`, opens the panel (`_meta.ui.resourceUri: ui://quiet/panel`,
  `openai/ui.entrypoints: [{type:"thread"}, {type:"global"}]`); `structuredContent: { path }` tells the panel
  what to show, and the next `/boot`'s `open` is that path.
- `open_in_quiet` (`_meta.ui.visibility: ["model", "app"]`): shows a document (`DOC#REF`) in the desktop app.
- `search_notes` (readOnlyHint, `_meta.ui.visibility: ["model", "app"]`): `{ query }` → `{ items: ResourceLink[] }` with
  `quiet://doc/<path>` URIs (the path percent-encoded but for `/`; empty query: the latest changed
  documents), declared as `capabilities.extensions["openai/mentions"].searchTool` and the same under
  `capabilities.experimental` (the spec's legacy place for `initialize`).
- `resources/templates/list`: `quiet://doc/{path}`.
- `resources/read` of `ui://quiet/panel`: the page (`text/html;profile=mcp-app`, `_meta.ui.csp`
  naming the local origin in `connectDomains` and `resourceDomains`, `openai/ui.preferredDisplayMode:
  "fullscreen"`); of `quiet://doc/<path>`: the document as Markdown.

## The page and the app

`crates/cli/src/panel/panel.html` sets `window.QUIET_MD_EMBED = true` and `window.QUIET_MD_PANEL =
{ origin, token }`, wraps `fetch` and `XMLHttpRequest.open` (the page is a `srcdoc`, so `<base href>`
does nothing): a relative URL goes to `<origin>/web/`, a rooted one (`/boot`) to `<origin>`. It imports
`<origin>/web/quiet_md.js` and runs `init({ module_or_path: "<origin>/web/quiet_md_bg.wasm" })`. Only
`#status` shows anything ("Loading…", or why the boot failed); console errors are kept in
`window.quietErrors`, never drawn.

It is the app's side of MCP Apps (`2026-01-26`; JSON-RPC 2.0 over `postMessage` with `parent`):

| when | message |
|---|---|
| at once | request `ui/initialize` `{ appInfo: { name: "Quiet", version }, appCapabilities: { availableDisplayModes: ["inline", "fullscreen"] }, protocolVersion: "2026-01-26" }`; on the answer `{ protocolVersion, hostInfo, hostCapabilities, hostContext }`, notification `ui/notifications/initialized` `{}` (the host sends nothing before it) |
| host → `ui/notifications/tool-input` | `{ arguments: { path? } }`: `path` is shown |
| host → `ui/notifications/tool-result` | a `CallToolResult` as is: `{ content, structuredContent: { path }, _meta? }`; `structuredContent.path` is shown |
| host → `ui/notifications/host-context-changed` | a part of `hostContext` (merge it); `theme: "light" \| "dark"` is followed, as is the answer's `hostContext.theme` |
| host → request `ui/resource-teardown` `{}`, `ping` | answered `{}` (every change is already on disk); other requests: -32601 |

and gives the app `window.quietHost`:

| `window.quietHost.…` | host call |
|---|---|
| `draft(blocks)` | `blocks` is JSON `[{ text, title? }]`. `ui/message` `{ role: "user", content: [{ type: "text", text, _meta?: { "openai/title": title } }], _meta: { "openai/message": { send: false } } }`: into the composer, not sent. A titled block is one removable label in the composer (the spec's "Titles": untitled text is typed text): 问 Codex sends the quote as one labelled item (`Quiet · 周报 #3`), 批注 the quote's item and then the note as untitled text. Only when the host says it drafts (`hostCapabilities.experimental["openai/message"]`, or a Codex / ChatGPT `hostInfo.name`); else it returns false and sends nothing (a host without the extension would send it) |
| `send(blocks)` | the same with `send: true` (the default), sent |
| `context(blocks)` | `ui/update-model-context` `{ content: [{ type: "text", text, _meta: { "openai/title": title, "openai/group": { title } } }] }`: which document is open, under its own label (`Quiet：周报`, not the default "Context" group), never the selection; each call replaces the last (the host may hold it until the user's next message) |
| `openApp(target)` | `tools/call` `{ name: "open_in_quiet", arguments: { path: target } }` |
| `available()` | whether a host answered `ui/initialize` |

Each returns whether it was sent; answers are not waited for. The app calls them through
`src/agent_panel.rs` (`available`, `draft`, `send`, `context`; no-ops off the panel), which
also sets `window.quietPanel = { open(target), theme("light" | "dark") }`: `open` takes a `quietmd://`
link or a document path as the CLI takes it (`工作/周报`, `工作/周报#3~k7f2`, a title) and goes through
the app's own link handling (`Workspace::open_link`); the page queues both until `quietPanel` is there.

What the app does with them, in the panel only (`agent_panel::available()`; the desktop draws none of it):

- **Model context**, every 700 ms when it changed: `Quiet：<title>`, the document's CLI path, the
  selected blocks' refs (`#3~k7f2`) and the selected text (up to 2000 characters, as a blockquote).
- **问 Codex** (selection toolbar): a draft with a line naming the document, the selection as a
  blockquote and `位置：<path>#<ref>`.
- **批注** (selection toolbar): a box under the selection; Enter drafts
  `在 <path>#<ref> 处：<note>` / `原文：> …` / `（用 quiet CLI 定位并修改）`. It is an instruction for the
  agent, not a stored comment: nothing is written to the document or beside it.
- **数据表**: open and edited as on the desktop, the server doing the SQLite work (HTTP, "数据表").
- **问 Codex from a 数据表**: ticked rows (the bar for them ends in it), or two or more cells, or columns
  (a bar of their own: 已选 6 个单元格 | 问 Codex). One titled item, `Quiet · <table> · <n> 行`: the
  picked columns and rows as a Markdown table (at most 50 rows, cells cut at 200 characters) and
  `位置：<path>[#<block ref>] · 表「<table>」· 行 r12、r15` (row ids as `quiet table` takes them).
- **问 Codex from a 画板**: elements selected, a bar beside help. One titled item,
  `Quiet · <title> · <n> 个元素`: the elements' words as a blockquote (texts, labels bound to shapes,
  frame names), then a line for each: its kind, its id in backticks, its words (at most 50), and
  `位置：<path>[#<block ref>] · 元素 <id>、…` for `quiet board`.

## Codex extensions (from the spec)

From https://github.com/openai/mcp-extensions/blob/main/docs/spec.md (read 2026-11-30; the npm README
was not reachable). Server capabilities go under `capabilities.extensions` (in `initialize` up to MCP
`2025-11-25` also the legacy `capabilities.experimental`; `server/discover` from `2026-07-28`).

- **Mentions**: `extensions["openai/mentions"] = { "searchTool": "<tool>" }`; the tool is read-only
  (`annotations.readOnlyHint: true`) and has `"app"` in `_meta.ui.visibility`; it gets `{ query }` (may be
  empty) and answers `structuredContent: { items: [{ "type": "resource_link", "uri", "name" }] }`.
  The spec does not say how a chosen mention is read (we answer `resources/read` of the URI).
- **Entrypoints** (`tool._meta["openai/ui"].entrypoints`, up to one of each): `{ "type": "global" }`
  (the tool must accept `{}`; on Desktop thread-targeted requests go to the global entrypoint's
  thread), `{ "type": "thread" }` (called with `{}`; one instance per thread), and
  `{ "type": "file", "extensions": [".md", ".xml"] }` (Desktop only; extensions in HTML `accept`
  form, no MIME types). A file entrypoint's tool takes
  `{ "file": { "name": "x.md", "resourceUri": "host-resource://…" } }` (`name` without folders; the URI
  opaque, not a path); the app gets the same in `ui/notifications/tool-input` `params.arguments`. The
  app reads it through the host (host capability `experimental["openai/resource"]`): `resources/read`
  `{ uri, _meta: { "openai/resource": { "representation": "text" | "blob" } } }` →
  `contents[0]._meta["openai/resource"] = { etag, writable }`; `resources/subscribe` →
  `notifications/resources/updated`; writes with `openai/resources/write`
  `{ uri, text | blob (base64), ifMatch?: etag }` → `{ outcome: "saved", etag }` |
  `{ outcome: "conflict", etag }` | `{ outcome: "too-large", maxBytes }`. Tool calls the app makes in a
  file entrypoint carry `_meta["openai/resource"].path`, the file's absolute path (the app never sees it).
- **Display modes**: on the UI resource's content `_meta["openai/ui"]`: `availableDisplayModes`,
  `preferredDisplayMode` (`"inline"` | `"fullscreen"`, no `pip`); ChatGPT uses fullscreen for every entrypoint.
- **Deep links** (inbound only): `codex://plugins/<pluginId>@<marketplace>/app/<toolName>?path=<encoded
  app-relative URL>` (iOS `chatgpt://`; web `https://chatgpt.com/plugins/<id>/app/<tool>?path=…`;
  `@<marketplace>` only for a custom marketplace.json's `name`). The app gets
  `hostContext["openai/deepLink"] = { "url": "/docs?x=1" }` in the `ui/initialize` answer, and later
  `ui/notifications/host-context-changed` `{ "openai/deepLink": { "url" } }`. Nothing for links from the app into Codex.
- **Settings**: `extensions["openai/settings"] = { "readTool", "updateTool" }`. The read tool takes `{}`,
  is read-only, declares an `outputSchema`, answers `structuredContent: { schema: { type: "object",
  properties: { k: { type: "boolean" | "string" (enum, minLength, maxLength, pattern) | "number" |
  "integer" (minimum, maximum, multipleOf), title, description? } }, required? }, values: { every k },
  layout?: [{ kind: "group", title, items: [{ kind: "property", property } | { kind: "tool", tool,
  description? }] }] }`. The update tool gets `{ set: { k: value, … } }` (only what changed) and answers
  `structuredContent: { values }`; the server keeps them. When the read tool is called is not said.
- **Messages**: `ui/message` `_meta["openai/message"] = { target?: "active" | "new", send?: bool }`
  (default active, sent); host capability `experimental["openai/message"]`.
- **Model context**: `ui/update-model-context` answers `_meta["openai/modelContext"].updateId`; blocks
  may carry `_meta["openai/group"] = { title }`, `_meta["openai/title"]`, `_meta["openai/thumbnail"]`
  (an Icon), `annotations.audience: ["assistant"]` (model only).
- **Opening a local file**: host capability `experimental["openai/files"]`; the app calls
  `openai/files/open { path }` (absolute, Desktop only) → `{}`.
