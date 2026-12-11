#!/bin/bash
# CI: the agent panel's web build from this run's web-panel job (ci.yml), waited for while it goes on (up to 30
# minutes), unpacked into $RUNNER_TEMP/web-panel and named in QUIET_WEB_BUILD for the packaging steps that follow.
# Needs GH_TOKEN with actions: read.
set -euo pipefail
api=repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID
id=
for _ in $(seq 1 120); do
  id=$(gh api "$api/artifacts" --jq '.artifacts[] | select(.name == "web-panel") | .id' || true)
  [ -n "$id" ] && break
  if gh api "$api/jobs" --jq '.jobs[] | select(.name == "Web build (agent panel)") | .conclusion' | grep -qE 'failure|cancelled'; then echo "the web-panel job failed" >&2; exit 1; fi
  sleep 15
done
[ -n "$id" ] || { echo "no web build after 30 minutes" >&2; exit 1; }
gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$id/zip" > "$RUNNER_TEMP/web-panel.zip"
rm -rf "$RUNNER_TEMP/web-panel" && mkdir -p "$RUNNER_TEMP/web-panel" && unzip -q "$RUNNER_TEMP/web-panel.zip" -d "$RUNNER_TEMP/web-panel"
test -f "$RUNNER_TEMP/web-panel/quiet_md_bg.wasm"
echo "QUIET_WEB_BUILD=$RUNNER_TEMP/web-panel" >> "$GITHUB_ENV"
