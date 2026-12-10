//! 问 Codex / 问 Claude, the selection toolbar's last button in an agent's panel (`crate::agent_panel`;
//! the desktop's toolbar has none). It quotes the selection into the agent's conversation: in
//! Codex's composer as a draft the user sends, in Claude as a titled quote attached to what the
//! model sees. Nothing is stored in the document.

use super::view::Editor;
use crate::agent_panel as panel;
use crate::settings::tr;
use crate::ui::ToastKind;
use gpui::*;

impl Editor {
    /// The button shows: a host answered and this is a page of the library.
    pub(super) fn agent_buttons(&self) -> bool { !self.read_only && panel::available() }

    /// The selection, quoted, into the conversation.
    pub(super) fn ask_agent(&mut self, cx: &mut Context<Self>) {
        let Some(p) = panel::picked(&self.core) else { return };
        self.menu = None;
        let me = cx.entity();
        panel::with_doc(me.clone(), cx, move |doc, cx| {
            let ok = panel::draft(&panel::ask_blocks(&doc, &p));
            me.update(cx, |e, cx| e.drafted(ok, cx));
        });
        cx.notify();
    }

    /// 问 Codex from a 数据表 block (`block`) or a table file: the selection, quoted with where it is.
    pub(super) fn ask_table(&mut self, block: crate::model::BlockId, p: panel::TablePick, cx: &mut Context<Self>) {
        let at = if self.table_file { None } else { fdl_core::block_ref::pin_of(&self.core.doc, block) };
        let me = cx.entity();
        panel::with_doc(me.clone(), cx, move |doc, cx| {
            let ok = panel::draft(&panel::table_blocks(&doc, at.as_deref(), &p));
            me.update(cx, |e, cx| e.drafted(ok, cx));
        });
    }

    /// 问 Codex from the open 画板 (block `block`, or a board file): the selected elements, quoted with
    /// where they are. The window's toast says how it went (the document's isn't drawn over the board).
    pub(super) fn ask_board(&mut self, block: crate::model::BlockId, items: Vec<panel::BoardItem>, window: &mut Window, cx: &mut Context<Self>) {
        let at = if self.board_file { None } else { fdl_core::block_ref::pin_of(&self.core.doc, block) };
        let ws = window.root::<crate::app::Workspace>().flatten();
        panel::with_doc(cx.entity(), cx, move |doc, cx| {
            let ok = panel::draft(&panel::board_blocks(&doc, at.as_deref(), &items));
            let (kind, msg) = said(ok);
            if let Some(ws) = ws { ws.update(cx, |ws, cx| ws.show_toast_kind(kind, msg, cx)); }
        });
    }

    fn drafted(&mut self, ok: bool, cx: &mut Context<Self>) {
        let (kind, msg) = said(ok);
        self.toast_kind(kind, msg, cx);
    }
}

/// What the toast says after a quote went to the host (`ok`) or didn't.
fn said(ok: bool) -> (ToastKind, &'static str) {
    let claude = panel::host_name() == "Claude";
    match (ok, claude) {
        (true, false) => (ToastKind::Success, tr("已放到 Codex 的输入框", "Put in Codex's composer")),
        (true, true) => (ToastKind::Success, tr("已引用到 Claude 的对话", "Quoted into the Claude conversation")),
        (false, false) => (ToastKind::Error, tr("Codex 没有接收：这里不能写入它的输入框", "Codex didn't take it: its composer can't be written to from here")),
        (false, true) => (ToastKind::Error, tr("Claude 没有接收这段引用", "Claude didn't take the quote")),
    }
}
