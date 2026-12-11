#!/bin/bash
# Build, sign, notarize and package this checkout as a .dmg (the download) and a .zip (the in-app
# updater's package, latest/update-*.json); never launches the app.
# MACOS_TARGET=x86_64-apple-darwin cross-compiles Intel on Apple Silicon.
# SIGNING_IDENTITY=- creates an ad-hoc signed, unnotarized CI package only.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${SIGNING_IDENTITY:?Set SIGNING_IDENTITY to your Developer ID Application identity}"
if [ "$SIGNING_IDENTITY" != - ]; then
  [ -n "${NOTARY_PROFILE:-}" ] || [ -n "${NOTARY_KEY_ID:-}" ] || { echo "Set NOTARY_PROFILE to a notarytool keychain profile, or NOTARY_KEY_ID and NOTARY_ISSUER to notarize with an App Store Connect API key" >&2; exit 1; }
fi
# Notarize with a keychain profile, or with an App Store Connect API key (NOTARY_KEY_ID, NOTARY_ISSUER; the .p8 is
# base64 in the keychain item NOTARY_KEYCHAIN_ITEM, default quiet-asc-api-key), written to a private temporary
# folder for the one submit and removed straight after (12-11: a notarytool profile stopped staying in the keychain).
notarize() {
  if [ -n "${NOTARY_PROFILE:-}" ]; then xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json; return; fi
  local d rc=0; d=$(mktemp -d); chmod 700 "$d"
  (umask 077; security find-generic-password -s "${NOTARY_KEYCHAIN_ITEM:-quiet-asc-api-key}" -w | base64 -d > "$d/AuthKey_$NOTARY_KEY_ID.p8")
  xcrun notarytool submit "$1" --key "$d/AuthKey_$NOTARY_KEY_ID.p8" --key-id "$NOTARY_KEY_ID" --issuer "${NOTARY_ISSUER:?Set NOTARY_ISSUER}" --wait --output-format json || rc=$?
  rm -rf "$d"; return $rc
}
export MACOSX_DEPLOYMENT_TARGET=13.0
# Google sign-in's desktop client secret is built in (crates/core/src/remote/cloud/signin.rs); a release without it
# can't sign in (0.2.2). Taken from the maintainer's keychain when not given; CI's ad-hoc packages may go without.
if [ -z "${QUIET_GOOGLE_DESKTOP_SECRET:-}" ]; then
  QUIET_GOOGLE_DESKTOP_SECRET=$(security find-generic-password -s quiet-google-desktop-secret -w 2>/dev/null || true)
fi
if [ -n "$QUIET_GOOGLE_DESKTOP_SECRET" ]; then export QUIET_GOOGLE_DESKTOP_SECRET
elif [ "$SIGNING_IDENTITY" != - ]; then echo "QUIET_GOOGLE_DESKTOP_SECRET is not set and not in the keychain (quiet-google-desktop-secret)" >&2; exit 1
fi
target=${MACOS_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
  aarch64-apple-darwin) arch=arm64 ;;
  x86_64-apple-darwin) arch=x86_64 ;;
  *) echo "Unsupported macOS target: $target" >&2; exit 1 ;;
esac
# The dist profile (Cargo.toml): LTO, no symbols, line tables in a dSYM.
binary="${CARGO_TARGET_DIR:-target}/dist/quiet_md"
if [ -n "${MACOS_TARGET:-}" ]; then
  cargo build --profile dist --locked --target "$target" -p quiet_md
  binary="${CARGO_TARGET_DIR:-target}/$target/dist/quiet_md"
else
  cargo build --profile dist --locked -p quiet_md
fi
lipo "$binary" -verify_arch "$arch"
if [ -n "${QUIET_GOOGLE_DESKTOP_SECRET:-}" ]; then
  # Every 8-byte piece, not the whole string: x86_64 may build it from 8-byte immediates (0.2.3's Intel build did).
  s=$QUIET_GOOGLE_DESKTOP_SECRET; while [ -n "$s" ]; do /usr/bin/grep -qaF -- "${s:0:8}" "$binary" || { echo "$binary was built without the Google sign-in secret (stale build cache?)" >&2; exit 1; }; s=${s:8}; done
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=$(mktemp -d "$PWD/dist-release.XXXXXX")
app="$out/Quiet.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/"
# The `quiet` command line is the app's own binary started by that name (src/main.rs `cli_args`):
# a relative link, so it survives the bundle being moved, and links made to it (设置 › Agent's
# ~/.local/bin/quiet, Homebrew's) keep working.
ln -s quiet_md "$app/Contents/MacOS/quiet"
"$app/Contents/MacOS/quiet" --version | grep -q '^quiet ' || { echo "Contents/MacOS/quiet does not run as the command line" >&2; exit 1; }
# Kept beside the package, not in it: resolves the addresses a panic logs
# (`atos -o <dSYM> -l <base> <addresses>`) and crash reports, matched by UUID.
ditto -c -k --norsrc --noextattr --noqtn --keepParent "$binary.dSYM/" "$out/dSYM-quiet-md-$version-macos-$arch.zip"
cp LICENSE THIRD_PARTY.md "$app/Contents/Resources/"
# The web build in Resources/web, for Quiet in an agent's side panel (`quiet mcp --app`, integrations/codex/PANEL.md):
# installed, it opens at once (31 MB, ~9 MB more in the DMG, ~14 in the update zip; 0.2.11 on). WEB_PANEL=0 leaves it
# out: `quiet` then fetches the signed build `scripts/publish-downloads.sh --web` puts on download.quiet.md.
# QUIET_WEB_BUILD: a build made already (CI's web-panel job), copied in place of building one.
if [ "${WEB_PANEL:-1}" != 0 ]; then
  rm -rf "$out/web"
  if [ -n "${QUIET_WEB_BUILD:-}" ]; then cp -R "$QUIET_WEB_BUILD" "$out/web"; else web/build.sh "$out/web"; fi
  rm -rf "$out/web/libraries" "$out/web/index.html"
  mv "$out/web" "$app/Contents/Resources/web"
