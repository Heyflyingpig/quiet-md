//! A Markdown file opened on its own (打开文件…, the Finder's Open With, the Dock):
//! edited where it is in a tab of the window in front, never listed in the sidebar,
//! which holds top-level folders only (folders opened the same way are `local_folders.rs`).
//! The library keeps an id for it, for 最近浏览 and so it opens as the same page.

use fdl_core::vfs::PathExt as _;
use crate::app::Workspace;
use crate::settings::tr;
use crate::ui::ToastKind;
use gpui::*;
use std::path::PathBuf;

/// What 打开文件… offers: Markdown, edited in place.
pub const MARKDOWN_EXTS: [&str; 4] = ["md", "markdown", "mdown", "mdx"];

pub fn is_markdown_path(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| MARKDOWN_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// A file Quiet edits where it is, by the one list of what it opens
/// (`shown::LIBRARY_FILES`): Markdown. `Store::open_local` keeps a 本机文件 as
/// Markdown only: a DocxXML page's file is named by its title and its links and
/// pictures are read from the library, a 数据库 is found by its place there, and a
/// 画板 keeps its pictures there, so those are not opened in place.
pub fn opens_here(p: &std::path::Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).and_then(fdl_core::shown::kind_of_name).is_some_and(|(kind, markdown)| kind.is_doc() && markdown)
}

/// Markdown files to open: the system open panel, or a scripted answer.
fn pick(cx: &mut App) -> impl std::future::Future<Output = Option<Vec<PathBuf>>> + use<> {
    let picked = crate::devtools::take_pick();
    let extensions = Some(MARKDOWN_EXTS.iter().map(|e| SharedString::from(*e)).collect());
    let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(tr("打开", "Open").into()), extensions }));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

