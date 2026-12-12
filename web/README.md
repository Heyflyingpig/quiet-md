# Quiet for the web

The website's [example notebooks](../site/public/notebooks/) run Quiet itself, compiled for wasm32. The web and desktop apps share their source. GPUI's single-threaded web backend in `vendor/zed/crates/gpui_web` builds on the stable toolchain.

## Platform differences

- **Files.** The web library lives in memory (`fdl_core::vfs`). Desktop delegates to `std::fs`. The browser unpacks a library bundle on startup. Edits persist within the tab until refresh. Query paths through `PathExt` (e.g. `p.fs_exists()`), since native `Path` methods query the real filesystem. Use `fs_is_absolute()` because `Path::is_absolute()` always returns false on wasm32-unknown-unknown. Pictures are fetched on first display, so until then they don't exist: check `vfs::lazy(p)` beside `p.fs_is_file()` where a missing file would be dropped.
- **Time and processes.** Use `web_time::{Instant, SystemTime}`, which maps to std on desktop. In a browser, `std::time::Instant::now()` panics, and the clock starts at 0 when the page loads, so `Instant::now() - d` panics during the first `d`: keep "long ago" as `None` or use `checked_sub`. Similarly, use `vfs::temp_dir()` and `vfs::process_id()` in place of `std::env::temp_dir()` and `std::process::id()`. Clippy denies those std calls in the wasm32 build (`clippy.toml`), and both `scripts/check.sh` (when the target is installed) and CI on every push to main lint that build, so a std time where core's `vfs` hands out `web_time` fails there too.
- **Fonts.** The browser cannot enumerate system fonts, and asking for a family it doesn't have panics (so the Chinese punctuation face, `ui::CJK_PUNCT_FONT`, is off). The page downloads Inter and JetBrains Mono (OFL) from `fonts/` and uses browser fallback for Chinese (`CanvasFontFallback::EmojiAndCjk`). Vendor patch 0029 maps `.SystemUIFont` to Inter.
- **Images.** The bundle excludes `.assets/`. Images sit alongside it and download on first display via `vfs::add_lazy`, with a loading indicator while pending.
- **Shortcuts.** Mac browsers use macOS bindings (⌘), and other platforms use PC bindings (`shortcuts::mac()`).
- **Startup.** The web app opens on Home (desktop reopens the last document), so visitors see the whole notebook first.
- **Boards.** Pictures decode on the main thread once downloaded, with no worker threads. The board fonts leave out the 14 MB Xiaolai (`build.rs`); Chinese uses the browser's font.
- Global hotkeys, automatic updates, printing, system notifications, Quick Look and Show in Finder are desktop-only. The web entry point is `src/web.rs`.

## Build

Install the target with `rustup target add wasm32-unknown-unknown`, the wasm-bindgen-cli version matching Cargo.lock with `cargo install wasm-bindgen-cli --version <version> --root ~/.local/wasm-bindgen-<version>`, and Binaryen for `wasm-opt`.

```sh
web/build.sh site/public/demo          # Production: web profile and wasm-opt -Oz (a few minutes)
FAST=1 web/build.sh <directory>        # Debugging: release profile, skip wasm-opt
```

