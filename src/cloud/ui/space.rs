//! 云端空间 (docs/design/cloud-space.md): where the account's space goes and letting it go, in one place.
//! The account card's bar split by folder, with a word when it is nearly full ([`usage`]); then 快速释放 —
//! only what frees space now, each with how much ([`quick`]); then each folder in the cloud with what it
//! holds by type, opening on a list of its files, what its history holds, or its duplicates — of a type,
//! sorted, eight rows then 查看全部 — each row named as people know it, with its picture or kind, the
//! documents using it, its exact size and a ⋯ that hangs off it ([`folders`]). Drawn from a [`SpaceView`] alone.

use super::*;
use crate::ui::TipExt as _;
use crate::design::{Button, ButtonSize, Item, Notice, Segment, Segmented, Spinner, alpha, color, geo, icon};
use crate::settings::group;
use fdl_core::remote::cloud::api::{ClearHistory, LibrarySpace, SpaceFile, SpaceList, SpaceSort, SpaceType, Usage};
use gpui::prelude::FluentBuilder;
use gpui::FontWeight;
use std::cell::Cell;

/// What a 云端空间 confirm asks, its words and what it does (`Confirm::Space`).
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// 清除历史版本 of folder `lib` (named `name`): all of it, before a time, or by file; `bytes` what it frees, about.
    Clear { lib: String, name: String, what: ClearHistory, bytes: u64, files: u64 },
    /// One file's older versions (`deleted`: the file is gone, so all of them).
    ClearFile { lib: String, path: String, bytes: u64, versions: u64, deleted: bool },
    /// 永久删除 a folder removed from the cloud.
    Purge { lib: String, name: String },
    /// 从云端删除 a folder of the account not on this device (30 days to bring it back).
    Remove { lib: String, name: String },
    /// 和云端那个分开: folder `key` (named `name`) stops syncing with the cloud folder it was put together with and
    /// goes up as a new one; the cloud's stays as it is.
    Separate { key: String, name: String },
    /// 取消同步 folder `key` (named `name`): its files stay here, the cloud's copy stays there.
    Unsync { key: String, name: String },
    /// 同步 on folder `key` (named `name`, not syncing) when the cloud has a folder of its name it isn't (`lib`, `files`
    /// files, changed `updated`): 合并 (the button), 分开 or 用云端的 (`trash.rs`'s footer), never two of a name unasked.
    Namesake { key: String, name: String, lib: String, files: u64, updated: u64 },
    /// 合并到 the cloud's `lib` (named `lib_name`): folder `key` (named `name`), syncing with another or not, from now on
    /// with that one, the two put together.
    MergeInto { key: String, name: String, lib: String, lib_name: String },
    /// Take device `id` (named `name`) off the ones that can open the end-to-end encrypted folders.
    RemoveDevice { id: String, name: String },
    /// 导出恢复码, asked first: each export makes a new code, and the one exported before stops working.
    NewRecovery,
    /// 恢复密码 off: asked first.
    PasswordOff,
    /// 导出恢复码: the code shown, 复制 puts it on the clipboard (and the reminder goes).
    Recovery { code: String },
}

