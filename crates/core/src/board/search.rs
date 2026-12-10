//! Canvas search (⌘F), after Excalidraw `components/SearchMenu.tsx` @
//! 3a317b5: the matches of a query in the texts (their `originalText`) and
//! the frame names, frames first, each sorted by `y`; for each match a preview
//! (`getMatchPreview`) and the boxes it covers on its element
//! (`getMatchedLines`, `getMatchInFrame`), which the board highlights
//! (`interactiveScene`'s `searchMatches`); stepping through them and the
//! viewport that shows the focused one. The menu itself (the field, the list,
//! the keys) is the app's `board::search`.
//!
//! Differs: indices count chars, not UTF-16 units (the same outside the
//! astral planes); the match ignores case char by char (`to_lowercase`, as
//! upstream's `/…/gi` folds case; no diacritics folded, as upstream);
//! no 350 ms debounce (the caller searches on each change).

use super::consts::{FrameStyle, font_family};
use super::frame::get_default_frame_name;
use super::text::font_of;
use super::text_measure::{Font, Measure, get_line_height, measure_text};
use super::types::{Element, TextAlign};
use super::viewport::{Bounds, Canvas, Fit, FitOpts, Offsets, Viewport, zoom_to_fit_bounds};

/// `SearchMatch.matchedLines[]`: a box the match covers, from the element's
/// top-left (a frame's in screen px, its name being drawn at screen size).
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedLine { pub offset_x: f64, pub offset_y: f64, pub width: f64, pub height: f64, pub show_on_canvas: bool }

/// `getMatchPreview`'s result: a few words around the match.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview { pub index_in_search_query: usize, pub preview_text: String, pub more_before: bool, pub more_after: bool }

/// `SearchMatchItem`: one match, in a text (`frame` false) or a frame name.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchMatch { pub id: String, pub frame: bool, pub index: usize, pub preview: Preview, pub matched_lines: Vec<MatchedLine> }

fn fold(c: char) -> char { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(a), None) => a, _ => c } }

/// Where `query` occurs in `text` ignoring case, left to right without
/// overlaps (a `/…/gi` regex's `exec` loop), as char indices.
pub fn find_all(text: &str, query: &str) -> Vec<usize> {
    let (t, q): (Vec<char>, Vec<char>) = (text.chars().map(fold).collect(), query.chars().map(fold).collect());
    let mut out = vec![];
    if q.is_empty() { return out; }
    let mut i = 0;
    while i + q.len() <= t.len() {
        if t[i..i + q.len()] == q[..] { out.push(i); i += q.len(); } else { i += 1; }
    }
    out
}

fn chars(s: &str) -> Vec<char> { s.chars().collect() }
fn slice(c: &[char], a: usize, b: usize) -> String { let b = b.min(c.len()); if a >= b { String::new() } else { c[a..b].iter().collect() } }

/// JS `s.split(/\s+/)`: runs of whitespace split, an empty piece kept at either end.
fn split_ws(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut in_ws = false;
    for c in s.chars() {
        if c.is_whitespace() { if !in_ws { out.push(String::new()); } in_ws = true; } else { out.last_mut().unwrap().push(c); in_ws = false; }
    }
    out
}

/// `getMatchPreview`: up to two words before the match (at most 20 chars) and
/// five after; the query is what shows for the match.
pub fn get_match_preview(text: &str, index: usize, query: &str) -> Preview {
    const WORDS_BEFORE: isize = 2;
    const WORDS_AFTER: usize = 5;
    const MAX_ALLOWED_CHARS: usize = 20;
    let t = chars(text);
    let before = slice(&t, 0, index);
    let words_before = split_ws(&before);
    let complete_before = before.ends_with(' ');
    let start = words_before.len() as isize - WORDS_BEFORE - 1 - if complete_before { 0 } else { 1 };
    let mut before_s = words_before[start.max(0) as usize..].join(" ") + if complete_before { " " } else { "" };
    let n = before_s.chars().count();
    if n > MAX_ALLOWED_CHARS { before_s = before_s.chars().skip(n - MAX_ALLOWED_CHARS).collect(); }
    let after = slice(&t, index + query.chars().count(), t.len());
    let words_after = split_ws(&after);
    let complete_after = !after.starts_with(' ');
    let take = if complete_after { WORDS_AFTER + 1 } else { WORDS_AFTER };
    let after_s = format!("{}{}", if complete_after { "" } else { " " }, words_after[..take.min(words_after.len())].join(" "));
    Preview { index_in_search_query: before_s.chars().count(), preview_text: format!("{before_s}{query}{after_s}"), more_before: start > 0, more_after: words_after.len() > take }
}

