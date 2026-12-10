#!/bin/sh
# The plugin's MCP server: `quiet mcp --app` (integrations/codex/PANEL.md). Codex starts it with a
# bare PATH, so the `quiet` command is looked for where Quiet installs it: QUIET_BIN, PATH,
# ~/.local/bin (设置 › 连接 Agent), then inside the app.
for q in "$QUIET_BIN" "$(command -v quiet 2>/dev/null)" "$HOME/.local/bin/quiet" /Applications/Quiet.app/Contents/MacOS/quiet "$HOME/Applications/Quiet.app/Contents/MacOS/quiet"; do
  [ -n "$q" ] && [ -x "$q" ] && exec "$q" mcp --app "$@"
done
echo "quiet: command not found. Install it in Quiet: 设置 › 连接 Agent, or set QUIET_BIN." >&2
exit 127