impl Ask {
    /// The title, the text, the button and whether it is destructive.
    pub fn text(&self) -> (String, String, &'static str, bool) {
        let days = |w: &ClearHistory| w.before.map(|b| (crate::time::now_ms().saturating_sub(b) + 3_600_000) / 86_400_000).unwrap_or(0);
        match self {
            Ask::RemoveDevice { name, .. } => (
                crate::localized_format!("移除「{}」？", "Remove “{}”?", if name.is_empty() { tr("这台设备", "this device") } else { name }),
                tr("它不能再打开同步的文件夹，以后的改动它也看不到。要再用它，重新登录并在这里允许。", "It can no longer open your synced folders, and won’t see changes from now on. To use it again, sign in there and allow it here.").to_string(),
                tr("移除", "Remove"), true),
            Ask::NewRecovery => (
                tr("导出新的恢复码？", "Export a new recovery code?").to_string(),
                tr("每次导出都会生成一份新的恢复码，之前导出的那份会失效。", "Each export makes a new recovery code, and the one you exported before stops working.").to_string(),
                tr("导出", "Export"), false),
            Ask::PasswordOff => (
                tr("关闭恢复密码？", "Turn off the recovery password?").to_string(),
                tr("关闭后，这个密码就不能再用来找回文件了。恢复码和你的设备不受影响。", "Once it’s off, the password can no longer get your files back. Your recovery code and devices aren’t affected.").to_string(),
                tr("关闭密码", "Turn Off"), false),
            Ask::Recovery { code } => (
                tr("恢复码", "Recovery code").to_string(),
                format!("{code}\n\n{}", tr("所有设备都丢了时，在新设备上用它找回云端的文件。抄下来放在安全的地方，不要给别人看。", "If you ever lose every device, use it on a new one to get your files back from the cloud. Write it down, keep it somewhere safe, and don’t show it to anyone.")),
                tr("复制", "Copy"), false),
            Ask::Clear { name, what, bytes, .. } if what.all() => (
                crate::localized_format!("清除「{}」的历史版本？", "Clear the version history of “{}”?", name),
                crate::localized_format!("云端会只保留这个文件夹现在的文件，旧版本和删掉的文件（{}）会立即删除，无法找回；各设备上的文件不受影响。", "The cloud keeps only the folder’s files as they are now; older versions and deleted files ({}) are removed at once and can’t be restored. Files on your devices are not affected.", size_exact(*bytes)),
                tr("清除历史版本", "Clear History"), true),
            Ask::Clear { name, what, bytes, .. } if what.before.is_some() => (
                crate::localized_format!("清除「{}」{} 天前的历史版本？", "Clear the history of “{}” older than {} days?", name, days(what)),
                crate::localized_format!("{} 天前的旧版本和那时已删除的文件（约 {}）会立即删除，无法找回。最近 {} 天的历史和各设备上的文件不受影响。", "Older versions and files deleted before {} days ago (about {}) are removed at once and can’t be restored. The last {} days of history and the files on your devices stay.", days(what), size_exact(*bytes), days(what)),
                tr("清除", "Clear"), true),
            Ask::Clear { name, what, bytes, .. } if what.internal => (
                crate::localized_format!("清除「{}」索引和设置的历史版本？", "Clear the history of the index and settings of “{}”?", name),
                crate::localized_format!("置顶、评论、格式等记录的旧版本（{}）会立即删除；它们现在的内容不受影响。", "Older versions of pins, comments, formats and similar records ({}) are removed at once; what they hold now stays.", size_exact(*bytes)),
                tr("清除", "Clear"), true),
            Ask::Clear { name, bytes, files, .. } => (
                crate::localized_format!("清除「{}」已删除文件的历史版本？", "Clear the history of files deleted from “{}”?", name),
                crate::localized_count!(*files as usize, "已删除的 {} 个文件在云端的旧版本（{}）会立即删除，无法找回；现有的文件和它们的历史不受影响。", "The versions of {} deleted file kept in the cloud ({}) are removed at once and can’t be restored. The files still there and their history stay.", "The versions of {} deleted files kept in the cloud ({}) are removed at once and can’t be restored. The files still there and their history stay.", files, size_exact(*bytes)),
                tr("清除", "Clear"), true),
            Ask::ClearFile { path, bytes, deleted: true, .. } => (
                crate::localized_format!("永久删除「{}」？", "Delete “{}” permanently?", display_name(path)),
                crate::localized_format!("这个已删除的文件在云端的所有版本（{}）会立即删除，无法找回。", "Every version of this deleted file kept in the cloud ({}) is removed at once and can’t be restored.", size_exact(*bytes)),
                tr("永久删除", "Delete Permanently"), true),
            Ask::ClearFile { path, bytes, versions, .. } => (
                crate::localized_format!("清除「{}」的旧版本？", "Clear the older versions of “{}”?", display_name(path)),
                crate::localized_count!(*versions as usize, "云端只保留它现在的样子，{} 个旧版本（{}）会立即删除，无法找回。", "The cloud keeps it as it is now; its {} older version ({}) is removed at once and can’t be restored.", "The cloud keeps it as it is now; its {} older versions ({}) are removed at once and can’t be restored.", versions, size_exact(*bytes)),
                tr("清除旧版本", "Clear Versions"), true),
            Ask::Purge { name, .. } => (
                crate::localized_format!("永久删除「{}」？", "Delete “{}” permanently?", name),
                tr("云端的这个文件夹和它的历史版本会立即删除，无法找回；各设备上已有的文件不受影响。", "This folder and its version history are deleted from the cloud at once and can’t be restored. Files already on your devices are not affected.").to_string(),
                tr("永久删除", "Delete Permanently"), true),
            Ask::Remove { name, .. } => (
                crate::localized_format!("从云端删除「{}」？", "Remove “{}” from the cloud?", name),
                tr("这个文件夹会从云端移除，30 天内可以在「最近从云端删除」里找回；各设备上已有的文件不受影响。", "The folder leaves the cloud; you can restore it from Recently removed for 30 days. Files already on your devices are not affected.").to_string(),
                tr("从云端删除", "Remove from Cloud"), true),
            Ask::Separate { name, .. } => (
                crate::localized_format!("和云端的「{}」分开？", "Separate from “{}” in the cloud?", name),
                tr("这个文件夹会作为新文件夹重新上传，云端原来那个不变。之前合到一起的文件两边都留着，多余的可以自己删掉。", "This folder goes up to the cloud again as a new folder, and the one there stays as it is. Files put together before stay on both sides; delete any you don’t need.").to_string(),
                tr("分开", "Separate"), false),
            Ask::Namesake { name, files, updated, .. } => (
                crate::localized_format!("云端已有「{}」，要合并吗？", "“{}” is already in the cloud. Merge them?", name),
                crate::localized_count!(*files as usize, "云端的「{}」来自另一台设备，有 {} 个文件，{}更新。合并：两边的文件放在一起，同一个文件两边内容不同的两份都保留；合并前会先给这台电脑上的文件夹存一份，可以撤销。分开：作为两个文件夹各自同步。用云端的：这台电脑上的「{}」移到废纸篓，换成云端那个。",
                    "“{}” in the cloud comes from another device: {} file, changed {}. Merge puts the files of both together, keeping both copies of a file that differs; the folder on this computer is saved first, so you can undo it. Keep Apart syncs them as two folders. Use the Cloud’s moves “{}” on this computer to the Trash and downloads the cloud’s instead.",
                    "“{}” in the cloud comes from another device: {} files, changed {}. Merge puts the files of both together, keeping both copies of a file that differs; the folder on this computer is saved first, so you can undo it. Keep Apart syncs them as two folders. Use the Cloud’s moves “{}” on this computer to the Trash and downloads the cloud’s instead.",
                    name, files, super::ago(*updated), name),
                tr("合并", "Merge"), false),
            Ask::MergeInto { name, lib_name, .. } => (
                crate::localized_format!("把「{}」合并到云端的「{}」？", "Merge “{}” into “{}” in the cloud?", name, lib_name),
                crate::localized_format!("这个文件夹以后和云端的「{}」同步，两边的文件放在一起，同一个文件两边内容不同的两份都保留。合并前会先给它存一份，可以撤销。它原来同步的云端文件夹不变，不需要的话可以在「云端还有…个文件夹」里删掉。",
                    "From now on this folder syncs with “{}” in the cloud, the files of both put together and both copies kept of a file that differs. It’s saved first, so you can undo this. The cloud folder it synced with before stays as it is; remove it under the cloud’s other folders if you don’t need it.", lib_name),
                tr("合并", "Merge"), false),
            Ask::Unsync { name, .. } if crate::cloud::web_client() => (
                crate::localized_format!("取消同步「{}」？", "Stop syncing “{}”?", name),
                tr("这个浏览器里的副本会移除；云端的文件夹不受影响，以后可以再打开。", "The copy in this browser is removed; the folder in the cloud stays as it is, and you can open it again later.").to_string(),
                tr("取消同步", "Stop Syncing"), false),
            Ask::Unsync { name, .. } => (
                crate::localized_format!("取消同步「{}」？", "Stop syncing “{}”?", name),
                tr("这台电脑上的文件都保留，只是不再同步。云端那份也保留，会列在「云端还有…个文件夹」里，随时可以再同步回来，不用的话也可以从那里删掉。", "The files on this computer stay; they just stop syncing. The copy in the cloud stays too, listed under the cloud’s other folders: sync it again any time, or remove it there if you don’t need it.").to_string(),
                tr("取消同步", "Stop Syncing"), false),
        }
    }

    pub fn run(self, cx: &mut App) {
        match self {
            Ask::Clear { lib, what, .. } if what.all() => Cloud::clear_history(&lib, cx),
            Ask::Clear { lib, what, .. } => Cloud::clear_space(&lib, what, cx),
            Ask::ClearFile { lib, path, .. } => Cloud::clear_space(&lib, ClearHistory { paths: vec![path], ..Default::default() }, cx),
            Ask::Purge { lib, .. } => Cloud::purge_library(&lib, cx),
            Ask::Remove { lib, .. } => Cloud::remove_library(&lib, cx),
            Ask::Separate { key, .. } => Cloud::separate(&key, cx),
            Ask::Unsync { key, .. } => Cloud::set_folder(&key, false, cx),
            Ask::Namesake { key, lib, .. } | Ask::MergeInto { key, lib, .. } => Cloud::merge(&key, &lib, cx),
            Ask::RemoveDevice { id, .. } => Cloud::e2ee(crate::cloud::E2eeAct::Remove(id), cx),
            Ask::NewRecovery => Cloud::export_recovery(cx),
            Ask::PasswordOff => {
                let t = Cloud::set_recovery_password(None, cx);
                cx.spawn(async move |cx| if let Err(e) = t.await { cx.update(|cx| crate::cloud::failed(crate::localized_format!("没能关闭恢复密码：{}", "Couldn’t turn off the recovery password: {}", e), cx)); }).detach();
            }
            Ask::Recovery { code } => { cx.write_to_clipboard(ClipboardItem::new_string(code)); Cloud::e2ee(crate::cloud::E2eeAct::Dismiss, cx) }
        }
    }
}

