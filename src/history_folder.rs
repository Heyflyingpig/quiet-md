//! 版本历史 of a whole top-level folder (its 「…」 menus): the same drawer as a page's, listing the
//! folder's changes newest first — who made each and which files it touched — read from the
//! folder's history (`history_ops`, the cloud's for a synced folder). A change selected shows its
//! files (one opens that page with its 版本历史 at that change) and offers 撤回这一轮 / 撤回这次改动
//! (what it did undone, later edits kept) and 恢复到此版本 (the folder's files as they were then,
//! files made since kept, after asking). 导出为 Git 仓库 writes the history as a Git repository.
//! Desktop only: on the web and phones the menus don't offer it.

use crate::app::{Workspace, HEADER_H, Confirm};
use crate::design::{Button, ButtonSize, Popover, menu as dmenu};
use crate::history::{Folder, FolderChange, HistoryView, DRAWER_W, day_key, day_label, hhmm, writers_named};
use crate::theme::Theme;
use crate::ui::ToastKind;
use fdl_core::history_ops as ops;
use gpui::{prelude::FluentBuilder, *};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How many of the folder's changes the drawer lists.
const LIMIT: usize = 200;

/// The folder's own files, not the library's bookkeeping under `.quiet/` (as `quiet log` without --all).
fn mine(p: &str) -> bool { !p.starts_with(".quiet/") }

