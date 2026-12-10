//! Links that leave Quiet for something other than a web page (#581, #603): a file or folder on this
//! computer (`file:///…`, `/…`, `~/…`, `C:\…`, `\\server\share`) and another app's scheme
//! (`whatsapp://send?phone=…`, `obsidian://open?vault=…`, `tel:…`).
//!
//! A link can come from anyone (a note someone sent, a synced folder, an imported vault), so nothing
//! it names runs without the user seeing it first: a file that would run a program (`runs_program`)
//! asks before it opens (运行 / 在访达中显示 / 取消), another app asks the first time its scheme
//! is used (with 始终允许, kept in this computer's preferences, never in the library, which a shared
//! folder could carry), and the schemes that run scripts or reach the system's own handlers
//! (`javascript:`, `ms-msdt:`, `shell:` …) never open at all.

use crate::app::{Confirm, Workspace};
use crate::settings::tr;
use crate::ui::ToastKind;
use fdl_core::vfs::PathExt as _;
use gpui::*;
use std::path::{Path, PathBuf};

/// What a link opens, by how it is written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    /// A web page, mail or VS Code (`link::open`, as before).
    Web,
    /// A file or folder on this computer.
    Path(PathBuf),
    /// Another app's link: its scheme, lowercased.
    App(String),
    /// A scheme that never opens from a note.
    Refused,
}

/// Schemes that open straight away (`link::open`).
const WEB: [&str; 4] = ["http", "https", "mailto", "vscode"];

use fdl_core::paste::{REFUSED_SCHEMES as REFUSED, scheme_of, windows_drive};

/// A path to a file or folder on this computer as a link can write it, or `None`.
pub(crate) fn local_path(url: &str) -> Option<PathBuf> {
    let url = url.trim();
    if url.chars().any(char::is_control) { return None }
    if let Some(rest) = url.get(..7).filter(|p| p.eq_ignore_ascii_case("file://")).map(|_| &url[7..]) {
        // `file:///Users/…`, `file://localhost/…`; `file:///C:/…` on Windows; `file://server/share` a share
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let path = fdl_core::markdown::percent_decode(rest);
        if path.is_empty() { return None }
        if !path.starts_with('/') { return Some(PathBuf::from(format!("//{path}"))) }
        if windows_drive(&path[1..]) { return Some(PathBuf::from(&path[1..])) }
        return Some(PathBuf::from(path));
    }
    if url == "~" || url.starts_with("~/") {
        let home = dirs::home_dir()?;
        return Some(if url == "~" { home } else { home.join(&url[2..]) });
    }
    if (url.starts_with('/') && !url.starts_with("//")) || windows_drive(url) || url.starts_with("\\\\") { return Some(PathBuf::from(url)) }
    None
}

/// Another app's link (`fdl_core::paste::app_link`): its scheme, lowercased.
pub(crate) fn app_scheme(url: &str) -> Option<String> { fdl_core::paste::app_link(url) }

/// What `url` (as stored in a link, after `normalize`) opens.
pub(crate) fn kind(url: &str) -> Kind {
    if url.chars().any(char::is_control) { return Kind::Refused }
    if let Some(p) = local_path(url) { return Kind::Path(p) }
    let Some(scheme) = scheme_of(url).map(str::to_ascii_lowercase) else { return Kind::Web };
    if WEB.contains(&scheme.as_str()) { return Kind::Web }
    if REFUSED.contains(&scheme.as_str()) { return Kind::Refused }
    match app_scheme(url) { Some(s) => Kind::App(s), None => Kind::Refused }
}

/// A link typed into the link panel that this module opens: kept as typed (`file://` for a path).
pub(crate) fn link_input(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(p) = local_path(s) { return (!s.contains('\n')).then(|| if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) { s.to_string() } else { file_url(&p) }) }
    let scheme = app_scheme(s)?;
    (!REFUSED.contains(&scheme.as_str())).then(|| s.to_string())
}

/// `file:///…` for a path, encoded as a Markdown link needs it (a space, brackets, `%`, `#`, `?`).
pub(crate) fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // `C:/…` → `file:///C:/…`; a share's `//server/…` → `file://server/…`
    let s = if windows_drive(&s) { format!("/{s}") } else if let Some(share) = s.strip_prefix("//") { share.to_string() } else { s };
    format!("file://{}", encode(&s))
}

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' => out.push_str("%20"), '%' => out.push_str("%25"), '#' => out.push_str("%23"), '?' => out.push_str("%3F"),
            '(' => out.push_str("%28"), ')' => out.push_str("%29"), '<' => out.push_str("%3C"), '>' => out.push_str("%3E"),
            c => out.push(c),
        }
    }
    out
}

/// What the hover card shows for a link: a path as the system writes it, the rest as it is.
pub(crate) fn shown(url: &str) -> String {
    match local_path(url) {
        Some(p) => {
            let s = p.to_string_lossy().into_owned();
            match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(Path::to_path_buf)) {
                Some(rest) if !cfg!(windows) => format!("~/{}", rest.to_string_lossy()),
                _ => s,
            }
        }
        None => url.to_string(),
    }
}