// ---- words

/// A size exact enough to tell two apart: "812 KB", "4.3 MB", "1.24 GB".
pub fn size_exact(n: u64) -> String {
    const K: f64 = 1024.;
    let f = n as f64;
    if n == 0 { "0 KB".into() }
    else if f < K * K { format!("{:.0} KB", (f / K).max(1.)) }
    else if f < 100. * K * K { format!("{:.1} MB", f / K / K) }
    else if f < K * K * K { format!("{:.0} MB", f / K / K) }
    else { format!("{:.2} GB", f / K / K / K) }
}

/// A file as people know it: its name without the folder, a pasted picture's random prefix (`6191bdf9-`) or an
/// attachment's `files/<id>/`, nor a document's extension.
pub fn display_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let in_assets = path.starts_with(".assets/") || path.contains("/.assets/");
    let name = match name.split_once('-') {
        Some((pre, rest)) if in_assets && pre.len() >= 6 && pre.chars().all(|c| c.is_ascii_hexdigit()) && !rest.is_empty() => rest,
        _ => name,
    };
    match fdl_core::shown::kind_of_name(name) { Some(_) if !in_assets => name.rsplit_once('.').map_or(name, |(s, _)| s).to_string(), _ => name.to_string() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Document, Board, Markdown, Picture, Table, File }

fn kind_of(path: &str) -> Kind {
    let lower = path.to_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    let in_assets = path.starts_with(".assets/") || path.contains("/.assets/");
    match ext {
        "sqlite" => Kind::Table,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "heic" | "avif" | "tif" | "tiff" => Kind::Picture,
        "xml" if !in_assets => Kind::Document,
        "md" | "markdown" | "mdown" | "mdx" if !in_assets => Kind::Markdown,
        "excalidraw" if !in_assets => Kind::Board,
        _ => Kind::File,
    }
}

fn kind_icon(k: Kind) -> &'static str {
    match k { Kind::Document => "doc", Kind::Markdown => "doc-md", Kind::Board => "board", Kind::Picture => "image", Kind::Table => "doc-table", Kind::File => "ft-attach" }
}

fn kind_word(k: Kind) -> &'static str {
    match k { Kind::Document | Kind::Markdown => tr("文档", "Document"), Kind::Board => tr("画板", "Board"), Kind::Picture => tr("图片", "Picture"), Kind::Table => tr("数据表", "Data table"), Kind::File => tr("附件", "Attachment") }
}

/// Where a file is in its folder, when not at the top or in the asset folder.
fn place_of(path: &str) -> Option<String> {
    let dir = path.rsplit_once('/').map(|(d, _)| d)?;
    if dir == ".assets" || dir.starts_with(".assets/") || dir.ends_with("/.assets") || dir.contains("/.assets/") { return None }
    Some(dir.to_string())
}

/// "用在《研究地图》", "用在《研究地图》等 3 篇".
fn used_in(users: &[String]) -> Option<String> {
    let first = users.first()?;
    let t = display_name(first);
    Some(if users.len() == 1 { crate::localized_format!("用在《{}》", "Used in “{}”", t) } else { crate::localized_format!("用在《{}》等 {} 篇", "Used in “{}” and {} more", t, users.len() - 1) })
}

// ---- the ⋯ menu

thread_local! {
    /// The ⋯ whose menu is open (the app's `pref_menu`), so its trigger shows it.
    static OPEN: std::cell::RefCell<Option<SharedString>> = const { std::cell::RefCell::new(None) };
}
/// Notes which ⋯ is open before the page is drawn.
pub fn set_open_menu(id: Option<SharedString>) { OPEN.with(|o| *o.borrow_mut() = id) }

/// A row's ⋯: its menu hangs off the button (`design::hang`, the app's `render_pref_menu`), its last item
/// in red when `danger`.
pub fn more(id: impl Into<SharedString>, items: Vec<(String, Act)>, danger: bool, on: &OnAct) -> AnyElement {
    let id: SharedString = id.into();
    let open = OPEN.with(|o| o.borrow().as_ref() == Some(&id));
    let at: std::rc::Rc<Cell<Bounds<Pixels>>> = Default::default();
    let (on, at2, id2) = (on.clone(), at.clone(), id.clone());
    div().relative().flex_none()
        .child(Button::ghost(id.clone()).icon("ellipsis").has_popup().selected(open).tip(tr("更多", "More"), None)
            .on_click(move |_, window, cx| on(Act::Menu { id: id2.clone(), at: at2.get(), items: items.clone(), danger }, window, cx)))
        .child(canvas(move |b, _, _| at.set(b), |_, _, _, _| {}).absolute().inset_0())
        .children(crate::devtools::anchor_probe(id))
        .into_any_element()
}

// ---- the account's bar

thread_local! {
    /// 云空间's ❓ is open, and where it was last drawn (its popover hangs off it).
    static HELP: Cell<(bool, Bounds<Pixels>)> = const { Cell::new((false, Bounds { origin: Point { x: Pixels::ZERO, y: Pixels::ZERO }, size: Size { width: Pixels::ZERO, height: Pixels::ZERO } })) };
}

/// What 云空间 is, for anyone who takes it for Google's (Drive) or Apple's: one line each.
fn help_lines(quota: u64) -> Vec<String> {
    vec![
        tr("云空间在 Quiet 自己的服务器上，和 Google 云端硬盘、iCloud 的空间无关。", "Cloud storage is on Quiet’s own servers, apart from Google Drive or iCloud.").to_string(),
        tr("Google、Apple 账号只用来登录。", "Your Google or Apple account is only for signing in.").to_string(),
        tr("用量算的是当前文件（含图片、附件和回收站）和历史版本，同样的内容只算一次。", "It counts your current files, images, attachments and the Trash included, and their version history; the same content counts once.").to_string(),
        crate::localized_format!("免费提供 {}。", "{} comes free.", size(quota)),
    ]
}

