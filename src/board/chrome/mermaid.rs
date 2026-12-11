//! The Mermaid dialog, after Excalidraw `components/TTDDialog/TTDDialog.tsx`
//! (its Mermaid tab, titled "Mermaid 至 Excalidraw" as without AI),
//! `MermaidToExcalidraw.tsx`, `TTDDialogPanels`, `TTDDialogOutput`,
//! `TTDDialogSubmitShortcut` and `common.ts` @ 3a317b5: a line on what is
//! converted, the definition on the left (upstream's example until one is
//! inserted), the preview on the right with 插入 and ⌘↩ under it. Every
//! change draws the preview anew (`convertMermaidToExcalidraw`: a failure
//! tried again with `"` as `'`, the first error shown in place of the
//! preview); 插入 or ⌘↩ puts the elements in at the view's center, one undo
//! step, the view fit to them if they don't fit (`insertToEditor`:
//! `fit: "scale-down"`), and keeps the definition for next time.
//! Opened from the more-tools menu (Generate) and the command palette.
//! Looks: a `design::Dialog` (closable, 1000 wide) over the board's scrim,
//! the definition a mono `Textarea`, the preview a box in the canvas color
//! drawn by the board's own painter (`render::paint_card`), the button
//! `Button::primary` with the arrow after its label, the keys `KbdGroup`.
//! Differs: no text-to-diagram tab (no AI); no syntax links in the line, the
//! error's syntax guidance or auto-fix; the definition is kept while the app
//! runs (upstream: local storage).

use super::*;
use crate::board::types::{Element, FileData};
use crate::design::{Button, Dialog, KbdGroup, Textarea};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use crate::whiteboard::Board;
use std::collections::BTreeMap;
use std::sync::Arc;

/// `MERMAID_EXAMPLE`.
const EXAMPLE: &str = "flowchart TD\n A[Christmas] -->|Get money| B(Go shopping)\n B --> C{Let me think}\n C -->|One| D[Laptop]\n C -->|Two| E[iPhone]\n C -->|Three| F[Car]";