impl Workspace {
    /// A top-level folder's 版本历史: the drawer, its changes read in the background.
    pub fn open_folder_history(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.store.top_keys_dirs().into_iter().find(|(k, _)| k == key).map(|(_, d)| d) else { return };
        self.close_history(cx);
        self.flush(cx);
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.history = Some(HistoryView {
            id: String::new(), versions: vec![], selected: None, marks: false, named_only: false, delta: HashMap::new(), error: None,
            list_scroll: ScrollHandle::new(), cloud: vec![], cloud_from: None, past: None, authors: HashMap::new(), expanded: HashSet::new(), blocked: None, pending: None,
            folder: Some(Folder { key: key.to_string(), root: root.clone(), name, read: false, changes: vec![], selected: None, busy: false }),
        });
        let task = crate::cloud::Cloud::folder_history(key, root, cx);
        let want = key.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let past = match task.await { Ok(p) => Arc::new(p), Err(e) => { let _ = this.update(cx, |w, cx| w.folder_history_failed(&want, e.to_string(), cx)); return } };
            // which files each change touched: a tree compared per change, off the main thread
            let read = cx.background_executor().spawn({ let past = past.clone(); async move { past.log(&mine, LIMIT, None, None, false) } }).await;
            let _ = this.update(cx, |w, cx| {
                let Some(h) = w.history.as_mut().filter(|h| h.folder.as_ref().is_some_and(|f| f.key == want)) else { return };
                let f = h.folder.as_mut().expect("folder");
                match read {
                    Ok(list) => f.changes = list.into_iter().map(|(i, files)| {
                        let c = &past.commits[i];
                        let round = ops::batches(c).into_iter().map(|b| b.1).next();
                        FolderChange { index: i, commit: c.id.clone(), ms: c.time_ms, who: writers_named(&ops::who(c)), round, files }
                    }).collect(),
                    Err(e) => h.error = Some(crate::localized_format!("读不到云端版本：{}", "Couldn’t read the cloud versions: {}", e)),
                }
                f.read = true;
                h.past = Some(past);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn folder_history_failed(&mut self, key: &str, e: String, cx: &mut Context<Self>) {
        let Some(h) = self.history.as_mut().filter(|h| h.folder.as_ref().is_some_and(|f| f.key == key)) else { return };
        if let Some(f) = h.folder.as_mut() { f.read = true }
        h.error = Some(crate::localized_format!("读不到云端版本：{}", "Couldn’t read the cloud versions: {}", e));
        cx.notify();
    }

    fn select_folder_change(&mut self, commit: &str, cx: &mut Context<Self>) {
        let Some(h) = self.history.as_mut() else { return };
        let Some(f) = h.folder.as_mut() else { return };
        f.selected = if f.selected.as_deref() == Some(commit) { None } else { Some(commit.to_string()) };
        h.error = None;
        h.blocked = None;
        cx.notify();
    }

    /// A file of the change clicked: that page, with its 版本历史 open at the change.
    fn open_change_file(&mut self, rel: &str, commit: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.history.as_ref().and_then(|h| h.folder.as_ref()).map(|f| f.root.clone()) else { return };
        let full = root.join(rel);
        let Some(id) = self.entries.iter().find(|e| self.store.file_path(&e.id).as_deref() == Some(full.as_path())).map(|e| e.id.clone()) else {
            return self.set_history_error(crate::settings::tr("这个文件已经不在了", "This file isn’t here any more").to_string(), cx);
        };
        self.close_history(cx);
        self.open(&id, window, cx);
        if self.current.as_deref() == Some(id.as_str()) { self.open_history_at(&id, commit, window, cx) }
    }

    /// The change selected, by commit: its round (when an agent's), its place in the history.
    fn folder_selected(&self) -> Option<(FolderChange, crate::history::Past, std::path::PathBuf)> {
        let h = self.history.as_ref()?;
        let f = h.folder.as_ref()?;
        let c = f.changes.iter().find(|c| Some(&c.commit) == f.selected.as_ref())?;
        Some((FolderChange { index: c.index, commit: c.commit.clone(), ms: c.ms, who: c.who.clone(), round: c.round.clone(), files: c.files.clone() }, h.past.clone()?, f.root.clone()))
    }

    fn folder_busy(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(f) = self.history.as_mut().and_then(|h| h.folder.as_mut()) { f.busy = on }
        cx.notify();
    }

    /// 撤回这一轮 / 撤回这次改动 for the folder: what the change (or the agent's round) did to its files
    /// undone, later edits kept; nothing written where later edits touch the same blocks, until 仍然撤回.
    pub(crate) fn undo_folder_change(&mut self, round: bool, take: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((c, past, root)) = self.folder_selected() else { return };
        let undo = match (round, c.round.clone()) { (true, Some(b)) => ops::Undo::Batch(b), (true, None) => return, _ => ops::Undo::Change(c.index) };
        self.flush(cx);
        self.folder_busy(true, cx);
        let task = cx.background_executor().spawn(async move {
            let r = past.revert(&undo, &mine, &|_| take)?;
            if r.left.is_empty() { ops::write(&root, &r.writes)? }
            anyhow::Ok(r)
        });
        let who = c.who.split(" · ").next().unwrap_or_default().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| {
                w.folder_busy(false, cx);
                match r {
                    Err(e) => w.set_history_error(e.to_string(), cx),
                    Ok(r) if !r.left.is_empty() => {
                        if let Some(h) = w.history.as_mut() { h.blocked = Some((round, c.commit.clone())) }
                        w.set_history_error(crate::settings::tr("之后又改过同一段，没能自动撤回", "Edited again since; couldn’t undo it on its own").to_string(), cx)
                    }
                    Ok(r) if r.writes.is_empty() => w.show_toast_kind(ToastKind::Info, crate::settings::tr("文件已经是撤回后的样子", "The files already read as they did before"), cx),
                    Ok(_) => {
                        w.close_history(cx);
                        let msg = if round { crate::localized_format!("已撤回{}的这一轮", "Undid {}’s round", crate::history::spaced(&who)) } else { crate::settings::tr("已撤回这次改动", "Undid this change").to_string() };
                        w.show_toast_kind(ToastKind::Success, &msg, cx);
                    }
                }
            });
        }).detach();
    }

