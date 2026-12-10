//! 图片与附件 (#586): what a top-level folder's asset folder holds — the pictures pasted, dropped or
//! picked into its documents and the files attached to them — in a dialog, as 所有评论 is: 全部 /
//! 图片 / 附件 / 未被引用 above, then a grid of cards, newest first, each with its picture or kind,
//! its size and the documents using it (a click opens the first). 未被引用 is the unused-asset sweep's
//! answer (#237: the 回收站 and the history count as using a file), and 移出未被引用的文件 hands those
//! to its confirm. The files stay where they are (the folder stays self-contained); this is a way to
//! see them, not a place they move to.

use crate::app::Workspace;
use crate::design::{Button, ButtonSize, Dialog, Segment, Segmented, color, scrim};
use crate::settings::tr;
use crate::ui::TipExt as _;
use fdl_core::asset_users::AssetFile;
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashSet;
use std::path::PathBuf;

/// Cards drawn at first, and added by each 显示更多: a folder of thousands of screenshots opens quickly.
const PAGE: usize = 120;
const CARD: f32 = 132.;

pub struct AssetsPage {
    pub key: String,
    pub root: PathBuf,
    pub name: String,
    pub files: Vec<Item>,
    /// The sweep's answer once it is in: the names nothing uses, or why it couldn't tell.
    pub unused: Option<Result<HashSet<String>, String>>,
    /// 0 全部, 1 图片, 2 附件, 3 未被引用.
    pub filter: usize,
    pub shown: usize,
    pub scroll: ScrollHandle,
}

pub struct Item {
    pub file: AssetFile,
    pub picture: bool,
    /// The documents using it: their ids (to open) and titles.
    pub users: Vec<(Option<String>, String)>,
}

impl AssetsPage {
    fn keep(&self, it: &Item, f: usize) -> bool {
        match f {
            1 => it.picture,
            2 => !it.picture,
            3 => matches!(&self.unused, Some(Ok(u)) if u.contains(&it.file.name)),
            _ => true,
        }
    }
}

/// The name shown: an attachment's own, not its `files/<id>/`; a pasted picture's uuid as it is.
fn shown_name(name: &str) -> &str { name.rsplit('/').next().unwrap_or(name) }