/// 云空间's ❓: hovered, the tooltip says what it is; pressed (a phone's only way), a popover hung off it does.
fn help(quota: u64) -> AnyElement {
    let (open, at) = HELP.get();
    let lines = help_lines(quota);
    let mut b = Button::ghost("sync-space-help").sized(ButtonSize::Xs).icon("circle-question").has_popup().selected(open)
        .on_click(move |_, window, cx| { cx.stop_propagation(); HELP.set((!open, HELP.get().1)); window.refresh() });
    if !open && !cfg!(mobile) && !crate::cloud::sync_first() { b = b.tip(&lines.join("\n"), None) }
    let pop = open.then(|| {
        let (pos, corner) = crate::design::hang(at, crate::design::Align::Start, None);
        gpui::deferred(gpui::anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin())
            .child(crate::design::Popover::new("sync-space-help-pop").padded().w(px(300.)).gap(px(6.))
                .on_mouse_down_out(|_, window, _| { HELP.set((false, HELP.get().1)); window.refresh() })
                .children(lines.into_iter().map(|l| div().w_full().min_w_0().text_size(px(geo().text)).line_height(px(geo().text * 1.5)).child(l)))))
            .with_priority(2)
    });
    div().relative().flex_none().my(px(-4.))
        .child(b)
        .child(gpui::canvas(|b, _, _| HELP.set((HELP.get().0, b)), |_, _, _, _| {}).absolute().inset_0())
        .children(pop)
        .children(crate::devtools::anchor_probe("sync-space-help".to_string()))
        .into_any_element()
}

/// Shades of the foreground for the folders' parts of the bar, the largest first (shadcn's charts are one hue too in Nova's neutral).
const SHADES: [f32; 5] = [1.0, 0.72, 0.52, 0.38, 0.27];

/// The account's space under its card's name: used of all, the bar split by folder (current files) and
/// version history, a legend, what is left; nearly full or full, a notice saying what to do.
pub fn usage(u: &Usage, sp: Option<&fdl_core::remote::cloud::api::Space>, warn: bool, manage: Option<AnyElement>) -> Div {
    let g = geo();
    let q = u.quota.max(1) as f32;
    let used = u.current + u.history;
    let share = used as f32 / q;
    let mut parts: Vec<(Hsla, String, u64)> = vec![];
    match sp {
        Some(sp) => {
            // Each folder's current files, as a share of the account's own count (a file in two folders is stored once).
            let mut libs: Vec<&LibrarySpace> = sp.libraries.iter().filter(|l| l.current.bytes > 0).collect();
            libs.sort_by_key(|a| std::cmp::Reverse(a.current.bytes));
            let scale = stored_share(u, sp);
            for (i, l) in libs.iter().enumerate() {
                let c = if i < SHADES.len() - 1 { alpha(color::primary(), SHADES[i]) } else { alpha(color::primary(), SHADES[SHADES.len() - 1]) };
                parts.push((c, l.name.clone(), (l.current.bytes as f64 * scale) as u64));
            }
            let gone: u64 = sp.deleted.iter().map(|l| l.current.bytes).sum();
            if gone > 0 { parts.push((alpha(color::primary(), 0.2), tr("已从云端删除", "Removed from the cloud").into(), (gone as f64 * scale) as u64)) }
        }
        None => parts.push((color::primary(), tr("当前文件", "Current files").into(), u.current)),
    }
    // What no version holds yet (an encryption's copy on its way up, an upload cut short) apart from older versions:
    // counted with them, it read as history far past what the folders' rows show (a 1 GB folder being encrypted).
    let pending = u.pending.min(u.history);
    parts.push((alpha(color::warning(), 0.7), tr("历史版本", "Version history").into(), u.history - pending));
    if pending > 0 { parts.push((alpha(color::warning(), 0.35), tr("未完成的上传", "Unfinished uploads").into(), pending)) }
    // What is free: the bar's track and its legend dot, a grey that stands out on the card (light and dark; the dot 3:1 or more).
    let (track, free) = (color::ring(), color::muted_foreground());
    let bar = div().w_full().h(px(8.)).rounded_full().bg(track).overflow_hidden().flex()
        .children(parts.iter().filter(|p| p.2 > 0).map(|(c, _, b)| div().h_full().w(relative((*b as f32 / q).clamp(0., 1.))).bg(*c)));
    let legend = |c: Hsla, label: String| div().flex().items_center().gap(px(6.)).child(div().size(px(8.)).rounded_full().bg(c)).child(label);
    let left = u.quota.saturating_sub(used);
    let warn = if !warn { None } else if share >= 1. {
        Some(tr("云端空间已满，新的改动只留在这台设备上。清除历史版本或下面的快速释放能马上腾出空间。", "Your cloud storage is full, so new changes stay on this device. Clearing version history or anything under Free up space makes room at once."))
    } else if share >= 0.8 {
        Some(tr("云端空间快满了。清除历史版本或下面的快速释放能马上腾出空间。", "Your cloud storage is almost full. Clearing version history or anything under Free up space makes room at once."))
    } else { None };
    let used_text = || div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(if share >= 0.8 { color::warning_foreground() } else { color::muted_foreground() })
        .child(crate::localized_format!("已用 {} / {}（{}%）", "{} of {} used ({}%)", size_exact(used), size(u.quota), (share * 100.).round().min(999.) as u32));
    // The name and its ❓ keep their width (squeezed, the ❓ lay over 已用); a phone puts 已用 on a line of its own.
    let title = div().flex_none().flex().items_center().gap(px(4.))
        .child(div().text_size(px(g.text)).line_height(px(g.text * 1.375)).text_color(color::foreground()).child(tr("云空间", "Cloud storage")))
        .child(help(u.quota));
    let narrow = cfg!(mobile);
    div().w_full().flex().flex_col().gap(px(10.))
        .child(div().flex().items_center().gap(px(12.))
            .child(title)
            .child(div().flex_1().min_w_0().flex().justify_end().when(!narrow, |d| d.child(used_text())))
            .children(manage.map(|m| div().flex_none().my(px(-4.)).child(m))))
        .when(narrow, |d| d.child(div().mt(px(-6.)).child(used_text())))
        .child(bar)
        .child(div().flex().flex_wrap().gap_x(px(16.)).gap_y(px(4.)).text_size(px(g.text_xs)).line_height(px(16.)).text_color(color::muted_foreground())
            .children(parts.iter().filter(|p| p.2 > 0 || sp.is_none()).map(|(c, name, b)| legend(*c, format!("{name} {}", size_exact(*b)))))
            .child(legend(free, crate::localized_format!("可用 {}", "Free {}", size_exact(left)))))
        .when(pending > 0, |d| d.child(div().text_size(px(g.text_xs)).line_height(px(16.)).text_color(color::muted_foreground())
            .child(crate::ui::ui_para(SharedString::from(tr("「未完成的上传」已经传到云端，但还没进入任何版本，比如正在加密的文件夹先传上来的加密副本：加密完成后它算作当前文件，原来未加密的那份随即删除。一周内没用上的会自动清理。", "Unfinished uploads are in the cloud but not in any version yet, such as the encrypted copy of a folder being encrypted: once that finishes it counts as current files and the unencrypted copy is deleted. Anything not used within a week is cleared automatically."))))))
        .children(warn.map(|w| Notice::new(w.to_string())))
}