The generated `site/public/demo/` directory stays outside version control and deploys with the site (`cd site && npx wrangler@4 deploy`). Compressed transfers are about 7 MB of Wasm (Brotli) and 2 MB of fonts. Startup waits only for the five fonts the first screen needs (Inter's upright weights and monospace, preloaded in `web/index.html` alongside the Wasm and the bundle); italics, and `assets-late.bin` (board and math fonts, cover pictures, the guides: build.rs `LATE`) load once the window is up. The site's home page prefetches the Wasm when idle. KaTeX and Mermaid are modules of their own (`crates/web-parts`, `quiet_katex*` and `quiet_mermaid*`, about 0.23 MB and 0.75 MB Brotli), fetched by `src/web_parts.rs` the first time a page shows an equation or a diagram (or the board's Mermaid dialog opens); until then an equation shows its source faintly and a diagram its placeholder. Each page that loads the client defines `window.quietPart(name)` for it (`web/index.html`, `web/boot.js`, the agent panel's `panel.html`). The interface's other languages (`src/l10n/`) are files of their own too, `l10n-<code>.bin` (build.rs writes them, about 50 KB Brotli each): the one in use is fetched with the fonts before the window opens, another when Settings switches to it, which then changes once, straight to it. The changelog's notes and boards' own icons come in `assets-late.bin`.

## Web client (app.quiet.md)

The same build opens the account's cloud folders when its page sets `QUIET_CLOUD` (`web/cloud.html` and `boot.js`; design in docs/design/cloud-sync.md §12). The editor is unchanged. `src/cloud/web.rs` stands in for the desktop's sync runtime and starts `sync-worker.js`, a module worker that runs the `quiet_web_sync` crate (`crates/web-sync`, built as `quiet_sync.js`). The worker keeps each folder's copy in the origin private file system, syncs over synchronous XHR to the page's own `/v1` with the session cookie, and listens on a WebSocket per folder. Folders open at `/Cloud/<name>`, listed in `folders.json`, and the page and worker mirror each other's file changes through the vfs journal.

```sh
web/build-cloud.sh                      # into cloud/web/public/ (gitignored), then deploy the web Worker
FAST=1 web/build-cloud.sh <directory>   # debugging (brotli level 5, no wasm-opt)
```

How it opens fast (`web/hash-cloud.py` lays the files out):

- Every file but the page goes in `a/` under a name by its content (`boot.<hash>.js`). The edge serves those itself, kept a year (`public/_headers`; `run_worker_first` in cloud/web/wrangler.jsonc leaves `/a/*` and `/sw.js` out). Only the page, from the Worker for a signed-in browser, is asked for again (`no-store`).
- The wasm files and `assets-late.bin` are kept only as brotli at level 11, in `z/` (`<name>.br`), smaller than the edge's own compression; the Worker sends them as they are (`compressed()` in cloud/web/src/index.ts). They aren't in `a/` because the edge answers every `a/` address itself, a missing one with 404.
- `boot.js` knows every address (`window.QUIET_ASSETS`, written in by the build). It starts the sync worker at once (it reads OPFS and asks who is signed in while the editor downloads; `src/cloud/web.rs` takes it over and hears what it said meanwhile), draws the window as it will be (the sidebar as pictured at the last visit, `localStorage["quiet.snap"]`, else laid out like src/sidebar.rs with the last visit's folders from `localStorage["quiet.shell"]`; a bar with the wasm's real progress), and compiles the wasm as it streams in. `src/web.rs` removes that picture once it draws: the sidebar at once, the note's grey lines with a short fade.
- `sw.js` keeps the page and the build's files: a later visit opens from it at once, also offline. The page is asked for behind it, and a new build's files are fetched in the background and used from the next visit on.

Locally: `npm run dev` and `npm run dev:web` in `cloud/` (api on 8787, web on 8788, which is the api's `PUBLIC_WEB` in dev). Sign in with `POST /auth/test` (`id_token=dev:<email>`, `next=/`), then open `http://localhost:8788/`.

## Example libraries

Persona materials live in the private `marketing/mock-users/<name>/` directory. For each library:

1. Build the folder as a user has it with the persona's `build_library.sh`: her vault (Markdown, pictures in `.attachments/` by relative links) is a folder opened in place, and `extras.py` adds the boards. `WEB=1 QMD_REPO=<this checkout>` readies it for the web: no data tables (the web build has no SQLite), pictures as 1400 px JPEGs (the boards' 1200 px) with their links rewritten, and preferences in English without the update check or the quick-note hotkey.
2. Set the top-level order with `web/curate.py <library> "<top-level-name>" …` before anything opens it: Home and the sidebar list folders newest first, and the script dates the folders in that order. Han Meimei's leads with `Index Blue "Signals & Clocks" "Old Medicine" "Manuscripts & Murals" "Maps & Cities" Seeing "Natural History" Journal`, as in the README's picture.
3. Open it once with a devtools build (`tools/harness/run.py` with `FDL_LIB_NAME="Quiet Notes"`, the web build's folder name), which writes `.quiet/` (the order kept in `.quiet/meta`, the hotkey off in `shortcuts.json`). Bundle that copy, without `.quiet/local/` and the window size in `.quiet/settings.json`.
4. Run `web/bundle.py <library> site/public/demo/libraries/<name>.qmdb`. It copies the pictures (`.assets/` and every other picture) to `libraries/<name>/` and lists them for fetching on first display. Bundles are zlib-compressed (they start with `QMZ1`) because static hosting does not compress `.qmdb`.

Open a library at `/demo/?lib=<name>`. To add a persona, generate the bundle, add an `index.html` modeled on an existing notebook and a 1280×800 devtools screenshot named `home.webp` in `site/public/notebooks/<name>/`, and add the entry to `notebooks/data.js`. The home page currently shows only Han Meimei (one `article.showcase` in `main.live`).

## Website

- `site/public/index.html` opens with the title, introduction and downloads. Next comes "Browse someone's notebook": a heading, one line of introduction, and Han Meimei's window right under it (the site shows this one example). Each persona's own page `site/public/notebooks/<name>/index.html` uses the same layout for one notebook.
- Window styling follows measurements from a macOS 26 screenshot: continuous corners with a 23 pt curve (visually about a 16 pt radius), 14 pt traffic lights spaced 23 pt apart, with the first center at (26.75, 23.75). The webpage draws the controls. The web app reserves 92 pt as on macOS (`theme::TRAFFIC_LIGHTS_W`).
- On desktop, a window loads the app at `/demo/?lib=<name>` when it enters the viewport; nothing loads with the page itself. Only one instance runs at a time. Starting another releases the offscreen one, which restarts on return. A transparent overlay lets the wheel scroll the page; pointer moves over it are relayed to the app's canvas, so hover and its animations (a folder card opening, a sidebar row's highlight) work before any click, without taking focus. A press removes the overlay and is handed to the app, whichever button it is (holding the wheel to pan a board works too). Moving the pointer out of the window restores it. Mobile shows `home.webp`.
- `site/public/window-resize.js` supplies resize behavior and styles. White outer handles resize the centered window horizontally on either side and vertically at the bottom. Double-click a handle to reset. Minimum size is 560×420. On first appearance the window briefly narrows and springs back, with a hint below. Resizing once sets `demo-resized` in localStorage to suppress the hint. These controls are desktop-only.
- The top GitHub button initially displays 1.9k stars, then fetches the live count from GitHub and caches it in the browser for one hour.
- The footer has another group of download buttons (`section.cta`).
- Persona descriptions in five languages live in `site/public/notebooks/data.js`.
