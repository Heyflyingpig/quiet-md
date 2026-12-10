//! 所有评论 (comments.md 6): every thread in a folder, or a top-level folder, by document — the
//! last touched first — in a dialog; 未解决 / 已解决 / 全部 above. A row opens its document with the
//! thread picked in the column (`Editor::show_comment`).

use crate::app::Workspace;
use crate::design::{Avatar, Dialog, Segment, Segmented, color, scrim};
use crate::settings::tr;
use fdl_core::comments;
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashSet;

/// What the dialog lists, read as it opened.
pub struct CommentsPage {
    pub name: String,
    pub docs: Vec<DocThreads>,
    /// 0 未解决, 1 已解决, 2 全部.
    pub filter: usize,
    pub scroll: ScrollHandle,
}

pub struct DocThreads { pub id: String, pub title: String, pub threads: Vec<Row> }

pub struct Row {
    pub id: String,
    /// What the anchor covers now, else the last words it covered.
    pub quote: String,
    pub whole: bool,
    pub detached: bool,
    pub solved: bool,
    pub author: String,
    pub text: String,
    pub replies: usize,
    pub touched: u64,
}

/// A document's threads as rows, the last touched first.
pub fn rows(doc: &fdl_core::model::Document) -> Vec<Row> {
    let texts = comments::anchor_texts(doc);
    let gone = comments::detached(doc);
    let mut out: Vec<Row> = doc.comments.iter().map(|t| Row {
        id: t.id.clone(),
        quote: texts.get(&t.id).cloned().unwrap_or_else(|| t.quote.clone()).replace('\n', " "),
        whole: t.whole,
        detached: gone.contains(&t.id),
        solved: t.solved.is_some(),
        author: t.author().to_string(),
        text: t.replies.first().map(|r| r.text.text.replace('\n', " ")).unwrap_or_default(),
        replies: t.replies.len().saturating_sub(1),
        touched: t.touched(),
    }).collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.touched));
    out
}

fn shown(r: &Row, filter: usize) -> bool { match filter { 0 => !r.solved, 1 => r.solved, _ => true } }

impl Workspace {
    /// 所有评论 of the folder `scope` (a row id; `None`: everything open).
    pub(crate) fn open_comments_page(&mut self, scope: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.doc_menu = false;
        self.flush(cx);
        let mut ids = vec![];
        self.store.each(|s| ids.extend(s.commented()));
        // the open page as it is now, saved or not yet listed
        let live = self.current.clone().zip(self.editor.as_ref().map(|e| e.read(cx).core.doc.clone()));
        if let Some((id, d)) = &live && !d.comments.is_empty() { ids.push(id.clone()) }
        ids.sort();
        ids.dedup();
        let name = match &scope {
            Some(f) => {
                // a top-level folder's row: what is in it; a folder: what is under it
                let under: HashSet<String> = match crate::shared_store::top_of_row(f) {
                    Some(k) => self.entries.iter().filter(|e| e.top == k).map(|e| e.id.clone()).collect(),
                    None => crate::tree::Tree::new(&self.entries).subtree(f).into_iter().collect(),
                };
                ids.retain(|i| under.contains(i));
                self.entries.iter().find(|e| &e.id == f).map(|e| crate::settings::display_title(&e.title)).unwrap_or_else(|| self.folder_name(crate::shared_store::top_of_row(f).unwrap_or(f)))
            }
            None => String::new(),
        };
        let mut docs = vec![];
        for id in ids {
            let doc = match &live { Some((l, d)) if *l == id => d.clone(), _ => match self.store.load(&id) { Ok(d) => d, Err(_) => continue } };
            let threads = rows(&doc);
            if threads.is_empty() { continue }
            let title = self.entries.iter().find(|e| e.id == id).map(|e| crate::settings::display_title(&e.title)).unwrap_or_else(|| crate::settings::display_title(&doc.title.text));
            docs.push(DocThreads { id, title, threads });
        }
        docs.sort_by(|a, b| b.threads[0].touched.cmp(&a.threads[0].touched));
        self.comments_page = Some(CommentsPage { name, docs, filter: 0, scroll: ScrollHandle::new() });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close_comments_page(&mut self, cx: &mut Context<Self>) { self.comments_page = None; cx.notify(); }

    /// A row picked: its document opened, the thread picked in the column.
    fn pick_comment(&mut self, doc: &str, thread: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.comments_page = None;
        self.open(doc, window, cx);
        if self.current.as_deref() == Some(doc) && let Some(ed) = self.editor.clone() {
            ed.update(cx, |e, cx| e.show_comment(thread, cx));
            let f = ed.read(cx).focus.clone();
            window.focus(&f, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_comments_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.comments_page.as_ref()?;
        let vh = f32::from(window.viewport_size().height);
        let count = |f: usize| p.docs.iter().map(|d| d.threads.iter().filter(|r| shown(r, f)).count()).sum::<usize>();
        let labels = [tr("未解决", "Open"), tr("已解决", "Resolved"), tr("全部", "All")];
        let mut tabs = Segmented::new().named("cp-filter");
        for (i, l) in labels.iter().enumerate() {
            tabs = tabs.child(Segment::new(("cp-filter", i), format!("{l} {}", count(i))).selected(p.filter == i)
                .on_click(cx.listener(move |w, _, _, cx| { if let Some(p) = &mut w.comments_page { p.filter = i; p.scroll.set_offset(point(px(0.), px(0.))); } cx.notify() })));
        }
        let title = if p.name.is_empty() { tr("所有评论", "All comments").to_string() } else { format!("{} · {}", tr("所有评论", "All comments"), p.name) };
        let head = div().flex_none().px(px(24.)).pt(px(20.)).pb(px(12.)).flex().flex_col().gap(px(12.))
            .child(div().pr(px(40.)).text_size(px(16.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground())
                .overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
            .child(tabs.w(px(300.)));
        let mut list = div().id("cp-list").flex_1().min_h_0().px(px(12.)).pb(px(12.)).flex().flex_col().overflow_y_scroll().track_scroll(&p.scroll);
        let mut any = false;
        for d in &p.docs {
            let rows: Vec<&Row> = d.threads.iter().filter(|r| shown(r, p.filter)).collect();
            if rows.is_empty() { continue }
            any = true;
            list = list.child(div().flex_none().mt(px(8.)).px(px(12.)).h(px(32.)).flex().items_center().gap(px(8.))
                .child(crate::search::doc_icon())
                .child(div().min_w_0().flex_1().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).overflow_hidden().text_ellipsis().whitespace_nowrap().child(d.title.clone()))
                .child(div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(rows.len().to_string())));
            for r in rows { list = list.child(self.comment_row(&d.id, r, cx)); }
        }
        if !any {
            list = list.child(div().flex_none().mt(px(48.)).flex().justify_center().text_size(px(13.)).text_color(color::muted_foreground())
                .child(match p.filter { 0 => tr("没有未解决的评论", "No open comments"), 1 => tr("没有已解决的评论", "No resolved comments"), _ => tr("还没有评论", "No comments yet") }));
        }
        let ws = cx.entity().downgrade();
        let modal = Dialog::new("comments-page")
            .keys(&self.dialog_focus, move |_, cx| { let _ = ws.update(cx, |w, cx| w.close_comments_page(cx)); }, None::<fn(&mut Window, &mut App)>)
            .w(px(640.))
            .h(px(640f32.min(vh - 120.).max(240.)))
            .p_0()
            .gap_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|w, _, _, cx| w.close_comments_page(cx)))
            .child(head)
            .child(div().flex_1().min_h_0().relative().flex().flex_col().child(list).child(crate::design::scroll::bar("cp-list", &p.scroll, 0.)));
        Some(deferred(scrim().id("comments-page-mask").on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| w.close_comments_page(cx))).child(modal)).with_priority(3).into_any_element())
    }

