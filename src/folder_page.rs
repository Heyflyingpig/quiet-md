//! A folder's page: the one-row header (`topbar`, folder_header.rs), then one level of the
//! tree as cards or a list, in the order 显示 picks. Dressed as 所有文档: a hairline list with quiet
//! hover fills, white cards and pills, native menus.

use crate::app::{RowMenu, Workspace};
#[path = "thumb_style.rs"]
mod bs;
#[path = "thumb_text.rs"]
mod text_preview;
#[path = "folder_header.rs"]
pub(crate) mod header;
use crate::settings::display_title;
use crate::model::{BlockId, BlockKind};
use crate::search::doc_icon;
use crate::store::{Entry, Store, TableSource};
use crate::editor::image::picture;
use crate::theme::Theme;
use crate::trash::{empty_state, list_header_text, row_hover, row_line};
use crate::design::{MenuItem, MenuSeparator, Popover};
use crate::design::Pointer;
use crate::ui::{ROW_RADIUS, icon, ui_text};
use fdl_core::table::TableRef;
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use web_time::Instant;

/// A card's title steps this far right in 批量管理, past its checkbox (`geo.checkbox` and a gap).
const CHECK_ROOM: f32 = 24.;

/// The optional list columns (标题 is always shown).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Col {
    Modified,
    Created,
    Visited,
}

impl Col {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Col::Modified => "修改时间",
            Col::Created => "创建时间",
            Col::Visited => "最近访问",
        }
    }
    /// Its name in settings (`Settings::page_hidden_cols`).
    fn key(self) -> &'static str { match self { Col::Modified => "modified", Col::Created => "created", Col::Visited => "visited" } }
    /// The order this column sorts by.
    fn sort(self) -> Option<PageSort> {
        match self {
            Col::Modified => Some(PageSort::Modified),
            Col::Created => Some(PageSort::Created),
            Col::Visited => Some(PageSort::Visited),
        }
    }
}

/// The list's columns beside 标题.
pub(crate) const COLS: [Col; 3] = [Col::Modified, Col::Created, Col::Visited];

/// Bounded document trees retain formatting without retaining a whole long document.
type EquationNumbers = HashMap<BlockId, u32>;
/// The 数据库 blocks' grids in miniature, by the preview block's id.
type Grids = HashMap<BlockId, Rc<crate::table::still::Thumb>>;
/// `listed`: for a preview with a child-page list, the entries' generation and the card's own
/// stamp it was built against; the same pair needs no new look at the page's siblings.
#[derive(Default)]
struct ThumbContent { blocks: Vec<crate::model::Block>, eqnos: EquationNumbers, has_subpages: bool, tables: CardTables, listed: Cell<(u64, u64)> }
type Thumb = Rc<ThumbContent>;
struct ThumbPaint<'a> { eqnos: &'a EquationNumbers, grids: &'a Grids }

/// A card's sources can change without the page XML changing, so resolve them separately.
#[derive(Default)]
struct CardTables {
    refs: Vec<(BlockId, TableRef)>,
    sources: RefCell<Option<CardSources>>,
}
struct CardSources { generation: u64, checked: Instant, paths: Vec<Option<PathBuf>> }
const TABLE_CHECK: Duration = Duration::from_secs(2);

fn card_table_path(store: &Store, id: &str, r: &TableRef, inline: bool) -> Option<PathBuf> {
    // The web demo has no SQLite; block_still draws its sample there.
    if !fdl_core::table::sqlite::available() { return Some(store.top_dir().join(&r.src)); }
    if !inline { return store.file_path(id); }
    match store.table_source(r) { TableSource::Live(path) => Some(path), _ => None }
}

impl CardTables {
    fn new(blocks: &[crate::model::Block]) -> Self {
        fn collect(blocks: &[crate::model::Block], out: &mut Vec<(BlockId, TableRef)>) {
            for b in blocks {
                match &b.kind {
                    BlockKind::DataTable(t) => out.push((b.id, t.clone())),
                    BlockKind::Table(t) => for cell in t.rows.iter().flatten() { collect(&cell.blocks, out); },
                    _ => {}
                }
                collect(&b.children, out);
            }
        }
        let mut refs = vec![];
        collect(blocks, &mut refs);
        Self { refs, sources: RefCell::new(None) }
    }

    fn grids(&self, store: &crate::shared_store::SharedStore, id: &str, generation: u64, inline: bool) -> Grids {
        if self.refs.is_empty() { return Grids::new(); }
        let mut sources = self.sources.borrow_mut();
        // A relist changes paths and trash state; the interval also covers private assets, which have no row.
        let now = Instant::now();
        if sources.as_ref().is_none_or(|s| s.generation != generation || now.duration_since(s.checked) >= TABLE_CHECK) {
            let paths = store.with(Some(id), |s| Ok(self.refs.iter().map(|(_, r)| card_table_path(s, id, r, inline)).collect())).unwrap_or_default();
            *sources = Some(CardSources { generation, checked: now, paths });
        }
        self.refs.iter().zip(&sources.as_ref().unwrap().paths)
            .filter_map(|((id, r), path)| Some((*id, card_grid(path.as_deref()?, r, inline)?))).collect()
    }
}

thread_local! {
    /// The top-level folder of the card being built: its asset paths are relative to it, which on a
    /// phone holding several folders need not be the one of the document in front (`active_dir`).
    static CARD_ROOT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}
fn card_root() -> std::path::PathBuf { CARD_ROOT.with(|r| r.borrow().clone()).unwrap_or_else(crate::store::Store::active_dir) }

/// The 数据库 shown on cards, their grids' top-left (`Still`) read off the main thread: reading a
/// table of 30,000 records took 100-400 ms, in the frame that first drew its card.
#[derive(Clone, PartialEq, Eq, Hash)]
struct GridKey { path: PathBuf, doc_id: Option<String>, table: Option<String>, view: Option<String>, inline: bool }
#[derive(Default)]
struct CardGrids {
    /// `None`: the file could not be read (asked again once its time changes); and when a card last
    /// asked for it: past `KEPT` grids the longest unasked goes.
    done: HashMap<GridKey, (Option<SystemTime>, Option<Rc<crate::table::still::Thumb>>, Instant)>,
    /// Asked for this frame, not yet being read.
    asked: Vec<(GridKey, TableRef)>,
    reading: std::collections::HashSet<GridKey>,
}
thread_local! { static GRIDS: std::cell::RefCell<CardGrids> = Default::default(); }
const KEPT: usize = 128;

/// A card's grid of the 数据库 `r` (`inline`: a block in a page), or none while it is read
/// (`fetch_card_grids`); a grid of an older file time stands in meanwhile.
fn card_grid(path: &Path, r: &TableRef, inline: bool) -> Option<Rc<crate::table::still::Thumb>> {
    let time = modified(path);
    let key = GridKey { path: path.into(), doc_id: r.doc_id.clone(), table: r.table.clone(), view: r.view.clone(), inline };
    GRIDS.with(|g| {
        let mut g = g.borrow_mut();
        let have = g.done.get_mut(&key).map(|(t, grid, used)| { *used = Instant::now(); (*t == time, grid.clone()) });
        if have.as_ref().is_none_or(|(fresh, _)| !fresh) && !g.reading.contains(&key) && !g.asked.iter().any(|(k, _)| *k == key) {
            g.asked.push((key, r.clone()));
        }
        have.and_then(|(_, grid)| grid)
    })
}

/// Reads the grids `card_grid` was asked for this frame on the background executor (the file, its
/// view run, cut to what a card shows), and draws the window again as each comes in; the main
/// thread only lays the cut copy out.
fn fetch_card_grids(cx: &mut Context<Workspace>) {
    let asked = GRIDS.with(|g| { let mut g = g.borrow_mut(); let asked = std::mem::take(&mut g.asked); for (k, _) in &asked { g.reading.insert(k.clone()); } asked });
    let (rows, width) = crate::table::still::Thumb::room();
    for (key, r) in asked {
        let (path, reference) = (key.path.clone(), r.clone());
        let read = cx.background_executor().spawn(async move {
            let _s = crate::devtools::span("card-grid-read");
            let before = file_modified(&path);
            let still = fdl_core::table::block_still(&path, &reference, rows, width);
            let after = file_modified(&path);
            (before == after, after, still)
        });
        cx.spawn(async move |this, cx| {
            let (stable, time, still) = read.await;
            let now = Instant::now();
            SEEN.with(|seen| seen.borrow_mut().insert(key.path.clone(), (now, time)));
            GRIDS.with(|g| {
                let mut g = g.borrow_mut();
                g.reading.remove(&key);
                if !stable { g.done.remove(&key); return; }
                let thumb = still.map(|s| crate::table::still::Thumb::new(s, &r, key.inline));
                if g.done.len() >= KEPT && !g.done.contains_key(&key) && let Some(old) = g.done.iter().min_by_key(|(_, (_, _, used))| *used).map(|(k, _)| k.clone()) { g.done.remove(&old); }
                g.done.insert(key, (time, thumb, now));
            });
            let _ = this.update(cx, |_, cx| cx.notify());
        }).detach();
    }
}

thread_local! { static SEEN: RefCell<HashMap<PathBuf, (Instant, Option<SystemTime>)>> = Default::default(); }
fn file_modified(path: &Path) -> Option<SystemTime> { std::fs::metadata(path).and_then(|m| m.modified()).ok() }

/// When `path` last changed, asked of the disk at most every 2 s: every card is drawn each
/// frame (a folder card's hover, a scroll), and a frame waiting on the disk drops.
fn modified(path: &Path) -> Option<SystemTime> {
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        let now = Instant::now();
        if let Some((at, t)) = seen.get(path) && now.duration_since(*at) < TABLE_CHECK { return *t }
        if seen.len() > 4096 { seen.retain(|_, (at, _)| now.duration_since(*at) < TABLE_CHECK); }
        let t = file_modified(path);
        seen.insert(path.to_path_buf(), (now, t));
        t
    })
}

fn has_subpage_list(blocks: &[crate::model::Block]) -> bool {
    blocks.iter().any(|b| match &b.kind {
        BlockKind::SubPageList => true,
        BlockKind::Table(t) => t.rows.iter().any(|row| row.iter().any(|cell| has_subpage_list(&cell.blocks))),
        _ => has_subpage_list(&b.children),
    })
}

fn thumb_blocks(blocks: &[crate::model::Block], budget: &mut usize, depth: usize, numbers: &EquationNumbers, eqnos: &mut EquationNumbers) -> Vec<crate::model::Block> {
    if depth > 8 { return vec![]; }
    let mut out = vec![];
    let mut sequence = 0;
    for b in blocks {
        if *budget == 0 { break; }
        *budget -= 1;
        let end = b.text.text.char_indices().nth(600).map_or(b.text.text.len(), |(i, _)| i);
        // A table owns its cell trees inside the kind, so bound those before cloning.
        let kind = match &b.kind {
            BlockKind::Table(t) => {
                let nr = t.rows.len().min(6); let nc = t.col_widths.len().min(6);
                let rows = t.rows.iter().take(nr).enumerate().map(|(r, row)| row.iter().take(nc).enumerate().map(|(c, cell)| {
                    crate::model::TableCell { blocks: thumb_blocks(&cell.blocks, budget, depth + 1, numbers, eqnos), bg: cell.bg.clone(), valign: cell.valign.clone(),
                        colspan: cell.colspan.min((nc - c) as u32), rowspan: cell.rowspan.min((nr - r) as u32) }
                }).collect()).collect();
                BlockKind::Table(crate::model::Table { col_widths: t.col_widths.iter().take(nc).copied().collect(), header_rows: t.header_rows.min(nr), header_col: t.header_col, caption: t.caption.clone(), rows, nowrap: (0..nc).map(|c| t.nowrap(c)).collect() })
            }
            BlockKind::Image { src, width, height, .. } => {
                let mut kind = b.kind.clone();
                // The file and missing dimensions found once per cached thumbnail, not each frame:
                // finding the file asks the disk (`moved_asset`), which a frame must not wait on.
                let path = crate::store::image_path_in(&card_root(), src);
                let dimensions = path.as_deref().and_then(crate::editor::image::shown_dims);
                let (iw, ih) = dimensions.map(|(w, h)| (w.max(1) as f32, h.max(1) as f32)).unwrap_or((690., 460.));
                let w = width.unwrap_or_else(|| height.map(|h| h * iw / ih).unwrap_or(iw)).max(1.);
                let h = height.unwrap_or(w * ih / iw).max(1.);
                // No wider than the page: a 1536 px picture would otherwise reserve its full height below a narrower drawing.
                let (w, h) = if w > 690. { (690., h * 690. / w) } else { (w, h) };
                if let BlockKind::Image { src, width, height, .. } = &mut kind {
                    *src = path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(); *width = Some(w); *height = Some(h);
                }
                kind
            }
            BlockKind::Raw { tag, .. } => BlockKind::Raw { tag: tag.clone(), xml: String::new() },
            // A 画板's pictures, found in the card's top-level folder now: drawn later, they were
            // looked for in the one in front (`active_dir`) and stayed placeholders.
            BlockKind::Board(bd) if bd.files.values().any(|f| f.path.is_some()) => {
                let root = card_root();
                let mut board = (**bd).clone();
                for f in board.files.values_mut() {
                    if let Some(p) = f.path.as_deref().and_then(|s| crate::store::image_path_in(&root, s)) { f.path = Some(p.to_string_lossy().into_owned()); }
                }
                BlockKind::Board(std::sync::Arc::new(board))
            }
            kind => kind.clone(),
        };
        let text = b.text.slice(0..end);
        let mut preview = crate::model::RichText::default();
        for (range, marks) in text.spans() {
            let mut marks = marks.clone();
            if marks.inline.as_ref().is_some_and(|i| i.equation().is_some()) {
                preview.push(&text.text[range], marks);
                continue;
            }
            let label = marks.inline.as_ref().map(|inline| match &inline.kind {
                crate::model::InlineKind::Equation(_) => unreachable!(),
                crate::model::InlineKind::File(file) => file.name.clone(),
                crate::model::InlineKind::Button(button) => button.text.clone(),
                crate::model::InlineKind::Reminder(reminder) => crate::editor::reminder::reminder_label(reminder, " "),
                crate::model::InlineKind::DocLink(doc) => display_title(&doc.title).to_string(),
                crate::model::InlineKind::Footnote(id) => format!("[{id}]"),
                crate::model::InlineKind::Other { tag } => tag.clone(),
            }).map(|label| label.chars().take(160).collect::<String>());
            if let Some(inline) = &marks.inline { match &inline.kind {
                crate::model::InlineKind::Equation(_) => {},
                crate::model::InlineKind::Button(_) => marks.bold = true,
                crate::model::InlineKind::DocLink(_) | crate::model::InlineKind::File(_) => marks.link = Some(String::new()),
                _ => {},
            } }
            marks.inline = None;
            preview.push(&text.text[range].replace('\u{fffc}', label.as_deref().unwrap_or("")), marks);
        }
        let mut copy = crate::model::Block::new(kind, preview);
        if let Some(n) = numbers.get(&b.id) { eqnos.insert(copy.id, *n); }
        if let BlockKind::Ordered { seq } = &mut copy.kind { sequence = seq.unwrap_or(sequence + 1); *seq = Some(sequence); } else { sequence = 0; }
        copy.bg = b.bg.clone(); copy.align = b.align;
        copy.children = thumb_blocks(&b.children, budget, depth + 1, numbers, eqnos);
        out.push(copy);
    }
    out
}

