#!/bin/zsh
# Build the web demo (wasm32) into an output folder: quiet_md.js, the optimized
# wasm, the parts fetched when first needed (quiet_katex.js, quiet_mermaid.js and their
# wasm), assets-late.bin, fonts/ and index.html. Libraries go into <out>/libraries/ separately
# (web/bundle.py).
# usage: [FAST=1] web/build.sh <out dir>
# Needs: rustup target wasm32-unknown-unknown, wasm-bindgen-cli matching
# Cargo.lock's wasm-bindgen (WASM_BINDGEN=<path> to override), wasm-opt (binaryen).
set -e
here=${0:A:h}; repo=${here:h}
out=${1:?usage: web/build.sh <out dir>}
mkdir -p "$out"; out=${out:A}
ver=$(grep -A1 '^name = "wasm-bindgen"$' "$repo/Cargo.lock" | sed -n 's/version = "\(.*\)"/\1/p')
wb=${WASM_BINDGEN:-$HOME/.local/wasm-bindgen-$ver/bin/wasm-bindgen}
[ -x "$wb" ] || { echo "need wasm-bindgen $ver: cargo install wasm-bindgen-cli --version $ver --root ~/.local/wasm-bindgen-$ver" >&2; exit 1; }
cd "$repo"
# FAST=1: the everyday release profile and no wasm-opt, for quick rebuilds.
profile=${FAST:+release}; profile=${profile:-web}
cargo build --profile $profile --target wasm32-unknown-unknown --bin quiet_md
"$wb" --target web --no-typescript --out-dir "$out" "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/quiet_md.wasm"
if [ -z "$FAST" ] && command -v wasm-opt > /dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-simd --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types \
    "$out/quiet_md_bg.wasm" -o "$out/quiet_md_bg.wasm.opt" && mv "$out/quiet_md_bg.wasm.opt" "$out/quiet_md_bg.wasm"
fi
# The parts fetched when first needed (crates/web-parts, src/web_parts.rs): quiet_<part>.js and its wasm.
for part in katex mermaid; do
  cargo build --profile $profile --target wasm32-unknown-unknown -p quiet_web_parts --lib --features $part
  "$wb" --target web --no-typescript --out-name quiet_$part --out-dir "$out" "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/quiet_web_parts.wasm"
  if [ -z "$FAST" ] && command -v wasm-opt > /dev/null; then
    wasm-opt -Oz --enable-bulk-memory --enable-simd --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types \
      "$out/quiet_${part}_bg.wasm" -o "$out/quiet_${part}_bg.wasm.opt" && mv "$out/quiet_${part}_bg.wasm.opt" "$out/quiet_${part}_bg.wasm"
  fi
done
# What the first screen doesn't draw (build.rs LATE), fetched after it.
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/assets-late.bin" "$out/"
# The guides' words, all a first visit waits for (their pictures are in assets-late.bin).
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/guides.bin" "$out/"
# The interface's other languages, one file each, fetched for the language in use (src/l10n.rs).
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/"l10n-*.bin "$out/"
mkdir -p "$out/fonts" "$out/libraries"
cp "$here"/fonts/* "$out/fonts/"
cp "$here/index.html" "$out/"
ls -la "$out/quiet_md_bg.wasm"