impl Workspace {
    /// 打开文件…: pick Markdown files and open them in place.
    pub fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let paths = pick(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.open_paths(&paths, window, cx));
        })
        .detach();
    }

    /// Open Markdown files and folders where they are: each file in a tab of its own here, brought
    /// forward (the tab already showing it, in this window or another, comes forward instead); a file
    /// outside the top-level folders is edited in place, never listed in the sidebar; anything else
    /// is imported as before.
    pub fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.iter().cloned().partition(|p| p.fs_is_dir());
        let (md, other): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| is_markdown_path(p));
        if !other.is_empty() { self.import_paths(&other, None, true, window, cx); }
        if !dirs.is_empty() { self.add_folders(&dirs, window, cx); }
        let mut opened = vec![];
        for p in &md {
            match self.store.open_local(p) {
                Ok(id) => if !opened.contains(&id) { opened.push(id) },
                Err(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::settings::diagnostic(&e.to_string())), cx),
            }
        }
        self.entries.set(self.store.list());
        self.sort();
        if !opened.is_empty() {
            // This window is being updated: the others are looked through once it is done.
            let here = window.window_handle();
            cx.defer(move |cx| for id in opened { show_opened(id, here, cx) });
        }
        cx.notify();
    }

    /// An attachment Quiet edits (`opens_here`): opened where it is like 打开文件…, in a new tab
    /// here, or the tab already showing it brought forward.
    pub(crate) fn open_attachment(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.open_local(path) {
            Ok(id) => {
                self.entries.set(self.store.list());
                self.sort();
                // This window is being updated: the others are looked through once it is done.
                let here = window.window_handle();
                cx.defer(move |cx| show_opened(id, here, cx));
            }
            Err(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::settings::diagnostic(&e.to_string())), cx),
        }
        cx.notify();
    }

    /// A `quietmd://` link another program handed over (`quiet open`): what it names is
    /// shown here, or a toast says why not. Links only navigate (`fdl_core::app_url`).
    pub(crate) fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        use fdl_core::app_url::Target;
        crate::logging::write(&format!("link {url}"));
        // The Home Screen's long-press menu (`home_shortcuts`), which no link can name.
        if let Some(kind) = url.strip_prefix(crate::home_shortcuts::PREFIX) { return self.home_shortcut(kind, window, cx) }
        // End-to-end encryption's pairing codes (cloud-e2ee.md §6.3), scanned in the app (`cloud::scan_pair`) or
        // by the system camera: another device's `pair?` to join it; a browser's `allow?p=<pairing>` to let it in
        // (only if this account has it asking; the four digits still compared). Phones only: a computer scans nothing.
        #[cfg(mobile)]
        if let Some(rest) = url.get(10..).filter(|_| url.get(..10).is_some_and(|p| p.eq_ignore_ascii_case("quietmd://"))) {
            let act = if rest.starts_with("pair?") { Some(crate::cloud::E2eeAct::JoinQr(url.to_string())) }
                else if let Some(q) = rest.strip_prefix("allow?") { q.split('&').find_map(|kv| kv.strip_prefix("p=")).filter(|id| !id.is_empty()).map(|id| crate::cloud::E2eeAct::Allow(id.to_string())) }
                else { None };
            if let Some(act) = act {
                // Settings › Sync is where the pairing's four digits show (its notices).
                self.open_settings(crate::settings::Page::Sync, cx);
                crate::cloud::Cloud::e2ee(act, cx);
                return cx.notify();
            }
        }
        let missing = |w: &mut Self, msg: &str, cx: &mut Context<Self>| { w.show_toast_kind(ToastKind::Error, msg, cx); cx.notify(); };
        match Target::parse(url) {
            Err(e) => missing(self, &crate::localized_format!("无法打开链接：{}", "Could not open the link: {}", e), cx),
            Ok(Target::Doc { doc, block, comment, .. }) => {
                // By id, which is unique across the top-level folders (W14).
                if !self.entries.iter().any(|e| e.id == doc && e.meta.folder.is_none()) { return missing(self, tr("找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "Document not found: it may have been moved or deleted, or its folder isn't in the sidebar"), cx) }
                if !self.try_open(&doc, window, cx) { return }
                // 评论's 复制链接: the thread picked in the pane, or 历史评论 opened on a solved one
                if let Some(c) = comment {
                    let found = self.editor.clone().is_some_and(|ed| ed.update(cx, |e, cx| e.show_comment_link(&c, cx)));
                    if !found { missing(self, tr("已打开文档，但找不到那条评论：它可能已被删除", "Opened the document, but the comment wasn't found: it may have been deleted"), cx) }
                    return;
                }
                let Some(block) = block else { return };
                let found = self.editor.clone().and_then(|ed| ed.update(cx, |e, cx| {
                    let id = fdl_core::block_ref::locate(&e.core.doc, &block)?;
                    e.scroll_to_block(id, cx);
                    e.core.select_block(id);
                    Some(())
                }));
                if found.is_none() { missing(self, tr("已打开文档，但找不到那个块：文档可能已经改过", "Opened the document, but the block wasn't found: the document may have changed"), cx) }
            }
            Ok(Target::Folder { top, folder }) => {
                if !self.store.shown_tops().iter().any(|r| r.0 == top) { return missing(self, tr("找不到这个文件夹：它不在侧栏里", "Folder not found: it isn't in the sidebar"), cx) }
                let id = match folder {
                    Some(id) if self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some() && e.top == top) => id,
                    Some(_) => return missing(self, tr("找不到这个文件夹：它可能已被移走或删除", "Folder not found: it may have been moved or deleted"), cx),
                    None => crate::shared_store::top_row(&top),
                };
                self.open_folder(&id, window, cx);
            }
            Ok(Target::Trash) => self.show_view(crate::app::View::Trash, cx),
            // A connection link (a QR code scanned): Settings › Sync asks before connecting.
            Ok(Target::Sync { connect }) => {
                if let Some(link) = connect { crate::cloud::Cloud::offer(&link, cx) }
                if !crate::cloud::sync_first() { self.open_settings(crate::settings::Page::Sync, cx) }
            }
            // The system brought the app forward to hand it over: that was all.
            Ok(Target::App) => {}
        }
    }

    /// An item of the Home Screen's long-press menu: 新建文档 opens a new document where 新建
    /// (⌘N) puts it, its title taking the keyboard. Nothing without a folder to write in (a
    /// phone not signed in shows the sign-in page).
    fn home_shortcut(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        if kind != crate::home_shortcuts::NEW || self.store.shown_tops().is_empty() { return }
        self.new_doc(window, cx);
        window.request_virtual_keyboard();
    }

    /// The file of a page in `vault` whose 属性 aliases include `name` (Obsidian's
    /// `[[别名]]` with no file of that name), letter case aside; the shortest path first.
    pub(crate) fn alias_file(&self, name: &str, vault: &std::path::Path) -> Option<std::path::PathBuf> {
        let name = name.trim().to_lowercase();
        if name.is_empty() { return None }
        self.entries.iter().filter(|e| e.aliases.iter().any(|a| a.to_lowercase() == name))
            .filter_map(|e| self.store.file_path(&e.id)).filter(|p| p.starts_with(vault))
            .min_by_key(|p| (p.components().count(), p.as_os_str().len()))
    }

    /// A relative link (`[周报](../工作/周报.md)`, `[报告](附件/报告.pdf)`,
    /// `[[page]]`): a document of the library, or a Markdown file, opens
    /// here; any other file opens in its app, and a folder, or a file that
    /// would run a program, shows in the Finder.
    pub(crate) fn open_relative(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.current.as_deref().and_then(|id| self.store.file_path(id)) else { return };
        // A move may have just rewritten the link on disk.
        let url = &self.follow_moved_links(cx).and_then(|m| m.get(url).cloned()).unwrap_or_else(|| url.to_string());
        let wiki = url.strip_prefix("quiet-wiki:");
        let (path, anchor) = match wiki {
            // `[[page]]`, looked up across the vault the way Obsidian does.
            Some(raw) => {
                let (name, anchor) = crate::markdown::wiki_parts(raw);
                let vault = crate::markdown::wiki_vault(&source, self.store.folder_dir(None).as_deref(), &self.store.top_dirs());
                let found = crate::markdown::resolve_wiki(name, &source, &vault).or_else(|| self.alias_file(name, &vault));
                (found.unwrap_or_default(), anchor.to_string())
            }
            None => {
                let (name, anchor) = url.split_once('#').unwrap_or((url, ""));
                let name = crate::markdown::percent_decode(name);
                let Some(dir) = source.parent() else { return };
                (if name.is_empty() { source.clone() } else { dir.join(&name) }, crate::markdown::percent_decode(anchor))
            }
        };
        let Some(path) = path.fs_canonicalize().ok().filter(|p| p.fs_exists()) else {
            self.show_toast_kind(ToastKind::Error, tr("文件已移走或删除", "The file was moved or deleted"), cx);
            return;
        };
        // A folder of the library (a Markdown page's `@` mention of one, #471) opens as its page.
        let folder = path.fs_is_dir().then(|| self.entries.iter().find(|e| e.meta.folder.is_some()
            && self.store.folder_dir(Some(&e.id)).and_then(|d| d.fs_canonicalize().ok()).is_some_and(|d| d == path)).map(|e| e.id.clone())).flatten();
        if let Some(id) = folder { self.open_folder(&id, window, cx); return; }
        let existing = self.entries.iter().find(|e| self.store.file_path(&e.id)
            .is_some_and(|p| p.file_name() == path.file_name() && p.fs_canonicalize().is_ok_and(|p| p == path))).map(|e| e.id.clone());
        if existing.is_none() && !(is_markdown_path(&path) && path.fs_is_file()) {
            if path.fs_is_file() && !runs_program(&path) { cx.open_with_system(&path); } else { cx.reveal_path(&path); }
            return;
        }
        let id = existing.or_else(|| self.store.open_local(&path).ok());
        let Some(id) = id else { return };
        self.entries.set(self.store.list());
        self.sort();
        if self.try_open(&id, window, cx) && !anchor.is_empty() && let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| {
                if let Some(id) = crate::markdown::find_heading(&e.core.doc, &anchor) { e.scroll_to_block(id, cx); }
            });
        }
    }

}

