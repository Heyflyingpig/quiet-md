#!/bin/zsh
# Build the web client (docs/design/cloud-sync.md §12) into the web Worker's static files,
# cloud/web/public/ by default: the editor as for the demo (web/build.sh), the editor again
# without the WebGL2 fallback for browsers with WebGPU (quiet_md_webgpu.js, boot.js picks one),
# the sync worker (crates/web-sync, as quiet_sync.js), and web/cloud.html as the page.
#
# Every file but the page and the service worker goes under a name by its content
# (boot.<hash>.js), kept a year; only the page (from the Worker) and sw.js are asked for
# again. In a/ the edge serves them itself (_headers). The wasm and the late assets are
# kept as brotli at its highest level, in z/ (`<name>.br`), which the Worker sends as they
# are (cloud/web/src/index.ts, compressed()).
# usage: [FAST=1] web/build-cloud.sh [out dir]
set -e
here=${0:A:h}; repo=${here:h}
final=${1:-$repo/cloud/web/public}
mkdir -p "$final"; final=${final:A}
# Built beside it and swapped in at the end (a running `wrangler dev` reloads on every change).
raw=$(mktemp -d "${TMPDIR:-/tmp}/quiet-web-client.XXXXXX"); trap 'rm -rf "$raw"' EXIT
"$here/build.sh" "$raw"
ver=$(grep -A1 '^name = "wasm-bindgen"$' "$repo/Cargo.lock" | sed -n 's/version = "\(.*\)"/\1/p')
wb=${WASM_BINDGEN:-$HOME/.local/wasm-bindgen-$ver/bin/wasm-bindgen}
cd "$repo"
profile=${FAST:+release}; profile=${profile:-web}
# The editor with WebGPU only (Cargo.toml `webgl`): 0.45 MB smaller, for most visitors.
cargo build --profile $profile --target wasm32-unknown-unknown --bin quiet_md --no-default-features
"$wb" --target web --no-typescript --out-name quiet_md_webgpu --out-dir "$raw" "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/quiet_md.wasm"
if [ -z "$FAST" ] && command -v wasm-opt > /dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-simd --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types \
    "$raw/quiet_md_webgpu_bg.wasm" -o "$raw/quiet_md_webgpu_bg.wasm.opt" && mv "$raw/quiet_md_webgpu_bg.wasm.opt" "$raw/quiet_md_webgpu_bg.wasm"
fi
cargo build --profile $profile --target wasm32-unknown-unknown -p quiet_web_sync --lib
"$wb" --target web --no-typescript --out-name quiet_sync --out-dir "$raw" "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/quiet_web_sync.wasm"
if [ -z "$FAST" ] && command -v wasm-opt > /dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-simd --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types \
    "$raw/quiet_sync_bg.wasm" -o "$raw/quiet_sync_bg.wasm.opt" && mv "$raw/quiet_sync_bg.wasm.opt" "$raw/quiet_sync_bg.wasm"
fi
out="$raw/site"
python3 "$here/hash-cloud.py" "$raw" "$here" "$out" ${FAST:+--fast}
mkdir -p "$final"
find "$final" -mindepth 1 -maxdepth 1 ! -name .gitignore -exec rm -rf {} +
mv "$out"/* "$final/"
rm -rf "$raw"
ls -la "$final/z/"*.br
