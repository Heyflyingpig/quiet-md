//! Design tokens: the app's palette, type scale, shapes and shadows (light).
//! The layout departs in one place: a sunken sidebar on the window surface
//! and a full-bleed white note plane instead of floating panels.

use gpui::{Hsla, Rgba, WindowBackgroundAppearance, rgb};
use std::sync::atomic::{AtomicBool, Ordering};

// ---- dark mode
//
// Every colour here is designed for the light look. In dark mode the
// palette helpers (`c`, `ca`, `mix`, `ta`) and the theme files' colours
// pass through `adapt`, which mirrors lightness: the white page turns dark
// gray, near-black text near-white, tints dark tints, while vivid colours
// (the accent, coloured text) keep their hue and stay readable. Text
// highlights keep their light colours instead (`mark`, `on_mark`).
// `rgbaf` stays literal for shadows, scrims and controls drawn over images.

// ---- window glass

/// Whether windows sit on blurred glass. Windows 10 and 11 21H2 drag acrylic
/// windows with a lag (GitHub #32): there the window is opaque.
pub fn glass() -> bool {
    #[cfg(target_os = "windows")] {
        static GLASS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *GLASS.get_or_init(|| windows_build().is_some_and(|b| b >= 22621))
    }
    #[cfg(any(target_os = "linux", target_family = "wasm"))] { false }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_family = "wasm")))] { true }
}

#[cfg(target_os = "windows")]
pub(crate) fn windows_build() -> Option<u32> {
    let key = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    key.get_string("CurrentBuildNumber").ok()?.trim().parse().ok()
}

pub fn window_background() -> WindowBackgroundAppearance {
    if glass() { WindowBackgroundAppearance::Blurred } else { WindowBackgroundAppearance::Opaque }
}

static DARK: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// Exports and printing draw light whatever the window shows.
    static FORCE_LIGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The look a `with_dark` block draws in, over the window's (the component panel's light and dark side by side).
    static SCHEME: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static ADAPTED: std::cell::RefCell<std::collections::HashMap<[u32; 4], Hsla>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static MARKED: std::cell::RefCell<std::collections::HashMap<[u32; 4], Hsla>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

pub fn dark() -> bool { !FORCE_LIGHT.with(|f| f.get()) && SCHEME.with(|s| s.get()).unwrap_or_else(|| DARK.load(Ordering::Relaxed)) }

/// Full screen: no desktop behind the window, so the sidebar is a solid colour, not glass.
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
pub fn fullscreen() -> bool { FULLSCREEN.load(Ordering::Relaxed) }
/// Set from the main window each frame; true when it changed.
pub fn set_fullscreen(on: bool) -> bool { FULLSCREEN.swap(on, Ordering::Relaxed) != on }
/// Switch the look; true when it changed.
pub fn set_dark(on: bool) -> bool { DARK.swap(on, Ordering::Relaxed) != on }
/// Run `f` in the dark look (`true`) or the light one, whatever the window shows.
pub fn with_dark<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let was = SCHEME.with(|s| s.replace(Some(on)));
    let r = f();
    SCHEME.with(|s| s.set(was));
    r
}
/// Run `f` with the light colours (HTML export, printing, copy as rich text).
pub fn light<R>(f: impl FnOnce() -> R) -> R {
    let was = FORCE_LIGHT.with(|l| l.replace(true));
    let r = f();
    FORCE_LIGHT.with(|l| l.set(was));
    r
}

/// The colour to draw for light-look colour `c`: itself, or in dark mode its dark counterpart.
pub fn adapt(c: Hsla) -> Hsla {
    if !dark() { return c }
    let key = [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()];
    if let Some(d) = ADAPTED.with(|m| m.borrow().get(&key).copied()) { return d }
    let d = to_dark(c);
    ADAPTED.with(|m| m.borrow_mut().insert(key, d));
    d
}

/// Lightness mirrored in OKLab: white → L 0.23 (the page, #1c1c1c), the
/// text (L 0.25) → L 0.91, black → white. Chroma and hue are kept; vivid
/// colours (chroma ≥ 0.14) keep their own lightness within 0.62–0.86, pale
/// ones follow the mirror, with a smooth blend between.
fn to_dark(c: Hsla) -> Hsla {
    let Rgba { r, g, b, a } = Rgba::from(c);
    let [ll, oa, ob] = oklab(r, g, b);
    let chroma = (oa * oa + ob * ob).sqrt();
    let mirror = (1.137 - 0.907 * ll).clamp(0., 1.);
    let t = ((chroma - 0.04) / 0.10).clamp(0., 1.);
    let t = t * t * (3. - 2. * t);
    let l2 = mirror + (ll.clamp(0.62, 0.86) - mirror) * t;
    srgb(l2, oa, ob, a)
}

