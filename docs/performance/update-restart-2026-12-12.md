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

## Windows

sida-windows (Win11 26200), `tools/perf/update_restart_windows.ps1`: two Inno installers from one devtools build with the test key (0.2.10 installed into a folder of its own, 9.9.9 served from 127.0.0.1), a library of its own per run. Phases: **quit** (click → old process gone), **swap** (→ new process started), **start** (→ first frame), **list** (→ the listing in).

| ms, median of 5 (10,000 notes: 3) | quit | swap | start | list | first frame | listing in |
|---|---|---|---|---|---|---|
| empty library, before | 34 | 2424 | 217 | 0 | 2686 | 2686 |
| empty library, after | 54 | 4 | 224 | 0 | **284** | **284** |
| 10,000 notes, before | 77 | 2406 | 437 | 170 | 2922 | 3092 |
| 10,000 notes, after | 91 | 4 | 445 | 167 | **540** | **708** |

Before is 0.2.10's way: PowerShell waits for the exit, then runs the installer silently (`/UPDATE=1`), which starts the app. Quit varies by ±20 ms between runs.

- **The installer at the restart** (swap): `setup.exe /VERYSILENT` over the installed copy, 2.2–2.6 s: its own start, LZMA, writing 50 MB (1.2 s for `quiet_md.exe`), the registry. Now the new installer runs as soon as the package is verified, `/STAGE=1`: it unpacks into `updates/<version>/files` and registers nothing (`Uninstallable`, `CreateUninstallRegKey`, `ChangesAssociations`, `ChangesEnvironment` and every icon, registry and run entry are off for it; checked: no uninstaller, the uninstaller's entry, PATH, `quietmd://` and the Start menu unchanged). The restart moves its entries in by renaming them (7 here) (the old ones aside into `.update-old-<pid>`, gone at the next launch), starts the new version and writes the uninstaller's entry (name, version, date, size), as the installer would. The uninstaller's own record (`unins000.dat`) lists the same files, so the uninstaller and a later installer over it work as before (checked: update → installer over it → uninstall leaves nothing).
- **Only what the installer would do the same way**: `registration` in the install folder (written by the installer, `#define Registration`) must match the staged one, and the new version may add no file or folder; bump it when the installer's registry entries, shortcuts or PATH handling change, and that update runs the installer. Anything else (a file held open, no permission, another volume) puts back what moved and runs the installer as before: 2.7 s, checked with a staged file held open. `QUIET_MD_UPDATE_SWAP=0` forces it.
- **The helper**: PowerShell takes ~0.2 s to start and the quit now takes 40–90 ms, so a PowerShell helper was still starting when the old copy had gone (swap 0.25–0.3 s). An encoded command line (`-EncodedCommand`) made Defender hold the click itself 0.3–1.2 s. The helper is now the app's own program, `quiet_md.exe --update-swap`, already running and looked over: up in ~10 ms, it settles whether the files can go in while the old copy quits and waits on its process handle. With PowerShell: 563 ms (empty), 766 / 936 ms (10,000 notes).
- **A new program's first run**: the staged `quiet_md.exe` runs once after unpacking (`quiet --version`), as on macOS: Defender's first look at a new program (129 ms vs 22 ms for the same `quiet --version`) is not waited for at the restart. Not visible in this table: both test installers carry the same binary.
- **Every document read again** (list): before 281fce96 a new version read the whole library on its first launch; 10,000 notes took 32 s here (the old copy's first open in these runs). Now 170 ms.
- The first update that swaps is the one from 0.2.11 on (`STAGES_FROM`): 0.2.10's installer knows no `/STAGE`, and copies installed before have no `registration`.

## Linux

The AppImage: the same pipe instead of the 0.2 s poll, and the parse cache. Not measured (no Linux desktop here).

## Running it

```sh
minisign -G -W -p $K/test.pub -s $K/test.key
QUIET_MD_UPDATE_PUBKEY="$(tail -1 $K/test.pub)" cargo build --release --features devtools --bin quiet_md
python3 tools/perf/launch/fixtures.py $F notes-10k
python3 tools/perf/update_restart.py $W 4 --pubkey-dir $K [--library $F/notes-10k] [--bump]
```

`--bump` drops the old copy's parse cache once it has quit, as a build of another version found it before this change. The devtools step `update` checks, waits for the package and restarts; a scripted copy passes its `FDL_*` and `HOME` to the new one and opens it with `open -g` (no focus taken), its output in `FDL_RELAUNCH_LOG`; `FDL_FRAMES` logs `first-frame … exec epoch-ms` and `listed epoch-ms`.

On Windows (from an Interactive scheduled task: it needs the desktop), with both installers built by `ISCC /DAppVersion=…` from that build and `<new>.minisig` signed with the test key under the installer's name:

```powershell
update_restart_windows.ps1 -Old quiet-md-0.2.10-windows-x64-setup.exe -New quiet-md-9.9.9-windows-x64-setup.exe -Out $D -Runs 5 [-Swap 0] [-Library $Lib]
update_restart_windows.ps1 -Old … -New … -Out $D -Chain   # /STAGE=1, update, installer over it, uninstall, a file held open
```

Each copy writes its marks to `FDL_MARKS` as well (one the helper starts has no stderr anyone reads), and the script waits for the old copy's listing (`listed`) before it updates, as the parse cache is written then.
