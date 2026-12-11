//! The web client's parts fetched when first needed, not with the client (crates/web-parts):
//! KaTeX (`katex`, the first equation on a page) and Mermaid (`mermaid`, the first diagram, or
//! the board's Mermaid dialog). Each is a wasm module of its own, named by its content and kept a
//! year like the client's other files; `window.quietPart(name)` (web/boot.js, web/index.html)
//! fetches and starts it. Until it's in, an equation shows its source faint and a diagram its
//! placeholder; when it comes, every window draws again (`generation` changes).

use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, prelude::*};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = quietPart, catch)]
    fn quiet_part(name: &str) -> Result<js_sys::Promise, JsValue>;
}

#[derive(Clone)]
enum State { Loading(js_sys::Promise), Ready(JsValue) }

thread_local! {
    static PARTS: RefCell<Vec<(&'static str, State)>> = const { RefCell::new(Vec::new()) };
    static APP: RefCell<Option<gpui::AsyncApp>> = const { RefCell::new(None) };
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Kept to draw again when a part comes in.
pub fn init(cx: &mut gpui::App) { APP.with(|a| *a.borrow_mut() = Some(cx.to_async())) }

/// Changes whenever a part comes in.
pub fn generation() -> u64 { GENERATION.get() }

fn state(name: &'static str) -> Option<State> { PARTS.with(|p| p.borrow().iter().find(|(n, _)| *n == name).map(|(_, s)| s.clone())) }
fn set(name: &'static str, s: Option<State>) {
    PARTS.with(|p| {
        let mut p = p.borrow_mut();
        p.retain(|(n, _)| *n != name);
        if let Some(s) = s { p.push((name, s)) }
    })
}

/// The part's exports when it's in; otherwise it's asked for (once at a time) and `None`.
fn get(name: &'static str) -> Option<JsValue> {
    match state(name) {
        Some(State::Ready(m)) => Some(m),
        Some(State::Loading(_)) => None,
        None => { start(name); None }
    }
}

fn start(name: &'static str) -> Option<js_sys::Promise> {
    let promise = quiet_part(name).map_err(|e| log::warn!("{name}: {e:?}")).ok()?;
    set(name, Some(State::Loading(promise.clone())));
    let p = promise.clone();
    wasm_bindgen_futures::spawn_local(async move {
        match wasm_bindgen_futures::JsFuture::from(p).await {
            Ok(m) => set(name, Some(State::Ready(m))),
            // offline, say: asked for again by the next page that needs it
            Err(e) => { log::warn!("{name}: {e:?}"); set(name, None); return }
        }
        refresh();
    });
    Some(promise)
}

/// Something drawn differently has come (a part, a language's strings): every window draws again,
/// rows included (`generation` is in their seed).
pub fn refresh() {
    GENERATION.set(GENERATION.get() + 1);
    let app = APP.with(|a| a.borrow().clone());
    if let Some(app) = app { app.update(|cx| cx.refresh_windows()); }
}

/// The part's exports, waiting for it to come in (`None`: it couldn't be fetched).
pub async fn ready(name: &'static str) -> Option<JsValue> {
    let promise = match state(name) {
        Some(State::Ready(m)) => return Some(m),
        Some(State::Loading(p)) => p,
        None => start(name)?,
    };
    let m = wasm_bindgen_futures::JsFuture::from(promise).await.ok()?;
    // (`start`'s own task records it too, maybe after this: what's asked next finds it in)
    set(name, Some(State::Ready(m.clone())));
    Some(m)
}

fn call(m: &JsValue, f: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let f: js_sys::Function = js_sys::Reflect::get(m, &f.into())?.dyn_into()?;
    f.apply(&JsValue::NULL, &args.iter().collect())
}

/// KaTeX's HTML (`mathml`: MathML) for `expr`, `Some(None)` when it rejects it; `None` until
/// its part is in (asked for here).
pub fn katex(expr: &str, display: bool, mathml: bool) -> Option<Option<String>> {
    let m = get("katex")?;
    Some(call(&m, "katex", &[expr.into(), display.into(), mathml.into()]).ok().and_then(|v| v.as_string()))
}

/// A Mermaid block drawn, the browser measuring its text.
pub async fn mermaid(source: &str, style: &fdl_core::diagram::Style, frame: fdl_core::diagram::Frame) -> Result<fdl_core::diagram::Drawn, fdl_core::diagram::Failure> {
    use fdl_core::diagram::Failure;
    let fail = |m: String| Failure::Error { syntax: false, line: 0, column: 0, message: m, snippet: String::new() };
    let m = ready("mermaid").await.ok_or_else(|| fail(crate::settings::tr("没能载入 Mermaid", "Couldn't load Mermaid").into()))?;
    let (style, frame) = (serde_json::to_string(style).unwrap_or_default(), serde_json::to_string(&frame).unwrap_or_default());
    let out = call(&m, "diagram", &[source.into(), style.into(), frame.into()]).map_err(|e| fail(format!("{e:?}")))?;
    serde_json::from_str::<Result<_, Failure>>(&out.as_string().unwrap_or_default()).map_err(|e| fail(e.to_string()))?
}

/// The board's Mermaid dialog: `board::mermaid::parse_mermaid_to_excalidraw` in the part, its
/// text measured by `m` here. `None` until the part is in (asked for here).
pub fn mermaid_board(def: &str, m: Rc<dyn fdl_core::board::text_measure::Measure>) -> Option<Result<fdl_core::board::mermaid::Parsed, String>> {
    let part = get("mermaid")?;
    let measure = Closure::<dyn Fn(String, f64, u32) -> f64>::new(move |text: String, size: f64, family: u32| m.line_width(&text, fdl_core::board::text_measure::Font::new(size, family)));
    let out = call(&part, "board", &[def.into(), measure.as_ref().clone()]);
    drop(measure);
    let out = match out { Ok(v) => v.as_string().unwrap_or_default(), Err(e) => return Some(Err(format!("{e:?}"))) };
    Some(serde_json::from_str::<Result<_, String>>(&out).unwrap_or_else(|e| Err(e.to_string())))
}
