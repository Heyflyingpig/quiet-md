# Updates and forced updates

`src/update.rs` keeps an installed copy current; fonts fetched on demand are in [Downloadable fonts](FONTS.md). Everything it trusts is signed with the release minisign key (`packaging/update-key.pub`; the secret key stays with the maintainer).

## Ordinary updates

`scripts/publish-downloads.sh <packages…>` uploads each package to `v<version>/`, signs it (trusted comment: the package's file name) and writes `latest/update-<platform>.json` last. The app reads that manifest 10 seconds after launch and then every hour while one of its windows is in front and every 6 hours while Quiet is in the background, as long as Settings › About › Automatic updates is on; also when a window comes forward more than an hour after the last check, and after the computer wakes from sleep. The manifest is unsigned, so it can name only a package on download.quiet.md over HTTPS whose signature carries that package's own name, version included. Only newer versions are offered.

From 0.2.2 on, a newer version downloads in the background as soon as the check finds it, with no progress bar or dialog; Settings › About says it is downloading in the background and that Quiet will ask for a restart. Only once the package has passed every check (size, minisign signature under its own file name, and on macOS the code signature team) does the update button, a small green circle with a white arrow, appear in the window header: beside the sidebar's buttons, or next to the Show sidebar button while the sidebar is hidden (on a document's or a folder page's header alike). A toast says so too, once per version, in the window in front: "Quiet x.y.z is ready. Restart to update", with Restart now and Later; it stays until one is clicked. A required update's banner, which already asks, gets no toast. One click saves open documents through the usual quit path and restarts into the new version (macOS: the bundle swap, Quiet.app replacing quiet.md.app; Windows: the files the new installer unpacked ahead of time with `/STAGE=1` (nothing registered) move into the install folder and the uninstaller's entry takes the new version, or, when they cannot (a file held open, no permission, an install that registers something else: `registration` in the install folder, bumped in packaging/windows/quiet-md.iss whenever its registry entries, shortcuts or PATH handling change), the installer runs silently with `/UPDATE=1` as before; Linux: the AppImage replaces itself). If starting the install fails, a toast gives the reason and a link to download the new version from the website.

- Packages are staged per version in the update cache (`updates/<version>/`: the package, its manifest, and the unpacked app: macOS's bundle, Windows' `files/`, which the installer unpacks right after verification, and whose program runs once then so the system's look at a new program is not waited for at the restart). A later launch verifies a staged package again and shows the pill straight away, offline too, without downloading it twice. Each launch removes versions it no longer needs and what copies that are no longer running left behind.
- A failed check or download stays silent and is retried after 10 minutes, then 30 minutes, then hourly. A package that fails verification is deleted.
- The automatic check skips metered connections (Low Data Mode or an expensive network on macOS, a metered profile on Windows, NetworkManager's Metered on Linux) and offline ones, without counting a failure.
- With automatic updates off, Settings › About › Check Now does the same once: it downloads quietly (the About row shows the progress) and then shows the pill.

## Changelog and rolling back

Settings › Changelog (更新日志, beside About) lists every version up to the running one, newest first: the version, its date, a muted *Current* badge, then its notes. The current version stands open; the others fold to one line and open on a click. The notes are compiled in from `assets/releases/<version>.md`, so the page reads offline: the front matter gives `version`, `date` and `format` (the library layout, `store::FORMAT`, that version writes), then a `## 中文` and an `## English` half; a Chinese interface reads the first, every other language the second. A release writes its file with `scripts/release-notes.py <version>` from `dist/notes-<version>.md`, on the release branch before the packages are built, and the file goes to main with the README changes. The card at the foot of the sidebar after an update reads the same file: its first six points, in the order written (most felt first: new features and the fixes most asked for), each its bold lead and one line, cut with an ellipsis rather than wrapped, and *See the full changelog* opens the page. The line is written under the point as `<!-- card: … -->` (hidden on the page and on GitHub), one in each half, short enough to fit with its heading in the sidebar's default width (about 20 characters in Chinese, 38 letters in English); notes from before it have none, and the card takes the first clause of the point (or of its first sub-point) instead. A catch-all point (其他 / Also) stays off the card. A test fails while the running version has no notes, its notes give another layout than `store::FORMAT`, or one of its points has no card line; `release-notes.py` refuses notes without them.

Above the list, *Roll back* offers the two releases before the running one, and only those. Rolling back:

- is off, with the reason under the version, when that version's layout is older than the library's (`.quiet/format.json`, the newest among the top-level folders): it would misread the library (an empty library, pins lost) or write over it. A version whose layout isn't known isn't offered either;
- asks first, saying which version it goes to, that documents, folders and settings stay (features added since won't be there; what was made with them stays), and that automatic updates go off;
- downloads `download.quiet.md/v<version>/<package>` (the size from a HEAD request, the signature from `<package>.minisig`) and checks it as an update is: the size, the minisign signature under the package's own name, on macOS the team;
- turns automatic updates off, so the older copy (which reads the same switch) doesn't update straight back, and deletes packages staged for later versions, so it doesn't offer one at launch; About turns updates on again;
- then installs as an update does: macOS swaps the bundle, Windows runs that version's installer silently (Inno Setup installs an older version over a newer one), Linux replaces the AppImage, and Quiet restarts. A failure says why on the page and leaves updates as they were.

A copy that can't replace itself (a development build, a distribution's package, the web, iOS) shows *Download this version*, opening the release's page, instead. The release folders must keep their packages and `.minisig` files for as long as their version can be rolled back to.

## Fonts

Xiaolai, the board's CJK handwriting font, and the downloadable document fonts are fetched from `fonts/` on download.quiet.md when first needed. See [Downloadable fonts](FONTS.md). Publishing packages uploads them first.

## Forced updates

If a released version has a serious problem, publish a fixed version as usual, then publish a policy that makes older copies update.

```sh
DRY_RUN=1 MIN_VERSION=0.1.15 MESSAGE_ZH='0.1.14 可能丢失刚输入的内容，请立即更新。' MESSAGE_EN='0.1.14 can lose text you just typed. Please update now.' scripts/publish-downloads.sh --policy
MIN_VERSION=0.1.15 MESSAGE_ZH='…' MESSAGE_EN='…' scripts/publish-downloads.sh --policy
```

- `MIN_VERSION`: copies older than this must update. `PLATFORM_MIN='windows-x64=0.1.16 macos-arm64=0.1.15'` sets the version for individual platforms (`macos-arm64`, `macos-x86_64`, `windows-x64`, `linux-x86_64`), overriding `MIN_VERSION` for those platforms. The messages are optional. Chinese interfaces (simplified and traditional) show `MESSAGE_ZH`, the others `MESSAGE_EN`, and each falls back to the other.
- The script refuses a policy that asks for more than a platform's `latest/update-<platform>.json` offers. Publish the packages first.
- Running it with neither variable set publishes an empty policy, which clears the forced update. Copies that already downloaded a package keep it as an ordinary update.
- Only copies that include this feature (the release after 0.1.13 and later) read the policy. Older copies never fetch the file.

### Format

`latest/policy.json`:

```json
{
  "policy": "{\"issued\":\"…\",\"message_en\":\"…\",\"message_zh\":\"…\",\"min_version\":\"0.1.15\",\"platforms\":{}}",
  "signature": "untrusted comment: …\n…\ntrusted comment: quiet-md-policy sha256:<hex SHA-256 of the policy string>\n…\n"
}
```

`policy` is the exact UTF-8 text that was signed. The trusted comment names that text by hash, and minisign's global signature covers the comment. So a policy signature fits no other text, a policy cannot pass as a package (whose trusted comment must be the package name), and a package signature cannot pass as a policy. The client ignores unknown fields in the policy, so later versions can add fields.

### What the app does

- It reads the policy 3 seconds after launch and then hourly, whether or not automatic updates are on. Copies that cannot update themselves (development builds, Linux distribution packages, a Windows copy without its installer) skip the policy entirely.
- The policy applies only when it verifies against the built-in key and requires a version newer than the running one. A policy that fails verification, is malformed, or asks for a version the manifest does not offer yet forces nothing. The last case is logged (`update policy: requires … but the newest package is …`).
- When it applies, the newest package downloads at once with the usual checks: size, minisign signature under its own file name, and on macOS the code signature team. Once it is verified, every window shows a dialog that cannot be dismissed, with the policy's message and one button: Restart and Update. Keys do not reach the window behind it (Return presses the button). The restart saves open documents through the usual quit path first.
- Until the package is there (offline, a failed download), a banner at the foot of the window says an update is required and the documents stay editable. Retry tries again now, and the app retries by itself every 10 minutes. The last verified policy is cached next to the download folder (`policy.json` in the update cache), so a copy launched offline still shows the banner.
- If the restart fails (no permission to replace the app, for example), the dialog gives way to the banner with the reason. Retry tries the restart again.
- Updates only move forward: the required version must be newer than the running one, and the package must be the manifest's newest version. A library opened by a newer version may not open in an older one, so a policy never asks for a downgrade.

### Testing

The client accepts only the key it was built with, so build a copy with a throwaway key:

```sh
minisign -G -W -p /tmp/t/test.pub -s /tmp/t/test.key
QUIET_MD_UPDATE_PUBKEY="$(tail -1 /tmp/t/test.pub)" cargo build --release --features devtools
```

Serve a folder on `127.0.0.1` containing `latest/update-<platform>.json`, `latest/policy.json` and the package it names, each signed with the test key. On macOS the package is a zip of an ad-hoc signed `quiet.md.app`. Run the app with `QUIET_MD_UPDATE_URL=http://127.0.0.1:<port>/latest`, a temporary `QUIET_MD_HOME` and a temporary `HOME`, so downloads and the cached policy stay out of your own cache folder. To produce `policy.json`, run a copy of `publish-downloads.sh` with `host`, `pub`, `MINISIGN_KEY` and `WRANGLER` pointed at the test server, the test key and a stand-in that copies files instead of uploading them. Rebuild without `QUIET_MD_UPDATE_PUBKEY` afterwards. To watch the check's timing, add `QUIET_MD_UPDATE_EVERY=60`: the hour becomes 60 s, the background's 6 h 6 minutes, a look every 5 s, and each look logs whether a window of Quiet's is in front (on Windows, whether the system's foreground window is Quiet's); a rollback against the test server needs `v<version>/` beside `latest/` with the package and its `.minisig`. `tools/perf/update_restart.py` (macOS) and `tools/perf/update_restart_windows.ps1` (Windows; `-Chain` also checks that `/STAGE=1` registers nothing, an installer over the update, the uninstaller and the fallback when a staged file is held open; `QUIET_MD_UPDATE_SWAP=0` makes a copy run the installer instead, as before) do all of this and time 重启以更新 from the click to the new version's first frame, phase by phase (docs/performance/update-restart-2026-12-12.md). The unit tests in `update.rs` cover verification, version comparison and the misconfiguration case (`cargo test --release --bin quiet_md update::tests`).