/// A `quietmd://` link (`fdl_core::app_url`), as the system hands it over.
fn is_link(s: &str) -> bool { s.get(..fdl_core::app_url::SCHEME.len() + 3).is_some_and(|p| p.eq_ignore_ascii_case(&format!("{}://", fdl_core::app_url::SCHEME))) }

/// Opening it would run something (an app, a script, an installer): a link
/// in a note someone sent must not, so it only shows in the Finder.
pub(crate) fn runs_program(p: &std::path::Path) -> bool {
    const RUN: &[&str] = &["app", "command", "tool", "terminal", "sh", "bash", "zsh", "csh", "fish", "py", "pyw", "pl", "rb", "php", "js", "jse",
        "scpt", "applescript", "workflow", "action", "pkg", "mpkg", "dmg", "jar", "exe", "com", "bat", "cmd", "msi", "msix", "ps1", "vbs", "vbe",
        "wsf", "wsh", "scr", "pif", "hta", "cpl", "reg", "lnk", "desktop", "appimage", "run", "url", "webloc", "inetloc", "fileloc",
        "prefpane", "mobileconfig", "msp", "psm1", "appref-ms", "jnlp"];
    // No extension: it may be a program.
    if p.extension().and_then(|e| e.to_str()).is_none_or(|e| RUN.contains(&e.to_ascii_lowercase().as_str())) { return true }
    // Linux runs a file marked executable whatever its name.
    #[cfg(target_os = "linux")]
    { use std::os::unix::fs::PermissionsExt; if std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) { return true } }
    false
}