/// A 数据库 in a page's card is drawn no taller than the tallest card (`render_page_grid`).
const GRID_ROOM: f32 = 420.;

/// Folder page cards decode pictures at this share of the size they are drawn:
/// a card is small and glanced at, so a softer picture costs nothing.
const THUMB: f32 = 0.75;

/// Long edge drawn for a picture `w` wide with this width / height `ratio`.
fn thumb_long(w: f32, ratio: f32) -> f32 { (if ratio >= 1. { w } else { w / ratio }) * THUMB }

fn thumb_block(b: &crate::model::Block, depth: usize, ink: Option<Hsla>, quote: bool, th: &ThumbPaint<'_>) -> AnyElement {
    thumb_block_in(b, depth, ink, quote, false, 0, th)
}

/// The text colour of block `b` as the editor gives it (`spec_for`): the body ink, a heading's or a
/// quote's own colour from the theme, a callout's text colour (`ink`) over them, a done to-do's last.
fn thumb_spec(b: &crate::model::Block, ink: Option<Hsla>, quote: bool) -> crate::editor::text::TextSpec {
    use crate::editor_theme::{self as theme, Theme};
    let mut spec = crate::editor::text::TextSpec::body();
    if let BlockKind::Heading { level, .. } = b.kind && let Some(c) = theme::heading_color(level) { spec.color = c; }
    spec.dim_marks = quote;
    if quote && !crate::settings::feishu() {
        if let Some(c) = theme::style().color("quote.color") { spec.color = c; }
        spec.italic = theme::style().flag("quote.italic");
    }
    if let Some(c) = ink { spec.color = c; }
    if let BlockKind::Todo { done: true } = b.kind { spec.color = Theme::todo_done(); spec.strike_all = crate::settings::feishu() || theme::style().flag("done.strike"); }
    spec
}

/// A card's text runs, coloured by the editor's own rule (`text::run_colors`): a note reads in the
/// same colours in its card as open, whatever the theme, light or dark; the card only draws it smaller.
fn thumb_runs(b: &crate::model::Block, spec: &crate::editor::text::TextSpec) -> Vec<TextRun> {
    use crate::editor_theme as theme;
    let s = bs::scale();
    b.text.runs.iter().map(|r| {
        let mut f = font(if r.marks.code { theme::MONO_FONT } else { theme::ui_family() });
        f.weight = if r.marks.bold { FontWeight::BOLD } else { bs::weight(&b.kind) };
        if r.marks.italic || spec.italic { f.style = FontStyle::Italic; }
        let (ink, mark) = crate::editor::text::run_colors(spec, &r.marks);
        TextRun { len: r.len, font: f, color: ink,
            background_color: mark.or_else(|| r.marks.code.then(bs::code_surface)),
            underline: (r.marks.underline || r.marks.link.is_some()).then_some(UnderlineStyle { thickness: px(s), color: None, wavy: false }),
            strikethrough: (r.marks.strike || spec.strike_all).then_some(StrikethroughStyle { thickness: px(s), color: None }) }
    }).collect()
}

fn thumb_block_in(b: &crate::model::Block, depth: usize, ink: Option<Hsla>, quote: bool, cell: bool, list_depth: usize, th: &ThumbPaint<'_>) -> AnyElement {
    // The note's colours are the document theme's, as in the editor, not the window chrome's.
    use crate::editor_theme::{self as theme, Theme, craft};
    let s = bs::scale();
    let metrics = bs::typography(&b.kind);
    let (font_size, line_height) = if cell && !matches!(b.kind, BlockKind::Heading { .. } | BlockKind::Code { .. }) { (14., 22.) } else { (metrics.size, metrics.line_height) };
    // A heading no bigger than the card's title: its line shrinks with it.
    let shrink = if matches!(b.kind, BlockKind::Heading { .. }) { (bs::HEADING_MAX / (font_size * s)).min(1.) } else { 1. };
    let spec = thumb_spec(b, ink, quote);
    let color = spec.color;
    let mut node = div().w_full().min_w_0().flex_none().flex().flex_col()
        .text_size(px(font_size * s * shrink)).line_height(px(line_height * s * shrink)).text_color(color)
        .when(b.kind.has_text(), |d| d.min_h(px(line_height * s * shrink)));
    if let Some(bg) = b.bg.as_ref().and_then(|c| theme::block_bg(&c.0)) { node = node.rounded(px(6. * s)).bg(bs::display_fill(bg)); }
    match &b.kind {
        BlockKind::Image { src, width, height, caption, .. } => {
            // `thumb_blocks` put the file found in `src` ("" when there is none).
            let path = (!src.is_empty()).then(|| std::path::PathBuf::from(src.to_string()));
            let ratio = width.unwrap_or(690.).max(1.) / height.unwrap_or(460.).max(1.);
            node = match b.align { crate::model::Align::Left | crate::model::Align::Justify => node.items_start(), crate::model::Align::Center => node.items_center(), crate::model::Align::Right => node.items_end() };
            // Reserve the proportional height at the available width before loading.
            let media = div().relative().flex_none().w_full().max_w_full().overflow_hidden().when_some(*width, |d, w| d.w(px(w * s)))
                .map(|mut d| { d.style().aspect_ratio = Some(ratio); d });
            node = node.child(if let Some(path) = path {
                // The web demo fetches pictures on first use: an empty frame until then.
                if fdl_core::vfs::pending(&path) { media.into_any_element() } else {
                media.child(picture(&path, thumb_long(width.unwrap_or(690.).min(690.), ratio) * s).absolute().inset_0().size_full().min_w_0().min_h_0().rounded(px(bs::RADIUS * s)).object_fit(ObjectFit::Contain)).into_any_element() }
            } else {
                media.rounded(px(bs::RADIUS * s)).bg(bs::code_surface()).flex().items_center().justify_center().child(icon("image-broken", 24. * s, Theme::text_disabled())).into_any_element()
            });
            return node.when_some(caption.as_ref().filter(|c| !c.is_empty()), |d, caption| d.child(div().w_full().max_w_full().when_some(*width, |d, w| d.w(px(w * s))).mt(px(6. * s)).text_size(px(13. * s)).line_height(px(20. * s)).text_color(Theme::text_caption()).text_center().child(caption.clone()))).into_any_element();
        }
        BlockKind::Divider => return node.h(px(25. * s)).justify_center().child(div().h(px(s)).w_full().bg(Theme::line_divider())).into_any_element(),
        BlockKind::Grid => node = node.flex_row().gap(px(20. * s)),
        BlockKind::Column { .. } => node = node.flex_1(),
        BlockKind::Quote => node = node.relative().py(px(bs::QUOTE_PAD * s)).pl(px(bs::QUOTE_INSET * s))
            .child(div().absolute().left_0().top_0().bottom_0().w(px(bs::QUOTE_BAR * s)).rounded_full().bg(Theme::quote_bar())),
        BlockKind::Callout { emoji, bg, border, text_color, .. } => {
            let tc = text_color.as_ref().and_then(|c| theme::text_color(&c.0)).or(ink);
            let mut body = div().flex_1().min_w_0().flex().flex_col();
            if depth < 8 { for (i, child) in b.children.iter().enumerate() {
                let gap = if i == 0 { 0. } else { bs::gap(&b.children[i - 1].kind).1.max(bs::gap(&child.kind).0) };
                body = body.child(div().mt(px(gap * s)).child(thumb_block_in(child, depth + 1, tc, quote, cell, list_depth, th)));
            } }
            let first_line = b.children.first().map(|b| bs::typography(&b.kind).line_height).unwrap_or(theme::body_line());
            // the editor's fill and rim when the callout names none (render.rs)
            let fill = bg.as_ref().and_then(|c| theme::callout_bg(&c.0)).unwrap_or(theme::c(craft::O50));
            let rim = border.as_ref().and_then(|c| theme::callout_border(&c.0)).unwrap_or(theme::c(craft::O200));
            return node.relative().p(px(bs::INSET * s)).rounded(px(bs::CALLOUT_RADIUS * s)).border(px(s)).border_color(rim).bg(fill)
                .child(div().flex().gap(px(bs::ICON_GAP * s)).child(div().size(px(bs::ICON * s)).mt(px((first_line - bs::ICON) / 2. * s)).text_size(px(20. * s)).line_height(px(22. * s)).flex_none().child(emoji.clone())).child(body)).into_any_element();
        }
        BlockKind::Code { lang, caption, wrap, .. } => {
            node = node.rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(bs::code_surface()).font_family(theme::MONO_FONT)
                .child(div().h(px(bs::CODE_HEADER * s)).pl(px(28. * s)).pr(px(8. * s)).rounded_t(px((bs::RADIUS - 1.) * s)).bg(bs::code_header()).flex().items_center().font_family(theme::ui_family()).text_size(px(13. * s)).text_color(Theme::text_caption()).child(crate::editor::code_name(caption.as_deref(), lang)));
            let spans = crate::highlight::spans(lang, &b.text.text);
            let mut body = div().pt(px(14. * s)).pb(px(18. * s)).pr(px(20. * s)).flex().flex_col();
            let mut off = 0;
            for (i, line) in b.text.text.split('\n').enumerate() {
                let end = off + line.len();
                let mut cuts = vec![off, end];
                for (r, _, _) in &spans {
                    if r.start > off && r.start < end { cuts.push(r.start); }
                    if r.end > off && r.end < end { cuts.push(r.end); }
                }
                cuts.sort_unstable(); cuts.dedup();
                let runs = cuts.windows(2).map(|r| {
                    let h = spans.iter().find(|(h, _, _)| h.start <= r[0] && r[1] <= h.end);
                    let mut f = font(theme::MONO_FONT); if h.is_some_and(|(_, _, it)| *it) { f.style = FontStyle::Italic; }
                    TextRun { len: r[1] - r[0], font: f, color: h.map_or(Theme::text_code(), |(_, c, _)| *c), background_color: None, underline: None, strikethrough: None }
                }).collect::<Vec<_>>();
                body = body.child(div().flex().items_start()
                    .child(div().w(px(bs::CODE_GUTTER * s)).mr(px(bs::CODE_GAP * s)).flex_none().text_right().text_color(Theme::text_caption()).child((i + 1).to_string()))
                    .child(div().min_w_0().flex_1().overflow_hidden().when(!*wrap, |d| d.whitespace_nowrap()).child(if line.is_empty() { StyledText::new(" ") } else { StyledText::new(line.to_string()).with_runs(runs) })));
                off = end + 1;
            }
            return node.child(body).into_any_element();
        }
        BlockKind::Table(table) => {
            let widths: Vec<f32> = table.col_widths.iter().map(|w| w * s).collect();
            let mut table_el = div().grid().grid_col_widths(widths.clone()).w(px(widths.iter().sum())).max_w_full();
            for (r, c, value) in table.cells() {
                let (rs, cs) = (value.rowspan as usize, value.colspan as usize);
                let header = r < table.header_rows || (table.header_col && c == 0);
                let mut col = div().min_w_0().flex().flex_col().row_start(r as i16 + 1).row_end((r + rs) as i16 + 1).col_start(c as i16 + 1).col_end((c + cs) as i16 + 1)
                    .p(px(8. * s)).border_r(px(s)).border_b(px(s)).when(r == 0, |d| d.border_t(px(s))).when(c == 0, |d| d.border_l(px(s))).border_color(bs::table_line())
                    .when(header, |d| d.bg(Theme::table_header())).when_some(value.bg.as_ref().and_then(|c| theme::block_bg(&c.0)), |d, c| d.bg(bs::display_fill(c)))
                    .map(|d| match value.valign.as_deref() { Some("middle") => d.justify_center(), Some("bottom") => d.justify_end(), _ => d });
                for (i, child) in value.blocks.iter().enumerate() {
                    let gap = if i == 0 { 0. } else { bs::gap(&value.blocks[i - 1].kind).1.min(6.).max(bs::gap(&child.kind).0.min(8.)) };
                    col = col.child(div().mt(px(gap * s)).child(thumb_block_in(child, depth + 1, ink, quote, true, 0, th)));
                }
                table_el = table_el.child(col);
            }
            return node.child(table_el).into_any_element();
        }
        BlockKind::File(f) => return node.p(px(12. * s)).rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(bs::code_surface()).flex_row().items_center().gap(px(12. * s))
            .child(icon("file-text", 30. * s, Theme::icon())).child(div().flex_1().min_w_0().text_size(px(15. * s)).font_weight(FontWeight::MEDIUM).child(f.name.clone())).into_any_element(),
        BlockKind::Countdown(c) => {
            let left = c.remaining(crate::time::now_ms());
            let color = u32::from_str_radix(c.color.trim_start_matches('#'), 16).map(theme::c).unwrap_or(Theme::primary_500());
            let mut ink = bs::display_ink(color); ink.l = ink.l.min(0.38);
            let mut row = div().flex().justify_center().gap(px(16. * s));
            for (i, value) in [left / 86400, left / 3600 % 24, left / 60 % 60, left % 60].into_iter().enumerate() {
                row = row.child(div().flex().flex_col().items_center().child(div().size(px(52. * s)).rounded(px(8. * s)).bg(bs::highlight(color)).flex().items_center().justify_center().font_family(theme::MONO_FONT).font_weight(FontWeight::MEDIUM).text_size(px(26. * s)).text_color(ink).child(format!("{value:02}")))
                    .child(div().mt(px(4. * s)).text_size(px(14. * s)).line_height(px(20. * s)).text_color(Theme::text_caption()).child([crate::settings::text("天"), crate::settings::text("时"), crate::settings::text("分"), crate::settings::text("秒")][i])));
            }
            return node.py(px(18. * s)).rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(bs::code_surface()).child(row).into_any_element();
        }
        BlockKind::SubPageList => {
            node = node.p(px(8. * s)).rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(Theme::bg_overlay());
            if b.children.is_empty() { return node.h(px(96. * s)).justify_center().text_center().text_color(Theme::text_caption()).child(crate::settings::text("目录下暂无子页面")).into_any_element(); }
            for child in &b.children { node = node.child(div().py(px(9. * s)).px(px(6. * s)).flex().items_start().gap(px(6. * s)).child(icon("doc", 16. * s, Theme::icon())).child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(child.text.text.clone()))); }
            return node.into_any_element();
        }
        // a 画板 block: its board fit into the block's box (painters cached by board version)
        BlockKind::Board(bd) => {
            let board = bd.clone();
            return node.h(px(bd.height * s)).rounded(px(8. * s)).border(px(s)).border_color(Theme::line_border()).bg(crate::board::render::canvas_color(bd)).overflow_hidden()
                .child(canvas(|_, _, _| {}, move |bounds, _, window, cx| crate::board::render::paint_card(&board, bounds, window, cx)).size_full()).into_any_element();
        }
        // a 数据库: its grid as it shows, cut at the tallest card
        BlockKind::DataTable(_) => return node.children(th.grids.get(&b.id).map(|g| g.element(s, GRID_ROOM))).into_any_element(),
        BlockKind::Raw { tag, .. } => return node.p(px(8. * s)).rounded(px(8. * s)).bg(Theme::bg_overlay()).text_color(Theme::text_caption()).child(crate::localized_format!("<{tag}> 已保留的内容", "<{tag}> Preserved content")).into_any_element(),
        _ => {}
    }
    if b.kind.has_text() {
        let runs = thumb_runs(b, &spec);
        let marker = match b.kind {
            BlockKind::Bullet => Some(div().w(px(24. * s)).h(px(line_height * s)).pl(px(4. * s)).flex_none().flex().items_center().child(match list_depth % 3 {
                0 => div().size(px(5.5 * s)).rounded_full().bg(Theme::text_caption()),
                1 => div().size(px(5.5 * s)).rounded_full().border(px(s)).border_color(Theme::text_caption()),
                _ => div().size(px(5. * s)).bg(Theme::text_caption()),
            }).into_any_element()),
            BlockKind::Ordered { seq } => Some(div().min_w(px(18. * s)).mr(px(6. * s)).flex_none().text_color(Theme::text_caption()).child(crate::editor::core::ordered_marker(seq.unwrap_or(1), list_depth)).into_any_element()),
            BlockKind::Todo { done } => Some(div().w(px(24. * s)).h(px(line_height * s)).flex_none().flex().items_center().child(div().size(px(16. * s)).rounded(px(4. * s)).border(px(s)).border_color(if done { Theme::primary_500() } else { Theme::text_disabled() }).bg(if done { Theme::primary_500() } else { Theme::bg_body() }).flex().items_center().justify_center().when(done, |d| d.child(icon("todo-check", 12. * s, gpui::white())))).into_any_element()),
            _ => None,
        };
        let text = if b.text.runs.iter().any(|r| r.marks.inline.as_ref().is_some_and(|i| i.equation().is_some())) {
            text_preview::PreviewText { text: b.text.clone(), runs, size: font_size * s, line_height: line_height * s, align: b.align, eq_counter: th.eqnos.get(&b.id).copied().unwrap_or(0) }.into_any_element()
        } else { StyledText::new(b.text.text.clone()).with_runs(runs).into_any_element() };
        node = node.child(div().flex().items_start().children(marker).child(div().min_w_0().flex_1().map(|d| match b.align { crate::model::Align::Center => d.text_center(), crate::model::Align::Right => d.text_right(), _ => d }).child(text)));
    }
    if depth < 8 { for (i, child) in b.children.iter().enumerate() {
        let nested = b.kind.nests();
        let gap = if i == 0 { if nested { 8. } else { 0. } } else { bs::gap(&b.children[i - 1].kind).1.max(bs::gap(&child.kind).0) };
        node = node.child(div().min_w_0().when(!matches!(b.kind, BlockKind::Grid), |d| d.mt(px(gap * s)))
            .when(nested, |d| d.pl(px(25. * s)))
            .when(matches!(b.kind, BlockKind::Grid), |d| d.flex().w_0().map(|mut d| { d.style().flex_grow = Some(match child.kind { BlockKind::Column { ratio } => ratio, _ => 1. }); d }))
            .child(thumb_block_in(child, depth + 1, ink, quote || matches!(b.kind, BlockKind::Quote), cell, list_depth + usize::from(nested), th)));
    } }
    node.into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortDir { Asc, Desc }