/// Can this system open a file or folder a link names? Not the browser, which has no files of the
/// computer, nor a phone, whose apps keep their files to themselves.
pub(crate) fn opens_paths() -> bool { !cfg!(any(target_family = "wasm", target_os = "android", target_os = "ios")) }

/// The front window's workspace, which shows the asks.
fn front(cx: &mut App) -> Option<WindowHandle<Workspace>> {
    cx.active_window().and_then(|w| w.downcast::<Workspace>()).or_else(|| cx.windows().into_iter().find_map(|w| w.downcast::<Workspace>()))
}

/// Opens a link from anywhere (a note, a table cell, a button): a web page at once (`link::open`);
/// a path or another app through the front window, asking first where it should. False when it is
/// not a link that opens (the caller says so with `link::not_opened`).
pub(crate) fn follow(cx: &mut App, url: &str) -> bool {
    match kind(url) {
        Kind::Web => crate::editor::open_link(cx, url),
        Kind::Refused => false,
        Kind::Path(_) if !opens_paths() => false,
        Kind::Path(_) | Kind::App(_) => {
            let Some(h) = front(cx) else { return false };
            let url = url.to_string();
            // The caller may be updating that window (a click in it): after it is done.
            cx.defer(move |cx| { let _ = h.update(cx, |w, window, cx| w.follow_link(&url, window, cx)); });
            true
        }
    }
}

/// The system's own opener for another app's link. On the Mac `open` says when no app takes it.
fn launch(url: &str) -> bool {
    if crate::devtools::scripted() { eprintln!("devtools: open {url}"); return true }
    #[cfg(target_os = "macos")]
    { std::process::Command::new("open").arg(url).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) }
    #[cfg(not(target_os = "macos"))]
    { let _ = url; false }
}

