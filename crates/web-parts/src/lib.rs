//! The web client's parts fetched when first needed (src/web_parts.rs), one module per feature.
//! Strings in and out: the client and a part share no memory.
#![cfg(target_family = "wasm")]

use wasm_bindgen::prelude::*;

/// KaTeX's HTML (`mathml`: MathML) for `expr`, `undefined` when it rejects it (src/editor/math.rs).
#[cfg(feature = "katex")]
#[wasm_bindgen]
pub fn katex(expr: &str, display: bool, mathml: bool) -> Option<String> {
    thread_local! { static CTX: katex::KatexContext = katex::KatexContext::default(); }
    let mut settings = katex::types::Settings::default();
    settings.display_mode = display;
    settings.output = if mathml { katex::types::OutputFormat::Mathml } else { katex::types::OutputFormat::Html };
    settings.throw_on_error = true;
    CTX.with(|ctx| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| katex::core::render_to_string(ctx, expr, &settings))).ok()?.ok())
}

/// A Mermaid block drawn (`fdl_core::diagram::draw`), its text measured by the browser, which
/// then draws the SVG as an image in the same fonts: the result as JSON.
#[cfg(feature = "mermaid")]
#[wasm_bindgen]
pub fn diagram(source: &str, style: &str, frame: &str) -> String {
    use fdl_core::diagram::{Failure, Measure, TextFont};
    use wasm_bindgen::JsCast;
    use web_sys::{OffscreenCanvas, OffscreenCanvasRenderingContext2d};
    let bad = |m: String| Failure::Error { syntax: false, line: 0, column: 0, message: m, snippet: String::new() };
    let out = (|| {
        let style = serde_json::from_str(style).map_err(|e| bad(e.to_string()))?;
        let frame = serde_json::from_str(frame).map_err(|e| bad(e.to_string()))?;
        let canvas: Option<OffscreenCanvasRenderingContext2d> = OffscreenCanvas::new(1, 1).ok().and_then(|c| c.get_context("2d").ok().flatten()).and_then(|c| c.dyn_into().ok());
        let measure: Measure = std::rc::Rc::new(move |text: &str, f: &TextFont| {
            let Some(c) = &canvas else { return 0. };
            c.set_font(&format!("{} {} {}px {}", if f.italic { "italic" } else { "normal" }, if f.bold { "bold" } else { "normal" }, f.size, f.family));
            c.measure_text(text).map(|m| m.width()).unwrap_or(0.)
        });
        fdl_core::diagram::draw(source, &style, frame, measure)
    })();
    serde_json::to_string(&out).unwrap_or_default()
}

/// The board's Mermaid dialog (`fdl_core::board::mermaid::parse_mermaid_to_excalidraw`), text
/// measured by the client's board fonts (`measure(text, size, family)`): the result as JSON.
#[cfg(feature = "mermaid")]
#[wasm_bindgen]
pub fn board(def: &str, measure: &js_sys::Function) -> String {
    use fdl_core::board::text_measure::{Font, Measure};
    struct Client(js_sys::Function);
    impl Measure for Client {
        fn line_width(&self, text: &str, font: Font) -> f64 {
            self.0.call3(&JsValue::NULL, &text.into(), &font.size.into(), &font.family.into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.)
        }
    }
    let out = fdl_core::board::mermaid::parse_mermaid_to_excalidraw(def, std::rc::Rc::new(Client(measure.clone())));
    serde_json::to_string(&out).unwrap_or_default()
}