/// WCAG relative luminance of an opaque colour.
fn luminance(c: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = Rgba::from(c);
    let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

/// Text in colour (a link, a font colour, a list marker) on the dark page, lifted until it reads:
/// vivid colours keep their own lightness in `to_dark`, which leaves a link blue or a red at about
/// 4:1 on the page; this raises the OKLab lightness (hue and chroma kept) until the colour is `min`
/// times the page's contrast (4.5 for text, 3 for marks). The light look and colours that already
/// read are unchanged.
pub fn lift(c: Hsla, min: f32) -> Hsla {
    if !dark() { return c }
    let pc = Rgba::from(adapt(gpui::white()));
    let page = luminance(pc.into());
    // a translucent colour (Obsidian's faint greys) reads as what it makes over the page
    let Rgba { r, g, b, a } = Rgba::from(c);
    let over = |v: f32, p: f32| p + (v - p) * a;
    let c: Hsla = Rgba { r: over(r, pc.r), g: over(g, pc.g), b: over(b, pc.b), a: 1. }.into();
    let reads = |x: Hsla, m: f32| (luminance(x) + 0.05) / (page + 0.05) >= m;
    if reads(c, min) { return c }
    // lifted past `min`: antialiased strokes and 1px edges read about a tenth below their colour
    let min = min * 1.15;
    let reads = |x: Hsla| reads(x, min);
    let Rgba { r, g, b, a } = Rgba::from(c);
    let [l, oa, ob] = oklab(r, g, b);
    let mut up = l;
    while up < 0.98 {
        up = (up + 0.01).min(0.98);
        let x = srgb(up, oa, ob, a);
        if reads(x) { return x }
    }
    srgb(0.98, oa, ob, a)
}

/// WCAG contrast of two opaque colours.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `fg` raised in OKLab lightness (hue and chroma kept) until it reads `min` times against `bg`,
/// with `lift`'s margin for antialiasing: coloured labels on their own tinted chip in the dark.
pub fn lift_on(fg: Hsla, bg: Hsla, min: f32) -> Hsla {
    if contrast(fg, bg) >= min { return fg }
    let Rgba { r, g, b, a } = Rgba::from(fg);
    let [l, oa, ob] = oklab(r, g, b);
    let mut up = l;
    while up < 0.98 {
        up = (up + 0.01).min(0.98);
        let x = srgb(up, oa, ob, a);
        if contrast(x, bg) >= min * 1.15 { return x }
    }
    srgb(0.98, oa, ob, a)
}

/// A literal fill lowered in OKLab lightness until white on it reads `min` times: a vivid swatch
/// that carries white figures (the countdown's tiles) without being mirrored light in the dark.
pub fn under_white(fill: Hsla, min: f32) -> Hsla {
    let w: Hsla = gpui::white();
    if contrast(fill, w) >= min { return fill }
    let Rgba { r, g, b, a } = Rgba::from(fill);
    let [l, oa, ob] = oklab(r, g, b);
    let mut down = l;
    while down > 0.2 {
        down -= 0.01;
        let x = srgb(down, oa, ob, a);
        if contrast(x, w) >= min * 1.1 { return x }
    }
    srgb(0.2, oa, ob, a)
}

/// Feishu's dark text highlights: `--ccmtoken-doc-highlightcolor-{hue}-{soft,solid}` under
/// `html[data-theme="dark"]`, read from a Feishu doc's stylesheet (12-09) — one vivid colour per hue
/// at the light row's and the strong row's opacity, laid over the page (#1a1a1a there, #1c1c1c here),
/// with the page's ink kept on top. (hue, light row, strong row), each (r, g, b, opacity). Grey has a
/// fainter third step, `neutral-light`, which the Feishu look's 浅灰 uses (`dark_mark("gray-faint")`).
const DARK_MARKS: [(&str, (u8, u8, u8, f32), (u8, u8, u8, f32)); 8] = [
    ("gray", (80, 80, 80, 0.5), (95, 95, 95, 0.6)),
    ("gray-faint", (67, 67, 67, 0.4), (67, 67, 67, 0.4)),
    ("red", (240, 91, 86, 0.28), (240, 91, 86, 0.47)),
    ("orange", (242, 150, 44, 0.22), (242, 150, 44, 0.36)),
    ("yellow", (245, 226, 49, 0.16), (245, 226, 49, 0.26)),
    ("green", (84, 194, 72, 0.22), (84, 194, 72, 0.36)),
    ("blue", (76, 136, 255, 0.28), (76, 136, 255, 0.46)),
    ("purple", (151, 98, 245, 0.31), (151, 98, 245, 0.51)),
];

/// The dark highlight for `hue` (a `DARK_MARKS` name), light or strong row: opaque, over the page.
pub fn dark_mark(hue: &str, strong: bool) -> Option<Hsla> {
    let &(_, l, s) = DARK_MARKS.iter().find(|m| m.0 == hue)?;
    let (r, g, b, a) = if strong { s } else { l };
    let Rgba { r: pr, g: pg, b: pb, .. } = Rgba::from(adapt(gpui::white()));
    let m = |v: u8, p: f32| p + (v as f32 / 255. - p) * a;
    Some(Rgba { r: m(r, pr), g: m(g, pg), b: m(b, pb), a: 1. }.into())
}

/// The text highlight to draw for light-look highlight `c` (a theme's own highlight colour): itself,
/// or in dark mode the `DARK_MARKS` hue nearest to it — grey when it is all but colourless — in the
/// strong row when it is deep (OKLab lightness over white below 0.86), else the light row. It used
/// to mix the pastel itself into the page, which left every highlight a dim grey (user reports 12-07,
/// 12-09). The editor's own palette names its row (`bg_color`), it does not guess.
pub fn mark(c: Hsla) -> Hsla {
    if !dark() { return c }
    let key = [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()];
    if let Some(d) = MARKED.with(|m| m.borrow().get(&key).copied()) { return d }
    let Rgba { r, g, b, a } = Rgba::from(c);
    let over = |v: f32| 1. + (v - 1.) * a;
    let [l, oa, ob] = oklab(over(r), over(g), over(b));
    let hue_of = |oa: f32, ob: f32| ob.atan2(oa);
    let name = if (oa * oa + ob * ob).sqrt() < 0.02 { "gray" } else {
        let h = hue_of(oa, ob);
        let gap = |x: f32| { let d = (x - h).abs() % std::f32::consts::TAU; d.min(std::f32::consts::TAU - d) };
        DARK_MARKS.iter().skip(2).min_by(|x, y| {
            let at = |m: &(&str, (u8, u8, u8, f32), (u8, u8, u8, f32))| { let (r, g, b, _) = m.2; let [_, a, b] = oklab(r as f32 / 255., g as f32 / 255., b as f32 / 255.); gap(hue_of(a, b)) };
            at(x).total_cmp(&at(y))
        }).map_or("gray", |m| m.0)
    };
    let d = dark_mark(name, l < 0.86).unwrap_or(c);
    MARKED.with(|m| m.borrow_mut().insert(key, d));
    d
}

/// Text drawn on highlight `bg` (`color` already adapted). In the dark the page's ink reads on every
/// `DARK_MARKS` tint as it is; a coloured run is lifted to read on the page and then on the tint
/// itself, so red on 红 doesn't sink into it (`lift`, `lift_on`).
pub fn on_mark(c: Hsla, bg: Hsla) -> Hsla {
    if !dark() { return c }
    lift_on(lift(c, 4.5), bg, 4.5)
}

// sRGB ⇄ OKLab with Björn Ottosson's matrices, kept digit for digit.
#[allow(clippy::excessive_precision)]
fn oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s]
}
/// OKLab → linear sRGB (unclamped: out of [0, 1] means out of gamut).
#[allow(clippy::excessive_precision)]
fn lrgb(l: f32, oa: f32, ob: f32) -> [f32; 3] {
    let l_ = l + 0.3963377774 * oa + 0.2158037573 * ob;
    let m_ = l - 0.1055613458 * oa - 0.0638541728 * ob;
    let s_ = l - 0.0894841775 * oa - 1.2914855480 * ob;
    let (l_, m_, s_) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_, -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_, -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_]
}
fn srgb(l: f32, oa: f32, ob: f32, a: f32) -> Hsla {
    let [r, g, b] = lrgb(l, oa, ob);
    let enc = |v: f32| { let v = v.clamp(0., 1.); if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 } };
    Rgba { r: enc(r), g: enc(g), b: enc(b), a }.into()
}