impl Workspace {
    /// A path or another app's link (`follow`): what it names opens, or the ask comes up.
    pub(crate) fn follow_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match kind(url) {
            Kind::Path(p) => self.open_local_path(&p, "", window, cx),
            Kind::App(scheme) => {
                if crate::settings::prefs().link_schemes.contains(&scheme) { self.open_app_link(url, &scheme, cx) }
                else { self.confirm = Some(Confirm::OpenApp { url: url.to_string(), scheme, always: false }); cx.notify(); }
            }
            Kind::Web => { crate::editor::open_link(cx, url); }
            Kind::Refused => self.show_toast_kind(ToastKind::Info, crate::editor::link_not_opened(), cx),
        }
    }

    /// A file or folder a link names, by its full path (a relative link's, resolved, too): a page
    /// of the library opens as that page, a Markdown file here, a folder in the system's file
    /// manager, a file that would run a program asks first, any other file in its app.
    pub(crate) fn open_local_path(&mut self, path: &Path, anchor: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = path.fs_canonicalize().ok().filter(|p| p.fs_exists()) else {
            return self.show_toast_kind(ToastKind::Error, tr("文件已移走或删除", "The file was moved or deleted"), cx);
        };
        // A folder of the library (a Markdown page's `@` mention of one, #471) opens as its page.
        let folder = path.fs_is_dir().then(|| self.entries.iter().find(|e| e.meta.folder.is_some()
            && self.store.folder_dir(Some(&e.id)).and_then(|d| d.fs_canonicalize().ok()).is_some_and(|d| d == path)).map(|e| e.id.clone())).flatten();
        if let Some(id) = folder { self.open_folder(&id, window, cx); return; }
        let existing = self.entries.iter().find(|e| self.store.file_path(&e.id)
            .is_some_and(|p| p.file_name() == path.file_name() && p.fs_canonicalize().is_ok_and(|p| p == path))).map(|e| e.id.clone());
        if existing.is_none() && !(crate::local_files::is_markdown_path(&path) && path.fs_is_file()) {
            if !path.fs_is_dir() && crate::local_files::runs_program(&path) { self.confirm = Some(Confirm::RunFile(path)); cx.notify(); }
            else if crate::devtools::scripted() { eprintln!("devtools: open {}", path.display()) }
            else { cx.open_with_system(&path) }
            return;
        }
        let id = existing.or_else(|| self.store.open_local(&path).ok());
        let Some(id) = id else { return };
        self.entries.set(self.store.list());
        self.sort();
        if self.try_open(&id, window, cx) && !anchor.is_empty() && let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| {
                if let Some(id) = crate::markdown::find_heading(&e.core.doc, anchor) { e.scroll_to_block(id, cx); }
            });
        }
    }

    /// Another app's link, allowed: handed to the system; a toast when nothing took it.
    pub(crate) fn open_app_link(&mut self, url: &str, scheme: &str, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") || crate::devtools::scripted() {
            if !launch(url) { self.show_toast_kind(ToastKind::Error, &crate::localized_format!("没有能打开 {}: 链接的应用", "No app can open {}: links", scheme), cx) }
        } else { cx.open_url(url) }
    }

    /// 运行 in the ask for a file that would run a program: opened as the system opens it.
    pub(crate) fn run_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        if crate::devtools::scripted() { eprintln!("devtools: run {}", path.display()); return }
        cx.open_with_system(path);
    }

    /// 打开 in the ask for another app's link, with 始终允许 kept for its scheme.
    pub(crate) fn allow_app_link(&mut self, url: &str, scheme: &str, always: bool, cx: &mut Context<Self>) {
        if always { self.set_pref(|p| if !p.link_schemes.iter().any(|s| s == scheme) { p.link_schemes.push(scheme.to_string()) }, cx) }
        self.open_app_link(url, scheme, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, app_scheme, file_url, kind, link_input, local_path, shown};
    use std::path::{Path, PathBuf};

    #[test]
    fn links_say_what_they_open() {
        assert_eq!(kind("https://quiet.md"), Kind::Web);
        assert_eq!(kind("mailto:a@b.co"), Kind::Web);
        assert_eq!(kind("file:///Users/a/%E6%8A%A5%E5%91%8A%20v2.pdf"), Kind::Path(PathBuf::from("/Users/a/报告 v2.pdf")));
        assert_eq!(kind("file://localhost/etc/hosts"), Kind::Path(PathBuf::from("/etc/hosts")));
        assert_eq!(kind("file:///C:/Users/a/x.docx"), Kind::Path(PathBuf::from("C:/Users/a/x.docx")));
        assert_eq!(kind("file://server/share/a.pdf"), Kind::Path(PathBuf::from("//server/share/a.pdf")));
        assert_eq!(kind("/Users/a/项目"), Kind::Path(PathBuf::from("/Users/a/项目")));
        assert_eq!(kind("C:\\Users\\a\\x.pdf"), Kind::Path(PathBuf::from("C:\\Users\\a\\x.pdf")));
        assert_eq!(kind("\\\\nas\\共享"), Kind::Path(PathBuf::from("\\\\nas\\共享")));
        assert_eq!(kind("whatsapp://send?phone=123"), Kind::App("whatsapp".into()));
        assert_eq!(kind("obsidian://open?vault=a&file=b"), Kind::App("obsidian".into()));
        assert_eq!(kind("tel:+8613800000000"), Kind::App("tel".into()));
        assert_eq!(kind("Zotero://select/items/1"), Kind::App("zotero".into()));
    }

    #[test]
    fn scripts_and_system_handlers_never_open() {
        for u in ["javascript:alert(1)", "JavaScript:alert(1)", "data:text/html,x", "vbscript:x", "ms-msdt:/id x", "search-ms:query=x", "shell:startup", "ms-officecmd:x", "file:///a\u{0}b", "whatsapp://a\u{7}"] {
            assert!(matches!(kind(u), Kind::Refused), "{u}");
            assert_eq!(link_input(u), None, "{u}");
        }
    }

    #[test]
    fn web_addresses_are_not_app_links() {
        for u in ["localhost:8080", "example.com:443/x", "a.b:c", "x:", "C:\\a", "c:/a", "TODO: fix", "a:b c"] { assert_eq!(app_scheme(u), None, "{u}"); }
        assert_eq!(app_scheme("TODO:fix").as_deref(), Some("todo"));
    }

    #[test]
    fn typed_paths_become_file_links() {
        assert_eq!(link_input("/Users/a/报告 (终稿).pdf").as_deref(), Some("file:///Users/a/报告%20%28终稿%29.pdf"));
        assert_eq!(link_input("C:\\Users\\a\\x y.pdf").as_deref(), Some("file:///C:/Users/a/x%20y.pdf"));
        assert_eq!(link_input("file:///kept%20as%20typed").as_deref(), Some("file:///kept%20as%20typed"));
        assert_eq!(link_input("whatsapp://send?phone=1").as_deref(), Some("whatsapp://send?phone=1"));
        assert_eq!(link_input("quiet.md"), None);
        // the file link reads back as the path it was made from
        for p in ["/Users/a/报告 (终稿) #2?.pdf", "/tmp/100%.txt"] { assert_eq!(local_path(&file_url(Path::new(p))), Some(PathBuf::from(p)), "{p}"); }
    }

    #[test]
    fn paths_show_from_home() {
        let Some(home) = dirs::home_dir() else { return };
        if cfg!(windows) { return }
        assert_eq!(shown(&file_url(&home.join("文稿/a b.pdf"))), "~/文稿/a b.pdf");
        assert_eq!(shown("whatsapp://send"), "whatsapp://send");
    }

    /// The asks, by their Chinese keys.
    #[test]
    fn every_language_asks_before_a_link_leaves() {
        const TEXTS: [&str; 9] = ["运行「{}」？", "这是一个程序、脚本或安装包，打开它会在这台电脑上运行。只打开来源可信的文件。", "运行",
            "用其他应用打开链接？", "这个链接会交给这台电脑上处理 {}: 链接的应用：{}", "始终允许 {}: 链接", "没有能打开 {}: 链接的应用", "本地文件…", "选择文件或文件夹"];
        for l in crate::settings::Lang::ALL.into_iter().filter(|l| !matches!(l, crate::settings::Lang::Zh | crate::settings::Lang::En)) {
            for k in TEXTS { assert!(crate::l10n::get(l, k).is_some(), "{l:?}: {k}"); }
        }
    }
}
