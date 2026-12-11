//! Mermaid definitions as board elements. Port of Excalidraw
//! `packages/excalidraw/mermaid.ts` (`isMaybeMermaidDefinition`,
//! `MERMAID_TO_EXCALIDRAW_CONFIG`) @ 3a317b5 and of the npm package it uses,
//! `@excalidraw/mermaid-to-excalidraw` 3.6.0 (`parseMermaidToExcalidraw`:
//! `pele/parsePele.js`, `pele/flowchart.js`, `pele/svg.js`,
//! `pele/elements.js`, `converter/types/flowchart.js`, `converter/helpers.js`,
//! `text.js`, `utils.js`, `cssUtils.js`, `constants.js`): the definition is
//! laid out by Pele (here pele-rs, the vendored Rust port of the same Pele
//! 1.13 the package uses), a flowchart is read from Pele's model and the SVG
//! it draws (positions, sizes, routes) and turned into element skeletons
//! (`transform::convert_to_excalidraw_elements` makes the elements): nodes
//! as rectangles, diamonds and ellipses with their labels, edges as arrows
//! bound to them (elbow arrows where Pele stepped them), subgraphs as boxes
//! with their title on a band. Nothing goes over the network.
//!
//! Differs: only flowcharts are converted to elements; the package's other
//! converted types (sequence, class, ER and state diagrams, Gantt, quadrant
//! charts, timelines) come back as a picture, as it returns the types it
//! doesn't convert (`Parsed::Image`, which the app rasterizes). Labels are
//! measured with the `Measure` given (upstream: a canvas with Excalifont).
//! No swimlanes (the app's Pele has no `swimlane` type). HTML entities are
//! decoded by html5ever (upstream: a `<textarea>`'s `innerHTML`).
// Without pele-rs (the web client's own build: crates/web-parts converts there) only the paste
// test and `Parsed` are used here.
#![cfg_attr(not(feature = "mermaid"), allow(dead_code, unused_imports))]

use super::color::parse_color;
use super::consts::font_family;
use super::text_measure::{Font, Measure};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;
use regex::Regex;

/// `DEFAULT_FONT_SIZE`.
pub const DEFAULT_FONT_SIZE: f64 = 20.;
// Nodes are opaque, in the canvas' color, above the arrows between them.
const NODE_BACKGROUND_COLOR: &str = "#ffffff";
const TITLE_BAND_STROKE_CLEARANCE: f64 = 4.;
const DEFAULT_TEXT_COLOR: &str = "#1e1e1e";
/// `MERMAID_CONFIG`.
const MAX_EDGES: usize = 500;
const MAX_TEXT_SIZE: usize = 50000;
const SPACING_SCALE: f64 = 1.5;
const EXCALIDRAW_BOUND_TEXT_PADDING: f64 = 5.;
const EXCALIDRAW_LINE_HEIGHT: f64 = 1.25;

// ---------------------------------------------------------------------------
// mermaid.ts
// ---------------------------------------------------------------------------

const MERMAID_DIAGRAM_TYPES: [&str; 21] = ["flowchart", "graph", "sequenceDiagram", "classDiagram", "stateDiagram", "stateDiagram-v2", "erDiagram", "journey", "gantt", "pie",
    "quadrantChart", "requirementDiagram", "gitGraph", "C4Context", "mindmap", "timeline", "zenuml", "sankey", "xychart", "block", "swimlane"];

/// `MERMAID_PREAMBLE`: whitespace, front matter, directives (not running
/// past the next `%%{`) and comment lines before the diagram type.
fn skip_preamble(t: &str) -> &str {
    static FRONT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---[ \t]*\r?\n(?s:.*?)\r?\n[ \t]*---[ \t]*(?:\r?\n|$)").unwrap());
    let mut s = t;
    loop {
        if let Some(c) = s.chars().next() && c.is_whitespace() { s = &s[c.len_utf8()..]; continue; }
        // front matter: the shortest whose closing `---` ends a line
        if let Some(m) = FRONT.find(s) { s = &s[m.end()..]; continue; }
        if let Some(rest) = s.strip_prefix("%%{") {
            let next = rest.find("%%{").unwrap_or(rest.len());
            if let Some(i) = rest[..next].find("}%%") { s = &rest[i + 3..]; continue; }
        }
        if let Some(rest) = s.strip_prefix("%%") { s = &rest[rest.find('\n').unwrap_or(rest.len())..]; continue; }
        return s;
    }
}

/// `isMaybeMermaidDefinition`: whether the text starts (past its preamble)
/// with a Mermaid diagram type.
pub fn is_maybe_mermaid_definition(text: &str) -> bool {
    static TYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^(?:{})(-beta)?\b", MERMAID_DIAGRAM_TYPES.map(regex::escape).join("|"))).unwrap());
    TYPE.is_match(skip_preamble(text))
}

// ---------------------------------------------------------------------------
// the SVG Pele draws, as a small DOM
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct P { pub x: f64, pub y: f64 }
fn p(x: f64, y: f64) -> P { P { x, y } }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds { x: f64, y: f64, width: f64, height: f64 }

struct Node { tag: String, attrs: Vec<(String, String)>, children: Vec<usize>, parent: Option<usize>, text: String }
struct Dom { nodes: Vec<Node> }

impl Dom {
    /// `parseSvg`.
    fn parse(svg: &str) -> Option<Dom> {
        use quick_xml::events::Event;
        let mut r = quick_xml::Reader::from_str(svg);
        r.config_mut().trim_text(false);
        let mut dom = Dom { nodes: vec![Node { tag: "#root".into(), attrs: vec![], children: vec![], parent: None, text: String::new() }] };
        let mut stack = vec![0usize];
        let attrs = |e: &quick_xml::events::BytesStart| -> Vec<(String, String)> {
            e.attributes().filter_map(Result::ok).map(|a| (String::from_utf8_lossy(a.key.as_ref()).into_owned(), a.unescape_value().map(|v| v.into_owned()).unwrap_or_default())).collect()
        };
        loop {
            match r.read_event().ok()? {
                Event::Start(e) => {
                    let parent = *stack.last()?;
                    let i = dom.push(String::from_utf8_lossy(e.name().as_ref()).into_owned(), attrs(&e), parent);
                    stack.push(i);
                }
                Event::Empty(e) => { let parent = *stack.last()?; dom.push(String::from_utf8_lossy(e.name().as_ref()).into_owned(), attrs(&e), parent); }
                Event::End(_) => { stack.pop(); if stack.is_empty() { return None; } }
                Event::Text(t) => { let i = *stack.last()?; let s = t.unescape().ok()?.into_owned(); dom.push_text(i, s); }
                Event::Eof => break,
                _ => {}
            }
        }
        let root = dom.nodes[0].children.first().copied()?;
        (dom.nodes[root].tag == "svg").then_some(dom)
    }
    fn push(&mut self, tag: String, attrs: Vec<(String, String)>, parent: usize) -> usize {
        let i = self.nodes.len();
        self.nodes.push(Node { tag, attrs, children: vec![], parent: Some(parent), text: String::new() });
        self.nodes[parent].children.push(i);
        i
    }
    /// Text as a child node (`#text`), for `textContent` in order.
    fn push_text(&mut self, parent: usize, s: String) {
        let i = self.push("#text".into(), vec![], parent);
        self.nodes[i].text = s;
    }
    fn tag(&self, i: usize) -> &str { &self.nodes[i].tag }
    fn attr(&self, i: usize, k: &str) -> Option<&str> { self.nodes[i].attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()) }
    fn has_attr(&self, i: usize, k: &str) -> bool { self.attr(i, k).is_some() }
    fn num(&self, i: usize, k: &str) -> f64 { self.attr(i, k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.) }
    fn has_class(&self, i: usize, c: &str) -> bool { self.attr(i, "class").is_some_and(|v| v.split_whitespace().any(|x| x == c)) }
    fn class_has(&self, i: usize, c: &str) -> bool { self.attr(i, "class").is_some_and(|v| v.contains(c)) }
    /// Descendants in document order (not `i` itself).
    fn descendants(&self, i: usize) -> Vec<usize> {
        let mut out = vec![];
        fn walk(d: &Dom, i: usize, out: &mut Vec<usize>) { for &c in &d.nodes[i].children { if d.nodes[c].tag != "#text" { out.push(c); walk(d, c, out); } } }
        walk(self, i, &mut out);
        out
    }
    fn text_content(&self, i: usize) -> String {
        if self.nodes[i].tag == "#text" { return self.nodes[i].text.clone(); }
        self.nodes[i].children.iter().map(|&c| self.text_content(c)).collect()
    }
    /// `getElementsByDataId` for `<g class="…">`: the first per `data-id`.
    fn by_data_id(&self, class: &str) -> HashMap<String, usize> {
        let mut m = HashMap::new();
        for i in self.descendants(0) {
            if self.tag(i) == "g" && self.has_class(i, class) && let Some(id) = self.attr(i, "data-id") { m.entry(id.to_string()).or_insert(i); }
        }
        m
    }
    /// `getOffset`: the `translate()`s of `i` and its ancestors.
    fn offset(&self, i: usize) -> P {
        static T: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"translate\(\s*([^\s,)]+)(?:[\s,]+([^\s,)]+))?\s*\)").unwrap());
        let mut o = p(0., 0.);
        let mut n = Some(i);
        while let Some(k) = n && k != 0 {
            if let Some(c) = self.attr(k, "transform").and_then(|t| T.captures(t)) {
                o.x += c.get(1).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.);
                o.y += c.get(2).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.);
            }
            n = self.nodes[k].parent;
        }
        o
    }
}

// ---------------------------------------------------------------------------
// pele/svg.js
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Arc { rx: f64, ry: f64, rotation: f64, large: bool, sweep: bool }
struct Seg { cmd: char, points: Vec<P>, arc: Option<Arc> }

