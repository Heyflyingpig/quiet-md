//! Quiet's document engine, free of any UI: the block model, DocxXML
//! reading and writing, the editing core with undo, the library on disk,
//! and Markdown / HTML import plus Markdown export.

// std calls that panic in a browser (clippy.toml); natively web_time is std, so only here.
#![cfg_attr(target_family = "wasm", deny(clippy::disallowed_methods))]

pub mod app_dirs;
pub mod app_url;
pub mod asset_users;
pub mod block_ref;
pub mod board;
pub mod changes;
pub mod clip_html;
pub mod comments;
pub mod data_images;
pub mod diagram;
pub mod diff;
pub mod doc_stats;
pub mod drop_later;
pub mod docxml;
pub mod editor;
pub mod emoji;
pub mod file_ids;
pub mod file_diff;
pub mod find;
#[cfg(not(target_family = "wasm"))]
pub mod git_export;
#[cfg(not(target_family = "wasm"))]
pub mod history_ops;
#[cfg(not(target_family = "wasm"))]
pub mod git_push;
#[cfg(test)]
mod format_fuzz_tests;
pub mod guides;
pub mod html_page;
pub mod lang;
pub mod markdown;
pub mod merge;
pub mod merge_file;
#[cfg(not(target_family = "wasm"))]
pub mod mirror;
pub mod objects;
pub mod model;
pub mod natural;
pub mod palette;
pub mod paths;
pub mod pins;
pub mod proofing;
pub mod props;
pub mod provenance;
pub mod paste;
pub mod picture;
pub mod remote;
pub mod shown;
pub mod siyuan;
pub mod spacing;
pub mod spell;
pub mod store;
pub mod sync_base;
pub mod table;
pub mod template;
pub mod time;
pub mod versions;
pub mod vfs;
pub mod writers;
pub mod whiteboard;
pub mod top_folders;
