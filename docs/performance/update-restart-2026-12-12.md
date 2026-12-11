# 重启以更新: from the click to the new version (2026-12-12)

A user compared Quiet's restart after an update (about 10 s) with apps that are back at once. Measured on an M5 Pro with `tools/perf/update_restart.py`: a devtools build with a throwaway update key restarts itself into a staged copy served from 127.0.0.1, its own library, HOME, cloud home and update folder; nothing of the user's is read. Phases on the wall clock: **quit** (click → old process gone), **swap** (→ new bundle in place), **launch** (→ new process exec'd), **start** (→ first frame), **list** (→ the library's listing in, 0 when it came before the first frame).

## Where the time went (macOS)

| ms, median of 4 interleaved runs | quit | swap | launch | start | list | first frame | listing in |
|---|---|---|---|---|---|---|---|
| guides only, before | 16 | 201 | 24 | 877 | 0 | 1094 | 1094 |
| guides only, after | 17 | 22 | 21 | 210 | 0 | **272** | **272** |
| 10,000 notes, before | 20 | 197 | 22 | 989 | 1025 | 1231 | 2261 |
| 10,000 notes, after | 24 | 19 | 21 | 423 | 29 | **492** | **530** |

- **The first run of a new program** (start): macOS looks over a program it has not run before (XProtect, the notarization ticket) before it starts it. 0.65 s for this 50 MB binary freshly unpacked (935 vs 190–310 ms exec → first frame), 0.36–0.4 s for the notarized 0.2.9 run straight from its unzipped bundle; what it found stays with the file when it is moved. Now `stage` runs the unpacked program once (`quiet --version`) in the background as soon as it is verified, so the restart never waits for it. On a slow connection to Apple this look can take far longer; it is paid while nobody waits either way.
- **Every document read again** (list): the parse cache was keyed by the app version, so a new version's first launch read every file: +1 s for 10,000 notes here, 2 s for 15,000, much longer on Windows, where each read is scanned (the cache's own comment, #170). The key is now `PARSED_CACHE` alone; `parsed_cache_digest_follows_parsed_cache` hashes what `list` takes from fixed documents (every block kind, an Obsidian vault, a page with properties) and fails until `PARSED_CACHE` is bumped when that changes.
- **The helper's wait** (swap): it looked every 0.2 s whether the old process was gone. It now reads a pipe whose writing end only the old process holds, so it wakes the moment it exits (macOS and Linux).
- **Quit** was already quick here (no cloud folders). With cloud sync on, quitting waited up to 5 s (`QUIT_WAIT`) for a sync under way, a push of what quitting itself saved included; restarting into a new version no longer waits (`update::restarting`), as it picks the sync up again at once. Not measured: it needs a signed-in sync.
- Launch Services (launch) takes ~20 ms. The bundle is 13 files, one binary; nothing to gain from packing it differently.

The warm-up runs in the copy that stages the update, so it helps from the update after the one that brings it; the parse cache's new key costs one more full read, on the first launch of this version.

## Windows and Linux

- Windows (sida-windows, Win11 26200): the update runs the Inno installer silently after the app has quit. `setup.exe /VERYSILENT` over an installed copy took 2.0–3.1 s (2.0 s warm; 1.2 s of it writing `quiet_md.exe` out of the LZMA archive), the same with or without `/CLOSEAPPLICATIONS`. PowerShell's start (~150 ms) overlaps the quit. The parse cache fix applies here too, where reading every document costs the most. Swapping staged files in place of the installer would save most of the 2 s; not done.
- Linux (AppImage): the same pipe instead of the 0.2 s poll, and the parse cache. Not measured (no Linux desktop here).

## Running it

```sh
minisign -G -W -p $K/test.pub -s $K/test.key
QUIET_MD_UPDATE_PUBKEY="$(tail -1 $K/test.pub)" cargo build --release --features devtools --bin quiet_md
python3 tools/perf/launch/fixtures.py $F notes-10k
python3 tools/perf/update_restart.py $W 4 --pubkey-dir $K [--library $F/notes-10k] [--bump]
```

`--bump` drops the old copy's parse cache once it has quit, as a build of another version found it before this change. The devtools step `update` checks, waits for the package and restarts; a scripted copy passes its `FDL_*` and `HOME` to the new one and opens it with `open -g` (no focus taken), its output in `FDL_RELAUNCH_LOG`; `FDL_FRAMES` logs `first-frame … exec epoch-ms` and `listed epoch-ms`.