impl SortDir {
    fn key(self) -> &'static str { match self { Self::Asc => "asc", Self::Desc => "desc" } }
    fn of(key: &str) -> Self { if key == "asc" { Self::Asc } else { Self::Desc } }
    fn flip(self) -> Self { match self { Self::Asc => Self::Desc, Self::Desc => Self::Asc } }
    fn label(self) -> &'static str { crate::settings::tr(if self == Self::Asc { "升序" } else { "降序" }, if self == Self::Asc { "Ascending" } else { "Descending" }) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageSort { Manual, Visited, Modified, Created, Title, Kind }
/// The orders as every 排序 menu lists them (显示, the sidebar's, 仅此文件夹 without 手动排序).
pub(crate) const SORTS: [PageSort; 6] = [PageSort::Manual, PageSort::Title, PageSort::Created, PageSort::Modified, PageSort::Visited, PageSort::Kind];
impl PageSort {
    fn key(self) -> &'static str { match self { Self::Manual => "manual", Self::Visited => "visited", Self::Modified => "modified", Self::Created => "created", Self::Title => "title", Self::Kind => "kind" } }
    fn of(key: &str) -> Self { match key { "manual" => Self::Manual, "modified" => Self::Modified, "created" => Self::Created, "title" => Self::Title, "kind" => Self::Kind, "visited" => Self::Visited, _ => Self::Manual } }
}
impl PageSort {
    fn label(self) -> &'static str {
        match self {
            Self::Manual => crate::settings::tr("手动排序", "Manual order"),
            Self::Visited => "最近访问时间",
            Self::Modified => "最近修改时间",
            Self::Created => "创建时间",
            Self::Title => "标题",
            Self::Kind => "类型",
        }
    }
    /// The direction a column sorts by the first time it is picked.
    fn default_dir(self) -> SortDir { if matches!(self, Self::Title | Self::Kind) { SortDir::Asc } else { SortDir::Desc } }
    /// 手动排序 has no direction; the others do.
    fn directional(self) -> bool { self != Self::Manual }
    /// A folder's own sort as saved (`Settings::folder_sorts`): `None` for a key this
    /// build does not know. 手动排序 is never one of them: a folder's own sort is automatic.
    fn parse(key: &str) -> Option<Self> {
        match key { "visited" => Some(Self::Visited), "modified" => Some(Self::Modified), "created" => Some(Self::Created), "title" => Some(Self::Title), "kind" => Some(Self::Kind), _ => None }
    }
}

/// The field and direction one folder sorts by on its own (文件夹级排序), read from
/// `Settings::folder_sorts`. Its subtree shows by it until a folder inside sets another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SortSpec { pub field: PageSort, pub dir: SortDir }

/// Folder id → the sort it set for itself; the global one (`PageSort` / `SortDir` on
/// `FolderPage`) is what every folder without a nearer folder here follows.
pub(crate) type FolderSorts = HashMap<String, SortSpec>;

/// `Settings::folder_sorts` read as sorts: an entry whose field this build does not
/// know is ignored, and a missing or unknown direction is the field's first. Ids are
/// kept exactly as saved, so a folder that leaves and comes back keeps its sort; one
/// that no longer names a folder is never looked up and costs nothing.
pub(crate) fn parse_folder_sorts(saved: &HashMap<String, crate::store::FolderSort>) -> FolderSorts {
    saved.iter().filter_map(|(id, s)| {
        let field = PageSort::parse(s.sort.as_deref()?)?;
        let dir = s.dir.as_deref().and_then(|d| match d { "asc" => Some(SortDir::Asc), "desc" => Some(SortDir::Desc), _ => None }).unwrap_or_else(|| field.default_dir());
        Some((id.clone(), SortSpec { field, dir }))
    }).collect()
}

/// A sort as `Settings::folder_sorts` saves it.
fn saved_sort(spec: SortSpec) -> crate::store::FolderSort {
    crate::store::FolderSort { sort: Some(spec.field.key().to_string()), dir: Some(spec.dir.key().to_string()) }
}

thread_local! {
    /// Where a folder menu's 排序 row (文件夹级排序) and its submenu were last painted: the submenu
    /// levels with the row, and a click in the submenu is not one outside the menu.
    static SORT_ROW: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
    static SORT_SUB: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
}

/// A click at `p` lands in the open 排序 submenu: its menu's `on_mouse_down_out` leaves the menu open.
pub(crate) fn in_sort_sub(p: Point<Pixels>) -> bool { SORT_SUB.with(|s| s.get()).is_some_and(|b| b.contains(&p)) }

/// Opens (`true`) or shuts a folder menu's 排序 submenu; true when that changed something.
pub(crate) type SortSubSet = Rc<dyn Fn(&mut Workspace, bool) -> bool>;

/// `SortSubSet` for a row's menu (a folder's, a top-level folder's): its `sub`.
pub(crate) fn row_sort_sub() -> SortSubSet {
    Rc::new(|w, on| w.row_menu.as_mut().filter(|m| m.sub != on).map(|m| m.sub = on).is_some())
}

/// `SortSubSet` for the page's 显示 menu.
pub(crate) fn view_sort_sub() -> SortSubSet {
    Rc::new(|w, on| { let changed = w.folder_page.sort_sub != on; w.folder_page.sort_sub = on; changed })
}

pub struct FolderPage {
    pub grid: bool,
    /// The list's time columns turned off (#536: a list of titles alone).
    pub hidden_cols: Vec<Col>,
    /// A phone's cards: a preview not built yet is queued here and built between frames
    /// (`pump_thumbs`), not in the frame that scrolls it into view.
    pub(crate) thumb_queue: RefCell<Vec<String>>,
    pub(crate) thumb_deferred: std::cell::Cell<bool>,
    /// Documents that could not be read (still in iCloud, mid-write) and when: asked for again a little later, not every frame.
    pub(crate) thumb_failed: RefCell<HashMap<String, web_time::Instant>>,
    pub(crate) thumb_task: Option<Task<()>>,
    pub(crate) folder_grid_scroll: UniformListScrollHandle,
    pub(crate) folder_list_scroll: UniformListScrollHandle,

    grid_scrollbar: Rc<crate::design::ScrollBar>,
    list_scrollbar: Rc<crate::design::ScrollBar>,
    /// The 搜索 dialog's results (`search.rs`).
    pub(crate) search_scrollbar: Rc<crate::design::ScrollBar>,
    sort: PageSort,
    sort_dir: SortDir,
    folders_first: bool,
    /// 文件夹级排序 (from `settings.folder_sorts`): a folder's own field and direction.
    /// A new map on every change, so the sidebar's row cache can tell by the `Rc` alone.
    overrides: Rc<FolderSorts>,
    /// `settings.folder_sorts` as saved, written back as it is but for the folders set here: an
    /// entry a newer build wrote (an order this one does not know) stays.
    saved_sorts: HashMap<String, crate::store::FolderSort>,
    /// 显示's 仅此文件夹 submenu is open.
    pub sort_sub: bool,
    /// The header's 显示 menu (view and sort) is open.
    pub view_menu: bool,
    thumbs: RefCell<HashMap<String, (u64, Thumb, web_time::Instant)>>,
    /// Last-frame bounds of the controls the popovers hang from.
    anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// Folder cards and dragging into them (`folder_card.rs`).
    pub(crate) folders: crate::folder_card::FolderCards,
    /// The level last shown, kept while the entries (`Level::key`: their
    /// `generation`) and the order stay as they were:
    /// copying and sorting a folder of 3,000 notes took most of a frame.
    level: RefCell<Option<Level>>,
    /// The list row under the pointer (its element id), so the hairlines on
    /// both sides of it hide (`ui::row_line`); the trash list shares it.
    pub(crate) list_hover: Option<SharedString>,
    /// 瀑布流 (`masonry`): its scroll, springs, pictures and viewer.
    pub(crate) masonry: crate::masonry::Masonry,
    /// 表格 (文件夹表): the tables open, by folder page.
    pub(crate) tables: crate::folder_table::FolderTables,
}

struct Level { key: (u64, u64), parent: Option<String>, order: Order, entries: Rc<Vec<Entry>> }

impl Default for FolderPage {
    fn default() -> Self {
        FolderPage {
            grid: true,
            hidden_cols: vec![],
            thumb_queue: Default::default(),
            thumb_deferred: Default::default(),
            thumb_failed: Default::default(),
            thumb_task: None,
            folder_grid_scroll: Default::default(),
            folder_list_scroll: Default::default(),
            // both run down to the window's bottom corner
            grid_scrollbar: Rc::new(crate::design::ScrollBar::corners(0., crate::design::scroll::WINDOW_R)),
            list_scrollbar: Rc::new(crate::design::ScrollBar::corners(0., crate::design::scroll::WINDOW_R)),
            search_scrollbar: Default::default(),
            // Manual: the sidebar's order (`Meta::place`), so both lists read the same.
            sort: PageSort::Manual,
            sort_dir: SortDir::Desc,
            // 文件夹优先 by default, as Windows lists them; `load_page_view` reads what was saved.
            folders_first: true,
            overrides: Default::default(),
            saved_sorts: Default::default(),
            sort_sub: false,
            view_menu: false,
            thumbs: Default::default(),
            anchors: Default::default(),
            folders: Default::default(),
            level: Default::default(),
            list_hover: None,
            masonry: Default::default(),
            tables: Default::default(),
        }
    }
}

impl FolderPage {
    /// The page list's current order, for anything else that lists pages
    /// (the sidebar's tree).
    pub(crate) fn order(&self) -> Order {
        Order { field: self.sort, dir: self.sort_dir, folders_first: self.folders_first }
    }

    /// 文件夹级排序 as loaded, and saved again as it is (`save_page_view`).
    pub(crate) fn overrides(&self) -> &Rc<FolderSorts> { &self.overrides }

    /// The sort `folder` set for itself, if it set one.
    pub(crate) fn own_sort(&self, folder: &str) -> Option<SortSpec> { self.overrides.get(folder).copied() }

    /// Sets `folder`'s own sort; `None` makes it follow its nearest set parent, else
    /// the global one. The map is replaced, never edited, so caches keyed by the `Rc`
    /// see the change.
    pub(crate) fn set_override(&mut self, folder: &str, spec: Option<SortSpec>) {
        let mut m: FolderSorts = (*self.overrides).clone();
        match spec {
            Some(s) => { m.insert(folder.to_string(), s); self.saved_sorts.insert(folder.to_string(), saved_sort(s)); }
            None => { m.remove(folder); self.saved_sorts.remove(folder); }
        }
        self.overrides = Rc::new(m);
    }

    /// The order the rows under `parent` show in: the nearest folder that set its own
    /// sort (`parent` itself or an ancestor of it) wins, else the global order. Under
    /// 手动排序 there are no overrides: every folder keeps the order it was arranged in.
    pub(crate) fn effective_order(&self, parent: Option<&str>, entries: &[Entry]) -> Order {
        let base = self.order();
        match self.sort_owner(parent, entries).and_then(|id| self.overrides.get(id)) {
            Some(s) => Order { field: s.field, dir: s.dir, folders_first: base.folders_first },
            None => base,
        }
    }