    fn comment_row(&self, doc: &str, r: &Row, cx: &mut Context<Self>) -> AnyElement {
        let (label, gone) = if r.whole { (Some(tr("全文评论", "On the page")), false) } else if r.detached { (Some(tr("原文已删除", "Text deleted")), true) } else { (None, false) };
        let (doc_id, tid) = (doc.to_string(), r.id.clone());
        div().id(SharedString::from(format!("cp-{doc}-{}", r.id))).flex_none().mx(px(4.)).px(px(12.)).py(px(10.)).rounded(px(crate::design::R)).flex().flex_col().gap(px(6.))
            .cursor_pointer().hover(|s| s.bg(color::accent()))
            .on_click(cx.listener(move |w, _, window, cx| w.pick_comment(&doc_id, &tid, window, cx)))
            .child(div().flex().items_center().gap(px(6.)).min_w_0().text_size(px(12.)).text_color(color::muted_foreground())
                .child(div().flex_none().w(px(2.)).h(px(14.)).rounded(px(1.)).bg(if gone || r.whole { color::border() } else { crate::editor_theme::Theme::comment_line() }))
                .when_some(label, |d, l| d.child(div().flex_none().px(px(4.)).rounded(px(3.)).bg(color::muted()).child(l)))
                .when(!r.quote.is_empty() && !r.whole, |d| d.child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().when(gone, |d| d.line_through()).child(r.quote.clone())))
                .when(r.solved, |d| d.child(div().flex_none().ml_auto().child(tr("已解决", "Resolved")))))
            .child(div().flex().items_center().gap(px(8.))
                .child(Avatar::new(&r.author).picture(crate::profile::picture_of(&r.author)).sized(20.))
                .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(r.author.clone()))
                .child(div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(crate::editor::comment_when(r.touched)))
                .when(r.replies > 0, |d| d.child(div().flex_none().ml_auto().text_size(px(12.)).text_color(color::muted_foreground())
                    .child({ let n = r.replies; crate::localized_count!(n, "{n} 条回复", "{n} reply", "{n} replies") }))))
            .child(div().pl(px(28.)).text_size(px(13.)).line_height(px(20.)).text_color(color::foreground()).line_clamp(2).child(r.text.clone()))
            .into_any_element()
    }
}
