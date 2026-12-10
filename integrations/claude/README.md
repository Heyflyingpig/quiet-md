# Quiet in Claude

The same MCP server as the Codex plugin, `quiet mcp --app` ([../codex/PANEL.md](../codex/PANEL.md)): an MCP App
(`ui://quiet/panel`) running Quiet itself, editing the user's library, plus the `quiet` and `quiet_run` tools. Not
published anywhere.

The server lets a page call it from Claude's MCP App sandbox (`https://*.claudemcpcontent.com`) as well as Codex's.

## Claude Code (plugin)

```sh
claude plugin marketplace add <this folder>          # --scope local to keep it to one project
claude plugin install quiet@quiet-local
```

`launch.sh` finds `quiet` (`QUIET_BIN`, PATH, `~/.local/bin`, the app). The web build comes from Quiet.app
(`Contents/Resources/web`, a `WEB_PANEL=1` build) or `QUIET_WEB_DIR`. To try it on a test library, add an `env` to
the server in `plugins/quiet/.mcp.json` before installing: `QUIET_BIN`, `QUIET_WEB_DIR`, `QUIET_MD_HOME`.

## Claude Desktop (chat)

Add the server to `~/Library/Application Support/Claude/claude_desktop_config.json` and restart Claude:

```json
{ "mcpServers": { "quiet": { "command": "/Users/<you>/.local/bin/quiet", "args": ["mcp", "--app"] } } }
```

Claude's documentation: a local server's MCP App renders in the conversation; the side panel and the sidebar entry
need a remote server and organization access.

## Differences from Codex

- `ui/message` drafts (`send: false`) are OpenAI's extension. In a host that does not advertise
  `openai/message`, 问 Codex / 批注 say the host did not take the draft instead of sending.
- The thread / global entrypoints and @-mentions are Codex extensions; Claude ignores them.