    /// The folder whose own sort the rows under `parent` show (`parent` itself or the nearest
    /// ancestor set on its own); None: they follow the global order.
    pub(crate) fn sort_owner<'a>(&self, parent: Option<&'a str>, entries: &'a [Entry]) -> Option<&'a str> {
        if self.sort == PageSort::Manual || self.overrides.is_empty() { return None }
        let mut cur = parent;
        // A parent chain with a cycle ends at the cap; it is not a folder's sort anyway.
        for _ in 0..4096 {
            let id = cur?;
            if self.overrides.contains_key(id) { return Some(id) }
            cur = entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.as_deref()).filter(|p| *p != id);
        }
        None
    }

    /// Tracks the hovered list row; true when it changed.
    pub(crate) fn hover_row(&mut self, key: &SharedString, on: bool) -> bool {
        let was = self.list_hover.clone();
        if on { self.list_hover = Some(key.clone()) } else if self.list_hover.as_ref() == Some(key) { self.list_hover = None }
        was != self.list_hover
    }

    pub(crate) fn anchor(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.anchors.borrow().get(key).copied()
    }

    /// Records the element's bounds under `key` each frame.
    pub(crate) fn track(&self, key: &'static str) -> impl IntoElement {
        let rec = self.anchors.clone();
        canvas(move |b, _, _| {
            rec.borrow_mut().insert(key, b);
        }, |_, _, _, _| {})
        .absolute()
        .inset_0()
    }
}

/// The column drawn as sorted; 标题 and 手动排序 mark their own header.
fn sort_col(order: Order) -> Option<Col> {
    match order.field {
        PageSort::Visited => Some(Col::Visited),
        PageSort::Modified => Some(Col::Modified),
        PageSort::Created => Some(Col::Created),
        PageSort::Title | PageSort::Kind | PageSort::Manual => None,
    }
}

/// The arrow on a sorted column: down for 降序, up for 升序. A chevron turned
/// over, rather than a second icon, so both directions share one glyph.
fn sort_glyph(dir: SortDir, size: f32) -> Svg {
    let g = icon("chevron-down", size, Theme::icon_muted());
    if dir == SortDir::Asc { g.with_transformation(Transformation::rotate(radians(std::f32::consts::PI))) } else { g }
}

/// Sort a folder's page. 手动排序 is the sidebar's order; the
/// automatic ones never write it, and fall back to it (then the id) for equal
/// values, so equal pages keep the order the user arranged by hand.
pub(crate) fn sort_entries(v: &mut [Entry], order: Order) {
    v.sort_by(|a, b| order.cmp(a, b));
}

/// What a folder's page shows of `parent` (`None`: the top level), in `order`: the sidebar's
/// `Tree::with_order` sorts the same rows with the same `Order`, so the two agree (#479).
/// A folder's 正文 is the folder's own card, not one inside it.
pub(crate) fn level_of(entries: &[Entry], parent: Option<&str>, order: Order) -> Vec<Entry> {
    let notes: std::collections::HashSet<&str> = entries.iter().filter_map(|e| e.note.as_deref()).collect();
    let mut v: Vec<Entry> = entries.iter().filter(|e| e.meta.parent.as_deref() == parent && !notes.contains(e.id.as_str())).map(crate::tree::face).collect();
    sort_entries(&mut v, order);
    v
}

/// How pages are ordered, as one value: the folder pages' setting, used there and by the
/// sidebar's tree so both lists always agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Order {
    pub field: PageSort,
    pub dir: SortDir,
    pub folders_first: bool,
}

impl Order {
    pub(crate) fn cmp(&self, a: &Entry, b: &Entry) -> std::cmp::Ordering {
        // 手动排序: every row keeps the hand order on disk, top-level folders' rows included
        // (`folders.json`'s order, which a drag rewrites).
        if self.field == PageSort::Manual {
            return (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id));
        }
        // 降序 is 升序 turned over whole, ties included (the Finder, Explorer): equal values keep the
        // hand order going up and reverse it coming down, so a switch of direction always shows.
        let order = match self.field {
            // As the Finder lists names: `第2章` before `第10章`, `apple` beside `Apple`.
            PageSort::Title => fdl_core::natural::cmp(&a.title, &b.title),
            PageSort::Visited => visited(a).cmp(&visited(b)),
            PageSort::Modified => a.meta.modified.cmp(&b.meta.modified),
            PageSort::Created => a.meta.created.cmp(&b.meta.created),
            PageSort::Kind => kind_class(a).cmp(&kind_class(b)).then_with(|| fdl_core::natural::cmp(&a.title, &b.title)),
            PageSort::Manual => std::cmp::Ordering::Equal,
        }.then_with(|| a.meta.place().cmp(&b.meta.place())).then_with(|| a.id.cmp(&b.id));
        let order = if self.dir == SortDir::Asc { order } else { order.reverse() };
        // 文件夹优先 holds in either direction.
        let group = if self.folders_first { b.meta.folder.is_some().cmp(&a.meta.folder.is_some()) } else { std::cmp::Ordering::Equal };
        group.then(order)
    }
}

/// Folders never given a view open as cards unless a list was picked: one choice for both
/// layouts, a phone's old one (`page_phone_list`, before 0.2.11) when the wide layout kept none.
pub(crate) fn grid_of(s: &crate::store::Settings) -> bool { !(s.page_list || s.page_phone_list) }

/// 按类型: folders, documents, Markdown, 画板, then 数据表. Names order equals kinds.
fn kind_class(e: &Entry) -> u8 {
    use crate::store::DocKind;
    match e.meta.kind {
        _ if e.meta.folder.is_some() => 0,
        DocKind::Doc => if e.meta.markdown { 2 } else { 1 },
        DocKind::Board => 3,
        DocKind::Table => 4,
    }
}

fn visited(e: &Entry) -> u64 {
    if let Some(t) = HELD.with_borrow(|h| if h.1.is_empty() { None } else { h.1.get(&e.id).map(|v| v.1) }) { return t; }
    if e.meta.opened > 0 { e.meta.opened } else { e.meta.modified }
}

thread_local! {
    /// 最近访问时间: what was just opened keeps its place in the lists on screen (飞书 and Finder
    /// keep the sidebar still), sorted by the visit it had until its folder is shown or unfolded
    /// again (`release_visits`). The generation, then id → (parent, visit sorted by).
    static HELD: RefCell<(u64, HashMap<String, (Option<String>, u64)>)> = Default::default();
}

/// `level_of`, made once for the windows that show the same rows (entries.rs): a folder of
/// 15,000 pages is a dozen MB of cards a window. Held while some window holds it.
fn shared_level(rows: &std::sync::Arc<Vec<Entry>>, parent: Option<&str>, order: Order) -> Rc<Vec<Entry>> {
    type Made = (std::sync::Weak<Vec<Entry>>, u64, Option<String>, Order, std::rc::Weak<Vec<Entry>>);
    thread_local! { static LEVELS: std::cell::RefCell<Vec<Made>> = const { std::cell::RefCell::new(vec![]) }; }
    let held = held_generation();
    LEVELS.with_borrow_mut(|made| {
        made.retain(|m| m.0.strong_count() > 0 && m.4.strong_count() > 0);
        let same = |m: &&Made| m.1 == held && m.3 == order && m.2.as_deref() == parent && std::ptr::eq(m.0.as_ptr(), std::sync::Arc::as_ptr(rows));
        if let Some(level) = made.iter().find(same).and_then(|m| m.4.upgrade()) { return level }
        let level = Rc::new(level_of(rows, parent, order));
        made.push((std::sync::Arc::downgrade(rows), held, parent.map(str::to_string), order, Rc::downgrade(&level)));
        level
    })
}

/// Bumps whenever `HELD` changes, so the cached orders (`Level`, the sidebar's rows) are redone.
pub(crate) fn held_generation() -> u64 { HELD.with_borrow(|h| h.0) }

/// Names sort another way (the interface language changed, `fdl_core::natural`): the cached orders are redone.
pub(crate) fn names_resorted() { HELD.with_borrow_mut(|h| h.0 += 1) }

/// `e` sorts by the visit it has now until released; one held already keeps the first.
pub(crate) fn hold(e: &Entry) {
    let t = visited(e);
    HELD.with_borrow_mut(|h| if !h.1.contains_key(&e.id) { h.1.insert(e.id.clone(), (e.meta.parent.clone(), t)); h.0 += 1; });
}

/// Sort what is in `parent` (`None`: everything) by its latest visits again.
pub(crate) fn release_visits(parent: Option<&str>) {
    HELD.with_borrow_mut(|h| {
        let n = h.1.len();
        h.1.retain(|_, v| parent.is_some_and(|p| v.0.as_deref() != Some(p)));
        if h.1.len() != n { h.0 += 1; }
    });
}

fn cell_text(e: &Entry, c: Col) -> String {
    match c {
        Col::Modified => crate::ui::format_visit(e.meta.modified),
        Col::Created => crate::ui::format_visit(e.meta.created),
        Col::Visited => crate::ui::format_visit(visited(e)),
    }
}

/// The title column grows three times as fast as the others.
fn weight3(mut d: Div) -> Div {
    d.style().flex_grow = Some(3.);
    d
}

/// A document's icon: its emoji, or the monochrome page glyph.
pub(crate) fn entry_icon(e: &Entry) -> AnyElement {
    if e.meta.folder.is_some() && e.note.is_none() { return icon("folder", 22., Theme::icon()).mr(px(13.)).into_any_element(); }
    match &e.icon {
        _ if e.meta.named_by_file() => crate::search::doc_icon_named(crate::search::file_glyph(&e.meta)).mr(px(12.)).into_any_element(),
        Some(em) => div().size(px(24.)).mr(px(12.)).flex_none().flex().items_center().justify_center().text_size(px(18.)).child(em.clone()).into_any_element(),
        None => doc_icon().mr(px(12.)).into_any_element(),
    }
}

impl Workspace {
    /// In 批量管理 a click checks or unchecks; otherwise it opens.
    pub(crate) fn card_click(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.batch.is_none() { return self.open(id, window, cx) }
        if !self.in_batch_scope(id) { return }
        if !self.toggle_check(id) {
            self.show_toast_kind(crate::ui::ToastKind::Error, &crate::localized_format!("一次最多选择 {} 项", "Select up to {} items at a time", crate::sidebar::BATCH_LIMIT), cx);
        }
        cx.notify();
    }

    /// The row's / card's checkbox while 批量管理 is on.
    pub(crate) fn card_check(&self, e: &Entry) -> Option<crate::design::Checkbox> {
        use crate::sidebar::{BATCH_LIMIT, Check, checkbox};
        let sel = self.batch.as_ref().filter(|_| self.in_batch_scope(&e.id))?;
        let on = sel.contains(&e.id);
        Some(checkbox(if on { Check::On } else { Check::Off }, !on && sel.len() >= BATCH_LIMIT))
    }

    /// One level of the tree as a folder's page shows it.
    /// Cards show no body, links or reminders: the entries come without them (`tree::face`).
    pub(crate) fn level_entries(&self, parent: Option<&str>) -> Rc<Vec<Entry>> {
        let (key, order) = (self.list_key(), self.level_order(parent));
        let mut level = self.folder_page.level.borrow_mut();
        if let Some(l) = level.as_ref().filter(|l| l.key == key && l.order == order && l.parent.as_deref() == parent) { return l.entries.clone(); }
        let entries = shared_level(&self.entries.shared(), parent, order);
        *level = Some(Level { key, parent: parent.map(str::to_string), order, entries: entries.clone() });
        entries
    }

    /// The order the rows under `parent` show in: the nearest folder set on its own
    /// (文件夹级排序) wins, else the global one — the sidebar's tree and the folder
    /// page both sort through this, so the two lists agree.
    pub(crate) fn level_order(&self, parent: Option<&str>) -> Order {
        self.folder_page.effective_order(parent, &self.entries)
    }