/// JS `hay.indexOf(needle, from)` over chars.
fn index_of(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() { return Some(from.min(hay.len())); }
    (from..hay.len().saturating_sub(needle.len() - 1)).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// `normalizeWrappedText`: a wrapped line gets back the spaces the wrap took
/// before the next line, so indices line up with the original text.
pub fn normalize_wrapped_text(wrapped: &str, original: &str) -> String {
    let lines: Vec<&str> = wrapped.split('\n').collect();
    let orig = chars(original);
    let mut out: Vec<String> = vec![];
    let mut at = 0usize;
    for (i, l) in lines.iter().enumerate() {
        let mut cur = l.to_string();
        if let Some(next) = lines.get(i + 1).filter(|n| !n.is_empty()) {
            let len = cur.chars().count();
            if let Some(ni) = index_of(&orig, &chars(next), at) && ni > len + at {
                cur.extend(std::iter::repeat_n(' ', ni - (len + at)));
            }
        }
        at += cur.chars().count();
        out.push(cur);
    }
    out.join("\n")
}

/// `measureText`'s width, 0 for the empty string (`getMatchedLines`' correction).
fn measured(m: &dyn Measure, s: &str, font: Font, lh: f64) -> (f64, f64) {
    let r = measure_text(m, s, font, lh);
    (if s.is_empty() { 0. } else { r.width }, r.height)
}

/// `getMatchedLines`: the boxes a match at `index` (of `originalText`) covers,
/// line by line of the wrapped text.
pub fn get_matched_lines(e: &Element, query_len: usize, index: usize, m: &dyn Measure) -> Vec<MatchedLine> {
    let Some(t) = e.text() else { return vec![] };
    let font = font_of(e);
    let normalized = normalize_wrapped_text(&t.text, &t.original_text);
    let lines: Vec<Vec<char>> = normalized.split('\n').map(chars).collect();
    // (line, start, end inclusive, number); the newlines aren't counted
    let mut ranges = vec![];
    let mut cur: isize = 0;
    for (n, l) in lines.iter().enumerate() {
        let start = cur;
        let end = start + l.len() as isize - 1;
        ranges.push((l, start, end, n));
        cur = end + 1;
    }
    let orig = chars(&t.original_text);
    let mut start_index = index as isize;
    let mut remaining: Vec<char> = orig[index.min(orig.len())..(index + query_len).min(orig.len())].to_vec();
    let mut out = vec![];
    for (line, ls, le, n) in ranges {
        if remaining.is_empty() { break; }
        if start_index >= ls && start_index <= le {
            let capacity = (le + 1 - start_index) as usize;
            let to_start: String = line[..(start_index - ls) as usize].iter().collect();
            let word: String = remaining[..capacity.min(remaining.len())].iter().collect();
            remaining = remaining[capacity.min(remaining.len())..].to_vec();
            let (mut ox, oh) = measured(m, &to_start, font, t.line_height);
            if t.text_align != TextAlign::Left && !line.is_empty() {
                let lw = measure_text(m, &line.iter().collect::<String>(), font, t.line_height).width;
                ox += if t.text_align == TextAlign::Center { (e.width - lw) / 2. } else { e.width - lw };
            }
            let w = measure_text(m, &word, font, t.line_height);
            out.push(MatchedLine { offset_x: ox, offset_y: n as f64 * oh, width: w.width, height: w.height, show_on_canvas: true });
            start_index += capacity as isize;
        }
    }
    out
}

/// The font frame names are measured in (`FRAME_STYLE.nameFontSize`, Assistant).
pub fn frame_name_font() -> Font { Font::new(FrameStyle::NAME_FONT_SIZE, font_family::ASSISTANT) }

/// A frame's name as search sees it (`frame.name ?? getDefaultFrameName`).
pub fn frame_search_name(f: &Element) -> String { f.frame_name().map(str::to_owned).unwrap_or_else(|| get_default_frame_name(f).to_owned()) }

/// `getMatchInFrame`: the box over the name, in screen px above the frame;
/// off the canvas when the zoomed frame is narrower than where it ends.
pub fn get_match_in_frame(f: &Element, query_len: usize, index: usize, zoom: f64, m: &dyn Measure) -> Vec<MatchedLine> {
    let name = chars(&frame_search_name(f));
    let (font, lh) = (frame_name_font(), get_line_height(font_family::ASSISTANT));
    let (ox, oh) = measured(m, &slice(&name, 0, index), font, lh);
    let w = measure_text(m, &slice(&name, index, index + query_len), font, lh);
    vec![MatchedLine { offset_x: ox, offset_y: -oh - FrameStyle::STROKE_WIDTH, width: w.width, height: w.height, show_on_canvas: ox + w.width <= f.width * zoom }]
}

/// `handleSearch`: every match of `query` (trimmed by the caller) in the
/// texts and frame names of `elements` (non-deleted), frames first, each
/// sorted by `y`; and where the focus starts: the first match whose element
/// `visible` says is in view, -1 when none is (upstream's `findIndex`); None
/// for an empty query.
pub fn handle_search<'a>(elements: impl IntoIterator<Item = &'a Element>, query: &str, zoom: f64, m: &dyn Measure, visible: impl Fn(&Element) -> bool) -> (Vec<SearchMatch>, Option<isize>) {
    if query.is_empty() { return (vec![], None); }
    let (mut texts, mut frames): (Vec<&Element>, Vec<&Element>) = (vec![], vec![]);
    for e in elements {
        if e.is_text() { texts.push(e) } else if e.is_frame_like() { frames.push(e) }
    }
    texts.sort_by(|a, b| a.y.total_cmp(&b.y));
    frames.sort_by(|a, b| a.y.total_cmp(&b.y));
    let n = query.chars().count();
    let mut items = vec![];
    for f in &frames {
        let name = frame_search_name(f);
        for i in find_all(&name, query) {
            let lines = get_match_in_frame(f, n, i, zoom, m);
            items.push(SearchMatch { id: f.id.clone(), frame: true, index: i, preview: get_match_preview(&name, i, query), matched_lines: lines });
        }
    }
    for t in &texts {
        let text = &t.text().unwrap().original_text;
        for i in find_all(text, query) {
            let lines = get_matched_lines(t, n, i, m);
            if !lines.is_empty() { items.push(SearchMatch { id: t.id.clone(), frame: false, index: i, preview: get_match_preview(text, i, query), matched_lines: lines }); }
        }
    }
    let ids: Vec<&Element> = frames.iter().chain(texts.iter()).copied().collect();
    let focus = items.iter().position(|it| ids.iter().find(|e| e.id == it.id).is_some_and(|e| visible(e))).map_or(-1, |i| i as isize);
    (items, Some(focus))
}

