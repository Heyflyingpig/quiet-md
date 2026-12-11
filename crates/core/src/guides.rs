//! The 开始指南 built into the binaries (shared-mock/library, built by
//! shared-mock/guides/build.py; crates/core/build.rs embeds it): the app seeds
//! a new library with them (its `guides.rs`), and 导入最新的开始指南 in the
//! app and `quiet guide import` put them into a folder of their own
//! (`Store::import_guides`).

include!(concat!(env!("OUT_DIR"), "/guides.rs"));
/// The Simplified Chinese guides (`build.py --lang zh`): documents and index
/// only, the images are the English library's.
pub mod zh { include!(concat!(env!("OUT_DIR"), "/guides_zh.rs")); }

/// Where the guides keep their pictures and attachments, from the library's top.
pub const ASSETS: &str = ".assets/guides/";

/// The guides for the interface language: Simplified Chinese gets the
/// Chinese ones, every other language the English ones.
pub fn files(chinese: bool) -> Vec<(&'static str, &'static [u8])> {
    let (en, zh) = bundled();
    let en = en.iter().chain(PICTURES.get().map_or(&[][..], Vec::as_slice));
    if !chinese { return en.copied().collect(); }
    zh.iter().chain(en.filter(|(n, _)| n.starts_with(".assets/"))).copied().collect()
}

type Files = Vec<(&'static str, &'static [u8])>;
/// The web build's words, which come on their own (the app's guides.bin): empty until then.
static LATE: std::sync::OnceLock<(Files, Files)> = std::sync::OnceLock::new();
pub fn set_late(en: Files, zh: Files) { let _ = LATE.set((en, zh)); }
/// …their pictures later still (the app's assets-late.bin; its guides.bin brings the words).
static PICTURES: std::sync::OnceLock<Files> = std::sync::OnceLock::new();
pub fn set_pictures(p: Files) { let _ = PICTURES.set(p); }
/// One of the guides' pictures by its path from the library's top, once here (`set_pictures`).
pub fn picture(rel: &str) -> Option<&'static [u8]> { PICTURES.get()?.iter().find(|(n, _)| *n == rel).map(|(_, b)| *b) }
fn bundled() -> (&'static [(&'static str, &'static [u8])], &'static [(&'static str, &'static [u8])]) {
    LATE.get().map_or((FILES, zh::FILES), |(en, zh)| (en.as_slice(), zh.as_slice()))
}

/// The folder an import makes, by the guides' language (the app's other
/// languages name it through their own tables).
pub fn folder_name(chinese: bool) -> &'static str { if chinese { "Quiet 指南" } else { "Quiet Guide" } }