thread_local! {
    /// `EDITOR_LS_KEYS.MERMAID_TO_EXCALIDRAW`: the last definition inserted.
    static LAST: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// What the definition makes (`data.current`), or the error.
type Preview = Result<Option<(Vec<Element>, BTreeMap<String, FileData>, Arc<Board>)>, String>;

pub struct Mermaid { field: Entity<TextField>, _sub: Subscription, preview: Preview }

fn convert(me: &BoardView, def: &str) -> Preview {
    if def.trim().is_empty() { return Ok(None); }
    let (els, files) = crate::board::run::mermaid_scene(me, def, true)?;
    let board = Arc::new(Board { elements: els.clone(), files: files.clone(), app: me.app.for_export(), height: 0. });
    Ok(Some((els, files, board)))
}

/// `openDialog: { name: "ttd", tab: "mermaid" }`.
pub(crate) fn open(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    me.finish_pending(window, cx);
    me.palette = None;
    me.help = false;
    set_pop(None, cx);
    let text = LAST.with(|l| l.borrow().clone()).unwrap_or_else(|| EXAMPLE.into());
    let field = cx.new(|cx| {
        let mut t = TextField::new(tr("在此处输入 Mermaid 图定义……", "Write Mermaid diagram definition here..."), cx);
        t.multiline = true;
        t.wrap = true;
        t.mono = true;
        t.placeholder_color = design::color::placeholder();
        t.set_text(&text, cx);
        t
    });
    let sub = cx.subscribe_in(&field, window, |me: &mut BoardView, f, ev: &TextFieldEvent, _, cx| {
        match ev {
            TextFieldEvent::Changed => {
                let def = f.read(cx).text.clone();
                let p = convert(me, &def);
                if let Some(d) = &mut me.mermaid { d.preview = p; }
            }
            TextFieldEvent::Cancel => me.mermaid = None,
            _ => return,
        }
        cx.notify();
    });
    let preview = convert(me, &text);
    me.mermaid = Some(Mermaid { field, _sub: sub, preview });
    // the web: Mermaid's part comes after the dialog opens the first time (crate::web_parts);
    // the preview is drawn again once it's in
    #[cfg(target_family = "wasm")]
    cx.spawn(async move |me, cx| {
        if crate::web_parts::ready("mermaid").await.is_none() { return }
        let _ = me.update(cx, |me, cx| {
            let Some(def) = me.mermaid.as_ref().map(|d| d.field.read(cx).text.clone()) else { return };
            let p = convert(me, &def);
            if let Some(d) = &mut me.mermaid { d.preview = p; }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

fn close(me: &mut BoardView, cx: &mut Context<BoardView>) { me.mermaid = None; cx.notify(); }

/// `insertToEditor`: nothing without elements.
fn insert(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some(d) = &me.mermaid else { return };
    let Ok(Some((els, files, _))) = &d.preview else { return };
    if els.is_empty() { return; }
    let (els, mut files) = (els.clone(), files.clone());
    let text = d.field.read(cx).text.clone();
    me.mermaid = None;
    crate::board::run::store_files(&mut files);
    crate::board::run::insert_scene_fitted(me, &els, &files, cx);
    LAST.with(|l| *l.borrow_mut() = Some(text));
    cx.notify();
}

/// The dialog over the board, when open.
pub(crate) fn render(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let open = me.mermaid.is_some();
    me.mermaid_focus.get_or_insert_with(|| design::DialogFocus::new(cx)).sync(open, window, cx);
    let d = me.mermaid.as_ref()?;
    let g = design::geo();
    let h = px((f32::from(window.viewport_size().height) - 320.).clamp(200., 480.));
    let fh = d.field.read(cx).focus_handle(cx);
    design::focus::autofocus(&fh);
    let focus = fh.clone();
    let input = Textarea::new("board-mermaid-input").focused(fh.is_focused(window)).relative().h(h).p_0()
        .children(crate::devtools::anchor_probe("board-mermaid-input"))
        .child(div().id("board-mermaid-scroll").size_full().px(px(g.area_pad)).py(px(8.)).overflow_y_scroll().cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx)).child(d.field.clone()));
    let output = div().id("board-mermaid-preview").relative().h(h).rounded(px(g.area_r)).border_1().border_color(design::color::border()).overflow_hidden()
        .children(crate::devtools::anchor_probe("board-mermaid-preview"));
    let output = match &d.preview {
        Ok(Some((_, _, b))) => {
            let b = b.clone();
            output.bg(crate::board::render::canvas_color(&b)).child(canvas(|_, _, _| {}, move |bounds, _, window, cx| crate::board::render::paint_card(&b, bounds, window, cx)).size_full())
        }
        Ok(None) => output,
        // `ttd-dialog-output-error`
        Err(e) => output.p(px(16.)).child(div().text_size(px(g.text_xs)).font_family(crate::theme::MONO_FONT).text_color(design::color::destructive()).child(e.clone())),
    };
    let can = matches!(&d.preview, Ok(Some((els, _, _))) if !els.is_empty());
    let actions = div().flex().items_center().gap(px(12.))
        .child(Button::primary("board-mermaid-insert").label(tr("插入", "Insert")).icon_end("arrow-right").disabled(!can).relative()
            .children(crate::devtools::anchor_probe("board-mermaid-insert"))
            .on_click(cx.listener(|me, _, _, cx| insert(me, cx))))
        .child(KbdGroup::new(vec![vec![shortcut("CtrlOrCmd"), shortcut("Enter")]]));
    let panels = div().flex().gap(px(16.))
        .child(div().flex_1().min_w_0().child(input))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(12.)).child(output).child(actions));
    let board = cx.entity().downgrade();
    let scope = me.mermaid_focus.as_ref().unwrap();
    let dialog = Dialog::new("board-mermaid").title(tr("Mermaid 至 Excalidraw", "Mermaid to Excalidraw"))
        .description(tr("流程图会转换成画板元素，其他类型的图以图片插入。", "Flowcharts are converted to board elements. Other types are inserted as an image."))
        .w(px(1000.)).max_w_full().max_h_full()
        .keys(scope, move |_, cx| { let _ = board.update(cx, close); }, None::<fn(&mut Window, &mut App)>)
        .closable(cx.listener(|me, _, _, cx| close(me, cx)))
        // ⌘↩ (`onKeyboardSubmit`), before the field takes ↩ as a line break
        .capture_key_down(cx.listener(|me, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key == "enter" && e.keystroke.modifiers.secondary(cx) { cx.stop_propagation(); insert(me, cx); }
        }))
        .child(panels);
    Some(super::help::modal("board-mermaid", dialog, true, close, cx).into_any_element())
}

/// For `board-state`: the dialog and what its preview holds.
#[cfg(feature = "devtools")]
pub(crate) fn state(me: &BoardView) -> String {
    match &me.mermaid {
        None => "mermaid=-".into(),
        Some(d) => match &d.preview {
            Ok(Some((els, _, _))) => format!("mermaid=elements:{}", els.len()),
            Ok(None) => "mermaid=empty".into(),
            Err(_) => "mermaid=error".into(),
        },
    }
}