/// `goToNextItem`: the next match, around to the first.
pub fn next_index(focus: Option<isize>, n: usize) -> Option<isize> {
    if n == 0 { return focus; }
    Some(match focus { None => 0, Some(f) => (f + 1).rem_euclid(n as isize) })
}

/// `goToPreviousItem`: the one before, around to the last.
pub fn prev_index(focus: Option<isize>, n: usize) -> Option<isize> {
    if n == 0 { return focus; }
    Some(match focus { None => 0, Some(f) if f - 1 < 0 => n as isize - 1, Some(f) => f - 1 })
}

/// `FONT_SIZE_LEGIBILITY_THRESHOLD`.
pub const FONT_SIZE_LEGIBILITY_THRESHOLD: f64 = 14.;

/// The focused match as `SearchMenu`'s `matchAsElement`: its first line's box
/// from the element's corner (scene; a frame's offsets are screen px, added
/// as upstream does) and its font size.
pub fn match_box(e: &Element, m: &SearchMatch) -> (Bounds, f64) {
    let l = m.matched_lines.first();
    let (x, y) = (e.x + l.map_or(0., |l| l.offset_x), e.y + l.map_or(0., |l| l.offset_y));
    let (w, h) = l.map_or((0., 0.), |l| (l.width, l.height));
    let size = if e.is_frame_like() { FrameStyle::NAME_FONT_SIZE } else { e.text().map_or(0., |t| t.font_size) };
    ([x, y, x + w, y + h], size)
}