/// `parsePath`: absolute points of each command.
fn parse_path(d: &str) -> Vec<Seg> {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[a-z]|-?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?").unwrap());
    let tokens: Vec<&str> = TOKEN.find_iter(d).map(|m| m.as_str()).collect();
    let is_cmd = |t: Option<&&str>| t.is_some_and(|t| t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic()));
    let (mut i, mut cmd, mut cur, mut start) = (0, ' ', p(0., 0.), p(0., 0.));
    let mut out = vec![];
    while i < tokens.len() {
        if is_cmd(tokens.get(i)) { cmd = tokens[i].chars().next().unwrap(); i += 1; } else if cmd == ' ' || cmd.eq_ignore_ascii_case(&'z') { break; }
        let rel = cmd.is_ascii_lowercase();
        let mut next = || { let v = tokens.get(i).and_then(|t| t.parse::<f64>().ok()).unwrap_or(f64::NAN); i += 1; v };
        let pt = |x: f64, y: f64, cur: P| if rel { p(cur.x + x, cur.y + y) } else { p(x, y) };
        let mut arc = None;
        let points = match cmd.to_ascii_uppercase() {
            'M' | 'L' | 'T' => { let (x, y) = (next(), next()); vec![pt(x, y, cur)] }
            'H' => { let x = next(); vec![p(if rel { cur.x + x } else { x }, cur.y)] }
            'V' => { let y = next(); vec![p(cur.x, if rel { cur.y + y } else { y })] }
            'C' => { let v: Vec<f64> = (0..6).map(|_| next()).collect(); vec![pt(v[0], v[1], cur), pt(v[2], v[3], cur), pt(v[4], v[5], cur)] }
            'S' | 'Q' => { let v: Vec<f64> = (0..4).map(|_| next()).collect(); vec![pt(v[0], v[1], cur), pt(v[2], v[3], cur)] }
            'A' => {
                let (rx, ry, rotation, large, sweep) = (next(), next(), next(), next() != 0., next() != 0.);
                arc = Some(Arc { rx, ry, rotation, large, sweep });
                let (x, y) = (next(), next());
                vec![pt(x, y, cur)]
            }
            'Z' => vec![start],
            _ => break,
        };
        if points.iter().any(|q| !q.x.is_finite() || !q.y.is_finite()) { break; }
        cur = *points.last().unwrap();
        let up = cmd.to_ascii_uppercase();
        out.push(Seg { cmd: up, points, arc });
        if up == 'M' { start = cur; cmd = if rel { 'l' } else { 'L' }; }
    }
    out
}

fn union_bounds(pts: &[P]) -> Option<Bounds> {
    if pts.is_empty() { return None; }
    let (x0, x1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| (a.min(q.x), b.max(q.x)));
    let (y0, y1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| (a.min(q.y), b.max(q.y)));
    Some(Bounds { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
}

const ARC_SAMPLES: usize = 24;

/// `sampleArc`: points along an SVG arc.
fn sample_arc(s: P, e: P, a: Arc) -> Vec<P> {
    let (mut rx, mut ry) = (a.rx, a.ry);
    if rx == 0. || ry == 0. { return vec![]; }
    let phi = a.rotation.to_radians();
    let (cos, sin) = (phi.cos(), phi.sin());
    let (dx, dy) = ((s.x - e.x) / 2., (s.y - e.y) / 2.);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let lambda = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    let scale = lambda.sqrt().max(1.);
    rx = rx.abs() * scale;
    ry = ry.abs() * scale;
    let coef = (if a.large != a.sweep { 1. } else { -1. }) * ((rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1) / (rx * rx * y1 * y1 + ry * ry * x1 * x1)).max(0.).sqrt();
    let (cx1, cy1) = (coef * rx * y1 / ry, -coef * ry * x1 / rx);
    let (cx, cy) = (cos * cx1 - sin * cy1 + (s.x + e.x) / 2., sin * cx1 + cos * cy1 + (s.y + e.y) / 2.);
    let theta = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let mut delta = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx) - theta;
    if a.sweep && delta < 0. { delta += std::f64::consts::TAU; } else if !a.sweep && delta > 0. { delta -= std::f64::consts::TAU; }
    (0..=ARC_SAMPLES).map(|k| {
        let t = theta + delta * k as f64 / ARC_SAMPLES as f64;
        p(cx + rx * cos * t.cos() - ry * sin * t.sin(), cy + rx * sin * t.cos() + ry * cos * t.sin())
    }).collect()
}

/// `getShapeExtents`: a shape's corner points, local.
fn shape_extents(d: &Dom, i: usize) -> Vec<P> {
    match d.tag(i).to_ascii_lowercase().as_str() {
        "rect" | "image" => { let (x, y) = (d.num(i, "x"), d.num(i, "y")); vec![p(x, y), p(x + d.num(i, "width"), y + d.num(i, "height"))] }
        "circle" | "ellipse" => {
            let (cx, cy) = (d.num(i, "cx"), d.num(i, "cy"));
            let r = d.has_attr(i, "r");
            let (rx, ry) = (d.num(i, if r { "r" } else { "rx" }), d.num(i, if r { "r" } else { "ry" }));
            vec![p(cx - rx, cy - ry), p(cx + rx, cy + ry)]
        }
        "polygon" | "polyline" => {
            let c: Vec<f64> = d.attr(i, "points").unwrap_or("").split(|ch: char| ch.is_whitespace() || ch == ',').filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(f64::NAN)).collect();
            c.as_chunks::<2>().0.iter().map(|w| p(w[0], w[1])).collect()
        }
        "path" => {
            let mut cur = p(0., 0.);
            parse_path(d.attr(i, "d").unwrap_or("")).into_iter().flat_map(|s| {
                let start = cur;
                cur = *s.points.last().unwrap();
                match s.arc { Some(a) => { let mut v = sample_arc(start, cur, a); v.extend(s.points); v } None => s.points }
            }).collect()
        }
        _ => vec![],
    }
}

const SHAPE_TAGS: [&str; 7] = ["rect", "circle", "ellipse", "polygon", "polyline", "path", "image"];

/// `getShapeBounds`: of the shape, or the shapes in the group, in the SVG's coordinates.
fn shape_bounds(d: &Dom, g: usize) -> Option<Bounds> {
    let shapes = if SHAPE_TAGS.contains(&d.tag(g)) { vec![g] } else { d.descendants(g).into_iter().filter(|&c| SHAPE_TAGS.contains(&d.tag(c))).collect() };
    let pts: Vec<P> = shapes.iter().flat_map(|&s| { let o = d.offset(s); shape_extents(d, s).into_iter().map(move |q| p(q.x + o.x, q.y + o.y)) }).collect();
    union_bounds(&pts)
}

/// `getPathRoute`: the points an edge passes through (a cubic's midpoint,
/// a quadratic's corner).
fn path_route(d: &Dom, path: usize) -> Vec<P> {
    let o = d.offset(path);
    let mut cur = p(0., 0.);
    parse_path(d.attr(path, "d").unwrap_or("")).into_iter().flat_map(|s| {
        let start = cur;
        cur = *s.points.last().unwrap();
        match s.cmd {
            'Q' => s.points,
            'C' => { let (c1, c2, e) = (s.points[0], s.points[1], s.points[2]); vec![p((start.x + 3. * c1.x + 3. * c2.x + e.x) / 8., (start.y + 3. * c1.y + 3. * c2.y + e.y) / 8.), e] }
            _ => vec![cur],
        }
    }).map(|q| p(q.x + o.x, q.y + o.y)).collect()
}

/// `simplifyRoute`: no consecutive duplicates nor collinear middles.
fn simplify_route(pts: &[P]) -> Vec<P> {
    let eps = 0.5;
    let dd: Vec<P> = pts.iter().enumerate().filter(|(i, q)| *i == 0 || (q.x - pts[i - 1].x).hypot(q.y - pts[i - 1].y) > eps).map(|(_, q)| *q).collect();
    dd.iter().enumerate().filter(|(i, q)| {
        if *i == 0 || *i == dd.len() - 1 { return true; }
        let (a, b) = (dd[i - 1], dd[i + 1]);
        let cross = (q.x - a.x) * (b.y - a.y) - (q.y - a.y) * (b.x - a.x);
        let len = (b.x - a.x).hypot(b.y - a.y);
        len == 0. || cross.abs() / len > eps
    }).map(|(_, q)| *q).collect()
}

/// `isOrthogonalRoute`.
pub fn is_orthogonal_route(r: &[P]) -> bool { r.windows(2).all(|w| (w[1].x - w[0].x).abs() < 0.5 || (w[1].y - w[0].y).abs() < 0.5) }
fn is_stepped_curve(c: &str) -> bool { c.starts_with("step") }
fn is_stepped_path(d: &Dom, path: usize) -> bool { d.attr(path, "d").unwrap_or("").contains(['q', 'Q']) }

/// `evenOutRoute`: long segments split near corners with short ones.
fn even_out_route(route: &[P]) -> Vec<P> {
    let max_ratio = 3.;
    let mut pts = route.to_vec();
    for _ in 0..route.len() * 8 {
        let lens: Vec<f64> = pts.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).collect();
        let Some(i) = (1..lens.len()).find(|&i| lens[i].min(lens[i - 1]) > 1. && lens[i].max(lens[i - 1]) > max_ratio * lens[i].min(lens[i - 1])) else { break };
        let after = lens[i] > lens[i - 1];
        let corner = pts[i];
        let far = pts[if after { i + 1 } else { i - 1 }];
        let (long, short) = if after { (lens[i], lens[i - 1]) } else { (lens[i - 1], lens[i]) };
        let t = 2. * short / long;
        pts.insert(if after { i + 1 } else { i }, p(corner.x + (far.x - corner.x) * t, corner.y + (far.y - corner.y) * t));
    }
    pts
}

