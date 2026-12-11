#!/usr/bin/env bash
# A .deb for Debian and Ubuntu (#651), from the dist build package-linux.sh and package-appimage.sh
# made: the same two programs, desktop entry and icon as the tarball. It doesn't update itself
# (update.rs updates only the AppImage); a newer .deb installs over it. Build on Ubuntu 22.04.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] || { echo 'Build on Linux x86_64.' >&2; exit 1; }
if command -v magick >/dev/null 2>&1; then resize=magick; else resize=convert; fi
bin="${CARGO_TARGET_DIR:-target}/dist"
[ -x "$bin/quiet_md" ] && [ -x "$bin/quiet" ] || cargo build --profile dist --locked
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
out="$PWD/dist/linux"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
root="$stage/quiet-md"
install -Dm755 "$bin/quiet_md" "$root/usr/bin/quiet_md"
install -Dm755 "$bin/quiet" "$root/usr/bin/quiet"
strip --strip-unneeded "$root/usr/bin/quiet_md" "$root/usr/bin/quiet"
install -Dm644 packaging/linux/com.s1dashu.quietmd.desktop "$root/usr/share/applications/com.s1dashu.quietmd.desktop"
for s in 48 64 128 256 512; do
  mkdir -p "$root/usr/share/icons/hicolor/${s}x$s/apps"
  "$resize" assets/branding/app-icon.png -resize "${s}x$s" "$root/usr/share/icons/hicolor/${s}x$s/apps/com.s1dashu.quietmd.png"
done
install -Dm644 LICENSE "$root/usr/share/doc/quiet-md/copyright"
# The web build for Quiet in an agent's side panel (QUIET_WEB_BUILD, as CI makes it), where `quiet mcp --app` looks.
if [ -n "${QUIET_WEB_BUILD:-}" ]; then
  mkdir -p "$root/usr/share/quiet" && cp -R "$QUIET_WEB_BUILD" "$root/usr/share/quiet/web"
  rm -rf "$root/usr/share/quiet/web/libraries" "$root/usr/share/quiet/web/index.html"
fi
install -Dm644 THIRD_PARTY.md "$root/usr/share/doc/quiet-md/THIRD_PARTY.md"
# The libraries the programs link, as packages (dpkg-shlibdeps wants a debian/control beside them),
# and those GPUI opens itself: Vulkan, xkbcommon for X11, Wayland's client and cursor.
mkdir -p "$stage/debian" "$root/DEBIAN"
printf 'Source: quiet-md\n\nPackage: quiet-md\nArchitecture: amd64\n' > "$stage/debian/control"
linked=$(cd "$stage" && dpkg-shlibdeps --ignore-missing-info -O quiet-md/usr/bin/quiet_md quiet-md/usr/bin/quiet | sed -n 's/^shlibs:Depends=//p')
[ -n "$linked" ] || { echo 'dpkg-shlibdeps found no dependencies' >&2; exit 1; }
size=$(du -sk "$root/usr" | cut -f1)
cat > "$root/DEBIAN/control" <<CONTROL
Package: quiet-md
Version: $version
Architecture: amd64
Maintainer: s1dashu <s1dashu@users.noreply.github.com>
Installed-Size: $size
Depends: $linked, libvulkan1, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libx11-data
Recommends: fonts-noto-cjk
Section: editors
Priority: optional
Homepage: https://quiet.md
Description: Quiet: local notes
 A quiet editor for notes kept as files in folders on your computer,
 with Markdown, boards and data tables. Includes the quiet command line tool.
CONTROL
deb="$out/quiet-md_${version}_amd64.deb"
dpkg-deb --root-owner-group --build -Zxz "$root" "$deb" >/dev/null
# Install it as a user would and run what it put on the PATH.
sudo apt-get install -y "$deb" >/dev/null
QUIET_NO_TELEMETRY=1 quiet version | grep -q '^quiet '
test -x /usr/bin/quiet_md
sudo apt-get remove -y quiet-md >/dev/null
(cd "$out" && sha256sum "$(basename "$deb")" > "$(basename "$deb").sha256")
printf 'deb: %s\nDepends: %s\n' "$deb" "$linked"