/// Files the system asked us to open (Finder's Open With, a double-click,
/// the command line), and `quietmd://` links (`quiet open`), waiting for a main window.
#[derive(Clone, Default)]
pub struct Incoming(std::rc::Rc<std::cell::RefCell<(Vec<PathBuf>, Vec<String>)>>);

impl Incoming {
    /// Markdown files, folders and links named on the command line (Windows and Linux
    /// "Open with", and a link the system starts the app with there; the Linux desktop
    /// entry's `%U` hands files over as `file://` links).
    pub fn from_args() -> Self {
        let me = Self::default();
        me.push_args(std::env::args_os().skip(1).filter_map(|a| a.into_string().ok()).collect());
        me
    }

    fn push_args(&self, args: Vec<String>) {
        let (links, paths): (Vec<String>, Vec<String>) = args.into_iter().partition(|a| is_link(a) || a.starts_with("file://"));
        self.push_urls(links);
        self.0.borrow_mut().0.extend(paths.into_iter().map(PathBuf::from).filter(|p| (is_markdown_path(p) && p.fs_is_file()) || p.fs_is_dir()));
    }

    /// What a copy running opens instead (`single_instance`): the files, by full paths (its
    /// working folder is another), and the links.
    #[cfg(any(windows, target_os = "linux"))]
    pub fn handoff(&self) -> Vec<String> {
        let q = self.0.borrow();
        q.0.iter().filter_map(|p| std::path::absolute(p).ok()?.into_os_string().into_string().ok()).chain(q.1.iter().cloned()).collect()
    }