pub fn c(hex: u32) -> Hsla {
    adapt(rgb(hex).into())
}

/// A surface above the page (menus, dialogs, toasts, buttons, the picked
/// segment): `light` in the light look; in dark mode a step lighter than the
/// page, as raised surfaces are.
pub fn raised(light: Hsla) -> Hsla { if dark() { rgbaf(0x2c, 0x2c, 0x2e, 1.) } else { light } }

/// A literal colour, never adapted (shadows, scrims, glyphs over images).
pub fn rgbaf(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a }.into()
}

/// `rgbaf` for the page and chrome: adapted in dark mode.
pub fn ta(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    adapt(rgbaf(r, g, b, a))
}

/// `hex` at opacity `a`.
pub fn ca(hex: u32, a: f32) -> Hsla {
    ta((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, a)
}

/// Colour blend: `a` moved `t` of the way to `b` (opaque result).
pub fn mix(a: u32, b: u32, t: f32) -> Hsla {
    let ch = |s: u32| -> (f32, f32) { (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32) };
    let m = |(x, y): (f32, f32)| (x + (y - x) * t).round() as u8;
    ta(m(ch(16)), m(ch(8)), m(ch(0)), 1.)
}

/// The palette on the ramp names the code was written against
/// (`N*` neutrals, `B*` accent, `R*` / `O*` reds and oranges), so every
/// `craft::N300` still means "border", `N600` "secondary text" and so on.
/// Neutrals are measured greys; `B*` is built around the accent
/// (#3A85F7); `R*` / `O*` are Tailwind v4 ramps.
#[allow(dead_code)]
pub mod craft {
    pub const N00: u32 = 0xffffff;
    /// Code block fill.
    pub const N50: u32 = 0xfbfbfb;
    /// Popover / quick-entry body.
    pub const N100: u32 = 0xf7f7f7;
    /// Inactive chrome.
    pub const N200: u32 = 0xf1f2f3;
    /// Code block border, card hairlines (opaque on white).
    pub const N300: u32 = 0xeaebeb;
    /// Selected sidebar row, opaque.
    pub const N350: u32 = 0xdedfe0;
    pub const N400: u32 = 0xc9cacb;
    /// Quaternary text, inactive glyphs.
    pub const N500: u32 = 0x9c9fa0;
    /// Secondary text (dates, meta).
    pub const N600: u32 = 0x737477;
    pub const N650: u32 = 0x5d6064;
    /// Sidebar rows (text at 85% on the sidebar).
    pub const N700: u32 = 0x3f4143;
    /// Toolbar glyphs.
    pub const N800: u32 = 0x303335;
    /// Text (`.page` color).
    pub const N900: u32 = 0x1f2225;
    pub const N950: u32 = 0x141517;
    pub const N1000: u32 = 0x000000;
    pub const B50: u32 = 0xf0f5fe;
    pub const B100: u32 = 0xe3edfd;
    pub const B200: u32 = 0xc6dafc;
    pub const B300: u32 = 0x9cc0fa;
    pub const B350: u32 = 0x80aef9;
    pub const B400: u32 = 0x5d99f8;
    /// The accent: caret, primary button, menu highlight.
    pub const B500: u32 = 0x3a85f7;
    pub const B600: u32 = 0x2f74e0;
    pub const B700: u32 = 0x2660c0;
    pub const B800: u32 = 0x1d4b96;
    pub const B900: u32 = 0x14356a;
    pub const R50: u32 = 0xfef2f2;
    pub const R100: u32 = 0xffe2e2;
    pub const R200: u32 = 0xffc9c9;
    pub const R300: u32 = 0xffa2a2;
    pub const R350: u32 = 0xff6467;
    pub const R400: u32 = 0xfb2c36;
    pub const R500: u32 = 0xe7000b;
    pub const R600: u32 = 0xc10007;
    pub const R700: u32 = 0x9f0712;
    pub const R800: u32 = 0x82181a;
    pub const R900: u32 = 0x460809;
    pub const O50: u32 = 0xfff7ed;
    pub const O100: u32 = 0xffedd4;
    pub const O200: u32 = 0xffd6a8;
    pub const O300: u32 = 0xffb86a;
    pub const O350: u32 = 0xff8904;
    pub const O400: u32 = 0xff6900;
    pub const O500: u32 = 0xf54900;
    pub const O600: u32 = 0xca3500;
    pub const O700: u32 = 0x9f2d00;
    pub const O800: u32 = 0x7e2a0c;
    pub const O900: u32 = 0x441306;

    /// The secondary accents some controls use (dialog buttons, countdown,
    /// focus rings, success): one accent family and a green.
    pub mod old {
        pub const B50: u32 = 0xf0f5fe;
        pub const B100: u32 = 0xe3edfd;
        pub const B200: u32 = 0xc6dafc;
        pub const B300: u32 = 0x9cc0fa;
        pub const B400: u32 = 0x5d99f8;
        pub const B500: u32 = 0x3a85f7;
        pub const B600: u32 = 0x2f74e0;
        pub const B700: u32 = 0x2660c0;
        pub const G500: u32 = 0x00c950;
        pub const O500: u32 = 0xfe9a00;
    }

    /// Window surfaces (measured on the key window).
    /// The sunken surface: the sidebar material, here the whole window
    /// behind the note.
    pub const WINDOW: u32 = 0xeff0f1;
    /// The chrome between floating panels.
    pub const CHROME: u32 = 0xe6e7e8;
}

/// The platform's sans: the interface's family unless 外观 › 界面字体 says
/// otherwise, and the document's when its theme names no family. On Linux
/// fontconfig's sans-serif (`gpui_linux::system_ui_font_family`, #452).
#[cfg(not(target_family = "wasm"))]
pub const SYSTEM_FONT: &str = ".SystemUIFont";
/// The web build brings its own fonts (src/web.rs).
#[cfg(target_family = "wasm")]
pub const SYSTEM_FONT: &str = "Inter";
pub const NUMERAL_FONT: &str = if cfg!(any(target_vendor = "apple", target_os = "windows")) { "Helvetica Neue" } else { SYSTEM_FONT };
/// Platform monospace font.
#[cfg(target_vendor = "apple")]
pub const MONO_FONT: &str = ".AppleSystemUIFontMonospaced";
#[cfg(target_os = "windows")]
pub const MONO_FONT: &str = "Consolas";
#[cfg(not(any(target_vendor = "apple", target_os = "windows", target_family = "wasm")))]
pub const MONO_FONT: &str = "Noto Sans Mono";
#[cfg(target_family = "wasm")]
pub const MONO_FONT: &str = "JetBrains Mono";

pub struct Theme;

impl Theme {
    pub fn text() -> Hsla { c(craft::N900) }
    /// Secondary text: dates, meta, captions of controls. Dark: shadcn's `muted-foreground`.
    pub fn text_caption() -> Hsla { if dark() { crate::design::color::muted_foreground() } else { c(craft::N600) } }
    pub fn text_placeholder() -> Hsla { c(craft::N500) }
    /// Empty-block hints: placeholders are text at ~25%.
    pub fn block_placeholder() -> Hsla { ca(craft::N900, 0.25) }
    /// Dark mode: 40%, as 30% of the light ink on a raised surface fades out (GitHub #319).
    pub fn text_disabled() -> Hsla { ca(craft::N900, if dark() { 0.4 } else { 0.3 }) }
    /// Toolbar glyphs.
    pub fn text_code() -> Hsla { c(craft::N800) }
    /// The link colour: the content accent (#0087FF) blended half-way to the
    /// text colour, #0F5492 measured.
    pub fn link() -> Hsla { lift(mix(0x0087ff, craft::N900, 0.5), 4.5) }
    /// A hovered link or document chip: a step closer to the text colour.
    pub fn link_hover() -> Hsla { lift(mix(0x0087ff, craft::N900, 0.65), 4.5) }
    pub fn primary() -> Hsla { c(craft::B500) }
    pub fn primary_500() -> Hsla { c(craft::B500) }
    pub fn primary_fill_1() -> Hsla { c(craft::B50) }
    /// The note: white page.
    pub fn bg_body() -> Hsla { c(craft::N00) }
    /// Light fills inside the note (code blocks, quiet cards).
    pub fn bg_overlay() -> Hsla { c(craft::N100) }
    pub fn line_divider() -> Hsla { ca(craft::N1000, 0.06) }
    pub fn line_border() -> Hsla { ca(craft::N1000, 0.08) }
    /// The 0.5pt edge of a folder page's document card, and the ring around it under the pointer.
    pub fn line_sheet() -> Hsla { ca(craft::N1000, 0.14) }
    pub fn ring_sheet() -> Hsla { ca(craft::N1000, 0.07) }
    pub fn fill_hover() -> Hsla { ca(craft::N1000, 0.045) }
    pub fn fill_hover_strong() -> Hsla { ca(craft::N1000, 0.06) }
    pub fn fill_pressed() -> Hsla { ca(craft::N1000, 0.09) }
    pub fn fill_turninto_active() -> Hsla { c(craft::B100) }
    /// Text selection: the accent, light.
    pub fn selection() -> Hsla { ca(craft::B500, 0.24) }
    /// A block whose handle menu is open.
    pub fn block_hover() -> Hsla { ca(craft::B500, 0.08) }
    /// Selected blocks.
    pub fn block_selected() -> Hsla { ca(craft::B500, 0.14) }
    pub fn handle_active() -> Hsla { ca(craft::N1000, 0.06) }
    pub fn size_cell() -> Hsla { c(craft::N100) }
    pub fn size_cell_border() -> Hsla { c(craft::N300) }
    pub fn size_cell_active() -> Hsla { c(craft::B300) }
    pub fn size_cell_disabled() -> Hsla { c(craft::B100) }
    /// Hairline drawn inside colour swatches (and the "none" swatch).
    pub fn swatch_border() -> Hsla { ca(craft::N1000, 0.08) }
    /// Hovered / focused to-do row.
    pub fn block_bg_area() -> Hsla { ca(craft::N1000, 0.03) }
    /// Done to-do text: faded to alpha 0.5.
    pub fn todo_done() -> Hsla { ca(craft::N900, 0.5) }
    pub fn shadow() -> Hsla { ca(craft::N1000, 0.08) }
    /// Ring of a code block / callout whose handle menu is open.
    pub fn code_hover_ring() -> Hsla { ca(craft::B500, 0.35) }
    /// The focus decoration: a rounded bar in the text colour.
    pub fn quote_bar() -> Hsla { ca(craft::N900, 0.82) }
    /// The caret is the accent, 2pt wide.
    pub fn caret() -> Hsla { c(craft::B500) }
    pub fn pinned() -> Hsla { c(craft::B500) }
    /// Table header row / column fill.
    pub fn table_header() -> Hsla { c(0xf8f8f8) }
    /// Table grid lines.
    pub fn table_line() -> Hsla { ca(craft::N1000, 0.09) }
    pub fn table_bar_hover() -> Hsla { c(craft::N350) }
    pub fn table_bar_selected() -> Hsla { c(craft::B200) }
    pub fn danger_bar() -> Hsla { c(craft::R350) }
    pub fn danger_cell() -> Hsla { c(craft::R50) }
    pub fn danger() -> Hsla { c(craft::R500) }
    /// 拼写检查's wavy line under a misspelled word: red, as macOS and Word draw it.
    pub fn spelling() -> Hsla { c(craft::R400) }
    /// The one under a grammar issue: green, as macOS draws it.
    pub fn grammar() -> Hsla { c(craft::old::G500) }

    // ---- Quiet shell
    /// A light gray tint separates the sidebar from the white page while keeping wallpaper colors quiet.
    /// The document pane paints its own opaque white surface.
    pub fn window() -> Hsla {
        // 外观 › 窗口背景: an opaque window keeps a moving desktop from showing
        // through the sidebar (which some people find distracting).
        if crate::settings::prefs().opaque_window || fullscreen() { return ca(craft::WINDOW, 1.) }
        // Liquid Glass stays bright over a light desktop even in the dark appearance (a washed grey
        // under light text): in the dark the sidebar lays a deep wash over it, so it reads as Finder's
        // and Notes' dark sidebars do and the desktop only colours it; in the light, none.
        if crate::native_header::supported() { ca(craft::WINDOW, if dark() { 0.82 } else { 0. }) } else if crate::theme::glass() { ca(craft::WINDOW, 0.84) } else { ca(craft::WINDOW, 1.) }
    }

    /// Sidebar row label: text at 85%; dark: shadcn's `sidebar-foreground` (`foreground`), the
    /// adapted ink at 85% read faint on the dark glass (2026-11-26).
    pub fn sidebar_text() -> Hsla { if dark() { crate::design::color::foreground() } else { ca(craft::N900, 0.85) } }
    /// A selected or receiving sidebar row's label: the text; dark: `sidebar-foreground` as every row.
    pub fn sidebar_text_on() -> Hsla { if dark() { crate::design::color::foreground() } else { Theme::text() } }
    pub fn sidebar_hover() -> Hsla { ca(craft::N1000, 0.045) }
    /// Selected sidebar row (measured #DEDEDF).
    pub fn sidebar_selected() -> Hsla { ca(craft::N1000, 0.072) }
    /// Dragging in the sidebar: the receiving folder's wash, the
    /// slot the row will land in, and the glow a landed row fades out from.
    pub fn sidebar_drop() -> Hsla { ca(craft::N1000, 0.05) }
    pub fn sidebar_drop_slot() -> Hsla { ca(craft::N1000, 0.08) }
    /// Renaming in the sidebar: the field's thin edge and the soft focus glow around it.
    pub fn sidebar_field_edge() -> Hsla { ca(craft::B500, 0.6) }
    pub fn sidebar_field_ring() -> Hsla { ca(craft::B500, 0.16) }
    pub fn sidebar_landed() -> Hsla { ca(craft::N1000, 0.07) }
    /// The fold chevron beside a top-level folder's heading: a caption in the light; dark:
    /// `sidebar-foreground`, as a 12pt stroke in `muted-foreground` antialiases to about 3:1 on the glass.
    pub fn sidebar_chevron() -> Hsla { if dark() { crate::design::color::foreground() } else { Theme::text_caption() } }
    /// Section headers on the sidebar; dark: `sidebar-foreground`.
    pub fn sidebar_section() -> Hsla { if dark() { crate::design::color::foreground() } else { c(0x333739) } }
    /// Normal monochrome icons: #191919 measured from the supplied Claude Code screenshot; dark:
    /// `foreground`, as the design system's buttons (the old 60% ink, ≈#919396, read faint).
    pub fn icon() -> Hsla { if dark() { crate::design::color::foreground() } else { rgb(0x191919).into() } }
    /// Secondary glyphs (disclosure chevrons, a field's type, a breadcrumb's separator): as `icon` in
    /// the light; dark: `muted-foreground`.
    pub fn icon_muted() -> Hsla { if dark() { crate::design::color::muted_foreground() } else { rgb(0x191919).into() } }
    /// Line above the sidebar footer (1pt, black 3.5%, #E8E8E9 on the sidebar).
    /// Line under the page title.
    /// White pill buttons on the note (back / + / share): hairline.
    pub fn button_border() -> Hsla { ca(craft::N1000, 0.075) }
    /// Inline code chip: #F8F8F8 in a #E2E3E3 rim (measured).
    pub fn code_chip() -> Hsla { c(0xf8f8f8) }

    /// 评论's marker (comments.md 5): the selection's blue (B500), fainter than a selection under
    /// commented text so the two stay apart, deeper under the selected thread's, solid in the line
    /// beneath and the picked card's bar (blue chosen over 飞书's yellow, 12-08).
    pub fn comment_bg() -> Hsla { ca(craft::B500, if dark() { 0.16 } else { 0.12 }) }
    pub fn comment_bg_active() -> Hsla { ca(craft::B500, if dark() { 0.26 } else { 0.2 }) }
    pub fn comment_line() -> Hsla { ca(craft::B500, if dark() { 0.8 } else { 0.9 }) }
    pub fn code_chip_border() -> Hsla { c(0xe2e3e3) }
    /// Code block surfaces.
    pub fn code_bg() -> Hsla { c(0xfbfbfb) }
    pub fn code_gutter() -> Hsla { c(0xf8f8f8) }
    pub fn code_gutter_line() -> Hsla { c(0xe8e8e8) }
    pub fn code_border() -> Hsla { c(0xeaebeb) }
    pub fn code_line_number() -> Hsla { c(0xc2c2c3) }
    /// Captions under media and code (weight 300).
    #[allow(dead_code)]
    pub fn caption() -> Hsla { c(0x7e8287) }
    /// The old accent menu highlight; kept as a theme token, menus now hover with `fill_hover`.
    pub fn menu_highlight() -> Hsla { c(craft::B500) }
    /// Menus / popovers body (quick-entry & native menus).
    pub fn popover_bg() -> Hsla { c(0xfafafa) }
    /// Dotted separator: dots at half the text colour.
    pub fn separator_dots() -> Hsla { ca(craft::N900, 0.5) }
    /// Open task box rim.
    pub fn todo_box() -> Hsla { ca(craft::N1000, 0.22) }
    /// Code text: plain tokens and punctuation in code blocks.
    pub fn code_text() -> Hsla { c(0x4c4d50) }
}

/// 外观 › 界面字号: the sidebar and the settings page scale together.
/// Module level on purpose — callers reach it as `theme::ui_font()`.
pub fn ui_font() -> f32 {
    // Touch: the HIG's 17pt body, whatever the desktop size is set to.
    if crate::design::touch() { return crate::phone::text(17.) }
    match crate::settings::prefs().ui_font.as_str() { "small" => 12., "large" => 15., _ => 13. }
}

/// The same scale for secondary rows (descriptions, counts).
pub fn ui_font_small() -> f32 { ui_font() - 1. }

/// 外观 › 界面字体: the family the sidebar, menus and settings are drawn in.
/// `None` is the platform's own sans. (The note has its own setting; a theme
/// that names a family keeps it there.)
static UI_FAMILY: std::sync::RwLock<Option<&'static str>> = std::sync::RwLock::new(None);

pub fn set_ui_family(family: &str) { crate::fonts::store(&UI_FAMILY, family) }

pub fn ui_family() -> &'static str { UI_FAMILY.read().unwrap().unwrap_or(SYSTEM_FONT) }

/// Labels drawn as part of a document rather than around it — list numbers,
/// mentions, captions, a table's cells, a board: the platform's sans, which
/// neither 界面字体 nor 文档字体 changes (the latter is for prose).
pub const DOC_UI_FONT: &str = SYSTEM_FONT;

#[allow(unused_imports)]
pub use crate::palette::{HUES, FONT_COLORS, BG_COLORS, CALLOUT_BG_COLORS, CELL_BG_COLORS, bg_canon};

/// Display colours for the DocxXML colour names. The names and the values
/// `palette` matches pasted DocxXML HTML against stay as they are; the page
/// shows its own text colours, marker highlights and block-decoration
/// tints (Tailwind v4 ramps).
mod hue {
    /// (text, marker highlight, block fill light, block fill medium, border, swatch)
    pub const fn of(h: &str) -> Option<(u32, u32, u32, u32, u32, u32)> {
        Some(match h.as_bytes() {
            // Text: the block colours (gray #9EA4AA, red #EF052A, orange
            // #FF9200, yellow #F9BD00, green #009E68, blue #004ABD, violet
            // #5700FF) darkened 15%, as coloured text is darkened (#004ABD
            // blocks set #0445AA / #093E8F text, measured).
            b"gray" => (0x868b90, 0xb8c0c5, 0xf5f5f5, 0xebebeb, 0xe0e0e0, 0x9ea4aa),
            b"red" => (0xcb0424, 0xff9898, 0xfef2f2, 0xffe2e2, 0xffc9c9, 0xef052a),
            b"orange" => (0xd97c00, 0xffb86a, 0xfff7ed, 0xffedd4, 0xffd6a8, 0xff9200),
            b"yellow" => (0xd4a100, 0xfff100, 0xfefce8, 0xfef9c2, 0xfff085, 0xf9bd00),
            b"green" => (0x008658, 0x39ff91, 0xecfdf5, 0xd0fae5, 0xa4f4cf, 0x009e68),
            b"blue" => (0x003fa1, 0x72c2ff, 0xeff6ff, 0xdbeafe, 0xbedbff, 0x004abd),
            b"purple" => (0x4a00d9, 0xc49bff, 0xf5f3ff, 0xede9fe, 0xddd6ff, 0x5700ff),
            _ => return None,
        })
    }
}

/// `light-red` → ("red", false), `medium-red` / `red` → ("red", true).
fn split(name: &str) -> Option<(&str, bool)> {
    if let Some(h) = name.strip_prefix("light-") {
        return Some((h, false));
    }
    if let Some(h) = name.strip_prefix("medium-") {
        return Some((h, true));
    }
    hue::of(name).map(|_| (name, true))
}

/// Font colour swatches as the colour panel shows them (first = default).
pub fn text_color(name: &str) -> Option<Hsla> {
    hue::of(name).map(|h| lift(c(h.0), 4.5)).or_else(|| custom(name).map(|v| lift(c(v), 4.5)))
}

/// A colour of one's own (`#rrggbb`, #606) as the page draws it: as picked, its lightness
/// mirrored in dark mode like every page colour.
fn custom(name: &str) -> Option<u32> {
    crate::palette::custom(name).map(|v| (v.r as u32) << 16 | (v.g as u32) << 8 | v.b as u32)
}

/// Text highlight: the marker colours at 35% (yellow #FFF100 → #FFFAA6
/// measured), 65% for the strong row.
pub fn bg_color(name: &str) -> Option<Hsla> {
    if let Some(v) = custom(name) { return Some(c(v)) }
    let (h, strong) = split(name)?;
    let m = hue::of(h)?;
    let (r, g, b) = ((m.1 >> 16) as u8, (m.1 >> 8) as u8, m.1 as u8);
    if dark() { return dark_mark(h, strong) }
    Some(rgbaf(r, g, b, if strong { 0.65 } else { 0.35 }))
}

/// Block background (blocks, table cells): the block decoration, the
/// block colour at 7.5% (#004ABD → #ECF1FA measured); the strong row at 15%.
pub fn block_bg(name: &str) -> Option<Hsla> {
    if let Some(v) = custom(name) { return Some(c(v)) }
    let (h, strong) = split(name)?;
    let m = hue::of(h)?;
    Some(if strong { mix(m.5, craft::N00, 0.85) } else { mix(m.5, craft::N00, 0.925) })
}

/// Block palette swatch (what the picker shows for a block colour).
pub fn bg_swatch(name: &str) -> Option<Hsla> {
    if let Some(v) = custom(name) { return Some(c(v)) }
    let (h, strong) = split(name)?;
    let m = hue::of(h)?;
    Some(if strong { c(m.4) } else { c(m.3) })
}

/// Callout fill: the block decoration tint.
pub fn callout_bg(name: &str) -> Option<Hsla> {
    block_bg(name)
}

/// Callout border: one step deeper than its fill.
pub fn callout_border(name: &str) -> Option<Hsla> {
    let h = name.strip_prefix("light-").or_else(|| name.strip_prefix("medium-")).unwrap_or(name);
    let h = if h == "neutral" { "gray" } else { h };
    hue::of(h).map(|m| c(m.4))
}

/// Border picker swatches.
pub fn callout_border_swatch(name: &str) -> Option<Hsla> {
    hue::of(name).map(|m| c(m.5))
}

// ---- layout metrics (pt)

/// The sidebar is 273pt wide plus its 7pt inset; the sunken
/// sidebar keeps that footprint.
/// A phone-sized pane (iOS, Android, or a phone's browser at app.quiet.md): the page drops its wide
/// margins, the sidebar is a drawer, settings go list then page. Desktop windows never count, however
/// narrow; a browser window does, as a phone's browser is one (the web client follows the native app).
pub fn compact(width: f32) -> bool { (cfg!(mobile) || cfg!(target_arch = "wasm32")) && width < 600. }
pub const SIDEBAR_WIDTH: f32 = 280.0;
pub const SIDEBAR_MIN: f32 = 240.0;
pub const SIDEBAR_MAX: f32 = 800.0;
/// The editor keeps at least this much room when the sidebar is dragged wider.
pub const SIDEBAR_MIN_CONTENT: f32 = 540.0;
/// Left inset of the header controls that sit beside the macOS traffic lights.
// On PC, 12pt padding + 4pt margin + half the 28pt button aligns with the sidebar icon at 30pt.
// The web demo is framed as a macOS window, its traffic lights drawn by the page; the web client
// (app.quiet.md) fills the browser tab and an agent's side panel (`window.QUIET_MD_EMBED`) frames
// none, so there its controls sit at the left as on Windows.
/// Whether the window has traffic lights at its top left (macOS, and the web demo's drawn ones).
pub fn traffic_lights() -> bool { cfg!(target_os = "macos") || (cfg!(target_family = "wasm") && !crate::cloud::web_client() && !embedded()) }
fn embedded() -> bool {
    #[cfg(target_family = "wasm")]
    return crate::web::embedded();
    #[cfg(not(target_family = "wasm"))]
    return false;
}
pub fn traffic_lights_w() -> f32 { if traffic_lights() { 92.0 } else { 12.0 } }

/// (font size, line height, margin top, margin bottom) per block.
pub struct BlockMetrics {
    pub size: f32,
    pub line_height: f32,
    pub mt: f32,
    pub mb: f32,
}

/// The text styles on Mac (iOS px × 0.882353): Title 21 / 700,
/// Subtitle 19 / 700, Heading 18 / 600, Strong 16 / 600; H5+ are body size
/// at 600. Line heights are multipliers on the font's natural line
/// height (1.19em); margins are padding-top / -bottom.
pub fn heading_metrics(level: u8) -> BlockMetrics {
    // Paddings are px as pt: measured gaps match them unscaled.
    let (size, lh, mt, mb) = match level {
        1 => (21.0, 27.0, 48.0, 16.0),
        2 => (19.0, 25.0, 36.0, 16.0),
        3 => (18.0, 24.0, 28.0, 12.0),
        4 => (16.0, 25.0, 16.0, 16.0),
        _ => (15.0, 22.0, 13.0, 13.0),
    };
    BlockMetrics { size, line_height: lh, mt, mb }
}

/// Body text: 15pt, 1.25 × natural line height ≈ 22pt; single-line
/// paragraphs repeat every 35pt, so 13pt between blocks.
pub const BODY_SIZE: f32 = 15.0;
pub const BLOCK_GAP: f32 = 13.0;

/// Heading weight per level (Title / Subtitle 700, Heading / Strong 600).
pub fn heading_weight(level: u8) -> gpui::FontWeight {
    if level <= 2 { gpui::FontWeight::BOLD } else { gpui::FontWeight::SEMIBOLD }
}

/// Page title: Quiet uses 34 / 55.25 Bold, larger than the 21pt
/// reference `.pageTitle`, to match preview typography; the larger title is
/// an intentional deviation, not a measurement.
pub const TITLE: BlockMetrics = BlockMetrics { size: 34.0, line_height: 55.25, mt: 0.0, mb: 0.0 };

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    /// `.SystemUIFont` loads, as the family fontconfig names for sans-serif.
    #[test]
    fn system_font_is_fontconfigs_sans() {
        use gpui::PlatformTextSystem;
        let family = gpui_linux::system_ui_font_family();
        let ts = gpui_wgpu::CosmicTextSystem::new(&family);
        // The two names load the face twice, under separate ids: compare the faces.
        let face = |name: &str| {
            let id = ts.font_id(&gpui::font(name.to_string())).unwrap_or_else(|e| panic!("{name} ({family}): {e}"));
            (format!("{:?}", ts.font_metrics(id)), "Quiet 中".chars().map(|c| ts.glyph_for_char(id, c)).collect::<Vec<_>>())
        };
        assert_eq!(face(super::SYSTEM_FONT), face(&family), "{family}");
    }
}

