//! Mermaid code blocks drawn as SVG (#23) by pele-rs (vendor/pele-rs: pure Rust, following
//! Obsidian's Pele 1.13): the app's editor draws them with it (src/mermaid.rs, text measured
//! by the resvg that then draws the picture), and on the web its own module does
//! (crates/web-parts, text measured by the browser), fetched the first time a page has a
//! diagram: the client's first screen doesn't carry the renderer. Everything but `draw` is
//! here without pele-rs too (the web client's own build, the `mermaid` feature off).

use serde::{Deserialize, Serialize};

/// Label size in points (Pele's own default is 16; the old renderer drew 14).
pub const FONT_SIZE: f64 = 14.;
/// Text measured per diagram, in bytes, before it gives up (a pasted novel).
pub const TEXT_BUDGET: usize = 1 << 20;
/// Pixels a diagram is rasterized at, at most (64 MB of RGBA).
pub const PIXELS: f64 = 4096. * 4096.;

/// Pele's colours as plain values (resvg reads no CSS variables): `pele_rs::Palette`.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Palette {
    pub bg: String,
    pub fg: String,
    pub muted: String,
    pub line: String,
    pub surface: String,
    pub surface_alt: String,
    pub border: String,
    pub accent: String,
    pub critical: String,
    pub series: [String; 8],
}

/// How diagrams look: the palette, the series as pastels (the fills Pele takes from
/// Mermaid's theme variables: pie slices, mindmap and timeline sections) and the fonts.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Style {
    pub palette: Palette,
    pub fills: [String; 8],
    pub font: String,
    pub mono: String,
}

impl Style {
    /// What a cache key takes from the look.
    pub fn config(&self) -> String {
        let p = &self.palette;
        let mut s = format!("{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}", p.bg, p.fg, p.muted, p.line, p.surface, p.surface_alt, p.border, p.accent, p.critical, self.font, self.mono, FONT_SIZE);
        for c in p.series.iter().chain(&self.fills) { s.push('|'); s.push_str(c); }
        s
    }
}

/// What one drawing asks for besides the source and the look.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Frame {
    /// The text column's width in points.
    pub width: f32,
    /// Today, 00:00 UTC, in ms since 1970 (a gantt chart's today marker).
    pub today: f64,
    /// Emoji sequences taken apart (`one_glyph_emoji`): resvg draws the picture. A browser
    /// draws a sequence as one glyph.
    pub split_emoji: bool,
}

/// A drawing: the SVG, sized in pixels (`pixel_scale`), and its size in points.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Drawn {
    pub svg: String,
    pub width: f64,
    pub height: f64,
}

/// Why a source draws nothing; the app words it (src/mermaid.rs `message`).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Failure {
    Empty,
    TooMuchText,
    NoSize,
    /// A Mermaid type Pele doesn't draw.
    Unsupported,
    NotMermaid,
    /// A parser's complaint (`syntax`) or another error, where it is (1-based, 0: nowhere)
    /// with the line and a caret under the spot.
    Error { syntax: bool, line: u32, column: u32, message: String, snippet: String },
}

/// The font a piece of text is measured in.
pub struct TextFont<'a> {
    pub family: &'a str,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
}

/// A text's advance in a font.
pub type Measure = std::rc::Rc<dyn Fn(&str, &TextFont) -> f64>;