/// `getRoutePosition`: how far along the route (0–1) the point nearest `q` is.
fn route_position(r: &[P], q: P) -> f64 {
    let (mut len, mut best_d, mut best_l) = (0., f64::INFINITY, 0.);
    for w in r.windows(2) {
        let (s, dx, dy) = (w[0], w[1].x - w[0].x, w[1].y - w[0].y);
        let seg = dx.hypot(dy);
        let t = if seg != 0. { (((q.x - s.x) * dx + (q.y - s.y) * dy) / (seg * seg)).clamp(0., 1.) } else { 0. };
        let dist = (s.x + t * dx - q.x).hypot(s.y + t * dy - q.y);
        if dist < best_d { best_d = dist; best_l = len + t * seg; }
        len += seg;
    }
    if len != 0. { best_l / len } else { 0.5 }
}

struct Marker { points: Vec<P>, radius: f64 }

fn marker_shape(d: &Dom, i: usize) -> Marker {
    let o = d.offset(i);
    let circle = d.tag(i).eq_ignore_ascii_case("circle");
    let pts = if circle { vec![p(d.num(i, "cx"), d.num(i, "cy"))] } else { shape_extents(d, i) };
    Marker { points: pts.into_iter().map(|q| p(q.x + o.x, q.y + o.y)).collect(), radius: if circle { d.num(i, "r") } else { 0. } }
}

fn extend_endpoint(end: P, prev: P, markers: &[&Marker]) -> P {
    let len = (end.x - prev.x).hypot(end.y - prev.y);
    if len == 0. || markers.is_empty() { return end; }
    let (dx, dy) = ((end.x - prev.x) / len, (end.y - prev.y) / len);
    let reach = markers.iter().flat_map(|m| m.points.iter().map(move |q| (q.x - end.x) * dx + (q.y - end.y) * dy + m.radius)).fold(0., f64::max);
    p(end.x + dx * reach, end.y + dy * reach)
}

/// `getRouteMarkers`: (start, end) markers, by which end is nearer.
fn route_markers(route: &[P], markers: &[Marker]) -> (Vec<usize>, Vec<usize>) {
    let (mut s, mut e) = (vec![], vec![]);
    let (Some(first), Some(last)) = (route.first(), route.last()) else { return (s, e) };
    for (k, m) in markers.iter().enumerate() {
        let Some(c) = union_bounds(&m.points) else { continue };
        let (cx, cy) = (c.x + c.width / 2., c.y + c.height / 2.);
        if (cx - first.x).hypot(cy - first.y) < (cx - last.x).hypot(cy - last.y) { s.push(k) } else { e.push(k) }
    }
    (s, e)
}

fn is_step_back(prev: P, from: P, to: P) -> bool {
    let (ax, ay, bx, by) = (from.x - prev.x, from.y - prev.y, to.x - from.x, to.y - from.y);
    (ax * by - ay * bx).abs() < 0.01 * ax.hypot(ay) && ax * bx + ay * by < 0.
}

fn drop_end_step_backs(route: &[P]) -> Vec<P> {
    let mut r = route.to_vec();
    while r.len() > 2 && is_step_back(r[r.len() - 3], r[r.len() - 2], r[r.len() - 1]) { let last = r.pop().unwrap(); r.pop(); r.push(last); }
    while r.len() > 2 && is_step_back(r[2], r[1], r[0]) { r.remove(1); }
    r
}

/// `extendRouteToMarkers`: the route's ends out to the far ends of its arrowheads.
fn extend_route_to_markers(path: &[P], markers: &[Marker]) -> Vec<P> {
    if path.len() < 2 || markers.is_empty() { return path.to_vec(); }
    let r = drop_end_step_backs(path);
    let (s, e) = route_markers(&r, markers);
    let mut out = r.clone();
    let n = r.len();
    out[0] = extend_endpoint(r[0], r[1], &s.iter().map(|&k| &markers[k]).collect::<Vec<_>>());
    out[n - 1] = extend_endpoint(r[n - 1], r[n - 2], &e.iter().map(|&k| &markers[k]).collect::<Vec<_>>());
    out
}

/// `getTextLines`: a line per positioned `<tspan>`.
fn text_lines(d: &Dom, t: Option<usize>) -> Vec<String> {
    let Some(t) = t else { return vec![] };
    let spans: Vec<usize> = d.descendants(t).into_iter().filter(|&c| d.tag(c) == "tspan").collect();
    if spans.is_empty() { return vec![d.text_content(t)]; }
    let mut lines: Vec<String> = vec![];
    for s in spans {
        if d.has_attr(s, "y") || lines.is_empty() { lines.push(String::new()); }
        lines.last_mut().unwrap().push_str(&d.text_content(s));
    }
    lines
}

// ---------------------------------------------------------------------------
// cssUtils.js, text.js, utils.js
// ---------------------------------------------------------------------------

/// `parseCSSDeclarations`: `property: value` pairs (quotes and parentheses kept whole).
fn css_declarations(input: &str) -> Vec<(String, String)> {
    let c: Vec<char> = input.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    let looks_like_start = |i: usize| -> bool {
        // `looksLikeDeclarationStart`: whitespace, then `name:`
        let mut j = i;
        while j < c.len() && c[j].is_whitespace() { j += 1; }
        let s = j;
        while j < c.len() && (c[j].is_alphanumeric() || c[j] == '-' || c[j] == '_') { j += 1; }
        j > s && j < c.len() && c[j] == ':'
    };
    while i < c.len() {
        while i < c.len() && (c[i].is_whitespace() || c[i] == ';' || c[i] == ',') { i += 1; }
        if i >= c.len() { break; }
        let ps = i;
        while i < c.len() && c[i] != ':' { if c[i] == ';' || c[i] == ',' { break; } i += 1; }
        if i >= c.len() || c[i] != ':' { break; }
        let prop: String = c[ps..i].iter().collect::<String>().trim().to_lowercase();
        i += 1;
        let vs = i;
        let (mut depth, mut quote) = (0usize, None::<char>);
        while i < c.len() {
            let ch = c[i];
            if let Some(q) = quote { if ch == q && c[i - 1] != '\\' { quote = None; } i += 1; continue; }
            if ch == '"' || ch == '\'' { quote = Some(ch); i += 1; continue; }
            if ch == '(' { depth += 1; i += 1; continue; }
            if ch == ')' { depth = depth.saturating_sub(1); i += 1; continue; }
            if depth == 0 && (ch == ';' || ch == ',' || (ch.is_whitespace() && looks_like_start(i))) { break; }
            i += 1;
        }
        let value = clean_css_value(&c[vs..i].iter().collect::<String>());
        if !prop.is_empty() && !value.is_empty() { out.push((prop, value)); }
        if i < c.len() && (c[i] == ';' || c[i] == ',') { i += 1; }
    }
    out
}

/// `cleanCSSValue`: trimmed, without `!important`.
fn clean_css_value(v: &str) -> String {
    let v = v.trim();
    let v = v.strip_suffix("!important").map(str::trim_end).unwrap_or(v);
    v.trim().to_string()
}

/// Pele's own colors are CSS variables, which elements can't use.
fn is_usable_color(v: &str) -> bool { !v.to_ascii_lowercase().contains("var(") && parse_color(v).is_some() }

/// `decodeMermaidText`: `<br>` and `\n` as line breaks, inline HTML tags
/// dropped, entity codes decoded.
fn decode_mermaid_text(text: &str) -> String {
    static INLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?(?:a|abbr|b|big|cite|code|del|em|font|i|ins|kbd|mark|q|s|samp|small|span|strike|strong|sub|sup|tt|u|var)(?:\s[^<>]*)?/?>").unwrap());
    entity_codes_to_text(&INLINE.replace_all(&normalize_text(text), ""))
}

static BR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());

/// `normalizeText` (`replaceEscapedNewlines`): an odd run of `\` before `n` breaks the line.
fn normalize_text(text: &str) -> String {
    static RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\+n").unwrap());
    let t = BR.replace_all(text, "\n");
    RUN.replace_all(&t, |c: &regex::Captures| {
        let n = c[0].len() - 1;
        format!("{}{}", "\\".repeat(n / 2), if n % 2 == 1 { "\n" } else { "n" })
    }).into_owned()
}

/// `entityCodesToText`: Pele's encoded entities back, `#9829;` as `♥`.
fn entity_codes_to_text(input: &str) -> String {
    static DEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#(\d+);").unwrap());
    static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#([a-z]+);").unwrap());
    let s = input.replace("ﬂ°°", "#").replace("ﬂ°", "&").replace("¶ß", ";");
    let s = DEC.replace_all(&s, "&#$1;");
    let s = NAMED.replace_all(&s, "&$1;");
    if !s.contains('&') { return s.into_owned(); }
    html_decode(&s)
}

/// A `<textarea>`'s value for `innerHTML = s`: entities decoded, nothing else.
fn html_decode(s: &str) -> String {
    use html5ever::tendril::TendrilSink;
    let html = format!("<textarea>{}</textarea>", s.replace("</", "&lt;/"));
    let Ok(dom) = html5ever::parse_document(RcDom::default(), Default::default()).from_utf8().read_from(&mut html.as_bytes()) else { return s.into() };
    fn find(n: &Handle) -> Option<Handle> {
        if let NodeData::Element { name, .. } = &n.data && &*name.local == "textarea" { return Some(n.clone()); }
        n.children.borrow().iter().find_map(find)
    }
    let Some(t) = find(&dom.document) else { return s.into() };
    let out: String = t.children.borrow().iter().filter_map(|c| if let NodeData::Text { contents } = &c.data { Some(contents.borrow().to_string()) } else { None }).collect();
    // (the parser drops a leading line break in a textarea)
    if s.starts_with('\n') { format!("\n{out}") } else { out }
}

/// `withPeleLineBreaks`: the text broken where Pele wrapped it.
fn with_pele_line_breaks(d: &Dom, text: &str, label: Option<usize>) -> String {
    let lines = text_lines(d, label);
    let norm = |v: &str| v.split_whitespace().collect::<Vec<_>>().join(" ");
    if lines.len() > text.split('\n').count() && norm(&lines.join(" ")) == norm(text) { lines.join("\n") } else { text.into() }
}