/// The viewport that shows a newly focused match (`SearchMenu`'s focus
/// effect): none when it is wholly in view (less `offsets`) and legible;
/// else it is fit in (`scale-down`, at most 100%), or filled when its text is
/// tiny (`contain`).
pub fn focus_viewport(e: &Element, m: &SearchMatch, v: Viewport, c: Canvas, offsets: Offsets) -> Option<Viewport> {
    let (b, size) = match_box(e, m);
    let tiny = size * v.zoom < FONT_SIZE_LEGIBILITY_THRESHOLD;
    // `isElementCompletelyInViewport` (scene coordinates of the padded canvas)
    let tl = [offsets.left / v.zoom - v.scroll_x, offsets.top / v.zoom - v.scroll_y];
    let br = [(c.width - offsets.right) / v.zoom - v.scroll_x, (c.height - offsets.bottom) / v.zoom - v.scroll_y];
    let inside = b[0] >= tl[0] && b[1] >= tl[1] && b[2] <= br[0] && b[3] <= br[1];
    if inside && !tiny { return None; }
    let fit = if tiny && size < FONT_SIZE_LEGIBILITY_THRESHOLD { Fit::Contain } else { Fit::ScaleDown };
    Some(zoom_to_fit_bounds(b, v, c, FitOpts { fit, offsets: Some(offsets), ..Default::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_like_js() {
        assert_eq!(split_ws("a b  c"), ["a", "b", "c"]);
        assert_eq!(split_ws(" a "), ["", "a", ""]);
        assert_eq!(split_ws(""), [""]);
    }

    #[test]
    fn previews() {
        // upstream's own spacing (HTML collapses the doubled spaces)
        let p = get_match_preview("one two three four five six seven eight", 8, "three");
        assert_eq!(p.preview_text, "one two  three  four five six seven");
        assert_eq!((p.index_in_search_query, p.more_before, p.more_after), (9, false, true));
        let p = get_match_preview("a b c d e find x1", 10, "find");
        assert_eq!(p.preview_text, "d e  find  x1");
        assert!(p.more_before && !p.more_after);
        // inside a word: the word's start and end come along
        let p = get_match_preview("small", 1, "mall");
        assert_eq!((p.preview_text.as_str(), p.index_in_search_query), ("small", 1));
    }

    #[test]
    fn case_folds() {
        assert_eq!(find_all("Test the TEST", "test"), [0, 9]);
        assert_eq!(find_all("aaaa", "aa"), [0, 2]);
        assert_eq!(find_all("Straße", "STRASSE"), Vec::<usize>::new());
        assert_eq!(find_all("Éclair éclair", "éCLAIR"), [0, 7]);
        // no diacritics folded (upstream's regex doesn't)
        assert_eq!(find_all("café", "cafe"), Vec::<usize>::new());
    }
}