/// What of a folder's own count the account stores: a file in two places (or two folders) is stored once, so
/// the folders' current files add up to more than the account's; each is scaled down alike, so the bar's parts,
/// the folders' rows and the account's total agree.
pub fn stored_share(u: &Usage, sp: &fdl_core::remote::cloud::api::Space) -> f64 {
    let sum: u64 = sp.libraries.iter().chain(&sp.deleted).map(|l| l.current.bytes).sum();
    if sum > u.current && sum > 0 { u.current as f64 / sum as f64 } else { 1. }
}

// ---- the section

/// 云端空间 under the account: while counting a spinner; then 快速释放 and each folder.
pub fn space(v: &SpaceView, s: &CloudStatus, on: &OnAct) -> Vec<Div> {
    let g = geo();
    let Some(sp) = &v.space else {
        let wait = div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(8.)).text_size(px(g.text)).text_color(color::muted_foreground())
            .child(Spinner::new(14.).id("sync-space-spin")).child(tr("正在统计…", "Counting…")).into_any_element();
        return vec![group("sync-space", Some(tr("云端空间", "Cloud storage")), vec![wait])];
    };
    let mut out = vec![];
    out.push(quick(v, sp, s, on));
    if !sp.libraries.is_empty() {
        let rows = sp.libraries.iter().map(|l| folder(l, v, s, on).into_any_element()).collect();
        out.push(group("sync-space", Some(tr("各文件夹在云端", "Folders in the cloud")), rows));
    }
    out
}

/// The folder here that syncs with library `id`, if any.
fn here<'a>(s: &'a CloudStatus, id: &str) -> Option<&'a FolderSync> { s.folders.iter().find(|f| f.library.as_deref() == Some(id)) }

/// The web has no files of its own to look in; a phone and a computer do.
fn local() -> bool { !crate::cloud::web_client() }

/// 快速释放: what frees space now, the most first, each with how much and one button.
fn quick(v: &SpaceView, sp: &fdl_core::remote::cloud::api::Space, s: &CloudStatus, on: &OnAct) -> Div {
    let mut items: Vec<(u64, AnyElement)> = vec![];
    let row = |id: String, title: String, desc: String, label: &str, act: Act, busy: bool| div().w_full().child(Item::new(title).description(Some(desc))
        .child(Button::outline(SharedString::from(id)).sized(ButtonSize::Sm).label(label.to_string()).disabled(busy).on_click(send(on, act)))).into_any_element();
    for l in &sp.libraries {
        let busy = v.busy.as_deref() == Some(l.id.as_str());
        let f = here(s, &l.id);
        if let Some(f) = f && l.types.trash.bytes > 0 {
            items.push((l.types.trash.bytes, row(format!("sync-quick-trash-{}", l.id), tr("回收站", "Trash").into(),
                format!("{} · {}", l.name, crate::localized_count!(l.types.trash.files as usize, "{} 个文件 · 可省 {}", "{} file · frees {}", "{} files · frees {}", count(l.types.trash.files), size_exact(l.types.trash.bytes))),
                tr("清空…", "Empty…"), Act::EmptyTrashOf(f.key.clone(), f.name.clone()), false)));
        }
        if let Some((_, files)) = v.unused.get(&l.id) && !files.is_empty() {
            let bytes: u64 = files.iter().map(|(_, n)| n).sum();
            items.push((bytes, row(format!("sync-quick-unused-{}", l.id), tr("没用到的图片和附件", "Unused pictures and attachments").into(),
                format!("{} · {}", l.name, crate::localized_count!(files.len(), "{} 个文件 · 可省 {} · 移出后保留 7 天", "{} file · frees {} · kept 7 days after", "{} files · frees {} · kept 7 days after", files.len(), size_exact(bytes))),
                tr("清理…", "Clean Up…"), Act::CleanUnused(l.id.clone()), false)));
        }
        if l.history_deleted.bytes > 0 {
            let what = ClearHistory { deleted: true, ..Default::default() };
            items.push((l.history_deleted.bytes, row(format!("sync-quick-deleted-{}", l.id), tr("已删除文件的历史版本", "History of deleted files").into(),
                format!("{} · {}", l.name, crate::localized_count!(l.history_deleted.files as usize, "{} 个文件 · 可省 {}", "{} file · frees {}", "{} files · frees {}", count(l.history_deleted.files), size_exact(l.history_deleted.bytes))),
                tr("清除…", "Clear…"), Act::Ask(Ask::Clear { lib: l.id.clone(), name: l.name.clone(), what, bytes: l.history_deleted.bytes, files: l.history_deleted.files }), busy)));
        }
        // the oldest that frees anything worth it: older than 30 days, else a week
        let (days, bytes) = if l.history_age.d30 > 0 { (30, l.history_age.d30) } else { (7, l.history_age.d7) };
        if bytes > 0 && bytes + 1024 < l.history.bytes.max(1) + 1024 {
            let what = ClearHistory { before: Some(crate::time::now_ms().saturating_sub(days * 86_400_000)), ..Default::default() };
            items.push((bytes, row(format!("sync-quick-age-{}", l.id), crate::localized_format!("{} 天前的历史版本", "History older than {} days", days),
                format!("{} · {}", l.name, crate::localized_format!("约可省 {} · 最近的历史保留", "frees about {} · recent history stays", size_exact(bytes))),
                tr("清除…", "Clear…"), Act::Ask(Ask::Clear { lib: l.id.clone(), name: l.name.clone(), what, bytes, files: 0 }), busy)));
        }
    }
    items.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut rows: Vec<AnyElement> = items.into_iter().take(6).map(|(_, r)| r).collect();
    if rows.is_empty() {
        let g = geo();
        rows.push(div().w_full().px(px(g.item_px)).py(px(g.item_py)).text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground())
            .child(tr("没有可以马上清理的内容。回收站已空，也没有可清除的旧版本。", "Nothing to clean up right now: the Trash is empty and there are no old versions to clear.")).into_any_element());
    }
    group("sync-space-quick", Some(tr("快速释放", "Free up space")), rows)
}