    pub fn push_urls(&self, urls: Vec<String>) {
        // `deliver` hands over what a copy sent (often nothing) on each pass: only news wakes it.
        if urls.is_empty() { return }
        let (links, files): (Vec<String>, Vec<String>) = urls.into_iter().partition(|u| is_link(u) || crate::home_shortcuts::is_shortcut(u));
        let paths = files.iter().filter_map(|u| u.strip_prefix("file://")).map(|p| PathBuf::from(crate::markdown::percent_decode(p.trim_end_matches('/'))));
        let mut q = self.0.borrow_mut();
        q.0.extend(paths.filter(|p| is_markdown_path(p) || p.fs_is_dir()));
        q.1.extend(links);
        drop(q);
        arrived();
    }

    /// Hand waiting files and links to the window in front (a main or a document window, not a
    /// quick note's), now and whenever more arrive, once it has listed its folders.
    pub fn deliver(self, cx: &mut App) {
        DELIVERING.with(|d| *d.borrow_mut() = Some(self.clone()));
        cx.spawn(async move |cx| loop {
            #[cfg(any(windows, target_os = "linux"))]
            {
                let (show, args): (Vec<String>, Vec<String>) = crate::single_instance::take().into_iter().partition(|a| a == crate::single_instance::SHOW);
                self.push_args(args);
                if !show.is_empty() { cx.update(show_app); }
            }
            let waiting = { let q = self.0.borrow(); !q.0.is_empty() || !q.1.is_empty() };
            if waiting {
                cx.update(|cx| {
                    let target = front_window(cx);
                    // No window at all (each closed, the app still running): the main window, which
                    // takes them once it has listed its folders.
                    let Some(target) = target else { crate::open_main_window(crate::devtools::scripted(), None, cx); return };
                    let _ = target.update(cx, |w, window, cx| {
                        // Files and links wait for the folders to be listed: what they name may be in one,
                        // and the tabs the window had come back first (`open_start`), the files' beside them.
                        if w.starting() { return }
                        bring_forward(window, cx);
                        let paths = std::mem::take(&mut self.0.borrow_mut().0);
                        if !paths.is_empty() { w.open_paths(&paths, window, cx); }
                        for link in std::mem::take(&mut self.0.borrow_mut().1) { w.open_link(&link, window, cx); }
                    });
                });
            }
            // Still waiting (no window yet, or its folders still being listed): look again
            // shortly. Otherwise sleep until something arrives (#497: no timer at rest).
            let waiting = { let q = self.0.borrow(); !q.0.is_empty() || !q.1.is_empty() };
            if waiting { cx.background_executor().timer(std::time::Duration::from_millis(250)).await; } else { next_arrival().await; }
        })
        .detach();
    }
}

/// The window files opened from outside go to: the frontmost one that isn't a quick note's, else any.
pub(crate) fn front_window(cx: &mut App) -> Option<WindowHandle<Workspace>> {
    let stack = cx.window_stack().unwrap_or_else(|| cx.windows());
    let order: Vec<WindowHandle<Workspace>> = cx.active_window().into_iter().chain(stack).filter_map(|w| w.downcast::<Workspace>()).collect();
    order.iter().copied().find(|h| h.read_with(cx, |w, _| w.frame != crate::quick_note::Frame::Quick).unwrap_or(false)).or_else(|| order.first().copied())
}

/// Quiet's window forward (the tray's icon clicked, the program started again): the one in front,
/// else a new main window.
pub(crate) fn show_app(cx: &mut App) {
    let Some(w) = front_window(cx) else { return crate::open_main_window(crate::devtools::scripted(), None, cx) };
    let _ = w.update(cx, |_, window, cx| bring_forward(window, cx));
}

/// The app in front and `window` its key window, the keyboard in it. A script never takes either.
fn bring_forward(window: &mut Window, cx: &mut App) {
    if crate::devtools::scripted() { return }
    cx.activate(true);
    window.activate_window();
}