#[cfg(test)]
mod mark_tests {
    use super::*;
    /// Dark highlights (Feishu's dark tokens): the page's ink reads on every one, each stands off the
    /// page — the light row too — the strong row is clearly deeper than the light one, the hues stay
    /// apart, a coloured run reads on its own tint, and the light look is untouched (12-07, 12-09).
    #[test]
    fn dark_highlights_read_and_stay_apart() {
        let hues = ["gray", "red", "orange", "yellow", "green", "blue", "purple"];
        let light: Vec<_> = hues.iter().map(|h| (bg_color(&format!("light-{h}")).unwrap(), bg_color(h).unwrap())).collect();
        assert_eq!(light[1].0, rgbaf(0xff, 0x98, 0x98, 0.35), "light look unchanged");
        with_dark(true, || {
            let (ink, page) = (Theme::text(), adapt(gpui::white()));
            let mut strong = vec![];
            for h in hues {
                let (l, s) = (bg_color(&format!("light-{h}")).unwrap(), bg_color(h).unwrap());
                assert!(contrast(ink, l) >= 4.5 && contrast(ink, s) >= 4.5, "{h}: ink {:.2} / {:.2}", contrast(ink, l), contrast(ink, s));
                assert!(contrast(l, page) >= 1.15, "{h}: light {:.2} off the page", contrast(l, page));
                assert!(contrast(s, page) >= 1.4, "{h}: strong {:.2} off the page", contrast(s, page));
                assert!(contrast(s, l) >= 1.12, "{h}: rows {:.2} apart", contrast(s, l));
                let red = on_mark(text_color("red").unwrap(), s);
                assert!(contrast(red, s) >= 4.5, "{h}: red text on it {:.2}", contrast(red, s));
                strong.push(s);
            }
            // the coloured strong rows are told apart by hue: OKLab a/b at least 0.03 apart
            for i in 1..strong.len() { for j in i + 1..strong.len() {
                let (Rgba { r, g, b, .. }, Rgba { r: r2, g: g2, b: b2, .. }) = (Rgba::from(strong[i]), Rgba::from(strong[j]));
                let ([_, a1, b1], [_, a2, b2]) = (oklab(r, g, b), oklab(r2, g2, b2));
                assert!(((a1 - a2).powi(2) + (b1 - b2).powi(2)).sqrt() > 0.03, "{} / {} too alike", hues[i], hues[j]);
            } }
        });
    }
}