/// One folder in the cloud: name, what it holds; ⋯ (清除历史版本 by time, its deleted files', 清空回收站,
/// 检查未使用资源); clicked, its list under it.
fn folder(l: &LibrarySpace, v: &SpaceView, s: &CloudStatus, on: &OnAct) -> Div {
    let g = geo();
    let sp = v.space.as_ref();
    let id = format!("sync-space-{}", l.id);
    let busy = v.busy.as_deref() == Some(l.id.as_str());
    let open = v.open.as_ref().filter(|o| o.library == l.id);
    let f = here(s, &l.id);
    let t = &l.types;
    // a service before the lists (`types` left out, or the list's route missing): totals and clearing all of it only
    let detail = detailed(l, open);
    let open = open.filter(|_| detail);
    let mut parts = vec![];
    for (a, w) in [(t.documents, tr("文档", "Documents")), (t.pictures, tr("图片", "Pictures")), (t.files, tr("附件", "Attachments")), (t.tables, tr("数据表", "Data tables")), (t.trash, tr("回收站", "Trash"))] {
        if a.bytes > 0 { parts.push(format!("{w} {}", size_exact(a.bytes))) }
    }
    // a service before the types: the kinds it has
    if parts.is_empty() && l.current.bytes > 0 { parts.push(crate::localized_format!("当前文件 {}", "Current files {}", size_exact(l.current.bytes))) }
    if l.history.bytes > 0 { parts.push(crate::localized_format!("历史版本 {}", "Version history {}", size_exact(l.history.bytes))) }
    // its files as the account stores them (the same contents once), as the bar on top counts them
    let share = sp.map_or(1., |sp| stored_share(&sp.usage, sp));
    let stored = (l.current.bytes as f64 * share) as u64;
    if stored + 1024 < l.current.bytes { parts.push(crate::localized_format!("相同内容只存一份，实占 {}", "the same contents stored once: {} in all", size_exact(stored))) }
    let ago = |d: u64| ClearHistory { before: Some(crate::time::now_ms().saturating_sub(d * 86_400_000)), ..Default::default() };
    let mut items: Vec<(String, Act)> = vec![];
    if let Some(f) = f.filter(|_| local()) { items.push((tr("检查未使用资源", "Check for Unused Assets").into(), Act::CheckUnused(f.key.clone()))) }
    if let Some(f) = f && t.trash.files > 0 { items.push((tr("清空回收站…", "Empty Trash…").into(), Act::EmptyTrashOf(f.key.clone(), f.name.clone()))) }
    for (d, b) in [(90, l.history_age.d90), (30, l.history_age.d30), (7, l.history_age.d7)] {
        if b > 0 { items.push((crate::localized_format!("清除 {} 天前的历史版本…", "Clear History Older Than {} Days…", d), Act::Ask(Ask::Clear { lib: l.id.clone(), name: l.name.clone(), what: ago(d), bytes: b, files: 0 }))) }
    }
    if l.history_deleted.bytes > 0 { items.push((tr("清除已删除文件的历史版本…", "Clear History of Deleted Files…").into(), Act::Ask(Ask::Clear { lib: l.id.clone(), name: l.name.clone(), what: ClearHistory { deleted: true, ..Default::default() }, bytes: l.history_deleted.bytes, files: l.history_deleted.files }))) }
    let danger = l.history.bytes > 0;
    if danger { items.push((tr("清除全部历史版本…", "Clear All Version History…").into(), Act::Ask(Ask::Clear { lib: l.id.clone(), name: l.name.clone(), what: ClearHistory::default(), bytes: l.history.bytes, files: l.history.files }))) }
    let total = stored + l.history.bytes;
    let quota = sp.map_or(total, |sp| sp.usage.quota).max(1) as f32;
    let head = div().id(SharedString::from(format!("{id}-head"))).w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(10.))
        .relative().children(crate::devtools::anchor_probe(format!("space-open-{}", l.name)))
        .when(detail, |d| d.cursor_pointer().on_click({ let (on, lib) = (on.clone(), l.id.clone()); move |_, w, cx| on(Act::SpaceOpen(lib.clone()), w, cx) }))
        .child(div().flex_none().size(px(16.)).when(detail, |d| d.child(icon(if open.is_some() { "chevron-down" } else { "chevron-right" }, 16., color::muted_foreground()))))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().flex().items_baseline().justify_between().gap(px(12.))
                .child(div().flex_1().min_w_0().truncate().text_size(px(g.text)).line_height(px(g.text * 1.375)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(crate::ui::ui_text(l.name.clone())))
                .child(div().flex_none().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::foreground()).child(size_exact(total))))
            .child(div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground()).child(crate::ui::ui_para(parts.join(" · "))))
            .when(!detail, |d| d.child(div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground()).child(tr("文件明细、重复文件和按时间清除在服务器更新后可用", "File details, duplicates and clearing by date come with a server update"))))
            .child(div().pt(px(4.)).w_full().h(px(4.)).flex().child(div().w_full().h(px(4.)).rounded_full().bg(color::muted()).overflow_hidden().flex()
                // against the account's quota, as the bar on top: a small folder's is short
                .child(div().h_full().w(relative((stored as f32 / quota).clamp(0., 1.))).bg(color::primary()))
                .child(div().h_full().w(relative((l.history.bytes as f32 / quota).clamp(0., 1.))).bg(alpha(color::warning(), 0.7))))))
        .when(busy, |d| d.child(Spinner::new(14.).id(SharedString::from(format!("{id}-spin")))))
        .when(!items.is_empty(), |d| d.child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(more(format!("{id}-more"), items, danger, on))));
    div().w_full().flex().flex_col().child(head).children(open.map(|o| list(l, o, f, on)))
}

/// Whether the service lists a folder's files (and clears by time or file): `types` sent, the list's route there.
pub fn detailed(l: &LibrarySpace, open: Option<&SpaceOpen>) -> bool { l.types.known && !open.is_some_and(|o| o.unsupported) }

