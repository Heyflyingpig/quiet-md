//! Embed the files under assets/ that the app reads into the binary (see
//! src/assets.rs); SKIP lists the rest. The guides are core's (crates/core/build.rs).

use std::fmt::Write;
use std::path::Path;

// The interface's other languages (src/l10n/): compiled in everywhere but the web, where each is a
// file of its own beside the page, fetched for the language in use (src/l10n.rs `load`).
#[allow(dead_code)]
#[path = "src/l10n/zh_tw.rs"]
mod zh_tw;
#[allow(dead_code)]
#[path = "src/l10n/ja.rs"]
mod ja;
#[allow(dead_code)]
#[path = "src/l10n/ko.rs"]
mod ko;
#[allow(dead_code)]
#[path = "src/l10n/fr.rs"]
mod fr;
#[allow(dead_code)]
#[path = "src/l10n/es.rs"]
mod es;
#[allow(dead_code)]
#[path = "src/l10n/ar.rs"]
mod ar;
#[allow(dead_code)]
#[path = "src/l10n/tr.rs"]
mod tr;
#[allow(dead_code)]
#[path = "src/l10n/vi.rs"]
mod vi;

fn main() {
    // `cfg(mobile)`: a phone or tablet build (iOS, Android), for what both have in common.
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    if matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("ios" | "android")) { println!("cargo::rustc-cfg=mobile"); }
    // Noto Color Emoji is for Linux only: macOS and Windows have color emoji fonts GPUI draws.
    let linux = matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("linux" | "freebsd"));
    // Xiaolai (14 MB) is fetched the first time a board needs it (src/font_downloads.rs);
    // `embed-xiaolai` (with `devtools`) keeps it in for tests and screenshots. The
    // site's live demo never has it: boards there draw CJK with the fallbacks.
    let web = std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f.split(',').any(|f| f == "wasm"));
    let xiaolai = std::env::var_os("CARGO_FEATURE_EMBED_XIAOLAI").is_some() && !web;
    // Fluent Emoji (表情样式, src/emoji_style.rs) is for the desktops; phones and the web draw the system's.
    let desktop = !web && matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("macos" | "windows" | "linux" | "freebsd"));
    let skip: Vec<&str> = SKIP.iter().copied().chain((!linux).then_some("fonts/emoji/NotoColorEmoji.ttf")).chain((!linux).then_some("fonts/emoji/OFL.txt")).chain((!desktop).then_some("fonts/emoji/fluent/")).chain((!xiaolai).then_some("fonts/excalidraw/Xiaolai-Regular.ttf.zlib")).collect();
    // On the web the heavy files that the first screen doesn't draw (boards' and math's fonts,
    // cover pictures, the large app icon) come after it, in assets-late.bin beside the page
    // (src/assets.rs; web/build.sh copies it from beside the binary).
    let late: &[&str] = if web { LATE } else { &[] };
    // …and so do the guides' pictures, which core embeds everywhere else (crates/core/build.rs);
    // their words come in guides.bin, all a first visit waits for (`guides`).
    let guides: Vec<(String, String)> = if web { [("shared-mock/library", "guides/"), ("shared-mock/library-zh", "guides-zh/")].iter().flat_map(|(dir, prefix)| {
        let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(dir);
        println!("cargo:rerun-if-changed={}", root.display());
        let mut files = vec![];
        collect(&root, &root, &mut files);
        files.into_iter().map(move |(rel, abs)| (format!("{prefix}{rel}"), abs))
    }).collect() } else { vec![] };
    // Only pictures wait: attachments (a table's SQLite, a PDF, notes) are small and read as soon as shown.
    let picture = |rel: &str| rel.starts_with("guides/.assets/") && [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| rel.to_ascii_lowercase().ends_with(e));
    let (pictures, words): (Vec<_>, Vec<_>) = guides.into_iter().partition(|(rel, _)| picture(rel));
    if web { guides_bundle(words, &pictures); }
    embed("assets", "assets.rs", &skip, late, pictures);
    println!("cargo:rerun-if-changed=src/l10n");
    if web { languages(&[("zh-TW", zh_tw::STRINGS), ("ja", ja::STRINGS), ("ko", ko::STRINGS), ("fr", fr::STRINGS), ("es", es::STRINGS), ("ar", ar::STRINGS), ("tr", tr::STRINGS), ("vi", vi::STRINGS)]); }
    // rc.exe comes with the MSVC toolchain; the windows-gnu target is only type-checked (CI's quick job), never shipped.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") { windows_resources(); }
}

