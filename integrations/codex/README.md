# Quiet in Codex

A Codex plugin: Quiet itself in the thread's side panel (the ChatGPT app's Codex), editing your real notes
beside the conversation. Select a passage, table rows or cells, or shapes on a board and press **问 Codex**
(Ask Codex): it goes into the composer as a quote with where it is, so Codex can find it with `quiet`.
Codex also gets the `quiet` and `quiet_run` tools, and changes it makes show in the panel as they land.

## Install

You need Quiet with its `quiet` command on your PATH (macOS: 设置 › Agent › 安装命令行工具, Settings › Agent ›
Install Command; Windows: the installer's PATH option; Linux: a link named `quiet` to the AppImage).

```sh
codex plugin marketplace add s1dashu/quiet-md
codex plugin add quiet@quiet
```

Or add the marketplace, then install **Quiet** from the ChatGPT app's Plugins page. Start a **new** thread
(a thread keeps the tools it started with) and ask "Open my Quiet notes".

The first time the panel opens, `quiet` downloads the matching web build of Quiet (about 30 MB, signed,
kept in Quiet's local data for that version). After that it works offline. Everything stays on your
computer: the panel talks only to `quiet` on 127.0.0.1, and nothing reaches the conversation unless you
press 问 Codex or Codex reads it with its tools.

Update: `codex plugin marketplace upgrade quiet`. Uninstall: `codex plugin remove quiet@quiet`,
`codex plugin marketplace remove quiet`.

## Not yet

- Windows: the plugin starts `quiet` through `/bin/sh`, so it doesn't start there yet.
- Codex in the terminal has no side panel: there you get the `quiet` tools only.
- Not in OpenAI's public plugin directory, which takes only remote servers.

## Development

How it works: [PANEL.md](PANEL.md).

- `plugins/quiet/`: the plugin. `launch.sh` finds the `quiet` command (`QUIET_BIN`, PATH,
  `~/.local/bin`, the app) and runs `quiet mcp --app`; no Node.
- `dev/`: a stand-in host (`mock-host.mjs`) that frames the panel in a browser the way Codex does, and
  `shoot.mjs`, which drives it in headless Chrome for screenshots.
- `spike/wasm-probe.mjs`: the spike that first ran the web build in the panel (measurements below).

## Install (local, for testing)

1. The web build: `web/build.sh <dir>` (or `FAST=1`). A Quiet.app built with `WEB_PANEL=1
   scripts/release.sh` carries it in `Contents/Resources/web`, where `quiet mcp --app` looks by default.
2. The `quiet` command: Quiet's 设置 › 连接 Agent installs it in `~/.local/bin`, or `cargo build
   --release -p quiet_cli` and set `QUIET_BIN`.
3. To use a build folder or a test library, add an `env` to the server in `plugins/quiet/.mcp.json`
   before installing: `"env": {"QUIET_WEB_DIR": "<dir>", "QUIET_MD_HOME": "<test library>"}` (the
   plugin is copied into `~/.codex/plugins/cache`).
4. ```sh
   codex plugin marketplace add <this folder>
   codex plugin add quiet@quiet-local
   ```
5. Refresh the Plugins page in the ChatGPT app (Codex) and start a **new** thread: a thread keeps the
   tool list it started with. After changing the plugin: `codex plugin remove quiet@quiet-local`, add
   it again, end the old `quiet mcp --app` processes, refresh, new thread.
6. Ask "Open my Quiet notes" (the `open_quiet` tool).

Uninstall: `codex plugin remove quiet@quiet-local`, `codex plugin marketplace remove quiet-local`.

Testing a build: give the server an `env` in `plugins/quiet/.mcp.json` before installing from a local
checkout (`codex plugin marketplace add <checkout>`): `QUIET_BIN` (a built `quiet`), `QUIET_WEB_DIR` (a
`web/build.sh` folder; or `QUIET_WEB_URL`, a server laid out as `scripts/publish-downloads.sh --web` does),
`QUIET_MD_HOME` (a test library). The plugin is copied into `~/.codex/plugins/cache`: after changing it,
remove and add it again, end the old `quiet mcp --app` processes, start a new thread.

## What the panel allows (measured 2026-11-29, ChatGPT app 26.1120)

- The iframe's origin is `https://mcp-registration-<hash>.web-sandbox.oaiusercontent.com`.
- With `_meta.ui.csp.connectDomains` / `resourceDomains` naming `http://127.0.0.1:<port>`: fetch, `<script>`,
  dynamic `import()` and `WebAssembly.compileStreaming` from that local server all work; inline wasm works.
  Undeclared hosts are blocked.
- `<base href>` is ignored: relative fetches go to the sandbox origin (404). The page wraps `window.fetch`
  to send relative URLs to the local server.
- WebGPU is available: the web build renders exactly as the desktop app (home, sidebar, documents, images,
  caret).
- Codex starts one MCP server process per thread: the port is chosen by the system, never fixed.
- `.mcp.json` needs `"cwd": "."` for a relative `args` path; Codex resolves it to the plugin's cache folder.