/// An open folder's list: 文件 / 历史版本 / 重复, the type and the order, the rows, 查看全部.
fn list(l: &LibrarySpace, o: &SpaceOpen, f: Option<&FolderSync>, on: &OnAct) -> Div {
    let g = geo();
    let id = format!("sync-space-{}", l.id);
    let (lst, kind, sort) = (o.list, o.kind, o.sort);
    let seg = |n: usize, label: String, to: SpaceList| Segment::new((SharedString::from(format!("{id}-view")), n), label).selected(lst == to)
        .on_click({ let on = on.clone(); move |_, w, cx| on(Act::SpaceList(to, if to == SpaceList::Duplicates { None } else { kind }, if to == SpaceList::History || sort != SpaceSort::Versions { sort } else { SpaceSort::Size }), w, cx) });
    let views = Segmented::new().named(SharedString::from(format!("{id}-views")))
        .child(seg(0, tr("文件", "Files").into(), SpaceList::Files))
        .child(seg(1, tr("历史版本", "History").into(), SpaceList::History))
        .child(seg(2, if l.duplicates.groups > 0 { crate::localized_format!("重复 {}", "Duplicates {}", l.duplicates.groups) } else { tr("重复", "Duplicates").into() }, SpaceList::Duplicates));
    let kinds = [(None, tr("全部", "All")), (Some(SpaceType::Pictures), tr("图片", "Pictures")), (Some(SpaceType::Files), tr("附件", "Attachments")), (Some(SpaceType::Documents), tr("文档", "Documents")), (Some(SpaceType::Tables), tr("数据表", "Data tables"))];
    let kind_label = kinds.iter().find(|k| k.0 == kind).map_or(tr("全部", "All"), |k| k.1);
    let sorts: Vec<(SpaceSort, &str)> = [(SpaceSort::Size, tr("按大小", "By size")), (SpaceSort::Name, tr("按名称", "By name")), (SpaceSort::Time, tr("按修改时间", "By date changed"))].into_iter()
        .chain((lst == SpaceList::History).then_some((SpaceSort::Versions, tr("按版本数", "By versions")))).collect();
    let sort_label = sorts.iter().find(|s| s.0 == sort).map_or(tr("按大小", "By size"), |s| s.1);
    let pick = |pid: String, label: &str, items: Vec<(String, Act)>| {
        let at: std::rc::Rc<Cell<Bounds<Pixels>>> = Default::default();
        let (on, at2, id2) = (on.clone(), at.clone(), SharedString::from(pid.clone()));
        let open = OPEN.with(|o| o.borrow().as_deref() == Some(pid.as_str()));
        div().relative().flex_none()
            .child(Button::ghost(SharedString::from(pid)).sized(ButtonSize::Sm).label(label.to_string()).icon_end("chevron-down").has_popup().selected(open)
                .on_click(move |_, w, cx| on(Act::Menu { id: id2.clone(), at: at2.get(), items: items.clone(), danger: false }, w, cx)))
            .child(canvas(move |b, _, _| at.set(b), |_, _, _, _| {}).absolute().inset_0())
    };
    let controls = div().w_full().flex().flex_wrap().items_center().gap(px(8.)).child(div().relative().child(views).children(crate::devtools::anchor_probe("space-views"))).child(div().flex_1())
        .when(lst != SpaceList::Duplicates, |d| d
            .child(pick(format!("{id}-kind"), kind_label, kinds.iter().map(|(k, w)| (w.to_string(), Act::SpaceList(lst, *k, sort))).collect()))
            .child(pick(format!("{id}-sort"), sort_label, sorts.iter().map(|(s2, w)| (w.to_string(), Act::SpaceList(lst, kind, *s2))).collect())));
    let mut rows: Vec<AnyElement> = vec![];
    let mut last_group: Option<&str> = None;
    for it in &o.items {
        if lst == SpaceList::Duplicates && it.group.as_deref() != last_group {
            last_group = it.group.as_deref();
            rows.push(div().w_full().pt(px(6.)).text_size(px(g.text_xs)).line_height(px(16.)).text_color(color::muted_foreground())
                .child(crate::localized_count!(it.copies as usize, "{} 份相同内容 · 各 {} · 云端只存一份", "{} copy of the same contents · {} each · stored once in the cloud", "{} copies of the same contents · {} each · stored once in the cloud", it.copies, size_exact(it.size))).into_any_element());
        }
        rows.push(file_row(l, o, it, f, on).into_any_element());
    }
    let empty = o.items.is_empty() && !o.loading;
    if empty {
        rows.push(div().w_full().py(px(8.)).text_size(px(g.text)).text_color(color::muted_foreground()).child(match lst {
            SpaceList::Files => tr("没有这类文件。", "No files of this kind."),
            SpaceList::History => tr("没有占空间的旧版本。", "No older versions taking up space."),
            SpaceList::Duplicates => tr("没有内容相同的文件。", "No files with the same contents."),
        }).into_any_element());
    }
    // what is never listed, as one row each: 索引和设置 (with its history), the 回收站
    if kind.is_none() && lst != SpaceList::Duplicates {
        let (amt, hist) = (l.types.internal, l.history_internal);
        let show = match lst { SpaceList::Files => amt.bytes > 0, _ => hist.bytes > 0 };
        if show {
            let right = if lst == SpaceList::Files { amt.bytes } else { hist.bytes };
            let act = (hist.bytes > 0).then(|| more(format!("{id}-internal-more"), vec![(tr("清除它们的历史版本…", "Clear Their History…").into(),
                Act::Ask(Ask::Clear { lib: l.id.clone(), name: l.name.clone(), what: ClearHistory { internal: true, ..Default::default() }, bytes: hist.bytes, files: hist.files }))], true, on));
            rows.push(plain_row(format!("{id}-internal"), "settings-gear", tr("索引和设置", "Index and settings").into(),
                tr("Quiet 记下的置顶、评论、格式等信息", "Pins, comments, formats and similar records Quiet keeps").into(), size_exact(right), act).into_any_element());
        }
        if lst == SpaceList::Files && l.types.trash.bytes > 0 {
            let act = f.map(|f| more(format!("{id}-trash-more"), vec![(tr("清空回收站…", "Empty Trash…").into(), Act::EmptyTrashOf(f.key.clone(), f.name.clone()))], true, on));
            rows.push(plain_row(format!("{id}-trash"), "bin", tr("回收站", "Trash").into(),
                crate::localized_count!(l.types.trash.files as usize, "{} 个文件", "{} file", "{} files", count(l.types.trash.files)), size_exact(l.types.trash.bytes), act).into_any_element());
        }
    }
    let shown = o.items.len() as u64;
    let footer = if o.loading {
        Some(div().flex().items_center().gap(px(8.)).text_size(px(g.text)).text_color(color::muted_foreground()).child(Spinner::new(14.).id(SharedString::from(format!("{id}-loading")))).child(tr("正在载入…", "Loading…")).into_any_element())
    } else if shown < o.total {
        let label = if o.all { crate::localized_format!("再显示 {} 个", "Show {} more", (o.total - shown).min(crate::cloud::ui::space::PAGE)) } else { crate::localized_format!("查看全部（{}）", "View all ({})", o.total) };
        Some(Button::ghost(SharedString::from(format!("{id}-all"))).sized(ButtonSize::Sm).label(label).on_click(send(on, Act::SpaceMore)).into_any_element())
    } else { None };
    div().w_full().pl(px(g.item_px + 26.)).pr(px(g.item_px)).pb(px(g.item_py)).flex().flex_col().gap(px(4.))
        .child(controls)
        .child(div().w_full().flex().flex_col().children(rows))
        .children(footer.map(|f| div().flex().child(f)))
}

/// How many rows 再显示 adds (the backend's page).
pub const PAGE: u64 = 50;

/// A row of a list: picture or kind, the name, a line under it, the size, ⋯.
fn plain_row(id: String, glyph: &str, name: String, line: String, right: String, act: Option<AnyElement>) -> Stateful<Div> {
    let g = geo();
    div().id(SharedString::from(id)).w_full().py(px(6.)).flex().items_center().gap(px(10.))
        .child(div().size(px(32.)).flex_none().rounded(px(6.)).bg(color::muted()).flex().items_center().justify_center().child(icon(glyph, 16., color::muted_foreground())))
        .child(text_cell(name, line))
        .child(div().flex_none().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::foreground()).child(right))
        .child(div().w(px(28.)).flex_none().children(act))
}

fn text_cell(name: String, line: String) -> Div {
    let g = geo();
    div().flex_1().min_w_0().flex().flex_col()
        .child(div().truncate().text_size(px(g.text)).line_height(px(g.text * 1.375)).text_color(color::foreground()).child(crate::ui::ui_text(name)))
        .child(div().truncate().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground()).child(crate::ui::ui_text(line)))
}