/// `source` as a diagram; `measure` gives a text's advance in a font.
#[cfg(feature = "mermaid")]
pub fn draw(source: &str, style: &Style, frame: Frame, measure: Measure) -> Result<Drawn, Failure> {
    use std::cell::Cell;
    use std::rc::Rc;
    struct Measurer { measure: Measure, font: String, mono: String, spent: Rc<Cell<usize>> }
    impl pele_rs::TextMeasurer for Measurer {
        fn width(&self, text: &str, size: f64, style: pele_rs::Style) -> f64 {
            use pele_rs::Style as S;
            let spent = self.spent.get() + 64 + text.len();
            self.spent.set(spent);
            if spent > TEXT_BUDGET || text.is_empty() { return 0.; }
            (self.measure)(text, &TextFont { family: if style.has(S::MONO) { &self.mono } else { &self.font }, size, bold: style.has(S::BOLD), italic: style.has(S::ITALIC) })
        }
    }
    let spent = Rc::new(Cell::new(0));
    let measurer: Box<dyn pele_rs::TextMeasurer> = Box::new(pele_rs::CachingMeasurer::new(Measurer { measure, font: style.font.clone(), mono: style.mono.clone(), spent: spent.clone() }, 4096));
    let p = &style.palette;
    let mut options = pele_rs::RenderOptions {
        font_family: Some(style.font.clone()),
        font_family_mono: Some(style.mono.clone()),
        font_size: Some(FONT_SIZE),
        max_width: Some(frame.width as f64),
        // Links would open nothing (the picture is an image); no images are fetched either.
        links: false,
        images: false,
        now: Some(frame.today),
        palette: Some(pele_rs::Palette { bg: p.bg.clone(), fg: p.fg.clone(), muted: p.muted.clone(), line: p.line.clone(), surface: p.surface.clone(), surface_alt: p.surface_alt.clone(), border: p.border.clone(), accent: p.accent.clone(), critical: p.critical.clone(), series: p.series.clone() }),
        config: Some(series_config(&style.fills, &p.series)),
        measurer: Some(measurer),
        ..Default::default()
    };
    let source = if frame.split_emoji { one_glyph_emoji(source) } else { source.into() };
    let parsed = pele_rs::parse(&source, &pele_rs::ParseOptions { limits: options.limits, config: options.config.clone() });
    // A header alone would draw an empty frame (or fail on the end of text).
    if !matches!(&parsed, Err(e) if e.code == pele_rs::ErrorCode::Unsupported) && only_header(&source) { return Err(Failure::Empty); }
    let parsed = parsed.map_err(failure)?;
    let mut r = parsed.render(&options).map_err(failure)?;
    // Pele turns a flowchart, class diagram or git graph that runs across to run down only
    // below a 640 pt column; Quiet's column is wider than that, so turn whenever across
    // would shrink its text under 80 %.
    if r.width > 1.25 * frame.width as f64 && matches!(parsed.kind(), pele_rs::DiagramKind::Flowchart | pele_rs::DiagramKind::Class | pele_rs::DiagramKind::GitGraph) {
        options.direction_breakpoint = Some(f64::MAX);
        if let Ok(down) = parsed.render(&options) && down.width < r.width { r = down; }
    }
    if spent.get() > TEXT_BUDGET { return Err(Failure::TooMuchText); }
    if !(r.width.is_finite() && r.height.is_finite() && r.width > 0. && r.height > 0.) { return Err(Failure::NoSize); }
    let svg = sized(&r.svg, (r.width, r.height), pixel_scale((r.width, r.height), frame.width as f64), &style.font).ok_or(Failure::NoSize)?;
    Ok(Drawn { svg, width: r.width, height: r.height })
}

#[cfg(feature = "mermaid")]
fn failure(e: pele_rs::Error) -> Failure {
    match e.code {
        // The first line is all an unknown type has to point at.
        pele_rs::ErrorCode::Unsupported if e.kind.is_some() => Failure::Unsupported,
        pele_rs::ErrorCode::Unsupported => Failure::NotMermaid,
        code => Failure::Error { syntax: code == pele_rs::ErrorCode::Syntax, line: e.line, column: e.column, message: e.message, snippet: e.snippet },
    }
}

/// Pixels per point for a `w` × `h` diagram in a column `width` wide: two (sharp on
/// Retina) at the size it shows, which is shrunk to the column, and fewer for one so big it
/// would pass `PIXELS`. A 1000-node flowchart was rasterized at twice its own 52908 pt
/// width: 2.5 GB.
pub fn pixel_scale((w, h): (f64, f64), width: f64) -> f64 {
    (2. * (width / w).min(1.)).min((PIXELS / (w * h)).sqrt())
}