    /// Numbers the pages not yet placed by hand. `record`: as an undo step of its own (picking
    /// 手动排序); opening a folder (`open_folder`) writes it into whatever is being recorded, so
    /// ⌘Z never first undoes a renumbering nobody sees.
    pub(crate) fn prepare_manual_order(&mut self, record: bool, cx: &mut Context<Self>) -> bool {
        if self.tree_writes_pending() { return false; }
        let previous = self.store.track_file_changes();
        match self.store.initialize_manual_order() {
            Err(e) => { self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx); return false; }
            // Already in order: nothing written, the rows stand.
            Ok(false) => return true,
            Ok(true) => self.entries.set(self.store.list()),
        }
        if record { self.remember_files(previous, crate::settings::tr("初始化手动排序", "Initialize manual order")); }
        true
    }

    pub(crate) fn manual_page_sort(&self) -> bool { self.folder_page.sort == PageSort::Manual }

    /// What the lists' cached orders depend on: the entries and the visits held (`HELD`).
    pub(crate) fn list_key(&self) -> (u64, u64) { (self.entries.generation(), held_generation()) }

    /// Before `store.touch(id)`: under 最近访问时间 the item keeps sorting by its visit until now.
    /// The order that matters is the one of the level the row is shown in — a folder the
    /// entry sits in may sort by visits on its own while the global setting does not.
    pub(crate) fn hold_visit(&self, id: &str) {
        let Some(e) = self.entries.iter().find(|e| e.id == id) else { return };
        if self.level_order(e.meta.parent.as_deref()).field != PageSort::Visited { return }
        hold(e)
    }

    /// A list header: clicking it sorts by that column; clicking the sorted
    /// one flips the direction. Headers without an order are not clickable.
    fn sort_head(&self, id: SharedString, label: &'static str, sorted: bool, on: Option<PageSort>, order: Order, cx: &mut Context<Self>) -> Stateful<Div> {
        let dir = order.dir;
        div()
            .id(id)
            .relative()
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(ROW_RADIUS))
            .text_size(px(13.))
            .line_height(px(24.))
            .text_color(if sorted { Theme::text() } else { list_header_text() })
            .when(sorted, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(on.is_some(), |d| d.cursor_control().hover(|s| s.bg(Theme::fill_hover())))
            .child(crate::settings::label(label))
            .when(sorted, |d| d.child(sort_glyph(dir, 12.)))
            .when_some(on, |d, field| d.on_click(cx.listener(move |w, _, _, cx| w.sort_open_folder(field, cx))))
    }

    /// A column header on the open folder's page edits the order the page shows, where it is
    /// set: the folder's own sort, or the ancestor's it follows; otherwise (手动排序 too) the
    /// global order, as the header always did. A header never gives a folder a sort of its own.
    fn sort_open_folder(&mut self, field: PageSort, cx: &mut Context<Self>) {
        let owner = self.folder_page.sort_owner(self.folder_current.as_deref(), &self.entries).map(str::to_string);
        let Some((owner, own)) = owner.and_then(|o| Some((o.clone(), self.folder_page.own_sort(&o)?))) else { return self.sort_by(field, cx) };
        let dir = if own.field == field { own.dir.flip() } else { field.default_dir() };
        self.set_folder_sort(&owner, Some(SortSpec { field, dir }), cx);
    }

    /// Pick or clear (`None`: 跟随全局) a folder's own sort (文件夹级排序).
    pub(crate) fn set_folder_sort(&mut self, folder: &str, spec: Option<SortSpec>, cx: &mut Context<Self>) {
        self.folder_page.set_override(folder, spec);
        // A sort picked shows everything in it, the latest visits too.
        release_visits(None);
        self.save_page_view();
        self.folder_page.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_page.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_page.view_menu = false;
        self.folder_page.sort_sub = false;
        self.row_menu = None;
        cx.notify();
    }

    /// A folder menu's 排序 row (文件夹级排序), `label` for its menu; its submenu (`folder_sort_sub`)
    /// is `open`. Off under 手动排序, which uses no folder's own sort.
    pub(crate) fn folder_sort_row(&self, id: &'static str, label: &'static str, open: bool, set: SortSubSet, cx: &mut Context<Self>) -> MenuItem {
        let manual = self.folder_page.sort == PageSort::Manual;
        let (hover, key, click) = (set.clone(), set.clone(), set);
        MenuItem::new(id).icon("sort-down").label(label).submenu(true).open(open && !manual).disabled(manual)
            .child(canvas(|b, _, _| SORT_ROW.with(|r| r.set(Some(b))), |_, _, _, _| {}).absolute().inset_0())
            .on_hover(crate::design::sub_hover(cx.listener(move |w, on: &bool, _, cx| { if *on && hover(w, true) { cx.notify(); } })))
            .opens(crate::docmenu::on_ws(cx, move |w, cx| { key(w, true); cx.notify(); }))
            // A click opens it too (Radix's sub-trigger), which is all a finger has: a tap leaves no
            // pointer resting on the row for the hover to open it (a phone's 显示 › 仅此文件夹 never did).
            .on_click(cx.listener(move |w, _, _, cx| { if !manual { click(w, true); cx.notify(); } }))
    }

    /// For the menu holding the 排序 row: the pointer on any other row shuts its submenu (Radix),
    /// after the grace on the way to it (`design::sub_move`).
    pub(crate) fn sort_sub_shut(&self, set: SortSubSet, cx: &mut Context<Self>) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
        crate::design::sub_move(cx.listener(move |w, ev: &MouseMoveEvent, _, cx| {
            if SORT_ROW.with(|r| r.get()).is_some_and(|b| b.contains(&ev.position)) { return }
            if set(w, false) { cx.notify(); }
        }))
    }

    /// The 排序 row's submenu, beside the row, when `open`: 跟随全局, the five automatic orders,
    /// and 升序 / 降序 once `folder` sorts on its own. Picking the order it has flips it, as the
    /// global rows do.
    pub(crate) fn folder_sort_sub(&self, folder: &str, open: bool, set: SortSubSet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = SORT_ROW.with(|r| r.get()).filter(|_| open && self.folder_page.sort != PageSort::Manual);
        let Some(row) = row else { SORT_SUB.with(|s| s.set(None)); return None };
        let pad = px(crate::design::menu::PAD);
        let own = self.folder_page.own_sort(folder);
        // the menu's span across, its top a row's padding above this one: the first row levels with it;
        // lifted as far as it would reach under a phone's home indicator (the window only snaps a menu
        // back that runs off its edge, not one that stops in the safe area)
        use crate::design::menu::{PAD, ROW_H, SEP_H};
        let h = 2. * PAD + if own.is_some() { 8. * ROW_H + 2. * SEP_H } else { 6. * ROW_H + SEP_H };
        let top = row.top() - pad;
        let top = top - px((h - crate::design::room(point(row.left(), top), Anchor::TopLeft)).max(0.));
        let span = Bounds::new(point(row.left() - pad, top), size(row.size.width + pad * 2., px(0.)));
        let follow = folder.to_string();
        let mut sub = Popover::new("folder-sort-sub").menu().submenu().w(px(crate::design::menu_w::SM))
            .keyboard(crate::docmenu::on_ws(cx, move |w, cx| { set(w, false); cx.notify(); }))
            .child(canvas(|b, _, _| SORT_SUB.with(|s| s.set(Some(b))), |_, _, _, _| {}).absolute().inset_0())
            .child(MenuItem::new("folder-sort-follow").label(crate::settings::tr("跟随全局", "Follow global")).checked(own.is_none())
                .on_click(cx.listener(move |w, _, _, cx| w.set_folder_sort(&follow, None, cx))))
            .child(MenuSeparator::new());
        for (index, field) in SORTS[1..].iter().copied().enumerate() {
            let f = folder.to_string();
            sub = sub.child(MenuItem::new(SharedString::from(format!("folder-sort-{index}"))).label(crate::settings::label(field.label()))
                .checked(own.is_some_and(|s| s.field == field))
                .on_click(cx.listener(move |w, _, _, cx| {
                    let dir = match w.folder_page.own_sort(&f) { Some(s) if s.field == field => s.dir.flip(), _ => field.default_dir() };
                    w.set_folder_sort(&f, Some(SortSpec { field, dir }), cx);
                })));
        }
        if let Some(spec) = own {
            sub = sub.child(MenuSeparator::new());
            for (index, dir) in [SortDir::Asc, SortDir::Desc].into_iter().enumerate() {
                let f = folder.to_string();
                sub = sub.child(MenuItem::new(SharedString::from(format!("folder-dir-{index}"))).label(dir.label()).checked(spec.dir == dir)
                    .on_click(cx.listener(move |w, _, _, cx| w.set_folder_sort(&f, Some(SortSpec { field: spec.field, dir }), cx))));
            }
        }
        Some(deferred(crate::design::beside(span, 4., false).child(sub)).with_priority(2).into_any_element())
    }

    /// Pick a sort field. Picking the current one flips 升序 / 降序; picking
    /// 手动排序 freezes the order shown right now, so later edits cannot
    /// reshuffle it.
    pub(crate) fn sort_by(&mut self, field: PageSort, cx: &mut Context<Self>) {
        if field == PageSort::Manual {
            if self.folder_page.sort != PageSort::Manual && !self.prepare_manual_order(true, cx) { return; }
            self.folder_page.sort = PageSort::Manual;
        } else if self.folder_page.sort == field {
            self.folder_page.sort_dir = self.folder_page.sort_dir.flip();
        } else {
            self.folder_page.sort = field;
            self.folder_page.sort_dir = field.default_dir();
        }
        // A sort picked shows everything in it, the latest visits too.
        release_visits(None);
        self.save_page_view();
        self.folder_page.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_page.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn thumb(&self, e: &Entry) -> Thumb {
        let root = self.store.top_of(&e.id).and_then(|k| self.store.top_path(&k));
        let was = CARD_ROOT.with(|r| r.replace(root));
        let t = self.thumb_in(e);
        CARD_ROOT.with(|r| *r.borrow_mut() = was);
        t
    }

    fn thumb_in(&self, e: &Entry) -> Thumb {
        use std::hash::{Hash, Hasher};
        let mut stamp = rustc_hash::FxHasher::default();
        e.meta.modified.hash(&mut stamp);
        crate::settings::feishu().hash(&mut stamp);
        let base_stamp = stamp.finish();
        // If the preview contains no sibling subpages, modified + settings uniquely
        // identifies it without rebuilding the whole tree on every frame.
        let listed = (self.entries.generation(), base_stamp);
        if let Some((m, t, used)) = self.folder_page.thumbs.borrow_mut().get_mut(&e.id)
            && (if t.has_subpages { t.listed.get() == listed } else { *m == base_stamp }) { *used = Instant::now(); return t.clone(); }
        // A phone's cards: not read and laid out in the frame that scrolls the card in. What
        // it showed last (or its title alone) stands in until `pump_thumbs` has built it.
        if self.folder_page.thumb_deferred.get() {
            let mut q = self.folder_page.thumb_queue.borrow_mut();
            let waits = self.folder_page.thumb_failed.borrow().get(&e.id).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
            if !waits && !q.contains(&e.id) { q.push(e.id.clone()); }
            return self.folder_page.thumbs.borrow().get(&e.id).map(|(_, t, _)| t.clone()).unwrap_or_default();
        }
        // A child-page list shows the other pages in the document's folder, as in
        // the open document (`sync_sub_pages`).
        let tree = crate::tree::Tree::new(&self.entries);
        // A document with children (a folder's 正文) lists them.
        let level = if e.note.is_some() { Some(e.id.as_str()) } else { e.meta.parent.as_deref() };
        let children: Vec<&Entry> = tree.children(level).iter().copied().filter(|p| p.id != e.id).collect();
        let mut full_stamp = stamp;
        for child in &children { (&child.id, &child.title, &child.icon).hash(&mut full_stamp); }
        let full_stamp = full_stamp.finish();
        if let Some((m, t, used)) = self.folder_page.thumbs.borrow_mut().get_mut(&e.id)
            && *m == full_stamp {
            *used = Instant::now();
            t.listed.set(listed);
            return t.clone();
        }
        let _s = crate::devtools::span("thumb-miss");
        // The derived rows exist only in this preview tree and never enter the editor/store.
        fn subpages(blocks: &mut [crate::model::Block], entries: &[&Entry], budget: &mut usize) {
            for b in blocks {
                if matches!(b.kind, BlockKind::SubPageList) {
                    b.children = entries.iter().take(*budget).map(|e| crate::model::Block::text(&format!("{}{}", e.icon.as_ref().map(|i| format!("{i} ")).unwrap_or_default(), display_title(&e.title)))).collect();
                    *budget -= b.children.len();
                } else {
                    subpages(&mut b.children, entries, budget);
                    if let BlockKind::Table(t) = &mut b.kind { for row in &mut t.rows { for cell in row { subpages(&mut cell.blocks, entries, budget); } } }
                }
            }
        }
        // A phone's card is half a desktop one: what fits on it is all that is laid out.
        let mut budget = if crate::design::touch() { 8 } else { 32 };
        let mut eqnos = HashMap::new();
        let id = e.note.as_deref().unwrap_or(&e.id);
        let doc = { let _s = crate::devtools::span("thumb-load"); self.store.with(Some(id), |s| s.load_for_card(id)) };
        let loaded = doc.as_ref().map(|doc| {
            // a table file: its grid, the card's whole face (its title is the card's)
            if e.meta.kind == crate::store::DocKind::Table {
                return doc.blocks.iter().filter(|b| matches!(b.kind, BlockKind::DataTable(_))).cloned().collect();
            }
            let numbers = crate::editor::equation_numbers(doc);
            thumb_blocks(&doc.blocks, &mut budget, 0, &numbers, &mut eqnos)
        });
        let read = loaded.is_ok();
        let mut blocks = loaded.unwrap_or_default();
        let has_subpages = has_subpage_list(&blocks);
        if has_subpages { subpages(&mut blocks, &children, &mut budget); }
        let tables = CardTables::new(&blocks);
        let stamp = if has_subpages { full_stamp } else { base_stamp };
        let t: Thumb = Rc::new(ThumbContent { blocks, eqnos, has_subpages, tables, listed: Cell::new(listed) });
        // A failed read (mid-write by another process, still in iCloud) is not
        // remembered: the card would stay blank until the document changes.
        if !read { return t; }
        let mut thumbs = self.folder_page.thumbs.borrow_mut();
        // Keep recent previews warm without retaining every document ever visited.
        if thumbs.len() >= 128 && !thumbs.contains_key(&e.id) {
            let oldest = thumbs.iter().min_by_key(|(_, (_, _, used))| *used).map(|(id, _)| id.clone());
            if let Some(id) = oldest { thumbs.remove(&id); }
        }
        thumbs.insert(e.id.clone(), (stamp, t.clone(), web_time::Instant::now()));
        t
    }

    /// Builds the previews a phone's cards asked for, one document a turn, each file read
    /// off the UI thread first: scrolling never waits for a card's document.
    pub(crate) fn pump_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.folder_page.thumb_task.is_some() || self.folder_page.thumb_queue.borrow().is_empty() { return }
        self.folder_page.thumb_task = Some(cx.spawn(async move |this, cx| {
            loop {
                // The card asked for last is the one on screen now.
                let Ok(Some((id, path))) = this.update(cx, |w, _| { let id = w.folder_page.thumb_queue.borrow_mut().pop()?; let path = w.store.file_path(&id); Some((id, path)) }) else { break };
                // Warms the file for the read below.
                if let Some(path) = path { cx.background_executor().spawn(async move { let _ = std::fs::read(path); }).await; }
                let built = this.update(cx, |w, cx| {
                    let Some(e) = w.entries.iter().find(|e| e.id == id).cloned() else { return };
                    let was = w.folder_page.thumb_deferred.replace(false);
                    let _ = w.thumb(&e);
                    w.folder_page.thumb_deferred.set(was);
                    if w.folder_page.thumbs.borrow().contains_key(&id) { w.folder_page.thumb_failed.borrow_mut().remove(&id); } else { w.folder_page.thumb_failed.borrow_mut().insert(id.clone(), web_time::Instant::now()); }
                    cx.notify();
                });
                if built.is_err() { break }
                cx.background_executor().timer(std::time::Duration::from_millis(1)).await;
            }
            let _ = this.update(cx, |w, _| w.folder_page.thumb_task = None);
        }));
    }

    /// The grid's scroll position (a carried card scrolls it).
    pub(crate) fn page_grid_scroll(&self) -> ScrollHandle { self.folder_page.folder_grid_scroll.0.borrow().base_handle.clone() }

    /// Folder pages as cards: the desktop's choice, or on a phone the folder's view as near as
    /// a phone shows it (`phone_list`; 批量管理 there keeps the cards it had).
    pub(crate) fn shows_grid(&self, window: &Window) -> bool {
        if crate::theme::compact(f32::from(window.viewport_size().width)) { !self.phone_list() || self.batch.is_some() } else { self.folder_page.grid }
    }

    fn open_row_menu(&mut self, id: &str, key: &str, cx: &mut Context<Self>) {
        let b = self.more_bounds.borrow().get(key).copied();
        let Some(b) = b else { return };
        let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
        self.row_menu = Some(RowMenu { id: id.to_string(), pos, corner, sub: false, batch: false, from: Some(key.to_string()) });
        cx.notify();
    }

    pub(crate) fn card_more(&self, e: &Entry, key: String, cx: &mut Context<Self>) -> crate::design::Button {
        let id = e.id.clone();
        let (rec, k2) = (self.more_bounds.clone(), key.clone());
        let open = self.row_menu.as_ref().is_some_and(|m| m.id == e.id && m.from.as_deref() == Some(key.as_str()));
        crate::design::Button::ghost(SharedString::from(key.clone()))
            .sized(crate::design::ButtonSize::Xs)
            .relative()
            .icon("ellipsis")
            .has_popup().selected(open)
            .child(canvas(move |b, _, _| {
                rec.borrow_mut().insert(key.clone(), b);
            }, |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |w, _, _, cx| {
                cx.stop_propagation();
                w.open_row_menu(&id, &k2, cx);
            }))
    }

    /// A newly opened folder page starts at its top.
    pub(crate) fn reset_folder_scroll(&self) {
        self.folder_page.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_page.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_page.masonry.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// The folder pages' view and sort order are remembered (`settings.json`).
    /// Whether folder pages list by hand (手动排序) under these settings, as `load_page_view` reads them.
    pub(crate) fn sorts_by_hand(s: &crate::store::Settings) -> bool { s.page_sort.as_deref().map(PageSort::of).unwrap_or(PageSort::Manual) == PageSort::Manual }

    pub(crate) fn load_page_view(&mut self) {
        let s = self.store.settings();
        self.folder_page.grid = grid_of(&s);
        self.folder_page.hidden_cols = COLS.into_iter().filter(|c| s.page_hidden_cols.iter().any(|k| k == c.key())).collect();
        self.folder_page.folders_first = s.page_folders_first.unwrap_or(true);
        // Never set: 手动排序, the sidebar's own order; one picked stays as it was saved.
        self.folder_page.sort = s.page_sort.as_deref().map(PageSort::of).unwrap_or(PageSort::Manual);
        release_visits(None);
        // Settings from before directions existed keep the order they used to show.
        self.folder_page.sort_dir = s.page_sort_dir.as_deref().map(SortDir::of).unwrap_or_else(|| self.folder_page.sort.default_dir());
        // 文件夹级排序: unknown orders are not used, and they and stale folder ids are saved back as they were.
        self.folder_page.overrides = Rc::new(parse_folder_sorts(&s.folder_sorts));
        self.folder_page.saved_sorts = s.folder_sorts;
        self.store.set_place_by_hand(self.folder_page.sort == PageSort::Manual);
    }

    pub(crate) fn save_page_view(&mut self) {
        let mut s = self.store.settings();
        s.page_folders_first = Some(self.folder_page.folders_first);
        s.page_phone_list = false;
        s.page_hidden_cols = self.folder_page.hidden_cols.iter().map(|c| c.key().to_string()).collect();
        (s.page_list, s.page_sort) = (!self.folder_page.grid, Some(self.folder_page.sort.key().to_string()));
        s.page_sort_dir = Some(self.folder_page.sort_dir.key().to_string());
        s.folder_sorts = self.folder_page.saved_sorts.clone();
        self.store.set_place_by_hand(self.folder_page.sort == PageSort::Manual);
        if let Err(e) = self.store.save_settings(&s) { eprintln!("无法保存文件夹视图：{e}"); }
    }

    /// No folder open (2.8): nothing to list or sort, a way to open one.
    pub(crate) fn render_empty(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let header = crate::trash::page_header_with(self, div(), 18., cx);
        div().flex_1().min_w_0().h_full().flex().flex_col().child(header).child(self.empty_main(cx)).into_any_element()
    }

    fn page_row_lit(&self, entry: &Entry) -> bool {
        self.folder_page.list_hover.as_ref().is_some_and(|h| *h == format!("page-row-{}", entry.id))
            || self.row_menu.as_ref().is_some_and(|m| m.id == entry.id)
    }

    pub(crate) fn render_page_list(&self, entries: &Rc<Vec<Entry>>, cx: &mut Context<Self>) -> AnyElement {
        let list_scroll = &self.folder_page.folder_list_scroll;
        self.page_nav.cols.set(1);
        let cols: Vec<Col> = COLS.into_iter().filter(|c| !self.folder_page.hidden_cols.contains(c)).collect();
        // The arrows and the lit title follow the order shown (文件夹级排序 included).
        let order = self.level_order(self.folder_current.as_deref());
        let sort = sort_col(order);
        // The title is sized at about three times a column.
        let title_cell = || div().flex_grow_1().flex_shrink_1().flex_basis(relative(0.)).min_w(px(200.));
        let col_cell = || div().flex_grow_1().flex_shrink_1().flex_basis(relative(0.)).max_w(px(240.)).min_w(px(120.));
        // The list: 13pt tertiary headers over a hairline; the
        // sorted column in the text colour, semibold, with its arrow.
        // A row is lit while hovered or holding its menu; the lines touching it hide.
        // its top where the grid's first row starts, 64pt down the window
        let mut header = div()
            .h(px(33.))
            .mt(px(8.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(row_line(entries.first().is_some_and(|e| self.page_row_lit(e))))
            .child(
                weight3(title_cell()).pl(px(20.)).child(
                    self.sort_head(SharedString::from("page-col-title"), "标题", order.field == PageSort::Title, Some(PageSort::Title), order, cx),
                ),
            );
        for c in &cols {
            let sorted = sort == Some(*c);
            header = header.child(
                col_cell().pl(px(20.)).child(
                    self.sort_head(SharedString::from(format!("page-col-{}", c.label())), c.label(), sorted, c.sort(), order, cx),
                ),
            );
        }
        header = header.child(div().w(px(60.)).flex_none());
        let entries = entries.clone();
        // Nothing here: the illustration in the rows' place, as before the rows were virtual.
        let rows = if entries.is_empty() {
            div().id("page-rows").flex_1().min_h_0().overflow_y_scroll().track_scroll(&list_scroll.0.borrow().base_handle).px(px(24.)).pb(px(24.))
                .child(div().pt(px(72.)).child(empty_state("illus/empty-list.svg", crate::settings::text("当前列表暂无内容")))).into_any_element()
        } else { uniform_list("page-rows", entries.len(), cx.processor(move |ws, range: std::ops::Range<usize>, _, cx| {
            ws.folder_page.folders.clear_row_bounds();
            range.map(|i| {
                let e = &entries[i];
                let (id, id2, arm) = (e.id.clone(), e.id.clone(), e.id.clone());
                let menu_on = ws.row_menu.as_ref().is_some_and(|m| m.id == e.id);
                let check = ws.card_check(e);
                let key = SharedString::from(format!("page-row-{}", e.id));
                // Carried away: its place an empty row, as a card's is.
                if ws.card_dragging(&e.id) {
                    let slot = div().id(key).relative().h(px(56.)).child(ws.record_card(&e.id))
                        .child(div().absolute().inset_0().rounded(px(ROW_RADIUS)).bg(Theme::fill_hover()));
                    return div().px(px(24.)).child(ws.card_motion(&e.id, slot.into_any_element())).into_any_element();
                }
                let over = ws.card_drop_over(&e.id);
                let mut row = div()
                    .id(key.clone())
                    .relative().child(ws.record_card(&e.id)).children(crate::devtools::anchor_probe(format!("list:{}", display_title(&e.title))))
                    .when(check.is_none(), |d| d.on_mouse_down(MouseButton::Left, cx.listener(move |w, ev: &MouseDownEvent, _, cx| w.arm_card_drag(&arm, ev.position, cx))))
                    // Touch: a long press picks the row up, as a card's.
                    .when(check.is_none() && crate::design::touch(), |d| d.child(ws.doc_card_hold(&e.id, cx)))
                    .when(over, |d| d.bg(Theme::sidebar_drop()).rounded(px(ROW_RADIUS)))
                    .h(px(56.))
                    .flex()
                    .items_center()
                    .when(i > 0, |d| d.border_t_1().border_color(row_line(ws.page_row_lit(&entries[i - 1]) || ws.page_row_lit(e))))
                    .cursor_default()
                    .hover(row_hover)
                    .on_hover(cx.listener(move |w, on: &bool, _, cx| if w.folder_page.hover_row(&key, *on) { cx.notify() }))
                    .when(menu_on, |d| d.bg(Theme::fill_hover()).rounded(px(ROW_RADIUS)))
                    .on_click(cx.listener(move |w, ev: &ClickEvent, window, cx| if ev.modifiers().secondary(cx) && w.batch.is_none() { w.open_in_new_tab(&id, false, window, cx) } else { w.card_click(&id, window, cx) }))
                    .when(check.is_none(), |d| d.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                            w.row_menu = Some(RowMenu { id: id2.clone(), pos: ev.position, corner: Anchor::TopLeft, sub: false, batch: false, from: None });
                            cx.notify();
                        }),
                    ))
                    .child(
                        weight3(title_cell())
                            .pl(px(24.))
                            .pr(px(16.))
                            .flex()
                            .items_center()
                            .when_some(check, |d, c| d.child(c.mr(px(12.))))
                            .child(entry_icon(e))
                            .child(div().min_w_0().text_size(px(15.)).line_height(px(22.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(display_title(&e.title))))
                            .when(e.meta.pinned, |d| d.child(icon("pin-filled", 14., Theme::pinned()).ml(px(6.)))),
                    );
                for c in &cols {
                    row = row.child(col_cell().pl(px(24.)).text_size(px(13.)).text_color(Theme::text_caption()).whitespace_nowrap().overflow_hidden().child(cell_text(e, *c)));
                }
                row = row.child(div().w(px(60.)).flex_none().flex().justify_end().pr(px(12.)).when(ws.batch.is_none(), |d| d.child(ws.card_more(e, format!("page-more-{}", e.id), cx))));
                div().px(px(24.)).child(ws.card_motion(&e.id, row.into_any_element())).into_any_element()
            }).collect::<Vec<_>>()
        })).flex_1().min_h_0().pb(px(24.)).track_scroll(list_scroll).into_any_element() };
        div().flex_1().min_h_0().flex().flex_col().child(header.mx(px(24.)))
            .child(div().relative().flex_1().min_h_0().flex().flex_col()
                .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, _, cx| w.track_card_press(ev, cx)))
                .child(rows).child(self.folder_page.list_scrollbar.render(&list_scroll.0.borrow().base_handle))).into_any_element()
    }

    pub(crate) fn render_page_grid(&self, entries: &Rc<Vec<Entry>>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let grid_scroll = &self.folder_page.folder_grid_scroll;
        let main_w = self.pane_w(window);
        let avail = (main_w - 48.).max(1.);
        let entries = entries.clone();
        let mixed = entries.iter().any(|e| e.meta.folder.is_some() && e.note.is_none());
        // Folders spill past their cell (shadow, tab, the front flaring open), so
        // a level holding them gets more air between cells.
        let gap = if mixed { 24. } else { 16. };
        let wide_cols = (((avail + gap) / (200. + gap)).floor() as usize).max(1);
        let n = if wide_cols >= 4 { (((avail + gap) / (240. + gap)).floor() as usize).max(4) } else { (((avail + gap) / (160. + gap)).floor() as usize).clamp(1, 3) };
        // A card is always 5:6 at its column's width, a folder's too: its tab
        // inside that height, so folders and documents share top and bottom
        // edges (the maintainer, 2026-11-27).
        let col_w = (avail - gap * (n - 1) as f32) / n as f32;
        let card_h = col_w * (6. / 5.);
        let rows = entries.len().div_ceil(n);
        self.page_nav.cols.set(n);
        let grid = uniform_list("page-grid-area", rows, cx.processor(move |workspace, range: std::ops::Range<usize>, window, cx| {
            let cards: Vec<AnyElement> = range.map(|row| {
                let start = row * n;
                let end = (start + n).min(entries.len());
                div().w_full().h(px(card_h + gap)).px(px(24.)).pb(px(gap))
                    .grid().grid_cols(n as u16).gap(px(gap))
                    .children(entries[start..end].iter().map(|e| {
                        // A folder with a 正文 is a document with child pages: a document's card (#357).
                        let card = if e.meta.folder.is_some() && e.note.is_none() { workspace.render_folder_card(e, col_w, card_h, window, cx) }
                        else { workspace.render_doc_card(e, card_h, cx) };
                        workspace.card_motion(&e.id, card)
                    }))
                    .into_any_element()
            }).collect();
            fetch_card_grids(cx);
            cards
        }))
        // The last row's own 16 plus 32 more: 48 below the cards at the end,
        // clear of the window's rounded corner. (32: GPUI 0.2's uniform_list
        // counted its padding twice, and the cards end where that put them.)
        // The top padding sits inside the list's clip, so a folder's papers can
        // rise above the first row without being cut off — and that clip line is
        // where a row scrolling out of sight stops. It used to sit 4pt higher,
        // the list lifted into the tab row above it, so a scrolling row drew over
        // the tabs and the buttons beside them (#238). 16 under the header (the
        // maintainer, 2026-11-26): the first row's top 64pt down the window, the list
        // view's header where it starts; rows scroll right up to the header.
        .flex_1().min_h_0().pt(px(16.)).pb(px(32.)).track_scroll(grid_scroll);
        let scroll = grid_scroll.0.borrow().base_handle.clone();
        div().relative().flex_1().min_h_0().flex().flex_col()
            .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, _, cx| w.track_card_press(ev, cx)))
            .child(grid).child(self.folder_page.grid_scrollbar.render(&scroll)).into_any_element()
    }

    /// A document's first page in miniature: a card's face, and the papers
    /// in a folder that show one (`folder_card.rs`). `pad`: its margin.
    pub(crate) fn thumb_page(&self, e: &Entry, pad: f32) -> Div {
        let thumb = self.thumb(e);
        self.thumb_page_with(e, &thumb, pad, 0., GRID_ROOM)
    }

    /// `indent`: room before the title for 批量管理's checkbox; `h`: the card's height (a table file's grid is drawn to it).
    fn thumb_page_with(&self, e: &Entry, thumb: &Thumb, pad: f32, indent: f32, h: f32) -> Div {
        if thumb.blocks.is_empty() && e.title.trim().is_empty() {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(img(crate::trash::illus_for("illus/blank-doc.svg")).size(px(64.)))
                    .child(div().mt(px(4.)).text_size(px(14.)).line_height(px(22.)).text_color(Theme::text_placeholder()).child(crate::settings::text("空白文档")))
            } else {
                let mut p = div().size_full().p(px(pad)).overflow_hidden().flex().flex_col();
                p = p.child(div().flex_none().flex().items_start().gap(px(6.)).mb(px(8.)).pl(px(indent))
                    .when_some(e.icon.as_ref(), |d, emoji| d.child(div().flex_none().text_size(px(14.)).line_height(px(20.)).child(emoji.clone())))
                    .child(div().min_w_0().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::BOLD).child(e.title.clone())));
                // A 画板: its board, drawn to fit the rest of the card.
                if e.meta.kind == crate::store::DocKind::Board {
                    let board = thumb.blocks.iter().find_map(|b| match &b.kind { BlockKind::Board(bd) => Some(bd.clone()), _ => None }).unwrap_or_default();
                    return p.child(canvas(|_, _, _| {}, move |bounds, _, window, cx| crate::board::render::paint_card(&board, bounds, window, cx)).flex_1().w_full());
                }
                let inline = e.meta.kind != crate::store::DocKind::Table;
                let grids = thumb.tables.grids(&self.store, e.note.as_deref().unwrap_or(&e.id), self.entries.generation(), inline);
                // A 数据库: its grid's top-left, the rows the card has room for.
                if !inline {
                    return p.children(thumb.blocks.first().and_then(|b| grids.get(&b.id)).map(|g| g.element(bs::scale(), h - pad - 28.)));
                }
                let paint = ThumbPaint { eqnos: &thumb.eqnos, grids: &grids };
                for (i, block) in thumb.blocks.iter().enumerate() {
                    let (mt, _) = bs::gap(&block.kind);
                    let prev = if i == 0 { 0. } else { bs::gap(&thumb.blocks[i - 1].kind).1 };
                    p = p.child(div().flex_none().mt(px(mt.max(prev) * bs::scale())).child(thumb_block(block, 0, None, false, &paint)));
                }
                p
            }
    }

    pub(crate) fn render_doc_card(&self, e: &Entry, card_h: f32, cx: &mut Context<Self>) -> AnyElement { self.render_doc_card_with(e, card_h, true, cx) }

    /// `drag`: pressed, it starts a drag (not in a 瀑布流, whose order is the sort's).
    pub(crate) fn render_doc_card_with(&self, e: &Entry, card_h: f32, drag: bool, cx: &mut Context<Self>) -> AnyElement {
            const RING: f32 = 3.;
            let id = e.id.clone();
            let id2 = e.id.clone();
            let thumb = self.thumb(e);
            let radius = 32.;
            let menu_on = self.row_menu.as_ref().is_some_and(|m| m.id == e.id);
            let check = self.card_check(e);
            // 批量管理: the title steps aside for the checkbox, which sits on its first line.
            let page = self.thumb_page_with(e, &thumb, 18., if check.is_some() { CHECK_ROOM } else { 0. }, card_h);
            let arm = e.id.clone();
            // Carried away as a paper: its place stays as an empty slot of the
            // card's shape (no page, no cover), so nothing half-shows through.
            if self.card_dragging(&e.id) {
                return div().id(SharedString::from(format!("page-card-{}", e.id))).w_full().min_w_0().h(px(card_h)).relative()
                    .child(self.record_card(&e.id))
                    .child(crate::ui::squircle_surface(radius, Theme::fill_hover()).size_full())
                    .into_any_element();
            }
                div()
                    .id(SharedString::from(format!("page-card-{}", e.id)))
                    .when(check.is_none() && drag, |d| d.on_mouse_down(MouseButton::Left, cx.listener(move |w, ev: &MouseDownEvent, _, cx| w.arm_card_drag(&arm, ev.position, cx))))
                    .child(self.record_card(&e.id)).children(crate::devtools::anchor_probe(format!("card:{}", display_title(&e.title))))
                    .when(check.is_none(), |d| d.child(self.doc_card_hold(&e.id, cx)))
                    .w_full().min_w_0().h(px(card_h)).relative().group("page-card")
                    .flex_none()
                    // A loose sheet on a folder page: squircle corners, a 0.5pt
                    // hairline and the faintest lift; hover darkens the hairline.
                    .cursor_control()
                    // Inset as the folder card's shadow box is (6 a side, 10 from the top).
                    .child(div().absolute().left(px(6.)).right(px(6.)).top(px(10.)).bottom_0().rounded(px(radius * 0.6)).shadow(crate::design::shadow::sheet()))
                    .on_click(cx.listener(move |w, ev: &ClickEvent, window, cx| if ev.modifiers().secondary(cx) && w.batch.is_none() { w.open_in_new_tab(&id, false, window, cx) } else { w.card_click(&id, window, cx) }))
                    .when(check.is_none(), |d| d.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                            w.row_menu = Some(RowMenu { id: id2.clone(), pos: ev.position, corner: Anchor::TopLeft, sub: false, batch: false, from: None });
                            cx.notify();
                        }),
                    ))
                    .child(crate::ui::squircle_surface(radius, Theme::bg_body()).size_full().overflow_hidden().child(page.relative()))
                    .child(crate::ui::squircle_outline(radius, 0.5, Theme::line_sheet()))
                    // Hovered, or its menu open: a soft grey ring around the card.
                    .child(div().absolute().left(px(-RING)).right(px(-RING)).top(px(-RING)).bottom(px(-RING))
                        .when(!menu_on, |d| d.opacity(0.).group_hover("page-card", |s| s.opacity(1.)))
                        .child(crate::ui::squircle_outline(radius + RING, RING, Theme::ring_sheet())))
                    .when_some(check, |d, c| d.child(div().absolute().top(px(18.)).left(px(18.)).h(px(20.)).flex().items_center().child(c)))
                    .when(self.batch.is_none() && !crate::design::touch(), |d| d.child(
                        div().absolute().top(px(8.)).right(px(8.))
                            .when(!menu_on, |d| d.opacity(0.).group_hover("page-card", |s| s.opacity(1.)))
                            .child(self.card_more(e, format!("page-gmore-{}", e.id), cx).rounded_full().bg(Theme::bg_overlay())),
                    ))
            .into_any_element()
    }

    /// 显示设置 and the sort dropdown: the menu panel; the sort item is a
    /// native menu row.
    pub(crate) fn render_page_menus(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if !matches!(self.view, crate::app::View::Default | crate::app::View::Folder) {
            return out;
        }
        let place = |pos: Point<Pixels>, corner: Anchor, menu: Popover| {
            deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(2).into_any_element()
        };
        if self.folder_page.view_menu && let Some(b) = self.folder_page.anchor("page-view") {
            let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
            out.push(place(pos, corner, self.view_menu(self.phone_pages(window), cx)));
            if let Some(folder) = self.folder_current.as_deref() { out.extend(self.folder_sort_sub(folder, self.folder_page.sort_sub, view_sort_sub(), cx)); }
        }
        out
    }
}

