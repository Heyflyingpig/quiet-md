//! 表情样式 (设置 › 外观): emoji drawn as Fluent Emoji (Microsoft, MIT; 3D, built by
//! tools/fluent-emoji) on macOS, Windows and Linux alike, or as the system draws them.
//!
//! GPUI's `BitmapEmoji` sends every emoji the pictures cover to "Quiet Fluent Emoji", a font
//! that only shapes them (one glyph a picture, sequences by ligature, Apple Color Emoji's 1em),
//! and draws its glyphs from `fluent-3d.pack` here. What the pictures lack (flags, the newest
//! emoji, ZWJ sequences Fluent has no picture of) stays with the system's font, as the text is
//! unchanged: documents keep plain Unicode.
use gpui::{App, BitmapEmoji, GlyphId};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};

const FONT: &str = "fonts/emoji/fluent/QuietFluentEmoji.ttf";
const PACK: &str = "fonts/emoji/fluent/fluent-3d.pack";
const FAMILY: &str = "Quiet Fluent Emoji";

/// 0: not loaded (no pictures in this build), 1: the system's, 2: Fluent.
static STATE: AtomicU8 = AtomicU8::new(0);

struct Pack {
    data: &'static [u8],
    /// glyph → (offset, length) of its WebP in `data`
    images: HashMap<u32, (usize, usize)>,
    sequences: HashSet<Box<[u32]>>,
    starts: HashSet<u32>,
    longest: usize,
}

fn pack() -> Option<&'static Pack> {
    static PACKED: OnceLock<Option<Pack>> = OnceLock::new();
    PACKED.get_or_init(|| parse(crate::assets::get(PACK)?)).as_ref()
}

/// tools/fluent-emoji/build.py's layout.
fn parse(b: &'static [u8]) -> Option<Pack> {
    if b.get(..4)? != b"QFE1" { return None }
    let mut at = 4;
    let u32_ = |at: &mut usize| { let v = u32::from_le_bytes(b.get(*at..*at + 4)?.try_into().ok()?); *at += 4; Some(v) };
    let (_px, n) = (u32_(&mut at)?, u32_(&mut at)?);
    let mut entries = Vec::with_capacity(n as usize);
    for _ in 0..n { entries.push((u32_(&mut at)?, u32_(&mut at)? as usize, u32_(&mut at)? as usize)) }
    let count = u32_(&mut at)?;
    let mut sequences = HashSet::new();
    let (mut starts, mut longest) = (HashSet::new(), 0);
    for _ in 0..count {
        let _glyph = u32_(&mut at)?;
        let len = *b.get(at)? as usize;
        at += 1;
        let seq: Box<[u32]> = (0..len).map(|_| u32_(&mut at)).collect::<Option<_>>()?;
        starts.insert(*seq.first()?);
        longest = longest.max(len);
        sequences.insert(seq);
    }
    let data = b.get(at..)?;
    let images = entries.into_iter().filter(|&(_, o, l)| o + l <= data.len()).map(|(g, o, l)| (g, (o, l))).collect();
    Some(Pack { data, images, sequences, starts, longest })
}

/// At start, with the preferences read: the font in, then 表情样式.
pub fn init(cx: &App) {
    let Some(font) = crate::assets::get(FONT) else { return };
    if pack().is_none() || cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(font)]).is_err() { return }
    STATE.store(1, Ordering::Release);
    apply(cx);
}

/// This build has the pictures (the desktop ones): 设置 offers the choice.
pub fn available() -> bool { STATE.load(Ordering::Acquire) != 0 }

/// 表情样式 as the preferences say it now; lines are laid out again when it changes.
pub fn apply(cx: &App) {
    let state = STATE.load(Ordering::Acquire);
    if state == 0 { return }
    let fluent = crate::settings::prefs().emoji_style != "system";
    if (state == 2) == fluent { return }
    let emoji = fluent.then(|| BitmapEmoji { family: FAMILY.into(), clusters: Arc::new(clusters), image: Arc::new(image), pictured: Arc::new(pictured) });
    match cx.text_system().set_bitmap_emoji(emoji) {
        Ok(()) => STATE.store(if fluent { 2 } else { 1 }, Ordering::Release),
        Err(e) => log::warn!("emoji style: {e}"),
    }
}

/// Whether a code point carries an emoji on (a skin tone, ZWJ and what it joins, a keycap,
/// a presentation selector, a tag): a match it follows is part of a longer emoji.
fn continues(c: u32) -> bool { matches!(c, 0x200D | 0xFE0E | 0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F) }

/// The byte ranges of the emoji in `text` that have a picture: the longest sequence at each
/// place, and only if the emoji ends there (a longer one without a picture keeps the system's).
fn clusters(text: &str, out: &mut Vec<Range<usize>>) {
    if text.is_ascii() { return }
    let Some(p) = pack() else { return };
    let cs: Vec<(usize, u32)> = text.char_indices().map(|(i, c)| (i, c as u32)).collect();
    let at = |i: usize| cs.get(i).map_or(text.len(), |c| c.0);
    let mut key: Vec<u32> = Vec::with_capacity(p.longest);
    let mut i = 0;
    while i < cs.len() {
        if !p.starts.contains(&cs[i].1) { i += 1; continue }
        let most = p.longest.min(cs.len() - i);
        key.clear();
        key.extend(cs[i..i + most].iter().map(|c| c.1));
        let Some(n) = (1..=most).rev().find(|&n| p.sequences.contains(&key[..n])) else { i += 1; continue };
        // the emoji's own end: on past joiners and modifiers (a ZWJ takes the next one with it)
        let mut end = i + n;
        while let Some(&(_, c)) = cs.get(end) && continues(c) { end += if c == 0x200D { 2 } else { 1 } }
        let end = end.min(cs.len());
        if end == i + n { out.push(cs[i].0..at(end)) }
        i = end;
    }
}

