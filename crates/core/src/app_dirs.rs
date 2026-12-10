//! Where Quiet keeps its own files on this computer: settings, the folder list, logs, caches,
//! cloud sync's state. The system's app-data and cache folders, unless the program is portable
//! (#565): a `portable.txt` beside it (Windows' ZIP, a Scoop install) keeps all of that in a
//! `data` folder beside it instead, and nothing in %APPDATA% / %LOCALAPPDATA%.

use std::path::PathBuf;

/// The marker beside the program that makes it portable.
pub const MARKER: &str = "portable.txt";

/// `<program folder>/data` when the program is portable.
pub fn portable() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if cfg!(test) { return None }
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        dir.join(MARKER).is_file().then(|| dir.join("data"))
    }).clone()
}

/// The system's local app data (`dirs::data_local_dir`), or the portable `data`.
pub fn data_local() -> Option<PathBuf> { portable().or_else(dirs::data_local_dir) }

/// The system's cache folder (`dirs::cache_dir`), or the portable `data/cache`.
pub fn cache() -> Option<PathBuf> { portable().map(|d| d.join("cache")).or_else(dirs::cache_dir) }