#[cfg(test)]
mod card_tests {
    use super::{BlockKind, CardTables, Store, TableRef, card_table_path};
    use fdl_core::table::{Base, Value, block_still};

    #[test]
    fn card_tables_follow_the_original_through_trash_and_restore() {
        let lib = fdl_core::vfs::TestDir::new("quiet-card-tables").canonical();
        let mut store = Store::open_at(lib.path().into()).unwrap();
        let base = |row: &str| {
            let mut base = Base::blank_named(0, "Tasks", "Name");
            let table = &mut base.tables[0];
            table.records[0].set(table.fields[0].id, Value::Text(row.into()));
            base
        };
        let original = store.create_table_in("Tasks", &base("Original"), None).unwrap();
        let xml = format!("<title>Plan</title>\n<datatable doc-id=\"{original}\" src=\"Tasks.sqlite\"/>\n");
        let page = store.create_from(&fdl_core::docxml::parse(&xml).unwrap()).unwrap();
        let page_path = store.file_path(&page).unwrap();
        let saved = fdl_core::vfs::read_to_string(&page_path).unwrap();
        let doc = store.load_for_card(&page).unwrap();
        assert!(matches!(doc.blocks[0].kind, BlockKind::DataTable(_)));
        let tables = CardTables::new(&doc.blocks);
        let (_, reference) = &tables.refs[0];
        let row = |path: &std::path::Path, r: &TableRef| {
            let still = block_still(path, r, 5, 420.).unwrap();
            let table = still.table().unwrap();
            table.records[0].get(table.fields[0].id).clone()
        };
        let old = card_table_path(&store, &page, reference, true).unwrap();
        assert_eq!(row(&old, reference), Value::Text("Original".into()));

        store.delete(&original, None).unwrap();
        let replacement = store.create_table_in("Tasks", &base("Replacement"), None).unwrap();
        assert_eq!(store.file_path(&replacement).unwrap(), old);
        assert!(card_table_path(&store, &page, reference, true).is_none());
        let legacy = TableRef::new("Tasks.sqlite");
        let legacy_path = card_table_path(&store, &page, &legacy, true).unwrap();
        assert_eq!(row(&legacy_path, &legacy), Value::Text("Replacement".into()));

        store.restore(&original).unwrap();
        let restored = card_table_path(&store, &page, reference, true).unwrap();
        assert_ne!(restored, old);
        assert_eq!(restored, store.file_path(&original).unwrap());
        assert_eq!(row(&restored, reference), Value::Text("Original".into()));
        assert_eq!(fdl_core::vfs::read_to_string(&page_path).unwrap(), saved);
    }
}