fn file_row(l: &LibrarySpace, o: &SpaceOpen, it: &SpaceFile, f: Option<&FolderSync>, on: &OnAct) -> Stateful<Div> {
    let g = geo();
    let k = kind_of(&it.path);
    let users: &[String] = o.users.get(&it.path).map(Vec::as_slice).unwrap_or(&[]);
    let has = o.here.contains(&it.path);
    let mut line: Vec<String> = vec![];
    match o.list {
        SpaceList::History if it.deleted => line.push(crate::localized_format!("已删除 · 最后一版 {}", "Deleted · last version {}", size_exact(it.size))),
        SpaceList::History => line.push(crate::localized_format!("现在 {}", "Now {}", size_exact(it.size))),
        _ => match used_in(users) {
            Some(u) => line.push(u),
            // a picture or an attachment no document of the folder here names
            None if o.root.is_some() && matches!(k, Kind::Picture | Kind::File) && (it.path.starts_with(".assets/") || it.path.contains("/.assets/")) => line.push(tr("没有文档用到", "Not used in any document").into()),
            None => line.push(kind_word(k).to_string()),
        },
    }
    if let Some(p) = place_of(&it.path) { line.push(p) }
    if it.versions > 0 && o.list != SpaceList::Duplicates { line.push(crate::localized_count!(it.versions as usize, "{} 个旧版本", "{} older version", "{} older versions", it.versions)) }
    if o.list == SpaceList::Files && it.history_bytes > 0 { line.push(crate::localized_format!("旧版本 {}", "versions {}", size_exact(it.history_bytes))) }
    if it.time > 0 { line.push(ago(it.time)) }
    let right = if o.list == SpaceList::History { it.history_bytes } else { it.size };
    // ⋯: open what uses it, show it in the file manager, let its history go (or bring a deleted one back)
    let mut items: Vec<(String, Act)> = vec![];
    if let Some(f) = f {
        if matches!(k, Kind::Document | Kind::Markdown | Kind::Board | Kind::Table) && !it.deleted && has { items.push((tr("打开", "Open").into(), Act::OpenFile(f.key.clone(), it.path.clone()))) }
        for u in users.iter().take(3) { items.push((crate::localized_format!("打开《{}》", "Open “{}”", display_name(u)), Act::OpenFile(f.key.clone(), u.clone()))) }
        if has && local() && !crate::cloud::sync_first() { items.push((crate::local_folders::show_in_files().to_string(), Act::Reveal(f.key.clone(), it.path.clone()))) }
        if it.deleted && local() { items.push((tr("恢复到原处", "Restore").into(), Act::RestoreFile(l.id.clone(), it.path.clone()))) }
    }
    let danger = it.history_bytes > 0;
    if danger {
        let label = if it.deleted { tr("永久删除…", "Delete Permanently…").into() } else { tr("清除旧版本…", "Clear Older Versions…").into() };
        items.push((label, Act::Ask(Ask::ClearFile { lib: l.id.clone(), path: it.path.clone(), bytes: it.history_bytes, versions: it.versions, deleted: it.deleted })));
    }
    let lead: AnyElement = match (&o.root, k == Kind::Picture && has && !it.path.to_lowercase().ends_with(".svg")) {
        (Some(root), true) => div().size(px(32.)).flex_none().rounded(px(6.)).overflow_hidden().bg(color::muted())
            .child(img(std::path::PathBuf::from(root).join(&it.path)).size(px(32.)).object_fit(ObjectFit::Cover)).into_any_element(),
        _ => div().size(px(32.)).flex_none().rounded(px(6.)).bg(color::muted()).flex().items_center().justify_center().child(icon(kind_icon(k), 16., color::muted_foreground())).into_any_element(),
    };
    let id = SharedString::from(format!("sync-space-file-{}-{}", o.list.key(), it.path));
    div().id(id.clone()).w_full().py(px(6.)).flex().items_center().gap(px(10.))
        .child(lead)
        .child(text_cell(display_name(&it.path), line.join(" · ")))
        .child(div().flex_none().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::foreground()).child(size_exact(right)))
        .child(div().w(px(28.)).flex_none().when(!items.is_empty(), |d| d.child(more(format!("{id}-more"), items, danger, on))))
}

#[cfg(test)]
mod tests {
    use super::{detailed, display_name, place_of, size_exact};
    use fdl_core::remote::cloud::{api::{LibrarySpace, Space}, status::SpaceOpen};

    /// A service before 云端空间's lists (2026-12-09): its space has no `types`, and a list's route answers 404.
    /// The folders keep their totals and 清除全部历史版本, without the lists or anything that clears by time or file.
    #[test]
    fn an_older_service_shows_totals_only() {
        let old: Space = serde_json::from_str(r#"{"usage":{"current":10,"history":5,"quota":100},"libraries":[{"id":"l","name":"Notes","current":{"bytes":10,"files":1},"kinds":{"documents":{"bytes":10,"files":1},"attachments":{"bytes":0,"files":0},"trash":{"bytes":0,"files":0},"other":{"bytes":0,"files":0}},"history":{"bytes":5,"files":2}}]}"#).unwrap();
        let l: &LibrarySpace = &old.libraries[0];
        assert!(!l.types.known && !detailed(l, None));
        assert_eq!((l.history_age.d7, l.history_deleted.bytes, l.duplicates.groups), (0, 0, 0));
        let new: Space = serde_json::from_str(r#"{"usage":{"current":10,"history":5,"quota":100},"libraries":[{"id":"l","name":"Notes","current":{"bytes":10,"files":1},"kinds":{"documents":{"bytes":10,"files":1},"attachments":{"bytes":0,"files":0},"trash":{"bytes":0,"files":0},"other":{"bytes":0,"files":0}},"history":{"bytes":5,"files":2},"types":{"documents":{"bytes":10,"files":1}}}]}"#).unwrap();
        let l = &new.libraries[0];
        assert!(l.types.known && detailed(l, None));
        // the types sent but the list's route missing (a 404 seen once): the folder stops asking
        assert!(!detailed(l, Some(&SpaceOpen { library: "l".into(), unsupported: true, ..Default::default() })));
        // and a status written and read back keeps telling them apart
        let back: Space = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert!(!back.libraries[0].types.known);
    }

    #[test]
    fn files_are_named_as_people_know_them() {
        assert_eq!(display_name(".assets/6191bdf9-atlas-research-map.png"), "atlas-research-map.png");
        assert_eq!(display_name(".assets/board-merian.png"), "board-merian.png");
        assert_eq!(display_name("方案/周报.xml"), "周报");
        assert_eq!(display_name("读书.md"), "读书");
        assert_eq!(display_name(".assets/files/a1b2c3/报告.pdf"), "报告.pdf");
        assert_eq!(display_name(".assets/0c5e2a77.sqlite"), "0c5e2a77.sqlite");
        assert_eq!(place_of("方案/周报.xml").as_deref(), Some("方案"));
        assert_eq!(place_of(".assets/x.png"), None);
        assert_eq!(size_exact(4_500_000), "4.3 MB");
        assert_eq!(size_exact(4_400_000), "4.2 MB");
        assert_eq!(size_exact(812 * 1024), "812 KB");
    }
}