impl Workspace {
    /// 图片与附件 of top-level folder `key` (its row's ⋯).
    pub(crate) fn open_assets_page(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.flush(cx);
        let Some(root) = self.store.top_path(&key) else { return };
        let name = self.folder_name(&key);
        // the documents of this folder by where they are, to name and open the ones using a file
        let known: Vec<(String, PathBuf, String)> = self.entries.iter().filter(|e| e.top == key)
            .filter_map(|e| Some((e.id.clone(), self.store.file_path(&e.id)?, crate::settings::display_title(&e.title)))).collect();
        let (live, outside) = self.sweep_inputs(cx);
        self.assets_page = Some(AssetsPage { key: key.clone(), root: root.clone(), name, files: vec![], unused: None, filter: 0, shown: PAGE, scroll: ScrollHandle::new() });
        window.focus(&self.focus, cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let at = root.clone();
            let listed = cx.background_executor().spawn(async move {
                let files = fdl_core::asset_users::asset_files(&at);
                let rels: Vec<String> = files.iter().filter_map(|f| f.path.strip_prefix(&at).ok().map(|r| r.to_string_lossy().replace('\\', "/"))).collect();
                let users = fdl_core::asset_users::asset_users(&at, &rels);
                (files, rels, users)
            }).await;
            let (files, rels, users) = listed;
            let _ = this.update(cx, |w, cx| {
                let Some(p) = w.assets_page.as_mut().filter(|p| p.key == key) else { return };
                p.files = files.into_iter().zip(rels).map(|(file, rel)| {
                    let users = users.get(&rel).map(|docs| docs.iter().map(|d| {
                        let full = p.root.join(d);
                        match known.iter().find(|(_, p, _)| *p == full) { Some((id, _, title)) => (Some(id.clone()), title.clone()), None => (None, shown_name(d).to_string()) }
                    }).collect()).unwrap_or_default();
                    Item { picture: fdl_core::shown::is_picture(&file.name), file, users }
                }).collect();
                cx.notify();
            });
            let at = root.clone();
            let sweep = cx.background_executor().spawn(async move { crate::store::Store::unused_assets_at(at, live, outside) }).await;
            let _ = this.update(cx, |w, cx| {
                let Some(p) = w.assets_page.as_mut().filter(|p| p.root == root) else { return };
                p.unused = Some(sweep.map(|v| v.into_iter().map(|(n, _)| n).collect()).map_err(|e| format!("{e:#}")));
                cx.notify();
            });
        }).detach();
    }

    fn close_assets_page(&mut self, cx: &mut Context<Self>) { self.assets_page = None; cx.notify(); }

    /// A card's document picked: it opens, the dialog closes.
    fn open_asset_user(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.assets_page = None;
        self.open(id, window, cx);
        cx.notify();
    }

    /// 移出未被引用的文件: the sweep's confirm, which runs the sweep again before it takes anything.
    fn remove_unused_from_page(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.assets_page.take() else { return };
        let Some(Ok(unused)) = &p.unused else { return };
        let files: Vec<(String, u64)> = p.files.iter().filter(|it| unused.contains(&it.file.name)).map(|it| (it.file.name.clone(), it.file.bytes)).collect();
        if files.is_empty() { return }
        self.confirm = Some(crate::app::Confirm::RemoveUnused(p.root.clone(), files));
        cx.notify();
    }

    pub(crate) fn render_assets_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.assets_page.as_ref()?;
        let vh = f32::from(window.viewport_size().height);
        let count = |f: usize| p.files.iter().filter(|it| p.keep(it, f)).count();
        let mut tabs = Segmented::new().named("ap-filter");
        let unused_known = matches!(p.unused, Some(Ok(_)));
        for (i, l) in [tr("全部", "All"), tr("图片", "Pictures"), tr("附件", "Files"), tr("未被引用", "Unused")].into_iter().enumerate() {
            let label = if i == 3 && !unused_known { l.to_string() } else { format!("{l} {}", count(i)) };
            tabs = tabs.child(Segment::new(("ap-filter", i), label).selected(p.filter == i)
                .on_click(cx.listener(move |w, _, _, cx| { if let Some(p) = &mut w.assets_page { p.filter = i; p.shown = PAGE; p.scroll.set_offset(point(px(0.), px(0.))); } cx.notify() })));
        }
        let title = format!("{} · {}", tr("图片与附件", "Pictures & files"), p.name);
        let total: u64 = p.files.iter().filter(|it| p.keep(it, p.filter)).map(|it| it.file.bytes).sum();
        let head = div().flex_none().px(px(24.)).pt(px(20.)).pb(px(12.)).flex().flex_col().gap(px(12.))
            .child(div().pr(px(40.)).text_size(px(16.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground())
                .overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
            .child(div().flex().items_center().gap(px(12.)).child(tabs.w(px(380.)))
                .child(div().flex_1().text_right().text_size(px(12.)).text_color(color::muted_foreground()).child(crate::docinfo::format_size(total))));
        let items: Vec<&Item> = p.files.iter().filter(|it| p.keep(it, p.filter)).collect();
        let more = items.len().saturating_sub(p.shown);
        let mut grid = div().flex().flex_wrap().gap(px(12.));
        for it in items.iter().take(p.shown) { grid = grid.child(self.asset_card(it, p, cx)); }
        let mut list = div().id("ap-list").flex_1().min_h_0().px(px(24.)).pb(px(16.)).flex().flex_col().gap(px(12.)).overflow_y_scroll().track_scroll(&p.scroll);
        let loading = p.files.is_empty() && p.unused.is_none();
        let empty = match p.filter {
            _ if loading => tr("正在读取…", "Reading…"),
            3 if p.unused.is_none() => tr("正在检查哪些文件没有被引用…", "Checking what nothing uses…"),
            3 if matches!(p.unused, Some(Err(_))) => tr("这次没能检查完：文件夹里有读不了的文件（比如还没从 iCloud 下载）。文件都保持原样。", "The check couldn't finish: something in the folder can't be read (not downloaded from iCloud, say). Every file stays as it was."),
            3 => tr("所有文件都在使用中", "Everything here is in use"),
            1 => tr("还没有图片。粘贴、拖入或插入到文档里的图片会出现在这里。", "No pictures yet. Pictures pasted, dropped or inserted into documents show here."),
            2 => tr("还没有附件", "No files attached yet"),
            _ => tr("还没有图片或附件。粘贴、拖入或插入到文档里的图片和文件会出现在这里。", "No pictures or files yet. What you paste, drop or insert into documents shows here."),
        };
        if items.is_empty() {
            list = list.child(div().flex_none().mt(px(48.)).px(px(24.)).flex().justify_center().text_center().text_size(px(13.)).text_color(color::muted_foreground()).child(empty));
        } else {
            list = list.child(grid);
            if more > 0 {
                list = list.child(div().flex().justify_center().child(Button::outline("ap-more").sized(ButtonSize::Sm)
                    .label(crate::localized_format!("显示更多（还有 {} 个）", "Show more ({} left)", more))
                    .on_click(cx.listener(|w, _, _, cx| { if let Some(p) = &mut w.assets_page { p.shown += PAGE } cx.notify() }))));
            }
        }
        let n_unused = match &p.unused { Some(Ok(u)) => p.files.iter().filter(|it| u.contains(&it.file.name)).count(), _ => 0 };
        let dir = crate::store::Store::assets_in(&p.root);
        let foot = div().flex_none().px(px(24.)).py(px(12.)).border_t_1().border_color(color::border()).flex().items_center().gap(px(8.))
            .child(div().flex_1().text_size(px(12.)).text_color(color::muted_foreground())
                .child(tr("文件保存在这个文件夹的 .assets 里，跟着文件夹走。", "The files are kept in this folder's .assets and travel with it.")))
            .when(crate::local_folders::can_reveal() && dir.exists(), |d| d.child(Button::ghost("ap-reveal").sized(ButtonSize::Sm).icon("folder").label(crate::local_folders::show_in_files())
                .on_click(move |_, _, cx| cx.reveal_path(&dir))))
            .when(n_unused > 0, |d| d.child(Button::outline("ap-remove").sized(ButtonSize::Sm)
                .label(crate::localized_format!("移出 {} 个未被引用的文件", "Move out {} unused files", n_unused))
                .on_click(cx.listener(|w, _, _, cx| w.remove_unused_from_page(cx)))));
        let ws = cx.entity().downgrade();
        let modal = Dialog::new("assets-page")
            .keys(&self.dialog_focus, move |_, cx| { let _ = ws.update(cx, |w, cx| w.close_assets_page(cx)); }, None::<fn(&mut Window, &mut App)>)
            .w(px(760.))
            .h(px(680f32.min(vh - 120.).max(260.)))
            .p_0()
            .gap_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|w, _, _, cx| w.close_assets_page(cx)))
            .child(head)
            .child(div().flex_1().min_h_0().relative().flex().flex_col().child(list).child(crate::design::scroll::bar("ap-list", &p.scroll, 0.)))
            .child(foot);
        Some(deferred(scrim().id("assets-page-mask").on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| w.close_assets_page(cx))).child(modal)).with_priority(3).into_any_element())
    }

    fn asset_card(&self, it: &Item, p: &AssetsPage, cx: &mut Context<Self>) -> AnyElement {
        let unused = matches!(&p.unused, Some(Ok(u)) if u.contains(&it.file.name));
        let name = shown_name(&it.file.name).to_string();
        let media = if it.picture {
            div().size(px(CARD)).rounded(px(crate::design::R)).overflow_hidden().bg(color::muted())
                .child(img(it.file.path.clone()).size_full().object_fit(ObjectFit::Cover)).into_any_element()
        } else {
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_uppercase()).unwrap_or_default();
            div().size(px(CARD)).rounded(px(crate::design::R)).bg(color::muted()).flex().flex_col().items_center().justify_center().gap(px(6.))
                .child(crate::design::icon("file-text", 28., color::muted_foreground()))
                .when(!ext.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(color::muted_foreground()).child(ext))).into_any_element()
        };
        let used = match it.users.len() {
            0 if unused => tr("未被引用", "Unused").to_string(),
            0 => tr("文档里没有直接引用", "No document mentions it").to_string(),
            1 => crate::localized_format!("用在《{}》", "Used in “{}”", it.users[0].1),
            n => crate::localized_format!("用在《{}》等 {} 篇", "Used in “{}” and {} more", it.users[0].1, n - 1),
        };
        let open = it.users.iter().find_map(|(id, _)| id.clone());
        let path = it.file.path.clone();
        let tip = format!("{}\n{}", it.file.name, crate::docinfo::format_size(it.file.bytes));
        div().id(SharedString::from(format!("ap-{}", it.file.name))).w(px(CARD)).flex_none().flex().flex_col().gap(px(6.))
            .child(media)
            .child(div().text_size(px(12.)).line_height(px(16.)).text_color(color::foreground()).overflow_hidden().text_ellipsis().whitespace_nowrap().child(name))
            .child(div().text_size(px(11.)).line_height(px(14.)).text_color(if unused { color::destructive() } else { color::muted_foreground() })
                .overflow_hidden().text_ellipsis().whitespace_nowrap().child(used))
            .cursor_pointer()
            .tip_label(tip, crate::ui::TipSide::Above)
            .on_click(cx.listener(move |w, _, window, cx| match &open {
                Some(id) => w.open_asset_user(id, window, cx),
                None => cx.reveal_path(&path),
            }))
            .into_any_element()
    }
}