#[cfg(test)]
mod sort_tests {
    // Not `use super::*`: it would bring in gpui's `test` attribute macro.
    use super::{FolderPage, Order, PageSort, SortDir, SortSpec, level_of, parse_folder_sorts, sort_entries, hold, release_visits, held_generation};
    use crate::store::Entry;

    fn page(id: &str, title: &str, modified: u64, created: u64, order: u64, folder: bool) -> Entry {
        Entry {
            id: id.into(),
            meta: crate::store::Meta {
                modified,
                created,
                order,
                // A page inside a folder: its hand order is `order`, not
                // `top_order` (which is only for the top level).
                parent: Some("p".into()),
                folder: folder.then(|| format!("{id}-dir")),
                ..Default::default()
            },
            title: title.into(),
            icon: None,
            body: "".into(),
            props: None,
            reminders: vec![],
            links: vec![],
            note: None,
            top: String::new(), tags: vec![], aliases: vec![],
        }
    }

    fn ids(v: &[Entry]) -> Vec<&str> { v.iter().map(|e| e.id.as_str()).collect() }

    #[test]
    fn manual_unless_picked() {
        assert!(crate::app::Workspace::sorts_by_hand(&crate::store::Settings::default()), "never set: 手动排序");
        let s: crate::store::Settings = serde_json::from_str(r#"{"home_sort":"visited","home_sort_dir":"asc"}"#).unwrap();
        assert!(!crate::app::Workspace::sorts_by_hand(&s), "a 最近访问时间 picked stays");
        assert_eq!((s.page_sort.as_deref(), s.page_sort_dir.as_deref()), (Some("visited"), Some("asc")));
        for (key, sort) in [("manual", PageSort::Manual), ("visited", PageSort::Visited), ("modified", PageSort::Modified), ("created", PageSort::Created), ("title", PageSort::Title)] {
            assert_eq!(PageSort::of(key), sort);
            assert_eq!(sort.key(), key, "saved back as it was read");
        }
        assert_eq!(PageSort::of("something newer"), PageSort::Manual);
    }

    #[test]
    fn an_opened_page_keeps_its_place_until_shown_again() {
        let visited = Order { field: PageSort::Visited, dir: SortDir::Desc, folders_first: false };
        let mut v = vec![page("a", "A", 0, 0, 1, false), page("b", "B", 0, 0, 2, false), page("c", "C", 0, 0, 3, false)];
        for (e, t) in v.iter_mut().zip([30, 20, 10]) { e.meta.opened = t; }
        let mut other = page("x", "X", 0, 0, 1, false);
        other.meta.parent = Some("q".into());
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["a", "b", "c"]);
        // c is opened: held at 10 while its list is on screen.
        let g = held_generation();
        hold(&v[2]);
        hold(&other);
        assert!(held_generation() > g, "the cached orders are redone");
        v[2].meta.opened = 99;
        hold(&v[2]);
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["a", "b", "c"], "no reordering on the spot, nor after a second open");
        // Another folder shown again leaves this one as it is.
        release_visits(Some("q"));
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["a", "b", "c"]);
        // Its own folder shown again (or unfolded): the latest visit.
        release_visits(Some("p"));
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["c", "a", "b"]);
        release_visits(None);
    }

    #[test]
    fn directions_apply_to_every_field() {
        let mut v = vec![
            page("a", "Banana", 20, 200, 3, false),
            page("b", "Apple", 10, 100, 2, false),
            page("c", "Cherry", 30, 300, 1, false),
        ];
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "a", "b"]);
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a", "c"]);
        sort_entries(&mut v, Order { field: PageSort::Created, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "a", "b"]);
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a", "c"]);
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "a", "b"]);
        // By title as the Finder lists names: numbers by value, any case.
        let mut v = vec![page("a", "第10章", 1, 1, 1, false), page("b", "第2章", 1, 1, 2, false), page("c", "banana", 1, 1, 3, false), page("d", "Apple", 1, 1, 4, false)];
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["d", "c", "b", "a"]);
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["a", "b", "c", "d"]);
    }

    #[test]
    fn kinds_group_then_sort_names() {
        use crate::store::DocKind;
        let mut folder = page("folder", "Same", 0, 0, 1, true);
        let doc = page("doc", "Same", 0, 0, 2, false);
        let mut md = page("md", "Same", 0, 0, 3, false);
        let mut board = page("board", "Same", 0, 0, 4, false);
        let mut table = page("table", "Same", 0, 0, 5, false);
        md.meta.markdown = true;
        board.meta.kind = DocKind::Board;
        table.meta.kind = DocKind::Table;
        // A folder's 正文 belongs with its folder, not with Markdown pages.
        folder.meta.markdown = true;
        let mut v = vec![table, board.clone(), md, doc, folder];
        sort_entries(&mut v, Order { field: PageSort::Kind, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["folder", "doc", "md", "board", "table"]);
        sort_entries(&mut v, Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["table", "board", "md", "doc", "folder"]);
        // The same kind is alphabetical, not its hand order.
        let other = page("board2", "图2", 0, 0, 0, false);
        board.title = "图10".into();
        let mut v = vec![board, other];
        sort_entries(&mut v, Order { field: PageSort::Kind, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["board2", "board"]);
        assert_eq!(PageSort::of(PageSort::Kind.key()), PageSort::Kind);
        assert_eq!(PageSort::Kind.default_dir(), SortDir::Asc);
        assert!(PageSort::Kind.directional());
    }

    #[test]
    fn manual_order_is_the_sidebar_order() {
        let mut v = vec![
            page("a", "A", 10, 10, 2, false),
            page("b", "B", 99, 99, 1, false),
            // Never placed by hand: above the placed ones, newest first.
            page("c", "C", 50, 50, 0, false),
        ];
        sort_entries(&mut v, Order { field: PageSort::Manual, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "b", "a"]);
    }

    #[test]
    fn equal_values_keep_the_hand_order_reversed_going_down() {
        // Same modification time: the hand order going up, reversed coming down (降序 turns 升序
        // over whole, as the Finder does, so switching direction always shows).
        let mut v = vec![page("a", "A", 10, 10, 2, false), page("b", "B", 10, 10, 1, false)];
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["a", "b"]);
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a"]);
        // Title has no eponymous column, but sorts the same way.
        let mut v = vec![page("a", "Same", 10, 10, 2, false), page("b", "Same", 20, 20, 1, false)];
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a"]);
    }

    #[test]
    fn folders_first_groups_only_when_asked() {
        let mut v = vec![page("d", "Doc", 30, 30, 2, false), page("f", "Folder", 20, 20, 3, true)];
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["d", "f"]);
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: true });
        assert_eq!(ids(&v), ["f", "d"]);
        // 手动排序 never groups: it is the order the sidebar shows.
        sort_entries(&mut v, Order { field: PageSort::Manual, dir: SortDir::Desc, folders_first: true });
        assert_eq!(ids(&v), ["d", "f"]);
    }

    /// 0.2.9 and before wrote `home_folders_first: false` on every save; that is not a choice,
    /// and 文件夹优先 is on after the update (0.2.10 read it as turned off, mixing everyone's lists).
    #[test]
    fn folders_first_is_on_after_updating_from_before_its_default() {
        let old: crate::store::Settings = serde_json::from_str(r#"{"home_sort":"title","home_folders_first":false}"#).unwrap();
        assert_eq!(old.page_folders_first, None);
        let off: crate::store::Settings = serde_json::from_str(r#"{"folders_first":false}"#).unwrap();
        assert_eq!(off.page_folders_first, Some(false));
        assert!(serde_json::to_string(&crate::store::Settings { page_folders_first: Some(true), ..Default::default() }).unwrap().contains(r#""folders_first":true"#));
    }

    #[test]
    fn top_rows_sort_with_the_rest_of_the_root() {
        // 多个顶层文件夹: their rows are rows of the root like any other and sort by the order
        // picked; 手动排序 alone keeps folders.json's order (`top_order`). Their times come from
        // what is in them (`with_top_rows`; a_top_row_carries_the_times_of_what_is_in_it), here 0.
        let row = |key: &str, title: &str, at: u64, modified: u64| {
            let mut e = page(&crate::shared_store::top_row(key), title, modified, 0, 0, true);
            (e.meta.parent, e.meta.top_order) = (None, Some(at));
            e
        };
        let mut v = vec![row("b", "Alpha", 2, 0), row("a", "Zulu", 1, 0), page("x", "Middle", 5, 5, 0, false)];
        // 手动排序: nothing placed by hand comes first, then folders.json's order.
        sort_entries(&mut v, Order { field: PageSort::Manual, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["x", "top:a", "top:b"]);
        // 标题: the rows' names order them among the loose document.
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["top:b", "x", "top:a"], "Alpha, Middle, Zulu");
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["top:a", "x", "top:b"]);
        // 最近修改时间, no row carrying one yet: x (5) first, the two rows tie at 0 and take
        // folders.json's order turned over, as 降序 turns everything over.
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["x", "top:b", "top:a"]);
        // 最近修改时间, with times in them: each row sorts among the others by the time it carries.
        for (id, t) in [("top:b", 30), ("top:a", 9)] { v.iter_mut().find(|e| e.id == id).unwrap().meta.modified = t; }
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["top:b", "top:a", "x"], "30, 9, 5");
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["x", "top:a", "top:b"], "5, 9, 30");
    }

    /// An entry with a real parent (the `page` helper puts everyone in `p`).
    fn child(id: &str, title: &str, parent: Option<&str>, folder: bool, modified: u64, created: u64, place: u64) -> Entry {
        let mut e = page(id, title, modified, created, place, folder);
        e.meta.parent = parent.map(str::to_string);
        e
    }

    /// Global 标题·降序; a sets 创建时间·升序 for its subtree, b (inside a) sets 类型·降序:
    /// the nearest folder wins, and a folder that set nothing between them inherits.
    fn tree_fixture() -> (Vec<Entry>, FolderPage) {
        let entries = vec![
            child("a", "A", None, true, 0, 50, 0),
            child("b", "B", Some("a"), true, 0, 50, 0),
            child("c", "C", Some("b"), true, 0, 50, 0),
            child("n1", "Banana", Some("a"), false, 0, 10, 1),
            child("n2", "Apple", Some("a"), false, 0, 60, 2),
            child("n3", "Zulu", Some("b"), false, 0, 30, 1),
            child("n4", "Alpha", Some("c"), false, 0, 40, 1),
            child("d", "D", None, true, 0, 50, 0),
            child("n5", "Cherry", Some("d"), false, 0, 20, 1),
            child("n6", "Apricot", None, false, 0, 10, 1),
        ];
        let mut fp = FolderPage::default();
        fp.sort = PageSort::Title;
        fp.sort_dir = SortDir::Desc;
        // These read the orders themselves, so they leave 文件夹优先 off whatever the default is.
        fp.folders_first = false;
        fp.set_override("a", Some(SortSpec { field: PageSort::Created, dir: SortDir::Asc }));
        fp.set_override("b", Some(SortSpec { field: PageSort::Kind, dir: SortDir::Desc }));
        (entries, fp)
    }

    #[test]
    fn folder_sorts_resolve_by_nearest_folder() {
        let (entries, fp) = tree_fixture();
        let order = |parent| fp.effective_order(parent, &entries);
        // The top level has no folder over it: the global order.
        assert_eq!(order(None), Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        // a set its own; b set another; c, below b, inherits the nearer one; d follows the global.
        assert_eq!(order(Some("a")), Order { field: PageSort::Created, dir: SortDir::Asc, folders_first: false });
        assert_eq!(order(Some("b")), Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false });
        assert_eq!(order(Some("c")), Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false });
        assert_eq!(order(Some("d")), Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        // What a column header edits: the folder set on its own nearest up, else (None) the global.
        assert_eq!(fp.sort_owner(Some("c"), &entries), Some("b"));
        assert_eq!(fp.sort_owner(Some("a"), &entries), Some("a"));
        assert_eq!(fp.sort_owner(Some("d"), &entries), None);
        // 文件夹优先 stays the global switch: an override changes only field and direction.
        let mut fp = fp;
        fp.folders_first = true;
        assert!(fp.effective_order(Some("a"), &entries).folders_first);
    }

    #[test]
    fn manual_sort_uses_no_folder_sorts() {
        let (entries, mut fp) = tree_fixture();
        fp.sort = PageSort::Manual;
        for parent in [None, Some("a"), Some("b"), Some("c")] {
            assert_eq!(fp.effective_order(parent, &entries).field, PageSort::Manual, "overrides wait while 手动排序 is global");
        }
    }

    #[test]
    fn following_global_again_drops_the_folder_sort() {
        let (entries, mut fp) = tree_fixture();
        fp.set_override("a", None);
        assert_eq!(fp.effective_order(Some("a"), &entries).field, PageSort::Title, "a follows the global setting again");
        assert_eq!(fp.effective_order(Some("b"), &entries).field, PageSort::Kind, "b keeps its own");
        // A cycle in the parent chain ends at the cap and falls back, rather than hanging.
        let cyc = vec![child("x", "X", Some("y"), true, 0, 0, 0), child("y", "Y", Some("x"), true, 0, 0, 0)];
        assert_eq!(fp.effective_order(Some("x"), &cyc).field, PageSort::Title);
    }

    #[test]
    fn a_folder_sort_survives_a_restart_and_ignores_junk() {
        use crate::store::{FolderSort, Settings};
        let (entries, fp) = tree_fixture();
        // What `save_page_view` writes and `load_page_view` reads back.
        let s = Settings { folder_sorts: fp.saved_sorts.clone(), ..Default::default() };
        assert_eq!(parse_folder_sorts(&s.folder_sorts), *fp.overrides, "every field and direction comes back");
        // Older settings (no `folder_sorts`) load as none; an unknown field or folder id is ignored.
        let old: Settings = serde_json::from_str(r#"{"home_sort":"title","home_sort_dir":"desc"}"#).unwrap();
        // One view for both layouts: the wide layout's list, else a phone's old one, else cards.
        for (json, grid) in [(r#"{}"#, true), (r#"{"home_list":true}"#, false), (r#"{"page_phone_list":true}"#, false), (r#"{"home_list":true,"page_phone_list":true}"#, false)] {
            assert_eq!(super::grid_of(&serde_json::from_str(json).unwrap()), grid, "{json}");
        }
        assert!(old.folder_sorts.is_empty());
        let mut junk = Settings::default();
        junk.folder_sorts.insert("gone".into(), FolderSort { sort: Some("title".into()), dir: Some("asc".into()) });
        junk.folder_sorts.insert("odd".into(), FolderSort { sort: Some("by-magic".into()), dir: Some("asc".into()) });
        junk.folder_sorts.insert("sideways".into(), FolderSort { sort: Some("created".into()), dir: Some("up".into()) });
        let parsed = parse_folder_sorts(&junk.folder_sorts);
        assert_eq!(parsed.get("odd"), None, "an unknown field is not a sort");
        assert_eq!(parsed.get("sideways"), Some(&SortSpec { field: PageSort::Created, dir: SortDir::Desc }), "an unknown direction is the field's first");
        // What a newer build wrote stays through a save here; a folder set here replaces its entry.
        let mut fp = fp;
        fp.saved_sorts = junk.folder_sorts.clone();
        fp.overrides = std::rc::Rc::new(parsed);
        fp.set_override("sideways", Some(SortSpec { field: PageSort::Title, dir: SortDir::Asc }));
        fp.set_override("gone", None);
        assert_eq!(fp.saved_sorts.get("odd"), junk.folder_sorts.get("odd"), "an order this build does not know is saved back");
        assert_eq!(fp.saved_sorts.get("sideways").and_then(|s| s.sort.as_deref()), Some("title"));
        assert!(!fp.saved_sorts.contains_key("gone"));
        // A stale id is kept in the map (so its folder gets it back) and used by no level with these entries.
        fp.set_override("stale-folder", Some(SortSpec { field: PageSort::Modified, dir: SortDir::Asc }));
        for parent in [None, Some("a"), Some("b"), Some("c"), Some("d")] {
            assert_ne!(fp.effective_order(parent, &entries).field, PageSort::Modified, "a folder not in the library changes nothing");
        }
    }

    #[test]
    fn the_sidebar_and_the_page_sort_a_folder_alike() {
        let (entries, fp) = tree_fixture();
        let order = fp.order();
        let tree = crate::tree::Tree::with_overrides(&entries, Some(order), Some(&fp.overrides));
        for parent in [Some("a"), Some("b"), Some("c"), Some("d")] {
            let level = level_of(&entries, parent, fp.effective_order(parent, &entries));
            let page: Vec<&str> = level.iter().map(|e| e.id.as_str()).collect();
            let sidebar: Vec<&str> = tree.children(parent).iter().map(|e| e.id.as_str()).collect();
            assert_eq!(page, sidebar, "same rows, same order under {parent:?}");
        }
        // The top level too (a, d and the loose n6).
        let top = level_of(&entries, None, fp.effective_order(None, &entries));
        let page: Vec<&str> = top.iter().map(|e| e.id.as_str()).collect();
        let sidebar: Vec<&str> = tree.children(None).iter().map(|e| e.id.as_str()).collect();
        assert_eq!(page, sidebar);
        // And the orders themselves do what the example says: a 内 ascending by 创建时间 …
        let under_a = tree.children(Some("a")).iter().map(|e| e.id.as_str()).collect::<Vec<_>>();
        assert_eq!(under_a, ["n1", "b", "n2"], "创建时间 ascending: n1 10, folder b 50, n2 60");
    }

    #[test]
    fn automatic_folder_sort_writes_no_hand_order() {
        let (entries, fp) = tree_fixture();
        let before: Vec<(Option<u64>, Option<u64>, (bool, u64, std::cmp::Reverse<u64>))> =
            entries.iter().map(|e| (e.meta.order.into(), e.meta.top_order, e.meta.place())).collect();
        let order = fp.effective_order(Some("a"), &entries);
        let sorted = level_of(&entries, Some("a"), order);
        assert_eq!(sorted.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["n1", "b", "n2"]);
        // Sorting reads the entries; it neither renumbers `order`/`top_order` nor moves anything in place.
        let after: Vec<(Option<u64>, Option<u64>, (bool, u64, std::cmp::Reverse<u64>))> =
            entries.iter().map(|e| (e.meta.order.into(), e.meta.top_order, e.meta.place())).collect();
        assert_eq!(before, after, "the hand order on disk is untouched by an automatic sort");
    }
}

#[cfg(test)]
mod thumb_color_tests {
    use super::{thumb_runs, thumb_spec};
    use crate::model::{Block, BlockKind, ColorName, Marks, RichText};
    use gpui::{Hsla, TextRun};

    const HUES: [&str; 7] = ["gray", "red", "orange", "yellow", "green", "blue", "purple"];

    /// Every mark a note can colour text with, one span each.
    fn sample() -> RichText {
        let mut t = RichText::default();
        let mut add = |m: Marks| t.push("Ab", m);
        add(Marks::default());
        for h in HUES {
            add(Marks { text_color: Some(ColorName(h.into())), ..Default::default() });
            for bg in [format!("light-{h}"), h.to_string()] {
                add(Marks { bg_color: Some(ColorName(bg.clone())), ..Default::default() });
                add(Marks { text_color: Some(ColorName(h.into())), bg_color: Some(ColorName(bg)), ..Default::default() });
            }
        }
        add(Marks { link: Some("https://quiet.md".into()), ..Default::default() });
        for m in [Marks { bold: true, ..Default::default() }, Marks { italic: true, ..Default::default() }, Marks { code: true, ..Default::default() }, Marks { strike: true, ..Default::default() }] { add(m); }
        t
    }

    /// Each byte's ink and highlight.
    fn per_byte(runs: &[TextRun]) -> Vec<(Hsla, Option<Hsla>)> {
        runs.iter().flat_map(|r| std::iter::repeat_n((r.color, r.background_color), r.len)).collect()
    }

    /// A card colours a note's text exactly as the editor does, under every bundled theme, light and dark (the
    /// cards once took the window's palette, so a theme's own colours — Craft's yellow, Feishu's hues — differed).
    #[test]
    fn cards_colour_text_as_the_editor() {
        let text = sample();
        for (id, css) in crate::themes::BUNDLED {
            let st: &'static _ = Box::leak(Box::new(crate::themes::parse(css, &[]).unwrap().0));
            for dark in [false, true] { crate::themes::with_style(st, || crate::theme::with_dark(dark, || {
                for kind in [BlockKind::Text, BlockKind::Heading { level: 2, seq_auto: false }, BlockKind::Todo { done: true }] {
                    for quote in [false, true] {
                        let block = Block::new(kind.clone(), text.clone());
                        let spec = thumb_spec(&block, None, quote);
                        let card = per_byte(&thumb_runs(&block, &spec));
                        let page = per_byte(&crate::editor::text::build_runs(&text, &spec, None, None));
                        assert_eq!(card.len(), page.len());
                        for (i, (c, p)) in card.iter().zip(&page).enumerate() {
                            // inline code keeps the card's chip behind it; the editor paints its chip apart
                            let code = text.spans().any(|(r, m)| m.code && r.contains(&i));
                            assert_eq!(c.0, p.0, "{id} dark={dark} {kind:?} quote={quote}: ink at byte {i}");
                            if !code { assert_eq!(c.1, p.1, "{id} dark={dark} {kind:?} quote={quote}: highlight at byte {i}"); }
                        }
                    }
                }
                // plain body text is the theme's ink, and a named colour is the theme's own
                let plain = thumb_spec(&Block::new(BlockKind::Text, text.clone()), None, false);
                assert_eq!(plain.color, crate::editor_theme::Theme::text(), "{id} dark={dark}");
                for h in HUES {
                    let m = Marks { text_color: Some(ColorName(h.into())), ..Default::default() };
                    assert_eq!(crate::editor::text::run_colors(&plain, &m).0, crate::editor_theme::text_color(h).unwrap(), "{id} dark={dark} {h}");
                    if let Some(own) = st.palette("color", h) { assert_eq!(crate::editor_theme::text_color(h), Some(own), "{id} {h}"); }
                }
            })); }
        }
    }
}