/// Pele's root carries its size as `width` / `height` plus a responsive
/// `max-width:100%;height:auto` style; here it is sized at `scale` times that and names its
/// fonts as an attribute too (usvg resolves the root's own `font-family` from it when the
/// style's shorthand confuses it).
pub fn sized(svg: &str, (w, h): (f64, f64), scale: f64, font: &str) -> Option<String> {
    let start = svg.find("<svg")?;
    let end = start + svg[start..].find('>')?;
    let root = &svg[start..end];
    let attr = |name: &str| -> Option<(usize, usize)> {
        let i = root.find(&format!(" {name}=\""))?;
        let close = i + name.len() + 3 + root[i + name.len() + 3..].find('"')?;
        Some((i, close + 1))
    };
    let mut cut: Vec<(usize, usize)> = ["width", "height", "font-family"].iter().filter_map(|n| attr(n)).collect();
    cut.sort();
    let mut out = String::with_capacity(svg.len() + 80);
    out.push_str(&svg[..start]);
    let mut at = 0;
    for (a, b) in cut {
        out.push_str(&root[at..a]);
        at = b;
    }
    let root = &root[at..];
    out.push_str(root.strip_suffix('/').unwrap_or(root));
    out.push_str(&format!(" width=\"{}\" height=\"{}\" font-family=\"{}\"", scale * w, scale * h, font.replace('&', "&amp;").replace('"', "&quot;")));
    if root.ends_with('/') { out.push('/'); }
    out.push_str(&svg[end..]);
    Some(out)
}

/// Nothing but the diagram's type line (`flowchart TD`, `pie showData`), past front
/// matter, directives and comments.
pub fn only_header(source: &str) -> bool {
    let mut lines = source.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("%%")).peekable();
    if lines.peek() == Some(&"---") {
        lines.next();
        for l in lines.by_ref() { if l == "---" { break; } }
    }
    let rest: Vec<&str> = lines.collect();
    rest.len() <= 1 && rest.first().is_none_or(|l| !l.contains(';') && l.split_whitespace().count() <= 2)
}

/// Emoji sequences that a colour emoji font draws as one glyph, taken apart: resvg's font
/// fallback gives up on the rest of a line when the fallback font makes fewer glyphs than
/// the code points it replaces, so `🖥️ 服务器` drew as five boxes. Variation selectors, skin
/// tones, keycaps and tags go, a ZWJ family shows its people side by side and a flag its two
/// letters (🇨🇳 → CN). Nothing else changes.
pub fn one_glyph_emoji(source: &str) -> std::borrow::Cow<'_, str> {
    let joined = |c: char| matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}' | '\u{1F1E6}'..='\u{1F1FF}');
    if !source.chars().any(joined) { return source.into(); }
    let mut out = String::with_capacity(source.len());
    let mut prev = ' ';
    for c in source.chars() {
        match c {
            '\u{1F1E6}'..='\u{1F1FF}' => out.push((b'A' + (c as u32 - 0x1F1E6) as u8) as char),
            // A ZWJ only between pictographs: Indic scripts use it in words.
            '\u{200D}' if !pictograph(prev) => out.push(c),
            '\u{20E3}' if !matches!(prev, '0'..='9' | '#' | '*') => out.push(c),
            c if joined(c) => {}
            c => out.push(c),
        }
        if !matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}') { prev = c; }
    }
    out.into()
}

/// Pictographs as emoji sequences build on them (roughly Extended_Pictographic).
fn pictograph(c: char) -> bool { matches!(c, '\u{2190}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}' | '\u{00A9}' | '\u{00AE}' | '\u{203C}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{3030}' | '\u{303D}' | '\u{3297}' | '\u{3299}') }

/// The series colours once more as Mermaid's theme variables: only for colours named there
/// does Pele pick black or white text from the colour (pie slices, timeline sections, git
/// branch labels); git graphs and xy charts take the mid tones.
pub fn series_config(series: &[String; 8], lines: &[String; 8]) -> String {
    let mut vars = serde_json::Map::new();
    for (i, (c, l)) in series.iter().zip(lines).enumerate() {
        vars.insert(format!("pie{}", i + 1), c.as_str().into());
        vars.insert(format!("git{i}"), l.as_str().into());
        vars.insert(format!("cScale{i}"), c.as_str().into());
    }
    vars.insert("xyChart".into(), serde_json::json!({ "plotColorPalette": lines.join(",") }));
    serde_json::json!({ "themeVariables": vars }).to_string()
}