fi
icons="$out/AppIcon.iconset"
mkdir -p "$icons"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" assets/branding/app-icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" assets/branding/app-icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Quiet</string>
<key>CFBundleDisplayName</key><string>Quiet</string>
<key>CFBundleIdentifier</key><string>com.s1dashu.quietmd</string>
<key>CFBundleExecutable</key><string>quiet_md</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSDocumentsFolderUsageDescription</key><string>Quiet 将笔记保存在文稿中的 Quiet Notes 文件夹。</string>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>Markdown</string>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>net.daringfireball.markdown</string></array>
    <key>CFBundleTypeExtensions</key><array><string>md</string><string>markdown</string><string>mdown</string></array>
  </dict><dict>
    <key>CFBundleTypeName</key><string>Folder</string>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>public.folder</string></array>
  </dict></array>
<key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>com.s1dashu.quietmd.open</string>
    <key>CFBundleURLSchemes</key><array><string>quietmd</string></array>
  </dict></array>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
if [ "$SIGNING_IDENTITY" = - ]; then
  codesign --force --sign - "$app"
else
  codesign --force --options runtime --timestamp --sign "$SIGNING_IDENTITY" "$app"
fi
codesign --verify --deep --strict --verbose=2 "$app"
suffix=
if [ "$SIGNING_IDENTITY" = - ]; then
  suffix=-unsigned
  echo "CI package only: ad-hoc signed, without notarization; do not publish."
else
  ditto -c -k --norsrc --noextattr --noqtn --keepParent "$app" "$out/notarization.zip"
  notarize "$out/notarization.zip" > "$out/notarization.json"
  python3 - "$out/notarization.json" <<'PYTHON'
import json, sys
result = json.load(open(sys.argv[1]))
if result.get("status") != "Accepted":
    raise SystemExit("Notarization was not accepted; see " + sys.argv[1])
print("Notarization accepted:", result["id"])
PYTHON
  xcrun stapler staple "$app"
  xcrun stapler validate "$app"
  spctl --assess --type execute --verbose=2 "$app"
fi
archive="$out/quiet-md-$version-macos-$arch$suffix.zip"
# No extended attributes: ditto stores them as `._*` entries, which unzip and
# other tools unpack as real files inside the bundle, breaking its signature
# ("damaged and can't be opened", #407). The bundle goes in as quiet.md.app, its name
# before 0.2.1: the updater of 0.2.0 and earlier looks for it (the signature does not
# cover the folder's name); later updaters take either and install Quiet.app.
legacy="$out/zip-root/quiet.md.app"
mkdir "$out/zip-root"
ditto --norsrc --noextattr --noqtn "$app" "$legacy"
ditto -c -k --norsrc --noextattr --noqtn --keepParent "$legacy" "$archive"
rm -rf "$out/zip-root"
if unzip -l "$archive" | grep '/\._' >/dev/null; then echo "AppleDouble entries in $archive" >&2; exit 1; fi
(cd "$out" && shasum -a 256 "$(basename "$archive")" > "$(basename "$archive").sha256")
# The download people install from: the same stapled .app beside an /Applications link to drag it onto,
# in a laid-out window (make-dmg.sh), about a fifth smaller than the zip.
# The zip above stays the in-app updater's package (latest/update-*.json); both hold the same bundle.
dmg="$out/quiet-md-$version-macos-$arch$suffix.dmg"
SIGNING_IDENTITY="$SIGNING_IDENTITY" scripts/make-dmg.sh "$app" "$dmg"
if [ "$SIGNING_IDENTITY" = - ]; then
  codesign --force --sign - "$dmg"
else
  codesign --force --timestamp --sign "$SIGNING_IDENTITY" "$dmg"
  notarize "$dmg" > "$out/notarization-dmg.json"
  python3 - "$out/notarization-dmg.json" <<'PYTHON'
import json, sys
result = json.load(open(sys.argv[1]))
if result.get("status") != "Accepted":
    raise SystemExit("DMG notarization was not accepted; see " + sys.argv[1])
print("DMG notarization accepted:", result["id"])
PYTHON
  xcrun stapler staple "$dmg"
  xcrun stapler validate "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
fi
codesign --verify --strict --verbose=2 "$dmg"
hdiutil verify -quiet "$dmg"
# Mounted read-only, the copy inside must still pass the strict signature check.
mount=$(mktemp -d)
hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$mount" "$dmg"
check=0
codesign --verify --deep --strict "$mount/Quiet.app" && [ -L "$mount/Applications" ] || check=1
hdiutil detach -quiet "$mount"; rmdir "$mount"
[ $check = 0 ] || { echo "$dmg: the app inside does not verify" >&2; exit 1; }
(cd "$out" && shasum -a 256 "$(basename "$dmg")" > "$(basename "$dmg").sha256")
printf 'Release artifacts: %s (download), %s (in-app update)\nDebug symbols (keep, do not publish): %s\n' "$dmg" "$archive" "$out/dSYM-quiet-md-$version-macos-$arch.zip"