/// `@excalidraw/markdown-to-text` `removeMarkdown` (defaults: list leaders
/// stripped, GFM, image alt text), line breaks kept.
fn remove_markdown(text: &str) -> String {
    let mut ph = "\u{E000}".to_string();
    while text.contains(&ph) { ph.push('\u{E000}'); }
    let mut o = text.replace('\n', &ph);
    let re = |p: &str| Regex::new(p).unwrap();
    o = re(r"(?m)^(-\s*?|\*\s*?|_\s*?){3,}\s*$").replace_all(&o, "").into_owned();
    o = re(r"(?m)^([\s\t]*)([\*\-\+]|\d+\.)\s+").replace_all(&o, "$1").into_owned();
    o = re(r"\n={2,}").replace_all(&o, "\n").into_owned();
    o = re(r"~{3}.*\n").replace_all(&o, "").into_owned();
    o = o.replace("~~", "");
    o = re(r"`{3}.*\n").replace_all(&o, "").into_owned();
    o = re(r"<[^>]*>").replace_all(&o, "").into_owned();
    o = re(r"^[=\-]{2,}\s*$").replace_all(&o, "").into_owned();
    o = re(r"\[\^.+?\](: .*?$)?").replace_all(&o, "").into_owned();
    o = re(r"\s{0,2}\[.*?\]: .*?$").replace_all(&o, "").into_owned();
    o = re(r"!\[(.*?)\][\[\(].*?[\]\)]").replace_all(&o, "$1").into_owned();
    o = re(r"\[(.*?)\][\[\(].*?[\]\)]").replace_all(&o, "$1").into_owned();
    o = re(r"^\s{0,3}>\s?").replace_all(&o, "").into_owned();
    o = re(r"(^|\n)\s{0,3}>\s?").replace_all(&o, "\n\n").into_owned();
    o = re(r#"^\s{1,2}\[(.*?)\]: (\S+)( ".*?")?\s*$"#).replace_all(&o, "").into_owned();
    o = re(r"(?m)^(\n)?\s{0,}#{1,6}\s+| {0,}(\n)?\s{0,}#{0,} {0,}(\n)?\s{0,}$").replace_all(&o, "$1$2$3").into_owned();
    o = strip_emphasis(&strip_emphasis(&o));
    o = strip_fences(&o);
    o = re(r"`(.+?)`").replace_all(&o, "$1").into_owned();
    o = re(r"\n{2,}").replace_all(&o, "\n\n").into_owned();
    o.replace(&ph, "\n")
}

/// `.replace(/([\*_]{1,3})(\S.*?\S{0,1})\1/g, "$2")` (no backreferences in `regex`).
fn strip_emphasis(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let delim = |ch: char| ch == '*' || ch == '_';
    let (mut out, mut i) = (String::new(), 0);
    'outer: while i < c.len() {
        for n in (1..=3).rev() {
            if i + n > c.len() || !c[i..i + n].iter().all(|&ch| delim(ch)) { continue; }
            let d = &c[i..i + n];
            let start = i + n;
            if start >= c.len() || c[start].is_whitespace() || c[start] == '\n' { continue; }
            let mut j = start + 1;
            while j + n <= c.len() {
                if c[j - 1] == '\n' { break; }
                if &c[j..j + n] == d { out.extend(&c[start..j]); i = j + n; continue 'outer; }
                j += 1;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// `.replace(/(`{3,})(.*?)\1/gm, "$2")`.
fn strip_fences(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    'outer: while i < c.len() {
        let mut run = 0;
        while i + run < c.len() && c[i + run] == '`' { run += 1; }
        for n in (3..=run).rev() {
            let mut j = i + n;
            while j + n <= c.len() {
                if c[j..j + n].iter().all(|&ch| ch == '`') { out.extend(&c[i + n..j]); i = j + n; continue 'outer; }
                if c[j] == '\n' { break; }
                j += 1;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// `getText`: markdown labels as plain text, Font Awesome icons dropped.
fn get_text(text: &str, label_type: &str) -> String {
    static FA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s?(fa|fab):[a-zA-Z0-9-]+").unwrap());
    let t = if label_type == "markdown" { remove_markdown(text) } else { text.to_string() };
    FA.replace_all(&t, "").into_owned()
}

// ---------------------------------------------------------------------------
// pele/flowchart.js
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct ContainerStyle { fill: Option<String>, stroke: Option<String>, stroke_width: Option<String>, stroke_dasharray: Option<String> }

#[derive(Clone, Debug)]
struct Vertex { id: String, kind: String, text: String, x: f64, y: f64, width: f64, height: f64, link: Option<String>, style: ContainerStyle, color: Option<String> }

#[derive(Clone, Debug)]
struct Edge { start: String, end: String, kind: Option<String>, text: String, stroke: Option<String>, start_x: f64, start_y: f64, points: Vec<P>, orthogonal: bool, label_position: Option<f64> }

#[derive(Clone, Debug)]
struct SubGraph { id: String, node_ids: Vec<String>, text: String, x: f64, y: f64, width: f64, height: f64, style: ContainerStyle, color: Option<String> }

struct Graph { vertices: Vec<Vertex>, edges: Vec<Edge>, subgraphs: Vec<SubGraph> }
impl Graph {
    fn vertex(&self, id: &str) -> Option<&Vertex> { self.vertices.iter().find(|v| v.id == id) }
}

/// `getContainerStyle`: the colors and stroke Pele resolved into a shape's style.
fn container_style(d: &Dom, shape: Option<usize>) -> ContainerStyle {
    let mut s = ContainerStyle::default();
    for (k, v) in css_declarations(shape.and_then(|i| d.attr(i, "style")).unwrap_or("")) {
        match k.as_str() {
            "fill" if is_usable_color(&v) => s.fill = Some(v),
            "stroke" if is_usable_color(&v) => s.stroke = Some(v),
            "stroke-width" => s.stroke_width = Some(v),
            "stroke-dasharray" => s.stroke_dasharray = Some(v),
            _ => {}
        }
    }
    s
}

/// `getLabelStyle`: a label's color.
fn label_color(d: &Dom, label: Option<usize>) -> Option<String> {
    let mut c = None;
    for (k, v) in css_declarations(label.and_then(|i| d.attr(i, "style")).unwrap_or("")) {
        if (k == "fill" || k == "color") && is_usable_color(&v) { c = Some(v); }
    }
    c
}

fn first_desc(d: &Dom, g: usize, f: impl Fn(usize) -> bool) -> Option<usize> { d.descendants(g).into_iter().find(|&c| f(c)) }
fn first_shape(d: &Dom, g: usize) -> Option<usize> { first_desc(d, g, |c| ["rect", "circle", "ellipse", "polygon", "path"].contains(&d.tag(c))) }

/// Measures a line of Excalifont at the converter's size (None: can't).
type MeasureFn<'a> = &'a dyn Fn(&str) -> Option<f64>;

fn diamond_distance(v: &Vertex, q: P) -> f64 { (q.x - (v.x + v.width / 2.)).abs() / (v.width / 2.) + (q.y - (v.y + v.height / 2.)).abs() / (v.height / 2.) }
fn ellipse_distance(v: &Vertex, q: P) -> f64 { ((q.x - (v.x + v.width / 2.)) / (v.width / 2.)).hypot((q.y - (v.y + v.height / 2.)) / (v.height / 2.)) }
const DOUBLE_CIRCLE_MARGIN: f64 = 5.;

/// `INSCRIBED_LABEL_SHAPES`: (ratio, inset, distance, reach) of shapes whose
/// label sits in the rectangle inscribed in them.
struct Inscribed { ratio: f64, inset: f64, distance: fn(&Vertex, P) -> f64, reach: fn(f64) -> f64 }
fn inscribed(kind: &str) -> Option<Inscribed> {
    match kind {
        "diamond" => Some(Inscribed { ratio: 2., inset: 0., distance: diamond_distance, reach: |o| 1. - o }),
        "circle" => Some(Inscribed { ratio: std::f64::consts::SQRT_2, inset: 0., distance: ellipse_distance, reach: |o| (1. - o * o).sqrt() }),
        "doublecircle" => Some(Inscribed { ratio: std::f64::consts::SQRT_2, inset: DOUBLE_CIRCLE_MARGIN * 2., distance: ellipse_distance, reach: |o| (1. - o * o).sqrt() }),
        _ => None,
    }
}

const MAX_DIAMOND_SCALE: f64 = 4.;
const MAX_UNORPHANED_DIAMOND_SCALE: f64 = 1.35;
const DIAMOND_SCALE_STEP: f64 = 0.02;
const ORPHAN_WIDTH_RATIO: f64 = 1. / 3.;

/// `wrapLines`: the widths of the lines each line of the text wraps into, None if a word is wider.
fn wrap_lines(text: &str, max: f64, m: MeasureFn) -> Option<Vec<Vec<f64>>> {
    let mut paras = vec![];
    for line in text.split('\n') {
        let (mut widths, mut cur, mut cur_w) = (vec![], String::new(), 0.);
        for word in line.split(' ').filter(|w| !w.is_empty()) {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            let w = m(&cand)?;
            if w <= max { cur = cand; cur_w = w; continue; }
            let ww = m(word).unwrap_or(f64::INFINITY);
            if ww > max { return None; }
            if !cur.is_empty() { widths.push(cur_w); }
            cur = word.into();
            cur_w = ww;
        }
        widths.push(cur_w);
        paras.push(widths);
    }
    Some(paras)
}

/// `fitDiamondToLabel`: Pele's size, enlarged around the center only if the
/// label, wrapped anew in the inscribed rectangle, doesn't fit (or leaves a
/// word alone on its last line).
fn fit_diamond(v: Vertex, font_size: f64, m: MeasureFn) -> Vertex {
    if v.text.is_empty() || m(&v.text).is_none() { return v; }
    let pad = EXCALIDRAW_BOUND_TEXT_PADDING * 2.;
    let lh = font_size * EXCALIDRAW_LINE_HEIGHT;
    let fits = |scale: f64, no_orphans: bool| -> bool {
        let max_w = (v.width * scale / 2.).round() - pad - 1.;
        let max_h = (v.height * scale / 2.).round() - pad;
        let Some(paras) = wrap_lines(&v.text, max_w, m) else { return false };
        paras.iter().map(Vec::len).sum::<usize>() as f64 * lh <= max_h
            && (!no_orphans || paras.iter().all(|w| w.len() < 2 || *w.last().unwrap() >= max_w * ORPHAN_WIDTH_RATIO))
    };
    let scale_for = |max: f64, no_orphans: bool| -> Option<f64> {
        let mut s = 1.;
        while s <= max { if fits(s, no_orphans) { return Some(s); } s += DIAMOND_SCALE_STEP; }
        None
    };
    let s = scale_for(MAX_UNORPHANED_DIAMOND_SCALE, true).or_else(|| scale_for(MAX_DIAMOND_SCALE, false)).unwrap_or(MAX_DIAMOND_SCALE);
    let (w, h) = (v.width * s, v.height * s);
    Vertex { x: v.x - (w - v.width) / 2., y: v.y - (h - v.height) / 2., width: w, height: h, ..v }
}

/// `fitShapeToLabel`: circles grown around their center to hold Pele's lines.
fn fit_shape_to_label(v: Vertex, lines: &[String], font_size: f64, m: MeasureFn) -> Vertex {
    if v.kind == "diamond" { return fit_diamond(v, font_size, m); }
    let Some(shape) = inscribed(&v.kind) else { return v };
    if lines.is_empty() { return v; }
    let Some(widths) = lines.iter().map(|l| m(l)).collect::<Option<Vec<f64>>>() else { return v };
    let pad = EXCALIDRAW_BOUND_TEXT_PADDING * 2.;
    let tw = widths.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let th = lines.len() as f64 * font_size * EXCALIDRAW_LINE_HEIGHT;
    let size = v.width.max(v.height).max(shape.ratio * (tw + pad + 1.) + shape.inset).max(shape.ratio * (th + pad + 1.) + shape.inset);
    Vertex { x: v.x - (size - v.width) / 2., y: v.y - (size - v.height) / 2., width: size, height: size, ..v }
}

/// `attachRouteStartToShape`: the route starts where the line from the
/// shape's center to the rest of it crosses the outline.
fn attach_route_start(route: Vec<P>, v: &Vertex) -> Vec<P> {
    let Some(shape) = inscribed(&v.kind) else { return route };
    let Some(ni) = route.iter().enumerate().position(|(i, q)| i > 0 && (shape.distance)(v, *q) > 1.01) else { return route };
    let next = route[ni];
    let (cx, cy) = (v.x + v.width / 2., v.y + v.height / 2.);
    let s = 1. / (shape.distance)(v, next);
    let mut out = vec![p(cx + (next.x - cx) * s, cy + (next.y - cy) * s)];
    out.extend_from_slice(&route[ni..]);
    out
}

/// `attachOrthogonalRouteStartToShape`: the first leg run on, or cut short,
/// along its axis to the outline; None if it misses or would turn back.
fn attach_orthogonal_start(route: Vec<P>, v: &Vertex) -> Option<Vec<P>> {
    let Some(shape) = inscribed(&v.kind) else { return Some(route) };
    let (start, next) = (route[0], route[1]);
    let vertical = (start.x - next.x).abs() < 0.5;
    let (c, half) = (p(v.x + v.width / 2., v.y + v.height / 2.), p(v.width / 2., v.height / 2.));
    let pick = |q: P| if vertical { (q.x, q.y) } else { (q.y, q.x) };
    let ((s_ac, _), (c_ac, c_al), (h_ac, h_al), (_, n_al)) = (pick(start), pick(c), pick(half), pick(next));
    let offset = (s_ac - c_ac).abs() / h_ac;
    let side = if n_al == c_al { 0. } else { (n_al - c_al).signum() };
    if offset.is_nan() || offset >= 1. || side == 0. { return None; }
    let on = c_al + side * h_al * (shape.reach)(offset);
    if (n_al - on) * side < 1. { return None; }
    let mut out = vec![if vertical { p(start.x, on) } else { p(on, start.y) }];
    out.extend_from_slice(&route[1..]);
    Some(out)
}

/// An edge's line (arrowheads are drawn as separate shapes).
fn edge_line(d: &Dom, g: usize) -> Option<usize> { first_desc(d, g, |c| d.tag(c) == "path" && !d.class_has(c, "pele-marker")) }

#[cfg(feature = "mermaid")]
struct ModelEdge<'a> { e: &'a pele_rs::FlowchartEdge }

#[cfg(feature = "mermaid")]
/// `parseEdge`.
fn parse_edge(d: &Dom, me: &ModelEdge, g: usize, label: Option<usize>, vertices: &[Vertex], stepped: bool) -> Option<Edge> {
    let e = me.e;
    let line = edge_line(d, g)?;
    let sv = vertices.iter().find(|v| v.id == e.start);
    let ev = vertices.iter().find(|v| v.id == e.end);
    let markers: Vec<Marker> = d.descendants(g).into_iter().filter(|&c| d.has_class(c, "pele-marker")).map(|c| marker_shape(d, c)).collect();
    let path = extend_route_to_markers(&path_route(d, line), &markers);
    let mut ortho = Some(simplify_route(&path)).filter(|r| stepped && is_orthogonal_route(r));
    if let (Some(r), Some(v)) = (ortho.take(), sv) { ortho = attach_orthogonal_start(r, v); } else if ortho.is_some() && sv.is_none() { /* kept */ }
    if let (Some(r), Some(v)) = (ortho.clone(), ev) { ortho = attach_orthogonal_start(r.into_iter().rev().collect(), v).map(|r| r.into_iter().rev().collect()); }
    let orthogonal = ortho.is_some();
    let route = match ortho {
        Some(r) => r,
        None => {
            let mut r = path;
            if let Some(v) = sv { r = attach_route_start(r, v); }
            if let Some(v) = ev { r = attach_route_start(r.into_iter().rev().collect(), v).into_iter().rev().collect(); }
            r
        }
    };
    let route = simplify_route(&route);
    if route.len() < 2 { return None; }
    let label_bounds = label.and_then(|l| shape_bounds(d, l));
    let text_el = label.and_then(|l| first_desc(d, l, |c| d.tag(c) == "text"));
    Some(Edge {
        start: e.start.clone(), end: e.end.clone(), kind: e.kind.clone(),
        text: get_text(&with_pele_line_breaks(d, &decode_mermaid_text(&e.text), text_el), e.label_type),
        stroke: e.stroke.clone(), start_x: route[0].x, start_y: route[0].y,
        points: if orthogonal { route.clone() } else { even_out_route(&route) }, orthogonal,
        label_position: (!e.text.is_empty()).then_some(label_bounds).flatten().map(|b| route_position(&route, p(b.x + b.width / 2., b.y + b.height / 2.))),
    })
}

#[cfg(feature = "mermaid")]
/// `parsePeleFlowchart`: the flowchart from Pele's model and SVG.
fn parse_pele_flowchart(model: &pele_rs::FlowchartModel, d: &Dom, font_size: f64, m: MeasureFn, stepped: &dyn Fn() -> bool) -> Graph {
    let nodes = d.by_data_id("pele-node");
    let edge_groups = d.by_data_id("pele-edge");
    let edge_labels = d.by_data_id("pele-edge-label");
    let clusters = d.by_data_id("pele-cluster");
    let titles = d.by_data_id("pele-cluster-title");
    let mut vertices = vec![];
    for n in &model.nodes {
        let Some(&g) = nodes.get(&n.id) else { continue };
        let Some(b) = shape_bounds(d, g) else { continue };
        let kind = n.kind.clone().unwrap_or_default();
        let label = first_desc(d, g, |c| d.has_class(c, "pele-label"));
        let raw = decode_mermaid_text(n.text.as_deref().unwrap_or(&n.id));
        let text = if kind == "diamond" { raw } else { with_pele_line_breaks(d, &raw, label) };
        let v = Vertex { id: n.id.clone(), kind, text: get_text(&text, n.label_type), x: b.x, y: b.y, width: b.width, height: b.height,
            link: first_desc(d, g, |c| d.tag(c) == "a" && d.has_attr(c, "href")).and_then(|a| d.attr(a, "href")).filter(|h| !h.is_empty()).map(str::to_owned),
            style: container_style(d, first_shape(d, g)), color: label_color(d, label) };
        vertices.push(fit_shape_to_label(v, &text_lines(d, label), font_size, m));
    }
    let mut parent: HashMap<&str, &str> = HashMap::new();
    for g in &model.subgraphs { for n in &g.nodes { parent.insert(n, &g.id); } }
    let inside = |id: &str, sub: &str| -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut cur = parent.get(id).copied();
        while let Some(pid) = cur && seen.insert(pid) { if pid == sub { return true; } cur = parent.get(pid).copied(); }
        false
    };
    let own_curve = |e: &pele_rs::FlowchartEdge| e.interpolate.clone().filter(|s| !s.is_empty()).or_else(|| model.default_interpolate.clone().filter(|s| !s.is_empty()));
    // `isDrawnStepped` over the edges following the diagram's curve
    let follow: Vec<(usize, Vec<P>, bool)> = model.edges.iter().filter(|e| own_curve(e).is_none()).filter_map(|e| {
        let line = edge_groups.get(&e.id).and_then(|&g| edge_line(d, g))?;
        Some((line, simplify_route(&path_route(d, line)), e.start == e.end))
    }).collect();
    let diagram_stepped = if follow.iter().any(|(l, _, _)| is_stepped_path(d, *l)) { true }
        else if follow.iter().any(|(_, r, lp)| !lp && !is_orthogonal_route(r)) { false }
        else { !follow.is_empty() && stepped() };
    let edges = model.edges.iter().filter(|e| !(inside(&e.start, &e.end) || inside(&e.end, &e.start))).filter_map(|e| {
        let &g = edge_groups.get(&e.id)?;
        let st = match own_curve(e) { Some(c) => is_stepped_curve(&c), None => diagram_stepped };
        parse_edge(d, &ModelEdge { e }, g, edge_labels.get(&e.id).copied(), &vertices, st)
    }).collect();
    let subgraphs = model.subgraphs.iter().filter_map(|s| {
        let &g = clusters.get(&s.id)?;
        let b = shape_bounds(d, g)?;
        let label = first_desc(d, g, |c| d.has_class(c, "pele-cluster-label")).or_else(|| titles.get(&s.id).and_then(|&t| first_desc(d, t, |c| d.has_class(c, "pele-cluster-label"))));
        Some(SubGraph { id: s.id.clone(), node_ids: s.nodes.clone(), text: get_text(&decode_mermaid_text(&s.title), s.label_type), x: b.x, y: b.y, width: b.width, height: b.height,
            style: container_style(d, first_shape(d, g)), color: label_color(d, label) })
    }).collect();
    Graph { vertices, edges, subgraphs }
}

// ---------------------------------------------------------------------------
// converter/helpers.js, converter/types/flowchart.js
// ---------------------------------------------------------------------------

/// `computeExcalidrawVertexStyle`.
fn vertex_style(s: &ContainerStyle) -> Map<String, Value> {
    let mut o = Map::new();
    if let Some(f) = &s.fill { o.insert("backgroundColor".into(), json!(f)); o.insert("fillStyle".into(), json!("solid")); }
    if let Some(c) = &s.stroke { o.insert("strokeColor".into(), json!(c)); }
    if let Some(w) = &s.stroke_width {
        let n = w.split("px").next().unwrap_or("").trim().parse::<f64>().unwrap_or(f64::NAN);
        // (`Number("")` is 0; NaN can't be JSON: left out)
        if n.is_finite() { o.insert("strokeWidth".into(), json!(n)); } else if w.split("px").next().unwrap_or("").trim().is_empty() { o.insert("strokeWidth".into(), json!(0.)); }
    }
    if s.stroke_dasharray.is_some() { o.insert("strokeStyle".into(), json!("dashed")); }
    o
}

/// `computeExcalidrawVertexLabelStyle`.
fn label_style(color: &Option<String>) -> Map<String, Value> {
    let mut o = Map::new();
    if let Some(c) = color { o.insert("strokeColor".into(), json!(c)); }
    o
}

/// `MERMAID_EDGE_TYPE_MAPPER`.
fn arrow_type(kind: &str) -> Map<String, Value> {
    let v = match kind {
        "arrow_circle" => json!({"endArrowhead": "circle"}),
        "arrow_cross" => json!({"endArrowhead": "bar"}),
        "arrow_open" => json!({"endArrowhead": null, "startArrowhead": null}),
        "double_arrow_circle" => json!({"endArrowhead": "circle", "startArrowhead": "circle"}),
        "double_arrow_cross" => json!({"endArrowhead": "bar", "startArrowhead": "bar"}),
        "double_arrow_point" => json!({"endArrowhead": "arrow", "startArrowhead": "arrow"}),
        _ => json!({}),
    };
    v.as_object().cloned().unwrap_or_default()
}

const TITLE_BAND_PADDING: f64 = 8.;

/// `createTitleBandElement`: a box's title on an opaque band on its top.
fn title_band(id: String, bx: f64, by: f64, bw: f64, text: &str, font_size: f64, style: &Map<String, Value>, label: &Map<String, Value>, m: MeasureFn) -> Value {
    let sw = style.get("strokeWidth").and_then(Value::as_f64).unwrap_or(2.);
    let lines: Vec<&str> = text.split('\n').collect();
    let measure = |l: &str| m(l).unwrap_or(l.encode_utf16().count() as f64 * font_size * 0.6);
    let width = (bw - sw * 2.).min(lines.iter().map(|l| measure(l)).fold(f64::NEG_INFINITY, f64::max) + (EXCALIDRAW_BOUND_TEXT_PADDING + TITLE_BAND_PADDING) * 2. + 2.);
    let cx = bx + bw / 2.;
    let mut lab = Map::new();
    lab.insert("text".into(), json!(text));
    lab.insert("fontSize".into(), json!(font_size));
    lab.insert("strokeColor".into(), style.get("strokeColor").cloned().unwrap_or(json!(DEFAULT_TEXT_COLOR)));
    lab.extend(label.clone());
    json!({
        "id": id, "type": "rectangle",
        "x": (bx + sw).max((cx - width / 2.).min(bx + bw - sw - width)), "y": by + sw + TITLE_BAND_STROKE_CLEARANCE,
        "width": width.max(1.), "height": lines.len() as f64 * font_size * EXCALIDRAW_LINE_HEIGHT + EXCALIDRAW_BOUND_TEXT_PADDING * 2.,
        "strokeColor": "transparent", "backgroundColor": style.get("backgroundColor").cloned().unwrap_or(json!(NODE_BACKGROUND_COLOR)),
        "fillStyle": "solid", "roughness": 0, "label": lab,
    })
}

/// `getElbowArrowProps`: an elbow arrow, its middle segments fixed.
fn elbow_props(points: &[[f64; 2]]) -> Map<String, Value> {
    let n = points.len();
    let fixed: Vec<Value> = if n > 3 { (2..n - 1).map(|k| json!({"start": points[k - 1], "end": points[k], "index": k})).collect() } else { vec![] };
    json!({"elbowed": true, "roundness": null, "fixedSegments": fixed}).as_object().cloned().unwrap()
}

const SUBGRAPH_LABEL_HORIZONTAL_PADDING: f64 = 32.;
const SUBGRAPH_LABEL_WIDTH_RATIO: f64 = 0.62;
const VERTEX_LABEL_HORIZONTAL_PADDING: f64 = 12.;
const MIN_VERTEX_LABEL_FONT_SIZE: f64 = 12.;

fn estimate_label_width(text: &str, fs: f64) -> f64 {
    let longest = text.split('\n').map(|l| l.encode_utf16().count()).max().unwrap_or(0) as f64;
    (longest * fs * SUBGRAPH_LABEL_WIDTH_RATIO).ceil().max(20.)
}

#[derive(Clone, Copy)]
struct HLayout { x: f64, width: f64, left: f64, right: f64 }
#[derive(Clone, Copy)]
struct VLayout { y: f64, height: f64 }
#[derive(Clone, Copy)]
struct Expansion { y: f64, amount: f64 }

fn subgraph_h_layouts(g: &Graph, fs: f64) -> HashMap<String, HLayout> {
    g.subgraphs.iter().map(|s| {
        let min = estimate_label_width(&s.text, fs) + SUBGRAPH_LABEL_HORIZONTAL_PADDING * 2.;
        let w = s.width.max(min);
        let x = s.x - (w - s.width) / 2.;
        (s.id.clone(), HLayout { x, width: w, left: s.x - x, right: x + w - (s.x + s.width) })
    }).collect()
}

/// `computeHorizontalOffsets`: everything beside a top-level subgraph with
/// a multi-line title that grew moves aside.
fn horizontal_offsets(g: &Graph, layouts: &HashMap<String, HLayout>) -> HashMap<String, f64> {
    let mut parent: HashMap<&str, &str> = HashMap::new();
    for s in &g.subgraphs { for n in &s.node_ids { parent.insert(n, &s.id); } }
    let all: Vec<&str> = g.vertices.iter().map(|v| v.id.as_str()).chain(g.subgraphs.iter().map(|s| s.id.as_str())).collect();
    let root = |id: &str| -> String {
        let mut seen = std::collections::HashSet::new();
        let mut r = id;
        while let Some(&pp) = parent.get(r) && seen.insert(r) { r = pp; }
        r.to_string()
    };
    let mut members: Vec<(String, Vec<&str>)> = vec![];
    for &id in &all {
        let r = root(id);
        match members.iter_mut().find(|(k, _)| *k == r) { Some((_, v)) => v.push(id), None => members.push((r, vec![id])) }
    }
    let mut off: HashMap<String, f64> = all.iter().map(|id| (id.to_string(), 0.)).collect();
    for s in &g.subgraphs {
        if parent.contains_key(s.id.as_str()) || !s.text.contains('\n') { continue; }
        let Some(l) = layouts.get(&s.id).filter(|l| l.left != 0. || l.right != 0.) else { continue };
        let src = s.x + s.width / 2.;
        for (cid, ids) in &members {
            if *cid == s.id { continue; }
            let cc = g.subgraphs.iter().find(|c| c.id == *cid).map(|c| c.x + c.width / 2.).or_else(|| g.vertex(cid).map(|v| v.x + v.width / 2.)).unwrap_or(src);
            let shift = if cc < src { -l.left } else { l.right };
            for id in ids { *off.get_mut(*id).unwrap() += shift; }
        }
    }
    off
}

fn child_top(g: &Graph, sid: &str, ids: &[String]) -> f64 {
    ids.iter().map(|n| g.vertex(n).map(|v| v.y).or_else(|| g.subgraphs.iter().find(|c| c.id == *n && c.id != sid).map(|c| c.y)).unwrap_or(f64::INFINITY)).fold(f64::INFINITY, f64::min)
}

fn required_header_height(text: &str, fs: f64) -> f64 {
    let n = text.split('\n').count();
    if n < 2 { return 0.; }
    (n as f64 * fs * EXCALIDRAW_LINE_HEIGHT + EXCALIDRAW_BOUND_TEXT_PADDING * 2.).ceil()
}

fn vertical_expansions(g: &Graph, fs: f64) -> Vec<Expansion> {
    let mut ex: Vec<Expansion> = vec![];
    for s in &g.subgraphs {
        let req = required_header_height(&s.text, fs);
        if req == 0. { continue; }
        let top = child_top(g, &s.id, &s.node_ids);
        if !top.is_finite() { continue; }
        let amount = (req - (top - s.y)).ceil();
        if amount <= 0. { continue; }
        if let Some(e) = ex.iter_mut().find(|e| (e.y - top).abs() < 0.5) { e.y = e.y.min(top); e.amount = e.amount.max(amount); continue; }
        ex.push(Expansion { y: top, amount });
    }
    ex.sort_by(|a, b| a.y.total_cmp(&b.y));
    ex
}

fn vertical_offset(ex: &[Expansion], y: f64) -> f64 { ex.iter().filter(|e| e.y <= y).map(|e| e.amount).sum() }

fn subgraph_v_layouts(g: &Graph, ex: &[Expansion], fs: f64) -> HashMap<String, VLayout> {
    fn compute(g: &Graph, ex: &[Expansion], fs: f64, id: &str, out: &mut HashMap<String, VLayout>) -> Option<VLayout> {
        if let Some(l) = out.get(id) { return Some(*l); }
        let s = g.subgraphs.iter().find(|s| s.id == id)?;
        let y = s.y + vertical_offset(ex, s.y);
        let mut bottom = y + s.height.max(required_header_height(&s.text, fs));
        for n in &s.node_ids {
            if let Some(v) = g.vertex(n) {
                let cb = v.y + vertical_offset(ex, v.y) + v.height;
                if cb > bottom { bottom = cb + EXCALIDRAW_BOUND_TEXT_PADDING * 2.; }
                continue;
            }
            if n == id { continue; }
            if let Some(c) = compute(g, ex, fs, n, out) && c.y + c.height > bottom { bottom = c.y + c.height + EXCALIDRAW_BOUND_TEXT_PADDING * 2.; }
        }
        let l = VLayout { y, height: bottom - y };
        out.insert(id.to_string(), l);
        Some(l)
    }
    let mut out = HashMap::new();
    for s in &g.subgraphs { compute(g, ex, fs, &s.id, &mut out); }
    out
}

fn vertex_label_font_size(kind: &str, text: &str, width: f64, fs: f64) -> f64 {
    if kind != "cylinder" || text.is_empty() { return fs; }
    let avail = (width - VERTEX_LABEL_HORIZONTAL_PADDING).max(20.);
    if estimate_label_width(text, fs) <= avail { return fs; }
    let longest = text.split('\n').map(|l| l.encode_utf16().count()).max().unwrap_or(0) as f64;
    (avail / (longest * SUBGRAPH_LABEL_WIDTH_RATIO)).floor().max(MIN_VERTEX_LABEL_FONT_SIZE)
}

#[derive(Clone, Copy)]
struct Rect { x: f64, y: f64, width: f64, height: f64 }
fn rect_of(v: &Value) -> Rect {
    let n = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.);
    Rect { x: n("x"), y: n("y"), width: n("width"), height: n("height") }
}
fn center(r: Rect) -> P { p(r.x + r.width / 2., r.y + r.height / 2.) }
fn inside_rect(q: P, r: Rect) -> bool { q.x >= r.x && q.x <= r.x + r.width && q.y >= r.y && q.y <= r.y + r.height }
fn boundary_point(r: Rect, t: P) -> P {
    let c = center(r);
    let (dx, dy) = (t.x - c.x, t.y - c.y);
    let s = (if dx != 0. { r.width / 2. / dx.abs() } else { f64::INFINITY }).min(if dy != 0. { r.height / 2. / dy.abs() } else { f64::INFINITY });
    if !s.is_finite() { return c; }
    p(c.x + dx * s, c.y + dy * s)
}

/// `attachRouteToElement`.
fn attach_route_to_element(pts: &[P], r: Rect, start: bool, fallback: P) -> Vec<P> {
    let ordered: Vec<P> = if start { pts.to_vec() } else { pts.iter().rev().copied().collect() };
    let mut adj = match ordered.iter().position(|q| !inside_rect(*q, r)) {
        None => { let mut a = ordered.clone(); a[0] = boundary_point(r, fallback); a }
        Some(i) => { let mut a = vec![boundary_point(r, ordered[i])]; a.extend_from_slice(&ordered[i..]); a }
    };
    if !start { adj.reverse(); }
    adj
}

/// `attachOrthogonalRouteToElement`.
fn attach_orthogonal_route_to_element(pts: &[P], r: Rect, start: bool) -> Option<Vec<P>> {
    let ordered: Vec<P> = if start { pts.to_vec() } else { pts.iter().rev().copied().collect() };
    let (end, next) = (ordered[0], ordered[1]);
    let vertical = (end.x - next.x).abs() < 0.5;
    let (amin, amax) = if vertical { (r.x, r.x + r.width) } else { (r.y, r.y + r.height) };
    let (lmin, lmax) = if vertical { (r.y, r.y + r.height) } else { (r.x, r.x + r.width) };
    let across = if vertical { end.x } else { end.y };
    let nal = if vertical { next.y } else { next.x };
    if across < amin || across > amax { return None; }
    let along = if nal <= lmin { lmin } else if nal >= lmax { lmax } else { return None };
    let mut adj = vec![if vertical { p(end.x, along) } else { p(along, end.y) }];
    adj.extend_from_slice(&ordered[1..]);
    if !start { adj.reverse(); }
    Some(adj)
}

/// `offsetOrthogonalRoute`.
fn offset_orthogonal_route(route: &[P], so: f64, eo: f64) -> Vec<P> {
    let mut pts = route.to_vec();
    let longest = |pts: &[P], horizontal: bool| -> Option<usize> {
        let mut best: Option<usize> = None;
        for i in 0..pts.len().saturating_sub(1) {
            let (a, b) = (pts[i], pts[i + 1]);
            let h = (a.y - b.y).abs() < 0.5;
            if (!horizontal || h) && best.is_none_or(|k| (b.x - a.x).hypot(b.y - a.y) > (pts[k + 1].x - pts[k].x).hypot(pts[k + 1].y - pts[k].y)) { best = Some(i); }
        }
        best
    };
    let mut split = if so == eo { Some(pts.len()) } else { longest(&pts, true) };
    if split.is_none() && let Some(i) = longest(&pts, false) {
        let (a, b) = (pts[i], pts[i + 1]);
        let mid = (a.y + b.y) / 2.;
        pts.splice(i + 1..i + 1, [p(a.x, mid), p(b.x, mid)]);
        split = Some(i + 1);
    }
    let split = split.unwrap_or(pts.len());
    pts.iter().enumerate().map(|(i, q)| p(q.x + if i <= split { so } else { eo }, q.y)).collect()
}

/// `FlowchartToExcalidrawSkeletonConverter`: subgraphs, then edges, then
/// titles, then (opaque) vertices above the edges.
fn convert_flowchart(g: &Graph, fs: f64, m: MeasureFn) -> Vec<Value> {
    let ex = vertical_expansions(g, fs);
    let vl = subgraph_v_layouts(g, &ex, fs);
    let hl = subgraph_h_layouts(g, fs);
    let off = horizontal_offsets(g, &hl);
    let off_of = |id: &str| off.get(id).copied().unwrap_or(0.);
    let sub_ids: Vec<&str> = g.subgraphs.iter().map(|s| s.id.as_str()).collect();
    let resized: Vec<&str> = g.subgraphs.iter().filter(|s| {
        (s.text.contains('\n') && hl.get(&s.id).is_some_and(|h| h.width != s.width)) || vl.get(&s.id).is_some_and(|v| v.height != s.height)
    }).map(|s| s.id.as_str()).collect();
    let (mut subs, mut edges, mut verts, mut titles) = (vec![], vec![], vec![], vec![]);
    for s in g.subgraphs.iter().rev() {
        let h = hl.get(&s.id).copied().unwrap_or(HLayout { x: s.x, width: s.width, left: 0., right: 0. });
        let x = h.x + off_of(&s.id);
        let v = vl.get(&s.id).copied().unwrap_or(VLayout { y: s.y, height: s.height });
        let style = vertex_style(&s.style);
        let lab = label_style(&s.color);
        let mut c = json!({"id": s.id, "type": "rectangle", "groupIds": [], "x": x, "y": v.y, "width": h.width, "height": v.height});
        c.as_object_mut().unwrap().extend(style.clone());
        subs.push(c);
        if !s.text.is_empty() { titles.push(title_band(format!("{}__title", s.id), x, v.y, h.width, &s.text, fs, &style, &lab, m)); }
    }
    for v in &g.vertices {
        let (x, y) = (v.x + off_of(&v.id), v.y + vertical_offset(&ex, v.y));
        let lfs = vertex_label_font_size(&v.kind, &v.text, v.width, fs);
        let lab = label_style(&v.color);
        let mut label = json!({"groupIds": [], "text": v.text, "fontSize": lfs});
        label.as_object_mut().unwrap().extend(lab.clone());
        let mut c = json!({"id": v.id, "type": "rectangle", "groupIds": [], "x": x, "y": y, "width": v.width, "height": v.height, "strokeWidth": 2,
            "link": v.link, "backgroundColor": NODE_BACKGROUND_COLOR, "fillStyle": "solid"});
        let o = c.as_object_mut().unwrap();
        if v.kind != "doublecircle" { o.insert("label".into(), label.clone()); }
        o.extend(vertex_style(&v.style));
        let mut inner = None;
        match v.kind.as_str() {
            "stadium" | "round" => { o.insert("roundness".into(), json!({"type": 3})); }
            "doublecircle" => {
                let gid = format!("doublecircle_{}}}", v.id);
                o.insert("groupIds".into(), json!([gid]));
                o.insert("type".into(), json!("ellipse"));
                let mut il = label.clone();
                il["groupIds"] = json!([gid]);
                inner = Some(json!({"type": "ellipse", "groupIds": [gid], "x": x + DOUBLE_CIRCLE_MARGIN, "y": y + DOUBLE_CIRCLE_MARGIN,
                    "width": v.width - DOUBLE_CIRCLE_MARGIN * 2., "height": v.height - DOUBLE_CIRCLE_MARGIN * 2., "strokeWidth": 2, "roundness": {"type": 3}, "label": il}));
            }
            "circle" => { o.insert("type".into(), json!("ellipse")); }
            "diamond" => { o.insert("type".into(), json!("diamond")); }
            _ => {}
        }
        verts.push(c);
        if let Some(i) = inner { verts.push(i); }
    }
    for e in &g.edges {
        let (so, eo) = (off_of(&e.start), off_of(&e.end));
        let mut orthogonal = e.orthogonal;
        let n = e.points.len();
        let mut pts: Vec<P> = if orthogonal { offset_orthogonal_route(&e.points, so, eo) } else {
            e.points.iter().enumerate().map(|(i, q)| { let t = if n > 1 { i as f64 / (n - 1) as f64 } else { 0. }; p(q.x + so + (eo - so) * t, q.y) }).collect()
        };
        for q in &mut pts { q.y += vertical_offset(&ex, q.y); }
        let find = |id: &str| verts.iter().chain(subs.iter()).find(|x| x.get("id").and_then(Value::as_str) == Some(id)).cloned();
        let (Some(sv), Some(ev)) = (find(&e.start), find(&e.end)) else { continue };
        let starts_at_sub = sub_ids.contains(&e.start.as_str());
        for (start, el, other) in [(true, &sv, &ev), (false, &ev, &sv)] {
            let id = el.get("id").and_then(Value::as_str).unwrap_or("");
            if !resized.contains(&id) { continue; }
            if orthogonal && let Some(a) = attach_orthogonal_route_to_element(&pts, rect_of(el), start) { pts = a; continue; }
            orthogonal = false;
            pts = attach_route_to_element(&pts, rect_of(el), start, center(rect_of(other)));
        }
        orthogonal = orthogonal && is_orthogonal_route(&pts);
        let local: Vec<[f64; 2]> = pts.iter().map(|q| [q.x - pts[0].x, q.y - pts[0].y]).collect();
        let y = if starts_at_sub { pts[0].y } else { e.start_y + vertical_offset(&ex, e.start_y) };
        let mut a = json!({"id": format!("{}_{}", e.start, e.end), "type": "arrow", "groupIds": [], "x": if starts_at_sub { pts[0].x } else { e.start_x + so }, "y": y,
            "strokeWidth": if e.stroke.as_deref() == Some("thick") { 4 } else { 2 }, "points": local});
        let o = a.as_object_mut().unwrap();
        if e.stroke.as_deref() == Some("dotted") { o.insert("strokeStyle".into(), json!("dashed")); }
        if !e.text.is_empty() {
            let mut l = json!({"text": e.text, "fontSize": fs, "groupIds": []});
            if let Some(lp) = e.label_position { l["labelPosition"] = json!(lp); }
            o.insert("label".into(), l);
        }
        o.insert("roundness".into(), json!({"type": 2}));
        if orthogonal { o.extend(elbow_props(&local)); }
        o.extend(arrow_type(e.kind.as_deref().unwrap_or("arrow_point")));
        o.insert("start".into(), json!({"id": sv["id"]}));
        o.insert("end".into(), json!({"id": ev["id"]}));
        edges.push(a);
    }
    subs.into_iter().chain(edges).chain(titles).chain(verts).collect()
}

/// `normalizeLinearElementPoints`: consecutive points within half a pixel dropped.
fn normalize_linear_points(els: &mut [Value]) {
    for e in els {
        let Some(pts) = e.get("points").and_then(Value::as_array).cloned() else { continue };
        if pts.len() < 2 { continue; }
        let mut out: Vec<Value> = vec![];
        for q in pts.iter() {
            let xy = |v: &Value| (v[0].as_f64().unwrap_or(0.), v[1].as_f64().unwrap_or(0.));
            if let Some(last) = out.last() { let (a, b) = (xy(last), xy(q)); if (b.0 - a.0).hypot(b.1 - a.1) <= 0.5 { continue; } }
            out.push(q.clone());
        }
        if out.len() != pts.len() { e["points"] = Value::Array(out); }
    }
}

// ---------------------------------------------------------------------------
// pele/parsePele.js, index.js
// ---------------------------------------------------------------------------

/// What `parseMermaidToExcalidraw` gives (on the web from crates/web-parts, as JSON).
#[derive(serde::Serialize, serde::Deserialize)]
pub enum Parsed {
    /// Element skeletons, for `transform::convert_to_excalidraw_elements`.
    Elements(Value),
    /// A diagram type not converted: Pele's drawing (light colors), its size.
    Image { svg: String, width: f64, height: f64 },
}

/// `getPeleConfig`: flowcharts by `curve` (stepped: elbow arrows), Pele's
/// spacing for each type times 1.5 (Excalidraw's strokes and heads are bigger).
fn pele_config(curve: &str) -> String {
    let sp = |n: f64, r: f64| json!({"nodeSpacing": n * SPACING_SCALE, "rankSpacing": r * SPACING_SCALE});
    let mut flow = sp(40., 48.);
    flow["curve"] = json!(curve);
    json!({"flowchart": flow, "class": sp(40., 56.), "er": sp(48., 64.), "state": sp(40., 44.),
        "sequence": {"actorMargin": 40. * SPACING_SCALE, "messageMargin": 35. * SPACING_SCALE}}).to_string()
}

#[cfg(feature = "mermaid")]
struct Excalifont(Rc<dyn Measure>);
#[cfg(feature = "mermaid")]
impl pele_rs::TextMeasurer for Excalifont {
    fn width(&self, text: &str, size: f64, _style: pele_rs::Style) -> f64 { self.0.line_width(text, Font::new(size, font_family::EXCALIFONT)) }
}

/// The font Pele lays converted diagrams out in (`EXCALIFONT_FONT_FAMILY`).
const EXCALIFONT_FAMILY: &str = "Excalifont, Xiaolai, sans-serif, Segoe UI Emoji";

#[cfg(feature = "mermaid")]
fn parse_options(config: &str) -> pele_rs::ParseOptions {
    pele_rs::ParseOptions { limits: pele_rs::Limits { source: MAX_TEXT_SIZE, max_edges: MAX_EDGES, ..Default::default() }, config: Some(config.into()) }
}

#[cfg(feature = "mermaid")]
fn render_options(config: &str, m: Option<Rc<dyn Measure>>) -> pele_rs::RenderOptions {
    pele_rs::RenderOptions {
        font_size: Some(DEFAULT_FONT_SIZE), responsive: Some(false), auto_direction: false, config: Some(config.into()),
        font_family: m.is_some().then(|| EXCALIFONT_FAMILY.into()), measurer: m.map(|m| Box::new(Excalifont(m)) as Box<dyn pele_rs::TextMeasurer>),
        ..Default::default()
    }
}

const PROBE_ID: &str = "peleStepProbe";

#[cfg(feature = "mermaid")]
/// `isSteppedDefinition`: whether Pele steps the definition's edges, asked
/// by drawing it with probe edges that bend appended.
fn is_stepped_definition(def: &str, config: &str) -> bool {
    static EDGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"class="pele-edge[^"]*"[^>]*data-id="([^"]*)"[^>]*><path d="([^"]*)""#).unwrap());
    let src = format!("{def}\n{PROBE_ID}A --> {PROBE_ID}B\n{PROBE_ID}A --> {PROBE_ID}C\n");
    let o = pele_rs::ParseOptions { limits: pele_rs::Limits { source: usize::MAX, max_edges: usize::MAX, ..Default::default() }, config: Some(config.into()) };
    let Ok(model) = pele_rs::parse(&src, &o) else { return false };
    let flow = model.kind() == pele_rs::DiagramKind::Flowchart;
    let Ok(r) = model.render(&pele_rs::RenderOptions { config: Some(config.into()), responsive: Some(false), auto_direction: false, ..Default::default() }) else { return false };
    EDGE.captures_iter(&r.svg).any(|c| (!flow || c[1].contains(PROBE_ID)) && c[2].contains(['q', 'Q']))
}

#[cfg(feature = "mermaid")]
/// `withLineBreakFallback` around parsing: `<br>` retried as `\n`.
fn parse_model(def: &str, config: &str) -> Result<(pele_rs::ParsedDiagram, String), String> {
    match pele_rs::parse(def, &parse_options(config)) {
        Ok(m) => Ok((m, def.to_string())),
        Err(e) => {
            let fb = BR.replace_all(def, "\\n").into_owned();
            if fb == def { return Err(e.message.clone()); }
            pele_rs::parse(&fb, &parse_options(config)).map(|m| (m, fb)).map_err(|_| e.message.clone())
        }
    }
}

#[cfg(feature = "mermaid")]
/// `parseMermaidToExcalidraw` with `MERMAID_TO_EXCALIDRAW_CONFIG` (flowchart
/// edges as elbow arrows unless the definition sets its own curve).
/// Text is measured with `m` in Excalifont.
pub fn parse_mermaid_to_excalidraw(def: &str, m: Rc<dyn Measure>) -> Result<Parsed, String> {
    // `resolveElbow`: `elbow.flowchart` steps flowcharts
    let flow = pele_rs::detect_type(def) == Some(pele_rs::DiagramKind::Flowchart);
    let config = pele_config(if flow { "step" } else { "linear" });
    let (model, parsed_def) = parse_model(def, &config)?;
    if let Some(fm) = model.flowchart() && model.kind() == pele_rs::DiagramKind::Flowchart {
        let r = model.render(&render_options(&config, Some(m.clone()))).map_err(|e| e.message.clone())?;
        if let Some(dom) = Dom::parse(&r.svg) {
            let mm = m.clone();
            let measure = move |t: &str| Some(mm.line_width(t, Font::new(DEFAULT_FONT_SIZE, font_family::EXCALIFONT)));
            let stepped = || is_stepped_definition(&parsed_def, &config);
            let g = parse_pele_flowchart(&fm, &dom, DEFAULT_FONT_SIZE, &measure, &stepped);
            let mut els = convert_flowchart(&g, DEFAULT_FONT_SIZE, &measure);
            normalize_linear_points(&mut els);
            return Ok(Parsed::Elements(Value::Array(els)));
        }
    }
    // other types (or a drawing that can't be read): Pele's picture
    let mut o = render_options(&config, None);
    o.palette = Some(pele_rs::Palette::light());
    let r = model.render(&o).map_err(|e| e.message.clone())?;
    Ok(Parsed::Image { svg: r.svg, width: r.width, height: r.height })
}