    /// 恢复到此版本, once asked (`Confirm::RestoreFolder`): the folder's files as they were after the
    /// change, files made since kept; written as an ordinary change, so it can be undone in turn.
    pub(crate) fn restore_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((c, past, root)) = self.folder_selected() else { return };
        self.flush(cx);
        self.folder_busy(true, cx);
        let task = cx.background_executor().spawn(async move {
            let r = past.restore(c.index, &mine, false)?;
            ops::write(&root, &r.writes)?;
            anyhow::Ok(r.writes.len())
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| {
                w.folder_busy(false, cx);
                match r {
                    Err(e) => w.set_history_error(e.to_string(), cx),
                    Ok(0) => w.show_toast_kind(ToastKind::Info, crate::settings::tr("文件已经是那时的样子", "The files already read as they did then"), cx),
                    Ok(_) => { w.close_history(cx); w.show_toast_kind(ToastKind::Success, crate::settings::tr("已恢复到所选版本", "Restored that version"), cx) }
                }
            });
        }).detach();
    }

    /// 导出为 Git 仓库: the folder's history as a Git repository in a folder picked (named after the folder there).
    fn export_folder_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((past, name)) = self.history.as_ref().and_then(|h| Some((h.past.clone()?, h.folder.as_ref()?.name.clone()))) else { return };
        let picked = crate::devtools::take_pick();
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(crate::settings::tr("导出到这里", "Export Here").into()), extensions: None }));
        cx.spawn_in(window, async move |this, cx| {
            let dir = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
            let Some(dir) = dir.and_then(|d| d.into_iter().next()) else { return };
            let dest = dir.join(&name);
            let _ = this.update(cx, |w, cx| w.folder_busy(true, cx));
            let r = cx.background_executor().spawn({ let dest = dest.clone(); async move { fdl_core::git_export::export(&*past.src, &dest, &fdl_core::git_export::Options::default()) } }).await;
            let _ = this.update(cx, |w, cx| {
                w.folder_busy(false, cx);
                match r {
                    Ok(_) => w.show_toast_kind(ToastKind::Success, &crate::localized_format!("已导出到 {}", "Exported to {}", dest.display()), cx),
                    Err(e) => w.set_history_error(e.to_string(), cx),
                }
            });
        }).detach();
    }

    pub(crate) fn render_folder_history(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let h = self.history.as_ref()?;
        let f = h.folder.as_ref()?;
        let ready = h.past.is_some() && !f.busy;
        let mut rows: Vec<AnyElement> = vec![];
        let mut day = None;
        for (i, c) in f.changes.iter().enumerate() {
            let key = day_key(c.ms / 1000);
            if day != Some(key) {
                day = Some(key);
                rows.push(div().flex_none().h(px(30.)).px(px(13.)).flex().items_end().pb(px(4.))
                    .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text_caption()).child(day_label(c.ms / 1000)).into_any_element());
            }
            let on = f.selected.as_deref() == Some(c.commit.as_str());
            let what = match c.files.as_slice() {
                [one] => one.rsplit('/').next().unwrap_or(one).trim_end_matches(".xml").to_string(),
                many => crate::localized_format!("改了 {} 个文件", "Changed {} files", many.len()).to_string(),
            };
            let commit = c.commit.clone();
            rows.push(div().id(("folder-history-row", i)).flex_none().mx(px(dmenu::PAD)).h(px(48.)).px(px(8.))
                .flex().flex_row().items_center().gap(px(10.)).rounded(px(crate::design::G.menu_row_r))
                .when(on, |d| d.bg(crate::design::color::accent()))
                .when(!on, |d| d.hover(|s| s.bg(Theme::fill_hover())))
                .cursor_default().on_click(cx.listener(move |w: &mut Workspace, _, _, cx| w.select_folder_change(&commit, cx)))
                .child(div().flex_none().w(px(40.)).text_size(px(13.)).text_color(crate::design::color::foreground()).when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(hhmm(c.ms / 1000)))
                .child(div().flex_1().min_w_0().flex().flex_col().justify_center()
                    .child(div().text_size(px(13.)).line_height(px(20.)).text_color(Theme::text()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(c.who.clone()))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(what)))
                .into_any_element());
            // the change selected: its files, each opening that page at this change
            if on && !c.files.is_empty() {
                for (j, file) in c.files.iter().enumerate() {
                    let (rel, commit) = (file.clone(), c.commit.clone());
                    rows.push(div().id(("folder-history-file", i * 1000 + j)).flex_none().mx(px(dmenu::PAD)).h(px(30.)).pl(px(58.)).pr(px(8.))
                        .flex().items_center().gap(px(6.)).rounded(px(crate::design::G.menu_row_r)).hover(|s| s.bg(Theme::fill_hover())).cursor_default()
                        .on_click(cx.listener(move |w: &mut Workspace, _, window, cx| w.open_change_file(&rel, &commit, window, cx)))
                        .child(crate::design::icon("file-text", 12., Theme::text_caption()))
                        .child(div().min_w_0().text_size(px(12.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(file.trim_end_matches(".xml").to_string()))
                        .into_any_element());
                }
            }
        }
        let header = div().flex_none().pt(px(14.)).pb(px(8.)).px(px(14.)).flex().items_center().gap(px(8.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(crate::settings::tr("版本历史", "Version history")))
                .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(f.name.clone())))
            .child(Button::ghost("history-close").sized(ButtonSize::Xs).icon("x").on_click(cx.listener(|w, _, _, cx| w.close_history(cx))));
        let list = if rows.is_empty() {
            div().flex_1().flex().items_center().justify_center().px(px(28.)).pb(px(40.)).text_size(px(12.)).text_color(Theme::text_caption())
                .child(if f.read { crate::settings::tr("还没有历史版本", "No versions yet") } else { crate::settings::tr("正在打开…", "Opening…") }).into_any_element()
        } else {
            crate::design::scroll::make_room(div().id("history-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&h.list_scroll).flex().flex_col().pb(px(6.)), "history-list", dmenu::PAD)
                .children(rows).child(crate::design::scroll::bar_corners("history-list", &h.list_scroll, 0., crate::design::scroll::WINDOW_R)).into_any_element()
        };
        let selected = f.changes.iter().find(|c| Some(&c.commit) == f.selected.as_ref());
        let round = selected.is_some_and(|c| c.round.is_some());
        let footer = div().flex_none().border_t_1().border_color(Theme::line_divider()).p(px(12.)).flex().items_center().gap(px(4.))
            .when(selected.is_none(), |d| d.child(Button::outline("history-export-git").sized(ButtonSize::Tool).disabled(!ready).label(crate::settings::tr("导出为 Git 仓库", "Export as Git repository"))
                .on_click(cx.listener(|w, _, window, cx| w.export_folder_git(window, cx)))))
            .when(selected.is_some(), |d| d
                .child(Button::outline("history-undo").sized(ButtonSize::Tool).disabled(!ready)
                    .label(if round { crate::settings::tr("撤回这一轮", "Undo this round") } else { crate::settings::tr("撤回这次改动", "Undo this change") })
                    .on_click(cx.listener(move |w, _, window, cx| w.undo_folder_change(round, false, window, cx))))
                .child(div().flex_1())
                .child(Button::outline("history-restore-folder").sized(ButtonSize::Tool).disabled(!ready).label(crate::settings::tr("恢复到此版本", "Restore this version"))
                    .on_click(cx.listener(|w, _, _, cx| { w.confirm = Some(Confirm::RestoreFolder); cx.notify() }))));
        Some(
            Popover::new("history-drawer").absolute().top(px(HEADER_H + 8.)).right(px(8.)).bottom(px(8.)).w(px(DRAWER_W))
                .flex().flex_col().overflow_hidden()
                .child(header)
                .children(h.error.clone().map(|e| div().flex_none().mx(px(14.)).mb(px(6.)).flex().flex_col().gap(px(6.))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::danger()).child(e))
                    .when(h.blocked.is_some(), |d| d.child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption())
                        .child(crate::settings::tr("之后对这几段的修改会丢掉，历史里还能找回", "Later edits to these blocks are dropped; they stay in the history"))))
                    .when(h.blocked.is_some(), |d| d.child(div().flex().child(Button::outline("history-undo-anyway").sized(ButtonSize::Tool).label(crate::settings::tr("仍然撤回", "Undo anyway"))
                        .on_click(cx.listener(|w, _, window, cx| {
                            let Some((round, _)) = w.history.as_mut().and_then(|h| h.blocked.take()) else { return };
                            w.undo_folder_change(round, true, window, cx)
                        })))))))
                .child(list)
                .child(footer)
                .into_any_element(),
        )
    }
}