/// A file just opened (`open_paths`), as an id: the tab already showing it comes forward, in
/// whichever window; else it opens in a new tab in `here`, brought forward, that window in front.
fn show_opened(id: String, here: AnyWindowHandle, cx: &mut App) {
    let windows: Vec<WindowHandle<Workspace>> = std::iter::once(here).chain(cx.windows()).filter_map(|w| w.downcast::<Workspace>()).collect();
    for h in windows {
        let shown = h.update(cx, |w, window, cx| {
            let Some(tab) = w.tab_showing(&id) else { return false };
            w.activate_tab(tab, window, cx);
            w.focus_page(window, cx);
            bring_forward(window, cx);
            true
        });
        if shown.unwrap_or(false) { return }
    }
    if let Some(h) = here.downcast::<Workspace>() {
        let _ = h.update(cx, |w, window, cx| {
            w.open_in_new_tab(&id, true, window, cx);
            bring_forward(window, cx);
        });
    }
}

thread_local! { static DELIVERING: std::cell::RefCell<Option<Incoming>> = const { std::cell::RefCell::new(None) }; }

/// `file://` and `quietmd://` links handed over as the system hands them (`on_open_urls`): a
/// script's `openfile`.
#[cfg(feature = "devtools")]
pub(crate) fn hand_over(urls: Vec<String>) { DELIVERING.with(|d| if let Some(i) = &*d.borrow() { i.push_urls(urls) }) }

/// Wakes `Incoming::deliver` when files or links arrive (from any thread).
static ARRIVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WAITER: std::sync::Mutex<Option<std::task::Waker>> = std::sync::Mutex::new(None);
pub(crate) fn arrived() {
    ARRIVED.store(true, std::sync::atomic::Ordering::Release);
    if let Some(w) = WAITER.lock().ok().and_then(|mut w| w.take()) { w.wake(); }
}
fn next_arrival() -> impl std::future::Future<Output = ()> {
    use std::sync::atomic::Ordering;
    std::future::poll_fn(|cx| {
        if ARRIVED.swap(false, Ordering::AcqRel) { return std::task::Poll::Ready(()) }
        if let Ok(mut w) = WAITER.lock() { *w = Some(cx.waker().clone()); }
        // one that arrived while the waker was being stored
        if ARRIVED.swap(false, Ordering::AcqRel) { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn programs_only_show() {
        for p in ["a/报告.pdf", "幻灯片.PPTX", "页.html", "表.xlsx"] { assert!(!super::runs_program(std::path::Path::new(p)), "{p}"); }
        for p in ["安装.pkg", "x.command", "run.SH", "a.app", "setup.exe", "无扩展名"] { assert!(super::runs_program(std::path::Path::new(p)), "{p}"); }
    }

    /// What `open_link` says, by its Chinese key.
    #[test]
    fn every_language_says_why_a_link_did_not_open() {
        const TEXTS: [&str; 5] = ["无法打开链接：{}", "找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "已打开文档，但找不到那个块：文档可能已经改过", "找不到这个文件夹：它不在侧栏里", "找不到这个文件夹：它可能已被移走或删除"];
        for l in crate::settings::Lang::ALL.into_iter().filter(|l| !matches!(l, crate::settings::Lang::Zh | crate::settings::Lang::En)) {
            for k in TEXTS { assert!(crate::l10n::get(l, k).is_some(), "{l:?}: {k}"); }
        }
    }

    /// Only Markdown is edited where it is; the list is `shown::LIBRARY_FILES`.
    #[test]
    fn markdown_opens_here() {
        for p in ["a/会议记录.md", ".assets/files/x/notes.MD", "b.markdown", "c.mdown"] { assert!(super::opens_here(std::path::Path::new(p)), "{p}"); }
        for p in ["报告.pdf", "页.xml", "图.excalidraw", "表.sqlite", "幻灯片.pptx", "a.txt", ".md", "无扩展名"] { assert!(!super::opens_here(std::path::Path::new(p)), "{p}"); }
        for (ext, _, markdown) in fdl_core::shown::LIBRARY_FILES { assert_eq!(super::opens_here(std::path::Path::new(&format!("x.{ext}"))), markdown, "{ext}"); }
    }
}
