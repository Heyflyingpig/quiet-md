#!/usr/bin/env bash
# Build on Ubuntu 22.04 (glibc 2.35); graphics drivers remain system-provided.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] || { echo 'Build on Linux x86_64.' >&2; exit 1; }
cargo build --profile dist --locked
# Google sign-in's desktop secret (signin.rs), when given (CI's secret for releases): make sure it is built in.
if [ -n "${QUIET_GOOGLE_DESKTOP_SECRET:-}" ]; then
  # Every 8-byte piece, not the whole string: x86_64 may build it from 8-byte immediates.
  for b in quiet_md quiet; do s=$QUIET_GOOGLE_DESKTOP_SECRET; while [ -n "$s" ]; do grep -qaF -- "${s:0:8}" "${CARGO_TARGET_DIR:-target}/dist/$b" || { echo "$b was built without the Google sign-in secret" >&2; exit 1; }; s=${s:8}; done; done
fi
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
out="$PWD/dist/linux"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
tool="$stage/linuxdeploy.AppImage"
curl --fail --location --retry 3 --proto '=https' --proto-redir '=https' \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage -o "$tool"
echo "c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  $tool" | sha256sum -c -
chmod +x "$tool"
appdir="$stage/Quiet.AppDir"
mkdir -p "$appdir/usr/share/doc/quiet-md"
# The web build for Quiet in an agent's side panel, where `quiet mcp --app` looks (../share/quiet/web beside usr/bin/quiet):
# QUIET_WEB_BUILD, else web/build.sh (wasm-bindgen-cli, wasm-opt, zsh); WEB_PANEL=0 leaves it out (fetched on first use).
if [ "${WEB_PANEL:-1}" != 0 ]; then
  web="${QUIET_WEB_BUILD:-$stage/web}"
  [ -n "${QUIET_WEB_BUILD:-}" ] || zsh web/build.sh "$web" >/dev/null
  mkdir -p "$appdir/usr/share/quiet" && cp -R "$web" "$appdir/usr/share/quiet/web"
  rm -rf "$appdir/usr/share/quiet/web/libraries" "$appdir/usr/share/quiet/web/index.html"
fi
cp LICENSE THIRD_PARTY.md "$appdir/usr/share/doc/quiet-md/"
mkdir -p "$appdir/usr/share/X11"
cp -a /usr/share/X11/locale "$appdir/usr/share/X11/"
# License notices for bundled shared libraries and their Compose data.
for package in libxkbcommon0 libxkbcommon-x11-0 libxau6 libxdmcp6 libxcb-xkb1 libbsd0 libmd0 libx11-data; do
  install -Dm644 "/usr/share/doc/$package/copyright" "$appdir/usr/share/doc/$package/copyright"
done
convert assets/branding/app-icon.png -resize 512x512 "$stage/com.s1dashu.quietmd.png"
export APPIMAGE_EXTRACT_AND_RUN=1
export OUTPUT="$out/quiet-md-$version-x86_64.AppImage"
export VERSION="$version"
"$tool" --appdir "$appdir" --executable "${CARGO_TARGET_DIR:-target}/dist/quiet_md" --executable "${CARGO_TARGET_DIR:-target}/dist/quiet" \
  --desktop-file packaging/linux/com.s1dashu.quietmd.desktop \
  --icon-file "$stage/com.s1dashu.quietmd.png" --custom-apprun packaging/linux/AppRun --output appimage
chmod +x "$OUTPUT"
# Inspect the packaged payload, not only the original executable.
(cd "$stage" && "$OUTPUT" --appimage-extract >/dev/null)
test -x "$stage/squashfs-root/AppRun"
# The CLI inside, reached through a link named quiet and through --cli.
test -x "$stage/squashfs-root/usr/bin/quiet"
[ "${WEB_PANEL:-1}" = 0 ] || test -f "$stage/squashfs-root/usr/share/quiet/web/quiet_md_bg.wasm"
ln -s "$OUTPUT" "$stage/quiet"
QUIET_NO_TELEMETRY=1 "$stage/quiet" version | grep -q '^quiet '
QUIET_NO_TELEMETRY=1 "$OUTPUT" --cli version | grep -q '^quiet '
payload="$stage/squashfs-root/usr/bin/quiet_md"
LD_LIBRARY_PATH="$stage/squashfs-root/usr/lib" ldd "$payload" > "$OUTPUT.libraries.txt"
if grep -q 'not found' "$OUTPUT.libraries.txt"; then cat "$OUTPUT.libraries.txt" >&2; exit 1; fi
objdump -T "$payload" | sed -n 's/.*(GLIBC_\([0-9.]*\)).*/\1/p' | sort -Vu > "$OUTPUT.glibc.txt"
max_glibc=$(tail -1 "$OUTPUT.glibc.txt")
[[ $(printf '%s\n' 2.35 "$max_glibc" | sort -V | tail -1) == 2.35 ]] \
  || { echo "Requires glibc $max_glibc, above the 2.35 baseline" >&2; exit 1; }
(cd "$out" && sha256sum "$(basename "$OUTPUT")" > "$(basename "$OUTPUT").sha256")
printf 'AppImage: %s (glibc %s)\n' "$OUTPUT" "$max_glibc"