/// A glyph's picture, `side` pixels square, RGBA with straight alpha.
fn pictured(glyph: GlyphId) -> bool { pack().is_some_and(|p| p.images.contains_key(&glyph.0)) }

fn image(glyph: GlyphId, side: u32) -> Option<Vec<u8>> {
    let p = pack()?;
    let &(o, l) = p.images.get(&glyph.0)?;
    let img = image::load_from_memory_with_format(&p.data[o..o + l], image::ImageFormat::WebP).ok()?.to_rgba8();
    let img = if img.width() == side && img.height() == side { img } else { image::imageops::resize(&img, side, side, image::imageops::FilterType::CatmullRom) };
    Some(img.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(t: &str) -> Vec<&str> {
        let mut out = vec![];
        clusters(t, &mut out);
        out.into_iter().map(|r| &t[r]).collect()
    }

    /// Plain text keeps its font; emoji with pictures go to Fluent, sequences whole; a text-style
    /// symbol needs FE0F; a flag or ZWJ sequence Fluent draws none of stays with the system.
    #[test]
    fn finds_the_emoji_with_pictures() {
        if pack().is_none() { return }
        assert_eq!(found("hello, 你好 © ™"), Vec::<&str>::new());
        assert_eq!(found("a👍b"), vec!["👍"]);
        assert_eq!(found("❤️ ❤"), vec!["❤️"]);
        assert_eq!(found("🧑‍💻 😮‍💨"), vec!["🧑‍💻", "😮‍💨"]);
        // only the default skin tone and the listed sequences: a toned hand, a cat or a family it has
        // no picture of stays the system's as a whole, not its first emoji
        assert_eq!(found("👍🏽 🐈‍⬛ 👨‍👩‍👧"), Vec::<&str>::new());
        // the common emoji only (subset.txt)
        assert_eq!(found("🦕"), Vec::<&str>::new());
        assert_eq!(found("#️⃣"), vec!["#️⃣"]);
        assert_eq!(found("🇨🇳"), Vec::<&str>::new());
        assert_eq!(found("👍👌😊🎉❤️👏🙏😂🤔✅").len(), 10);
        // every picture decodes at its size
        let g = *pack().unwrap().images.keys().next().unwrap();
        assert_eq!(image(GlyphId(g), 40).map(|b| b.len()), Some(40 * 40 * 4));
    }
    /// The platform's own text system shapes the picture font: 👍 and ❤️ (a sequence) are one
    /// glyph each, drawn as emoji, at Apple's optical width (1.3125em at 16pt); text keeps its font.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    #[test]
    fn the_platform_shapes_the_pictures() {
        if pack().is_none() { return }
        #[cfg(target_os = "macos")]
        let (platform, family): (Arc<dyn gpui::PlatformTextSystem>, &str) = (Arc::new(gpui_apple::AppleTextSystem::new()), "Helvetica");
        #[cfg(target_os = "windows")]
        let (platform, family): (Arc<dyn gpui::PlatformTextSystem>, &str) = (Arc::new(gpui_windows::DirectWriteTextSystem::new().unwrap()), "Segoe UI");
        #[cfg(target_os = "linux")]
        let (platform, family): (Arc<dyn gpui::PlatformTextSystem>, &str) = (Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Inter")), "Inter");
        let ts = Arc::new(gpui::TextSystem::new(platform));
        ts.add_fonts(vec![std::borrow::Cow::Borrowed(crate::assets::get(FONT).unwrap())]).unwrap();
        #[cfg(target_os = "linux")]
        ts.add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!("../web/fonts/Inter-Regular.ttf"))]).unwrap();
        ts.set_bitmap_emoji(Some(BitmapEmoji { family: FAMILY.into(), clusters: Arc::new(clusters), image: Arc::new(image), pictured: Arc::new(pictured) })).unwrap();
        let wts = gpui::WindowTextSystem::new(ts);
        let t = "a👍b❤️c";
        let run = gpui::TextRun { len: t.len(), font: gpui::font(family), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let lay = wts.layout_line(t, gpui::px(16.), &[run], None);
        let glyphs: Vec<(usize, bool, f32)> = lay.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| (g.index, g.is_emoji, f32::from(g.position.x)))).collect();
        let at = |i: usize| glyphs.iter().find(|g| g.0 == i).copied().unwrap_or_else(|| panic!("no glyph at {i}: {glyphs:?}"));
        let (thumb, b, heart) = (1, 1 + "👍".len(), 1 + "👍".len() + 1);
        assert_eq!(glyphs.iter().filter(|g| g.1).map(|g| g.0).collect::<Vec<_>>(), vec![thumb, heart], "{glyphs:?}");
        assert!((at(b).2 - at(thumb).2 - 21.).abs() < 0.5, "{glyphs:?}");
    }
}