fn windows_resources() {
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let icon = root.join("assets/branding/app-icon.ico").to_string_lossy().replace('\\', "/");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    // FILEVERSION and PRODUCTVERSION take four numbers; a release candidate's
    // `-rc.2` suffix belongs in the text fields below, since rc.exe rejects it.
    let mut numbers: Vec<&str> = version.split('-').next().unwrap_or(&version).split('.').collect();
    numbers.resize(4, "0");
    let numbers = numbers.join(",");
    let rc = format!(r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Quiet\0"
      VALUE "FileVersion", "{version}\0"
      VALUE "ProductName", "Quiet\0"
      VALUE "ProductVersion", "{version}\0"
      VALUE "OriginalFilename", "quiet_md.exe\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#);
    let source = out.join("quiet-md.rc");
    let resource = out.join("quiet-md.res");
    std::fs::write(&source, rc).unwrap();
    let status = std::process::Command::new("rc.exe").arg("/nologo").arg("/fo").arg(&resource).arg(&source).status().expect("Windows SDK rc.exe is required; build from a Visual Studio developer shell");
    assert!(status.success(), "Windows resource compilation failed");
    println!("cargo:rustc-link-arg-bin=quiet_md={}", resource.display());
}

/// Files under assets/ the binary never reads: source art, the preview's dev
/// icon (scripts/preview.sh), the 1024px app icon (the bundles' icons are made
/// from it; the app reads app-icon-352.png), the Windows icon (linked as a resource below and
/// used by the installer), themes (`include_str!` in src/themes.rs) and notes.
/// What the web build loads after its first screen (prefixes ending in `/`, or whole paths).
/// Boards' own icons come with boards' fonts (an icon not here yet draws once it is: GPUI's atlas keeps
/// no misses); 设置 › 更新日志 reads the notes at each frame, so it fills in as they come.
const LATE: &[&str] = &["fonts/excalidraw/", "fonts/katex/", "covers/", "branding/app-icon-352.png", "icons/excalidraw/", "releases/", "icons/LICENSE-lucide", "editor-icons/LICENSE-lucide"];

const SKIP: &[&str] = &["branding/hamster-source.png", "branding/quiet-q/", "branding/app-icon-dev.png", "branding/app-icon.png", "branding/app-icon.ico", "themes/"];

fn embed(source: &str, output: &str, skip: &[&str], late: &[&str], extra_late: Vec<(String, String)>) {
    // Read at run time: a compile-time path goes stale when the checkout moves.
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(source);
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = vec![];
    collect(&root, &root, &mut files);
    let matches = |list: &[&str], rel: &str| list.iter().any(|s| if s.ends_with('/') { rel.starts_with(s) } else { rel == *s });
    files.retain(|(rel, _)| !matches(skip, rel));
    files.sort();
    // The late ones: `[u32 name length][name][u32 length][bytes]…`, little-endian.
    let (mut later, now): (Vec<_>, Vec<_>) = files.into_iter().partition(|(rel, _)| matches(late, rel));
    later.extend(extra_late);
    later.sort();
    let files = now;
    let mut bundle = vec![];
    for (rel, abs) in &later {
        let b = std::fs::read(abs).unwrap();
        bundle.extend((rel.len() as u32).to_le_bytes()); bundle.extend(rel.as_bytes());
        bundle.extend((b.len() as u32).to_le_bytes()); bundle.extend(b);
    }
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // Beside the binary too (target/<target>/<profile>/), where web/build.sh picks it up.
    if !later.is_empty() && let Some(dir) = out_dir.ancestors().nth(3) { std::fs::write(dir.join("assets-late.bin"), &bundle).unwrap(); }
    std::fs::write(out_dir.join("assets-late.bin"), bundle).unwrap();
    let mut out = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (rel, abs) in files {
        writeln!(out, "    ({rel:?}, include_bytes!({abs:?})),").unwrap();
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join(output);
    std::fs::write(dest, out).unwrap();
}

/// `guides.bin` beside the binary (web/build.sh copies it): the guides' words, as assets-late.bin is laid
/// out, and `guides/.late`, a line per picture that comes in assets-late.bin, `<path>\t<width>\t<height>`
/// (sizes empty for one not a PNG or JPEG), so a guide shows each at its size before it is here.
fn guides_bundle(words: Vec<(String, String)>, pictures: &[(String, String)]) {
    let Some(dir) = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).ancestors().nth(3).map(Path::to_path_buf) else { return };
    let mut late = String::new();
    for (rel, abs) in pictures {
        let (w, h) = pixel_size(&std::fs::read(abs).unwrap()).map_or((String::new(), String::new()), |(w, h)| (w.to_string(), h.to_string()));
        writeln!(late, "{}\t{w}\t{h}", rel.trim_start_matches("guides/")).unwrap();
    }
    let mut files: Vec<(String, Vec<u8>)> = words.into_iter().map(|(rel, abs)| (rel, std::fs::read(abs).unwrap())).collect();
    files.push(("guides/.late".into(), late.into_bytes()));
    files.sort();
    let mut b = vec![];
    for (rel, bytes) in files { b.extend((rel.len() as u32).to_le_bytes()); b.extend(rel.as_bytes()); b.extend((bytes.len() as u32).to_le_bytes()); b.extend(bytes); }
    std::fs::write(dir.join("guides.bin"), b).unwrap();
}

/// A PNG's or a baseline/progressive JPEG's pixel size, from its header.
fn pixel_size(b: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| b.get(i..i + 2).map(|x| u16::from_be_bytes([x[0], x[1]]) as u32);
    if b.starts_with(b"\x89PNG") { let be32 = |i: usize| b.get(i..i + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap())); return Some((be32(16)?, be32(20)?)) }
    if !b.starts_with(&[0xFF, 0xD8]) { return None }
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF { return None }
        let marker = b[i + 1];
        if marker == 0xFF { i += 1; continue }
        let len = be16(i + 2)? as usize;
        // SOF0–SOF15 but DHT (C4), JPG (C8) and DAC (CC): height, then width
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) { return Some((be16(i + 7)?, be16(i + 5)?)) }
        i += 2 + len;
    }
    None
}

/// `l10n-<code>.bin` beside the binary (web/build.sh copies them), as src/l10n.rs reads them.
fn languages(tables: &[(&str, &[(&str, &str)])]) {
    let Some(dir) = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).ancestors().nth(3).map(Path::to_path_buf) else { return };
    for (code, strings) in tables {
        let mut b = vec![];
        for s in strings.iter().flat_map(|(k, v)| [k, v]) { b.extend((s.len() as u32).to_le_bytes()); b.extend(s.as_bytes()); }
        std::fs::write(dir.join(format!("l10n-{code}.bin")), b).unwrap();
    }
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(root, &p, out);
        } else {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.push((rel, p.to_string_lossy().into_owned()));
        }
    }
}
