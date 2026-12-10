//! The bucket fill tool's geometry. Port of Excalidraw
//! `packages/element/src/bucketFill.ts` @ 3a317b5, function by function, plus
//! the scene-free parts of `excalidraw/components/App.bucketFill.ts`: the
//! color picks, `getBucketFillBackgroundColor` (without the dark-mode branch:
//! our renderer applies the theme filter), `cycleBackgroundColor` and `fill`
//! as a decision (`bucket_fill`) the app then carries out.
//!
//! Given a click point and the scene, `compute_bucket_fill_polygon` finds the
//! closed polygon (scene coordinates) filling the enclosed region under the
//! pointer: a planar arrangement of the visible strokes nearby is built
//! (segments split at intersections, loose ends bridged across small gaps)
//! and the smallest bounded face containing the click is selected. The OWNER
//! (topmost closed, visible element containing the click) only anchors the
//! common case: elements near its bounds feed the arrangement, and the fill
//! inherits its frame and groups. Without one, candidates come from an
//! expanding box around the click. Islands inside the region become holes,
//! spliced into the ring as zero-width "keyhole" bridges, so the result is
//! one closed polygon that renders with unpainted holes under the even-odd
//! rule (holes wind the other way, so nonzero works too).
//!
//! Differences: element ids are interned as indices while the graph is
//! built; JS `Map`/`Set` insertion order is kept where it decides ties
//! (adjacency, edges, contributors); deleted elements in `elements` are
//! skipped (upstream takes the non-deleted list); `isOpaqueColor` reads the
//! color with `parse_color` (8-bit alpha).

use super::bounds::*;
use super::collision::{distance_to_element, intersect_element_with_line_segment, is_point_in_element};
use super::color::parse_color;
use super::math::*;
use super::new_element::{ElementOpts, new_linear_element};
use super::rough::curve::{curve_to_bezier, points_on_bezier_curves, simplify};
use super::shape::get_freedraw_stroke_center_points;
use super::types::{Element, ElementType, FillStyle, StrokeStyle, is_valid_polygon};
use super::utils::{ElementsMap, get_size_from_points, has_background, is_path_a_loop, is_transparent};
use rustc_hash::{FxHashMap, FxHashSet};

/// How big a visual gap between strokes still counts as closed (scene px).
/// A bridging radius, not a snapping one: gaps are closed by adding short
/// connector edges between loose stroke ends (`build_faces`), never by
/// moving vertices, so a generous value doesn't distort the shape.
const BUCKET_FILL_GAP_TOLERANCE: f64 = 6.;

/// How far apart two fill outlines' bounds may lie and still count as the
/// same region (`is_restylable_fill`): above the pipeline's own jitter
/// (~0.75px simplification, `snap_epsilon`), under typical stroke widths.
const BUCKET_FILL_REGION_MATCH_TOLERANCE: f64 = 2.;

/// How deep inside a coverer a stroke must lie before it counts as hidden
/// (`clip_segment_to_visible`). A fill runs along the CENTERLINE of its
/// bounding strokes, so without a margin the fill (itself a coverer) would
/// clip its own boundary on the next click and adjacent regions would merge.
const BUCKET_FILL_COVER_MARGIN: f64 = 2.;

/// Max deviation of a curved (`roundness`) line's sampled boundary from its
/// rendered curve (`line_element_ideal_segments`). Values well below the
/// final ~0.75px simplification add segments without visible fidelity.
const BUCKET_FILL_CURVE_MAX_DEVIATION: f64 = 0.5;

/// `BucketFillOptions`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BucketFillOptions {
    /// Geometric fidelity: vertices closer than this collapse into one node,
    /// and a node this close to a stroke splits it (T-junction). Keep SMALL:
    /// it bounds how far the fill may deviate from the strokes.
    pub snap_epsilon: f64,
    /// Connectivity: loose stroke ends within this distance of another stroke
    /// are bridged. Also broad-phase padding around the owner bounds.
    pub gap_tolerance: f64,
    /// Faces / polygons smaller than this absolute area are discarded.
    pub min_area: f64,
    /// `too_complex` above this many input segments.
    pub max_boundary_segments: usize,
    /// Cap on the generated polygon's points.
    pub max_generated_points: usize,
    /// Initial half-extent of the owner-less search box (doubles up to 3
    /// times while the found face touches the box frontier).
    pub fallback_search_radius: f64,
}

/// `DEFAULT_BUCKET_FILL_OPTIONS`.
pub const DEFAULT_BUCKET_FILL_OPTIONS: BucketFillOptions = BucketFillOptions {
    snap_epsilon: 0.5, gap_tolerance: BUCKET_FILL_GAP_TOLERANCE, min_area: 4., max_boundary_segments: 2560,
    max_generated_points: 1536, fallback_search_radius: 512.,
};

impl Default for BucketFillOptions {
    fn default() -> Self { DEFAULT_BUCKET_FILL_OPTIONS }
}

/// `BucketFillFailureReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BucketFillFailureReason { NoOwner, OpenRegion, TooComplex, TooSmall, InvalidPolygon }

impl BucketFillFailureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoOwner => "no_owner", Self::OpenRegion => "open_region", Self::TooComplex => "too_complex",
            Self::TooSmall => "too_small", Self::InvalidPolygon => "invalid_polygon",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement { Above, Below }

/// `BucketFillInsertion`: where the fill goes in z-order, relative to an
/// existing element (resolved against whatever array the caller inserts into).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BucketFillInsertion { pub placement: Placement, pub element_id: String }

/// The `ok: true` arm of `BucketFillGeometryResult`.
#[derive(Clone, Debug, PartialEq)]
pub struct BucketFillGeometry {
    /// The closed element under the click; None for owner-less fills.
    pub owner_id: Option<String>,
    /// Elements other than the owner whose outlines bound the fill.
    pub boundary_element_ids: Vec<String>,
    /// Closed ring (first point repeated last), possibly a keyhole path.
    pub scene_points: Vec<Point>,
    pub insertion: BucketFillInsertion,
}

// small geometry helpers

fn expand_bounds([x1, y1, x2, y2]: Bounds, pad: f64) -> Bounds { [x1 - pad, y1 - pad, x2 + pad, y2 + pad] }
fn segment_length(s: Segment) -> f64 { point_distance(s[0], s[1]) }

/// `projectParam`: position of `q` projected on the line through a-b.
fn project_param(a: Point, b: Point, q: Point) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    if len2 == 0. { return 0.; }
    ((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2
}

/// `forEachCellAlongSegment`: every grid cell meeting the `inflate`-grown
/// segment, column by column (a long diagonal visits the cells it passes
/// near, not its whole bounding box).
fn for_each_cell_along_segment(a: Point, b: Point, inflate: f64, cell: f64, mut visit: impl FnMut(i64, i64)) {
    let (min_x, max_x) = (a[0].min(b[0]), a[0].max(b[0]));
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let from_cx = ((min_x - inflate) / cell).floor() as i64;
    let to_cx = ((max_x + inflate) / cell).floor() as i64;
    for cx in from_cx..=to_cx {
        // the segment's y-extent over this column's (inflated) x-interval
        let (mut y0, mut y1) = (a[1], b[1]);
        if dx != 0. {
            let t0 = (min_x.max(cx as f64 * cell - inflate) - a[0]) / dx;
            let t1 = (max_x.min((cx + 1) as f64 * cell + inflate) - a[0]) / dx;
            y0 = a[1] + t0 * dy;
            y1 = a[1] + t1 * dy;
        }
        let from_cy = ((y0.min(y1) - inflate) / cell).floor() as i64;
        let to_cy = ((y0.max(y1) + inflate) / cell).floor() as i64;
        for cy in from_cy..=to_cy { visit(cx, cy); }
    }
}

fn perpendicular_distance(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dy);
    if len == 0. { return point_distance(p, a); }
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
}

fn point_at_param(a: Point, b: Point, t: f64) -> Point { [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t] }

/// `subtractIntervals`: `base` minus the `cuts` parameter intervals.
fn subtract_intervals(base: Vec<[f64; 2]>, cuts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut result = base;
    for &[c0, c1] in cuts {
        let mut next = vec![];
        for &[b0, b1] in &result {
            if c1 <= b0 || c0 >= b1 { next.push([b0, b1]); continue; }
            if c0 > b0 { next.push([b0, c0]); }
            if c1 < b1 { next.push([c1, b1]); }
        }
        result = next;
    }
    result
}

fn to_segments(points: &[Point]) -> Vec<Segment> { points.windows(2).map(|w| [w[0], w[1]]).collect() }

/// `lineElementIdealSegments`: a line's boundary from its LOGICAL path (the
/// stroke's centerline), not the two jittery rough passes, which would leave
/// a sliver between them and make line ends degree-2. Curved lines sample
/// the curve fitted through the points (roughjs' `curveToBezier`), bounded
/// by RDP at `BUCKET_FILL_CURVE_MAX_DEVIATION`.
fn line_element_ideal_segments(e: &Element, map: &dyn ElementsMap) -> Vec<Segment> {
    let center = element_center_point(e, map, 0., 0.);
    let pts = e.points().unwrap_or(&[]);
    let local = if e.roundness.is_some() && pts.len() > 2 {
        points_on_bezier_curves(&curve_to_bezier(pts), 0.15, Some(BUCKET_FILL_CURVE_MAX_DEVIATION))
    } else { pts.to_vec() };
    let points: Vec<Point> = local.iter().map(|p| point_rotate_rads([e.x + p[0], e.y + p[1]], center, e.angle)).collect();
    to_segments(&points)
}

/// `freedrawIdealSegments`: a freedraw's boundary from its RENDERED
/// (streamline-smoothed) centerline: raw points can sit 20px+ apart and the
/// chords between them stray from the stroke on screen.
fn freedraw_ideal_segments(e: &Element, map: &dyn ElementsMap) -> Vec<Segment> {
    let center = element_center_point(e, map, 0., 0.);
    let points: Vec<Point> = get_freedraw_stroke_center_points(e).iter().map(|p| point_rotate_rads([e.x + p[0], e.y + p[1]], center, e.angle)).collect();
    to_segments(&points)
}

/// `clipSegmentToVisible`: the parts of a-b not covered by an opaque element
/// above its source. A part only counts as covered when it lies inside the
/// coverer by more than `margin` (a stroke ON a coverer's edge still renders
/// its outer half).
fn clip_segment_to_visible(a: Point, b: Point, coverers: &[&Element], map: &dyn ElementsMap, eps: f64, margin: f64) -> Vec<Segment> {
    let mut intervals = vec![[0., 1.]];
    for &coverer in coverers {
        if intervals.is_empty() { break; }
        let hits = intersect_element_with_line_segment(coverer, map, [a, b], 0., false);
        let mut ts: Vec<f64> = hits.iter().map(|&p| project_param(a, b, p)).filter(|&t| t > 0. && t < 1.).collect();
        ts.sort_by(|x, y| x.total_cmp(y));
        let mut breaks = vec![0.];
        breaks.extend(ts);
        breaks.push(1.);
        let mut covered = vec![];
        for k in 0..breaks.len() - 1 {
            let (t0, t1) = (breaks[k], breaks[k + 1]);
            if t1 - t0 < 1e-9 { continue; }
            let mid = point_at_param(a, b, (t0 + t1) / 2.);
            if is_point_in_element(mid, coverer, map) && distance_to_element(coverer, map, mid) > margin { covered.push([t0, t1]); }
        }
        if !covered.is_empty() { intervals = subtract_intervals(intervals, &covered); }
    }
    intervals.into_iter()
        .filter(|&[t0, t1]| point_distance(point_at_param(a, b, t0), point_at_param(a, b, t1)) >= eps)
        .map(|[t0, t1]| [point_at_param(a, b, t0), point_at_param(a, b, t1)])
        .collect()
}

/// `NodeStore`: spatial hash merging points within `eps` into one node, so
/// the planar graph has no near-duplicate vertices.
struct NodeStore { nodes: Vec<Point>, cells: FxHashMap<(i64, i64), Vec<usize>>, cell_size: f64, eps: f64 }

impl NodeStore {
    fn new(eps: f64) -> Self { NodeStore { nodes: vec![], cells: FxHashMap::default(), cell_size: eps.max(1.), eps } }
    fn get_or_create(&mut self, p: Point) -> usize {
        let cx = (p[0] / self.cell_size).floor() as i64;
        let cy = (p[1] / self.cell_size).floor() as i64;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = self.cells.get(&(cx + dx, cy + dy)) {
                    for &i in bucket { if point_distance(self.nodes[i], p) <= self.eps { return i; } }
                }
            }
        }
        let i = self.nodes.len();
        self.nodes.push(p);
        self.cells.entry((cx, cy)).or_default().push(i);
        i
    }
    /// Nodes within `radius` of `p`, a superset by cell granularity (callers
    /// check distances).
    fn for_each_in_radius(&self, p: Point, radius: f64, mut visit: impl FnMut(usize)) {
        let c = self.cell_size;
        for cx in ((p[0] - radius) / c).floor() as i64..=((p[0] + radius) / c).floor() as i64 {
            for cy in ((p[1] - radius) / c).floor() as i64..=((p[1] + radius) / c).floor() as i64 {
                if let Some(bucket) = self.cells.get(&(cx, cy)) { for &i in bucket { visit(i) } }
            }
        }
    }
}

// owner & boundary selection

/// `isOpaqueColor`: alpha exactly 1 (unparseable colors are opaque, as in
/// tinycolor).
fn is_opaque_color(c: &str) -> bool { parse_color(c).is_none_or(|c| c.a == 255) }

/// `rendersOpaqueFill`: the element paints an opaque background that can
/// hide outlines beneath it. Not: types that never paint `backgroundColor`,
/// see-through fill styles, partial opacity, colors with alpha, open strokes.
/// Shared with the z-order pass so "covers" means the same in both.
pub fn renders_opaque_fill(e: &Element) -> bool {
    if !has_background(e.ty()) || e.fill_style != FillStyle::Solid || e.opacity < 100. || !is_opaque_color(&e.background_color) { return false; }
    // open strokes never paint their background
    if (e.is_line() || e.is_freedraw()) && !is_path_a_loop(e.points().unwrap_or(&[]), 1.) { return false; }
    true
}

/// `FILL_BOUNDARY_TYPES`: outlines that can bound a fill (text, image,
/// embeddable, iframe and arrows can't, in v1).
fn is_fill_boundary_type(t: ElementType) -> bool {
    use ElementType::*;
    matches!(t, Rectangle | Diamond | Ellipse | Frame | MagicFrame | Line | FreeDraw)
}

fn is_invisible(e: &Element) -> bool { e.opacity <= 0. }

/// `rendersAnyMark`: a visible stroke (the text color for text), a painted
/// background, or image content.
fn renders_any_mark(e: &Element) -> bool {
    !is_invisible(e) && (e.is_image() || !is_transparent(&e.stroke_color) || (has_background(e.ty()) && !is_transparent(&e.background_color)))
}

/// `isBucketFillCompatible`: pure paint the bucket could have produced, a
/// closed visible line polygon with a background and no visible stroke.
/// Recognized by shape, not a marker (a marker goes stale on restyle). Never
/// an owner; the app restyles it in place on re-click.
pub fn is_bucket_fill_compatible(e: &Element) -> bool {
    e.is_line_polygon() && is_valid_polygon(e.points().unwrap_or(&[])) && !is_invisible(e) && !is_transparent(&e.background_color) && is_transparent(&e.stroke_color)
}

fn is_closed_owner_candidate(e: &Element) -> bool {
    if !is_fill_boundary_type(e.ty()) { return false; }
    if e.is_line() { return e.is_line_polygon() && is_valid_polygon(e.points().unwrap_or(&[])); }
    if e.is_freedraw() { return is_path_a_loop(e.points().unwrap_or(&[]), 1.); }
    true
}

// Boundary and coverer roles go by VISIBILITY, not provenance: a fill the
// user gave a visible stroke bounds new fills like any outline.
fn is_eligible_boundary(e: &Element) -> bool { !is_invisible(e) && is_fill_boundary_type(e.ty()) && !is_transparent(&e.stroke_color) }

/// `findOwner`: index of the topmost closed, visible element containing the
/// point. Fill-compatible paint never owns (re-clicking restyles it or
/// re-derives the region from the strokes), nor do elements that render no
/// pixels (they would conjure a fill on seemingly empty canvas).
fn find_owner(point: Point, elements: &[&Element], map: &dyn ElementsMap) -> Option<usize> {
    (0..elements.len()).rev().find(|&i| {
        let e = elements[i];
        renders_any_mark(e) && !is_bucket_fill_compatible(e) && is_closed_owner_candidate(e) && is_point_in_element(point, e, map)
    })
}

// planar arrangement + face extraction

struct WorkingSegment { a: usize, b: usize, pa: Point, pb: Point, bx: Bounds, element: usize, splits: Vec<(usize, f64)> }

/// A segment and the (index of the) element it came from.
struct SourceSegment { segment: Segment, element: usize }

/// A face ring, the elements whose outlines bound it, and its connected
/// component (other components' faces inside a selected face are islands;
/// the same component's are its subdivisions).
struct Face { ring: Vec<Point>, contributors: Vec<usize>, component_id: usize }

/// `Math.sign` (0 for 0, unlike `signum`).
fn sign(a: f64) -> f64 { if a > 0. { 1. } else if a < 0. { -1. } else { 0. } }

fn push_unique(v: &mut Vec<usize>, x: usize) { if !v.contains(&x) { v.push(x) } }
fn edge_key(u: usize, v: usize) -> (usize, usize) { if u < v { (u, v) } else { (v, u) } }

/// The arrangement's graph. Adjacency keeps JS `Map` order (nodes in order
/// of first link), which decides which face wins a tie.
struct Graph {
    store: NodeStore,
    eps: f64,
    adjacency: Vec<Vec<usize>>,
    has_adjacency: Vec<bool>,
    order: Vec<usize>,
    edge_set: FxHashSet<(usize, usize)>,
    /// `edgeSet` in insertion order, for the one pass that iterates it
    /// (before any edge is removed).
    edge_list: Vec<(usize, usize)>,
    /// atomic edge -> elements whose segments produced it
    edge_to_elements: FxHashMap<(usize, usize), Vec<usize>>,
}

impl Graph {
    fn link(&mut self, u: usize, v: usize) {
        if self.adjacency.len() <= u { self.adjacency.resize(u + 1, vec![]); self.has_adjacency.resize(u + 1, false); }
        if !self.has_adjacency[u] { self.has_adjacency[u] = true; self.order.push(u); }
        self.adjacency[u].push(v);
    }
    fn neighbours(&self, u: usize) -> &[usize] { self.adjacency.get(u).map_or(&[], |v| v.as_slice()) }
    fn add_edge(&mut self, u: usize, v: usize, element: usize) {
        if u == v || point_distance(self.store.nodes[u], self.store.nodes[v]) < self.eps { return; }
        let key = edge_key(u, v);
        push_unique(self.edge_to_elements.entry(key).or_default(), element);
        if !self.edge_set.insert(key) { return; }
        self.edge_list.push(key);
        self.link(u, v);
        self.link(v, u);
    }
    fn unlink(&mut self, u: usize, v: usize) -> Option<Vec<usize>> {
        let key = edge_key(u, v);
        self.edge_set.remove(&key);
        let owners = self.edge_to_elements.remove(&key);
        if let Some(i) = self.adjacency[u].iter().position(|&n| n == v) { self.adjacency[u].remove(i); }
        if let Some(i) = self.adjacency[v].iter().position(|&n| n == u) { self.adjacency[v].remove(i); }
        owners
    }
    fn is_dangling_end(&self, node: usize) -> bool {
        let n = self.neighbours(node);
        !n.is_empty() && n.iter().all(|&x| x == n[0])
    }
}

/// `buildFaces`: the planar straight-line graph of the segments (split at
/// intersections and T-junctions, gaps bridged) and its face rings. Empty
/// when there are no usable edges; None when too complex. Collinear overlaps
/// need no pass of their own: an overlap always puts an endpoint on the other
/// segment, the T-junction pass splits it, and `add_edge` dedupes the pieces.
fn build_faces(raw: &[SourceSegment], o: &BucketFillOptions) -> Option<Vec<Face>> {
    let eps = o.snap_epsilon;
    // Two radii, deliberately decoupled: `eps` merges nodes and snaps
    // T-junctions (it moves vertices, so it bounds the shape's deviation);
    // `gap_tolerance` bridges loose ends further down (adds edges only).
    let mut g = Graph {
        store: NodeStore::new(eps), eps, adjacency: vec![], has_adjacency: vec![], order: vec![],
        edge_set: FxHashSet::default(), edge_list: vec![], edge_to_elements: FxHashMap::default(),
    };
    let mut segments: Vec<WorkingSegment> = vec![];
    // first element that produced each node, to attribute bridge edges
    let mut node_element: FxHashMap<usize, usize> = FxHashMap::default();

    for s in raw {
        // sub-epsilon segments are NOT dropped: their ends merge (a == b) and
        // collapse them while keeping the chain connected (a diamond's tiny
        // corner arcs would otherwise open the outline)
        let a = g.store.get_or_create(s.segment[0]);
        let b = g.store.get_or_create(s.segment[1]);
        node_element.entry(a).or_insert(s.element);
        node_element.entry(b).or_insert(s.element);
        if a == b { continue; }
        let (pa, pb) = (g.store.nodes[a], g.store.nodes[b]);
        segments.push(WorkingSegment {
            a, b, pa, pb, element: s.element,
            bx: [pa[0].min(pb[0]), pa[1].min(pb[1]), pa[0].max(pb[0]), pa[1].max(pb[1])],
            splits: vec![(a, 0.), (b, 1.)],
        });
    }

    // transversal intersections. Broad phase: sweep by bbox minX, each pair
    // tested at most once (a grid re-enumerates dense pairs in every cell)
    let mut by_min_x: Vec<usize> = (0..segments.len()).collect();
    by_min_x.sort_by(|&a, &b| segments[a].bx[0].total_cmp(&segments[b].bx[0]));
    for oi in 0..by_min_x.len() {
        let i = by_min_x[oi];
        let sweep_max_x = segments[i].bx[2] + eps;
        let grown = expand_bounds(segments[i].bx, eps);
        for &j in &by_min_x[oi + 1..] {
            if segments[j].bx[0] > sweep_max_x { break; }
            if !do_bounds_intersect(Some(grown), Some(segments[j].bx)) { continue; }
            let Some(x) = line_segment_intersection_points([segments[i].pa, segments[i].pb], [segments[j].pa, segments[j].pb], eps) else { continue };
            let node = g.store.get_or_create(x);
            // an intersection node may end up a loose end (after clipping)
            // and get bridged, which reads `node_element`
            node_element.entry(node).or_insert(segments[i].element);
            let q = g.store.nodes[node];
            let ti = project_param(segments[i].pa, segments[i].pb, q);
            segments[i].splits.push((node, ti));
            let tj = project_param(segments[j].pa, segments[j].pb, q);
            segments[j].splits.push((node, tj));
        }
    }

    // intersection splitting can grow the node count quadratically; bail
    // before the later passes turn a click into a freeze
    if g.store.nodes.len() > o.max_boundary_segments * 4 { return None; }

    // T-junction broad phase: segments go into the cells along their path
    // grown by `eps`; the cell size scales with the scene so even a
    // scene-spanning segment walks a bounded number of cells
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for s in &segments { min_x = min_x.min(s.bx[0]); min_y = min_y.min(s.bx[1]); max_x = max_x.max(s.bx[2]); max_y = max_y.max(s.bx[3]); }
    let scene_span = (max_x - min_x).max(max_y - min_y).max(0.);
    let seg_cell = (eps * 2.).max(scene_span / 128.);
    let mut seg_grid: FxHashMap<(i64, i64), Vec<usize>> = FxHashMap::default();
    for (i, s) in segments.iter().enumerate() {
        for_each_cell_along_segment(s.pa, s.pb, eps, seg_cell, |cx, cy| seg_grid.entry((cx, cy)).or_default().push(i));
    }

    // T-junctions: split segments passing within `eps` of a node. Tight on
    // purpose (an edge routed through an off-stroke node bends the shape);
    // wider gaps are the bridging pass's. A node only tests its own cell:
    // the eps-grown insertion puts every segment within `eps` there.
    for n in 0..g.store.nodes.len() {
        let q = g.store.nodes[n];
        let Some(bucket) = seg_grid.get(&((q[0] / seg_cell).floor() as i64, (q[1] / seg_cell).floor() as i64)) else { continue };
        for &i in bucket {
            let s = &mut segments[i];
            if n == s.a || n == s.b { continue; }
            let t = project_param(s.pa, s.pb, q);
            if t <= 0. || t >= 1. { continue; }
            if distance_to_line_segment(q, [s.pa, s.pb]) <= eps { s.splits.push((n, t)); }
        }
    }

    // atomic edges
    for s in &segments {
        let mut ordered: Vec<(usize, f64)> = vec![];
        for &(node, t) in &s.splits { if !ordered.iter().any(|&(n, _)| n == node) { ordered.push((node, t)) } }
        ordered.sort_by(|a, b| a.1.total_cmp(&b.1));
        for k in 0..ordered.len().saturating_sub(1) { g.add_edge(ordered[k].0, ordered[k + 1].0, s.element); }
    }

    // nothing usable: not an error, just no enclosed region
    if g.edge_set.is_empty() { return Some(vec![]); }

    // Bridging pass: close visual gaps up to `gap_tolerance`. Each dangling
    // end (degree-1 node; boundaries are single-pass paths, so stroke ends
    // are exactly those) gets a short connector EDGE to the nearest node or
    // to a point ON a nearby edge (split at the projection). Existing
    // vertices never move, so a generous radius can't distort the shape.
    let bridge_radius = eps.max(o.gap_tolerance);
    let loose_ends: Vec<usize> = g.order.iter().copied().filter(|&n| g.is_dangling_end(n)).collect();
    if !loose_ends.is_empty() {
        // spatial hash of live edges, updated as bridging splits and adds
        // edges; cells at least `bridge_radius` wide so an edge within the
        // radius lies in the 3x3 neighbourhood, and the longest axis kept to
        // ~128 cells. Removed edges are filtered on lookup via `edge_set`.
        let edge_cell = bridge_radius.max(scene_span / 128.).max(1.);
        let mut edge_grid: FxHashMap<(i64, i64), Vec<(usize, usize)>> = FxHashMap::default();
        let insert_live_edge = |grid: &mut FxHashMap<(i64, i64), Vec<(usize, usize)>>, nodes: &[Point], u: usize, v: usize| {
            for_each_cell_along_segment(nodes[u], nodes[v], 0., edge_cell, |cx, cy| grid.entry((cx, cy)).or_default().push((u, v)));
        };
        for &(u, v) in &g.edge_list { insert_live_edge(&mut edge_grid, &g.store.nodes, u, v); }

        for loose in loose_ends {
            // skip ends an earlier bridge closed
            if !g.is_dangling_end(loose) { continue; }
            let p = g.store.nodes[loose];
            let neighbours = g.neighbours(loose).to_vec();

            // nearest non-adjacent node in the radius; closer than `eps` is
            // the same point (and `add_edge` refuses it anyway)
            let (mut best_node, mut best_node_d) = (None, f64::INFINITY);
            g.store.for_each_in_radius(p, bridge_radius, |n| {
                if n == loose || neighbours.contains(&n) { return; }
                let d = point_distance(p, g.store.nodes[n]);
                if d >= eps && d <= bridge_radius && d < best_node_d { best_node_d = d; best_node = Some(n); }
            });

            // nearest edge not incident to the loose end whose interior it
            // projects onto, within the radius
            let (mut best_edge, mut best_edge_d, mut best_edge_t) = (None, f64::INFINITY, 0.);
            let (lcx, lcy) = ((p[0] / edge_cell).floor() as i64, (p[1] / edge_cell).floor() as i64);
            // an edge spans cells, so it can show up in several buckets
            let mut seen: FxHashSet<(usize, usize)> = FxHashSet::default();
            for dcx in -1..=1 {
                for dcy in -1..=1 {
                    let Some(bucket) = edge_grid.get(&(lcx + dcx, lcy + dcy)) else { continue };
                    for &(u, v) in bucket {
                        let key = edge_key(u, v);
                        if !seen.insert(key) { continue; }
                        if !g.edge_set.contains(&key) || u == loose || v == loose { continue; }
                        let (eu, ev) = (g.store.nodes[u], g.store.nodes[v]);
                        let t = project_param(eu, ev, p);
                        if t <= 0. || t >= 1. { continue; }
                        let d = distance_to_line_segment(p, [eu, ev]);
                        if d <= bridge_radius && d < best_edge_d { best_edge_d = d; best_edge = Some((u, v)); best_edge_t = t; }
                    }
                }
            }

            // every node gets a source at creation; the fallback is defensive
            let bridge_element = node_element.get(&loose).copied().unwrap_or(segments[0].element);
            if let Some((u, v)) = best_edge && best_edge_d < best_node_d {
                // split the edge at the projection (a point ON the stroke)
                let proj = g.store.get_or_create(point_at_param(g.store.nodes[u], g.store.nodes[v], best_edge_t));
                if proj == u || proj == v {
                    // merged into an endpoint: a plain node bridge
                    g.add_edge(loose, proj, bridge_element);
                    insert_live_edge(&mut edge_grid, &g.store.nodes, loose, proj);
                } else {
                    node_element.entry(proj).or_insert_with(|| g.edge_to_elements.get(&edge_key(u, v)).and_then(|o| o.first().copied()).unwrap_or(bridge_element));
                    let owners = g.unlink(u, v).unwrap_or_else(|| vec![bridge_element]);
                    for owner in owners { g.add_edge(u, proj, owner); g.add_edge(proj, v, owner); }
                    insert_live_edge(&mut edge_grid, &g.store.nodes, u, proj);
                    insert_live_edge(&mut edge_grid, &g.store.nodes, proj, v);
                    g.add_edge(loose, proj, bridge_element);
                    insert_live_edge(&mut edge_grid, &g.store.nodes, loose, proj);
                }
            } else if let Some(n) = best_node {
                g.add_edge(loose, n, bridge_element);
                insert_live_edge(&mut edge_grid, &g.store.nodes, loose, n);
            }
        }
    }

    // connected components of the final graph (bridges included: a bridged
    // island shares its component and can't become a hole)
    let mut component_of: FxHashMap<usize, usize> = FxHashMap::default();
    let mut components = 0;
    for &start in &g.order {
        if component_of.contains_key(&start) { continue; }
        let mut stack = vec![start];
        component_of.insert(start, components);
        while let Some(node) = stack.pop() {
            for &n in g.neighbours(node) {
                if let std::collections::hash_map::Entry::Vacant(e) = component_of.entry(n) { e.insert(components); stack.push(n); }
            }
        }
        components += 1;
    }

    // outgoing half-edges sorted by angle around each node
    let nodes = &g.store.nodes;
    let angle_of = |from: usize, to: usize| (nodes[to][1] - nodes[from][1]).atan2(nodes[to][0] - nodes[from][0]);
    let mut sorted_out: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
    let mut position_of: FxHashMap<(usize, usize), usize> = FxHashMap::default();
    for &node in &g.order {
        let mut unique: Vec<usize> = vec![];
        for &n in g.neighbours(node) { push_unique(&mut unique, n) }
        unique.sort_by(|&p, &q| angle_of(node, p).total_cmp(&angle_of(node, q)));
        for (i, &n) in unique.iter().enumerate() { position_of.insert((node, n), i); }
        sorted_out.insert(node, unique);
    }

    // walk half-edges into face rings
    let mut visited: FxHashSet<(usize, usize)> = FxHashSet::default();
    let mut faces = vec![];
    let max_steps = g.edge_set.len() * 2 + 4;
    for &node in &g.order {
        for &first in g.neighbours(node) {
            if visited.contains(&(node, first)) { continue; }
            let mut ring: Vec<usize> = vec![];
            let (mut from, mut to) = (node, first);
            let mut steps = 0;
            while steps <= max_steps {
                steps += 1;
                visited.insert((from, to));
                ring.push(from);
                let outs = &sorted_out[&to];
                let twin = position_of[&(to, from)];
                // the next edge is the one immediately clockwise of the twin
                let next = outs[(twin + outs.len() - 1) % outs.len()];
                from = to;
                to = next;
                if from == node && to == first { break; }
            }
            if ring.len() >= 3 {
                let mut contributors = vec![];
                for k in 0..ring.len() {
                    if let Some(owners) = g.edge_to_elements.get(&edge_key(ring[k], ring[(k + 1) % ring.len()])) {
                        for &id in owners { push_unique(&mut contributors, id) }
                    }
                }
                faces.push(Face { ring: ring.iter().map(|&i| nodes[i]).collect(), contributors, component_id: component_of.get(&node).copied().unwrap_or(usize::MAX) });
            }
        }
    }
    Some(faces)
}

/// The selected face and the island contours to punch out of it.
struct FaceSelection { face: usize, holes: Vec<usize> }

/// `selectFaceFromArrangement`: the smallest bounded face containing the
/// point, and its holes: each other component's outside contour lying inside
/// it, outermost ones only (an island in an island already sits in a hole).
fn select_face_from_arrangement(faces: &[Face], point: Point, o: &BucketFillOptions) -> Option<FaceSelection> {
    if faces.is_empty() { return None; }
    // The walk ("next = immediately clockwise of the twin", y down) traces
    // every BOUNDED face with negative shoelace area and every component's
    // outside contour with positive area. Decide by this sign alone, never
    // by size: the outermost outline's interior and outside contour tie on
    // |area|, which made hole detection depend on element order.
    let outer_sign = 1.;
    // negated: polygon_signed_area is CCW-positive
    let area: Vec<f64> = faces.iter().map(|f| -polygon_signed_area(&f.ring, 0.)).collect();

    let (mut best, mut best_area) = (None, f64::INFINITY);
    for (i, f) in faces.iter().enumerate() {
        if sign(area[i]) == outer_sign { continue; }
        let abs = area[i].abs();
        if abs < o.min_area || !polygon_includes_point_non_zero(point, &f.ring) { continue; }
        if abs < best_area { best_area = abs; best = Some(i); }
    }
    let selected = best?;
    let sel = &faces[selected];

    let islands: Vec<usize> = (0..faces.len()).filter(|&i| {
        let f = &faces[i];
        f.component_id != sel.component_id
            // a component's outside contour has the unbounded orientation
            && sign(area[i]) == outer_sign && area[i].abs() >= o.min_area
            // defensive: the click face never sits in one of its own holes
            && !polygon_includes_point_non_zero(point, &f.ring)
            // components never cross, so one vertex decides containment
            && polygon_includes_point_non_zero(f.ring[0], &sel.ring)
    }).collect();
    let holes = islands.iter().copied().filter(|&h| !islands.iter().any(|&other| other != h && polygon_includes_point_non_zero(faces[h].ring[0], &faces[other].ring))).collect();
    Some(FaceSelection { face: selected, holes })
}

// simplification

fn dedupe_consecutive(pts: &[Point], eps: f64) -> Vec<Point> {
    let mut out: Vec<Point> = vec![];
    for &p in pts { if out.last().is_none_or(|&l| point_distance(l, p) >= eps) { out.push(p) } }
    while out.len() > 1 && point_distance(out[0], out[out.len() - 1]) < eps { out.pop(); }
    out
}

fn remove_collinear(pts: Vec<Point>, tolerance: f64) -> Vec<Point> {
    if pts.len() <= 3 { return pts; }
    let mut out: Vec<Point> = vec![];
    for i in 0..pts.len() {
        let prev = out.last().copied().unwrap_or(pts[pts.len() - 1]);
        let next = pts[(i + 1) % pts.len()];
        if perpendicular_distance(pts[i], prev, next) >= tolerance { out.push(pts[i]); }
    }
    if out.len() >= 3 { out } else { pts }
}

/// `simplifyRing`: an open ring under a point budget; None when it collapses
/// below a triangle or can't fit.
fn simplify_ring(ring: &[Point], o: &BucketFillOptions, budget: usize) -> Option<Vec<Point>> {
    let pts = dedupe_consecutive(ring, o.snap_epsilon);
    if pts.len() < 3 { return None; }
    // RDP with the freedraw renderer's tolerance, escalating to fit the cap
    let mut tolerance = 0.75;
    let mut simplified = simplify(&pts, tolerance);
    while simplified.len() > budget && tolerance < 1e6 { tolerance *= 2.; simplified = simplify(&pts, tolerance); }
    if simplified.len() > budget { return None; }
    let simplified = remove_collinear(simplified, 0.05);
    (simplified.len() >= 3).then_some(simplified)
}

/// `spliceHoleIntoRing`: a zero-width "keyhole": walk the ring to the
/// attachment vertex, bridge to the hole, go round it, and bridge back along
/// the same edge. The hole winds opposite to the ring (even-odd doesn't care;
/// nonzero then works too).
fn splice_hole_into_ring(ring: &[Point], hole: &[Point]) -> Vec<Point> {
    let same = sign(polygon_signed_area(hole, 0.)) == sign(polygon_signed_area(ring, 0.));
    let oriented: Vec<Point> = if same { hole.iter().rev().copied().collect() } else { hole.to_vec() };
    // shortest bridge, so the (invisible) channel never spans the region
    let (mut bi, mut bj, mut bd) = (0, 0, f64::INFINITY);
    for (i, &r) in ring.iter().enumerate() {
        for (j, &h) in oriented.iter().enumerate() {
            let d = point_distance(r, h);
            if d < bd { bd = d; bi = i; bj = j; }
        }
    }
    let mut out = ring[..=bi].to_vec();
    // the full hole loop, ending back on its attachment vertex
    for k in 0..=oriented.len() { out.push(oriented[(bj + k) % oriented.len()]); }
    out.push(ring[bi]);
    out.extend_from_slice(&ring[bi + 1..]);
    out
}

/// `finalizePolygon`: simplify the ring and each hole (separately, so the
/// bridges stay zero-width), splice the holes in, and close the result.
/// Returns the indices of the holes spliced; holes that don't fit the point
/// budget are dropped (the island is painted over). None: no valid ring.
fn finalize_polygon(outer: &[Point], holes: &[&[Point]], o: &BucketFillOptions) -> Option<(Vec<Point>, Vec<usize>)> {
    let mut ring = simplify_ring(outer, o, o.max_generated_points)?;
    // largest first, so a tight budget drops the least visible islands
    let mut by_area: Vec<usize> = (0..holes.len()).collect();
    by_area.sort_by(|&a, &b| polygon_area(holes[b], 0.).total_cmp(&polygon_area(holes[a], 0.)));
    let mut spliced = vec![];
    for i in by_area {
        // a spliced hole costs its points + 2 bridge duplicates
        let budget = o.max_generated_points as isize - ring.len() as isize - 2;
        if budget < 3 { break; }
        let Some(hole) = simplify_ring(holes[i], o, budget as usize) else { continue };
        ring = splice_hole_into_ring(&ring, &hole);
        spliced.push(i);
    }
    // close exactly once
    ring.push(ring[0]);
    Some((ring, spliced))
}

// public API

/// `computeBucketFillPolygon`. `elements` in z-order; deleted ones are
/// skipped.
pub fn compute_bucket_fill_polygon(point: Point, elements: &[Element], map: &dyn ElementsMap, o: &BucketFillOptions) -> Result<BucketFillGeometry, BucketFillFailureReason> {
    use BucketFillFailureReason::*;
    let elements: Vec<&Element> = elements.iter().filter(|e| !e.is_deleted).collect();
    let bounds: Vec<Bounds> = elements.iter().map(|e| get_element_bounds(e, map, false)).collect();

    // 1. the owner: the fast common case. Without one (regions of open
    // lines, outlines whose hit test fails) the owner-less fallback below
    // builds the arrangement from everything near the click.
    let owner = find_owner(point, &elements, map);

    // 2+3. boundary segments within `candidate`, tagged with their element
    // and clipped to their visible parts (only what the user sees can stop a
    // fill). None when over the segment cap.
    let collect_segments = |candidate: Bounds, primary: Option<usize>| -> Option<Vec<SourceSegment>> {
        let in_range = |i: usize| do_bounds_intersect(Some(candidate), Some(bounds[i]));
        let boundaries = (0..elements.len()).filter(|&i| Some(i) != primary && is_eligible_boundary(elements[i]) && in_range(i));
        // the opaque elements hiding outlines beneath them, existing fills
        // included
        let coverers: Vec<usize> = (0..elements.len()).filter(|&i| renders_opaque_fill(elements[i]) && in_range(i)).collect();
        let mut raw: Vec<SourceSegment> = vec![];
        let collect = |i: usize, raw: &mut Vec<SourceSegment>| {
            let e = elements[i];
            let above: Vec<&Element> = coverers.iter().filter(|&&c| c != i && c > i).map(|&c| elements[c]).collect();
            // half the stroke still renders when its centerline is on a
            // coverer's edge: never treat that band as hidden
            let clip_margin = o.snap_epsilon.max(e.stroke_width / 2.).max(BUCKET_FILL_COVER_MARGIN);
            let mut segments = if e.is_line() { line_element_ideal_segments(e, map) } else if e.is_freedraw() { freedraw_ideal_segments(e, map) } else { get_element_line_segments(e, map) };
            // freedraw and non-polygon line loops render closed once their
            // ends are within LINE_CONFIRM_THRESHOLD (isPathALoop, the
            // renderer's own rule, not gap_tolerance): bridge that gap
            if (e.is_freedraw() || (e.is_line() && !e.is_line_polygon())) && is_path_a_loop(e.points().unwrap_or(&[]), 1.) && !segments.is_empty() {
                let (first, last) = (segments[0][0], segments[segments.len() - 1][1]);
                if point_distance(first, last) >= o.snap_epsilon { segments.push([last, first]); }
            }
            for s in segments {
                // the budget is enforced WHILE collecting, before the costly
                // clipping of a huge scene
                if raw.len() > o.max_boundary_segments { return; }
                // sub-epsilon segments stay (see build_faces); only true
                // zero-length ones are noise
                if segment_length(s) == 0. { continue; }
                if above.is_empty() { raw.push(SourceSegment { segment: s, element: i }); continue; }
                for seg in clip_segment_to_visible(s[0], s[1], &above, map, o.snap_epsilon, clip_margin) { raw.push(SourceSegment { segment: seg, element: i }); }
            }
        };
        for i in primary.into_iter().chain(boundaries) {
            if raw.len() > o.max_boundary_segments { break; }
            collect(i, &mut raw);
        }
        (raw.len() <= o.max_boundary_segments).then_some(raw)
    };

    // Err(()) = too complex
    let build_and_select = |raw: &[SourceSegment]| -> Result<Option<(Vec<Face>, FaceSelection)>, ()> {
        let faces = build_faces(raw, o).ok_or(())?;
        Ok(select_face_from_arrangement(&faces, point, o).map(|s| (faces, s)))
    };

    // 4. the face under the click
    let (faces, selection) = if let Some(oi) = owner {
        let pad = o.gap_tolerance + 2. + elements[oi].stroke_width.max(1.);
        let raw = collect_segments(expand_bounds(bounds[oi], pad), Some(oi)).ok_or(TooComplex)?;
        build_and_select(&raw).map_err(|_| TooComplex)?.ok_or(OpenRegion)?
    } else {
        // Owner-less fallback: an expanding box around the click. A face is
        // final once its ring stays clear of the box frontier (anything that
        // could still subdivide it meets the box and is included); a ring on
        // the frontier may miss far boundaries, so grow and retry.
        let total_eligible = elements.iter().filter(|e| is_eligible_boundary(e)).count();
        if total_eligible == 0 { return Err(NoOwner); }
        let mut radius = o.fallback_search_radius;
        let mut found = None;
        for attempt in 0..4 {
            let bx = [point[0] - radius, point[1] - radius, point[0] + radius, point[1] + radius];
            radius *= 2.;
            let in_range = (0..elements.len()).filter(|&i| is_eligible_boundary(elements[i]) && do_bounds_intersect(Some(bx), Some(bounds[i]))).count();
            // everything eligible is in range: this box's result is FINAL (a
            // bigger one rebuilds the same arrangement)
            let is_final = attempt == 3 || in_range == total_eligible;
            // empty here: the region may lie farther out, keep growing
            if in_range == 0 { continue; }
            // the fallback is speculative: never toast on its failures, the
            // segment cap included
            let raw = collect_segments(bx, None).ok_or(NoOwner)?;
            let selected = build_and_select(&raw).map_err(|_| NoOwner)?;
            if let Some((faces, s)) = selected {
                let t = o.gap_tolerance;
                if is_final || faces[s.face].ring.iter().all(|p| p[0] > bx[0] + t && p[1] > bx[1] + t && p[0] < bx[2] - t && p[1] < bx[3] - t) {
                    found = Some((faces, s));
                    break;
                }
            }
            // nothing more can come into range
            if is_final { break; }
        }
        // no enclosed region: silent like no_owner, open canvas shouldn't nag
        found.ok_or(NoOwner)?
    };
    let face = &faces[selection.face];
    let holes: Vec<&Face> = selection.holes.iter().map(|&h| &faces[h]).collect();

    // 5. simplify and validate. A keyhole ring's signed area is the NET
    // filled area, which is what the size check should measure.
    let hole_rings: Vec<&[Point]> = holes.iter().map(|h| h.ring.as_slice()).collect();
    let (scene_points, spliced) = finalize_polygon(&face.ring, &hole_rings, o).ok_or(InvalidPolygon)?;
    if polygon_area(&scene_points, 0.) < o.min_area { return Err(TooSmall); }

    // spliced islands bound the visible fill too
    let mut contributors = face.contributors.clone();
    for &i in &spliced { for &id in &holes[i].contributors { push_unique(&mut contributors, id) } }

    // 6. z-order, over ALL elements:
    // - ABOVE the topmost opaque element whose paint overlaps the region
    //   anywhere (so older paint can't poke through: the raster flood-fill
    //   outcome);
    // - otherwise BELOW the lowest element that must stay visible: every
    //   participant (islands whose hole was dropped included: the fill paints
    //   over them, so staying below is what keeps them visible) and any
    //   visible mark inside the region (a crossing stroke would already be a
    //   participant, so center + path samples catch the rest; even-odd
    //   containment, so marks in a keyhole hole don't count).
    // When they conflict, above-the-coverer wins: a mark under opaque paint
    // was mostly hidden already, paint poking through reads as a failed fill.
    let mut participants: FxHashSet<usize> = contributors.iter().copied().collect();
    participants.extend(owner);
    for h in &holes { participants.extend(h.contributors.iter().copied()); }

    let [rx1, ry1, rx2, ry2] = get_bounds_from_points(&scene_points, 0.);
    let outside = |[x1, y1, x2, y2]: Bounds| x2 < rx1 || x1 > rx2 || y2 < ry1 || y1 > ry2;
    let mark_inside_region = |i: usize| -> bool {
        let e = elements[i];
        let [x1, y1, x2, y2] = bounds[i];
        if outside(bounds[i]) { return false; }
        let mut samples = vec![[(x1 + x2) / 2., (y1 + y2) / 2.]];
        if (e.is_linear() || e.is_freedraw()) && let Some(pts) = e.points() {
            let center = element_center_point(e, map, 0., 0.);
            let step = (pts.len() / 8).max(1);
            for p in pts.iter().step_by(step) { samples.push(point_rotate_rads([e.x + p[0], e.y + p[1]], center, e.angle)); }
        }
        samples.iter().any(|&s| polygon_includes_point(s, &scene_points))
    };
    // whether the paint overlaps the region anywhere: sampled both ways
    // (outline in region, ring in element) plus the click itself
    let paint_overlaps_region = |i: usize| -> bool {
        let e = elements[i];
        if outside(bounds[i]) { return false; }
        if is_point_in_element(point, e, map) { return true; }
        let outline = get_element_line_segments(e, map);
        if outline.iter().step_by((outline.len() / 16).max(1)).any(|s| polygon_includes_point(s[0], &scene_points)) { return true; }
        scene_points.iter().step_by((scene_points.len() / 16).max(1)).any(|&p| is_point_in_element(p, e, map))
    };

    let (mut lowest_above, mut covering) = (None, None);
    for (i, &e) in elements.iter().enumerate() {
        // evaluated for EVERY element: an opaque one overlapping the region
        // away from the click is neither participant nor sampled mark
        if renders_opaque_fill(e) && paint_overlaps_region(i) { covering = Some(i); }
        if lowest_above.is_none() && (participants.contains(&i) || (renders_any_mark(e) && mark_inside_region(i))) { lowest_above = Some(i); }
    }
    // a face always has contributors, so the fallback is defensive only
    let insertion = match covering {
        Some(c) => BucketFillInsertion { placement: Placement::Above, element_id: elements[c].id.clone() },
        None => BucketFillInsertion { placement: Placement::Below, element_id: elements[lowest_above.unwrap_or(elements.len() - 1)].id.clone() },
    };

    Ok(BucketFillGeometry {
        owner_id: owner.map(|i| elements[i].id.clone()),
        boundary_element_ids: contributors.iter().filter(|&&i| Some(i) != owner).map(|&i| elements[i].id.clone()).collect(),
        scene_points,
        insertion,
    })
}

/// `isRestylableFill`: whether the clicked element is a fill to restyle in
/// place rather than stack a copy on. Fill-compatible by shape, and the
/// region's net area and bounds must match it: otherwise a click in a shape
/// drawn ON a fill, or in a since-subdivided part of one, would recolor the
/// old fill instead of making a new one.
pub fn is_restylable_fill(hit: &Element, scene_points: &[Point], map: &dyn ElementsMap) -> bool {
    if !is_bucket_fill_compatible(hit) { return false; }
    let center = element_center_point(hit, map, 0., 0.);
    let ring: Vec<Point> = hit.points().unwrap_or(&[]).iter().map(|p| point_rotate_rads([hit.x + p[0], hit.y + p[1]], center, hit.angle)).collect();
    // same region? net areas (keyhole bridges cancel) and bounds agree
    let (fill_area, region_area) = (polygon_area(&ring, 0.), polygon_area(scene_points, 0.));
    let same_area = (fill_area - region_area).abs() <= 0.05 * fill_area.max(region_area);
    let a = get_bounds_from_points(&ring, 0.);
    let b = get_bounds_from_points(scene_points, 0.);
    let t = BUCKET_FILL_REGION_MATCH_TOLERANCE;
    let same_bounds = (0..4).all(|k| (a[k] - b[k]).abs() <= t);
    same_area && same_bounds
}

// App.bucketFill.ts

/// `BUCKET_FILL_BACKGROUND_PICKS` (common/src/colors.ts): white, then the
/// palette's red, green, blue and yellow at the default background shade.
pub const BUCKET_FILL_BACKGROUND_PICKS: [&str; 5] = ["#ffffff", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];
/// `BUCKET_FILL_KEYBOARD_COLOR_PICKS`: the picks without white.
pub const BUCKET_FILL_KEYBOARD_COLOR_PICKS: [&str; 4] = ["#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];

/// `getBucketFillBackgroundColor`: the shared background color, green when
/// it's transparent (the tool's picker has no transparent, but the generic
/// shape picker can leave it there). No dark-mode filter: the renderer
/// applies the theme.
pub fn get_bucket_fill_background_color(bg: &str) -> String {
    if is_transparent(bg) { BUCKET_FILL_BACKGROUND_PICKS[2].into() } else { bg.into() }
}

/// `cycleBackgroundColor`: the keyboard pick after the effective color (the
/// first one when it isn't a pick).
pub fn next_bucket_fill_background_color(current: &str) -> String {
    let c = get_bucket_fill_background_color(current);
    let k = &BUCKET_FILL_KEYBOARD_COLOR_PICKS;
    let next = k.iter().position(|&p| p == c).map_or(0, |i| (i + 1) % k.len());
    k[next].into()
}

/// The style the fill takes from app state: `currentItemBackgroundColor`
/// (raw; the transparent fallback is applied here), `currentItemFillStyle`,
/// `currentItemOpacity`.
#[derive(Clone, Debug, PartialEq)]
pub struct BucketFillStyle { pub background_color: String, pub fill_style: FillStyle, pub opacity: f64 }

/// `restyle`'s no-op check: whether applying `style` changes `e`. The app
/// sets `background_color` (`get_bucket_fill_background_color`),
/// `fill_style` and `opacity` when it does.
pub fn restyle_needed(e: &Element, style: &BucketFillStyle) -> bool {
    !(e.background_color == get_bucket_fill_background_color(&style.background_color) && e.fill_style == style.fill_style && e.opacity == style.opacity)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BucketFillToast { TooComplex, NoRegion }

/// What a bucket click does, for the app to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum BucketFillOutcome {
    /// Insert `element` at `insert_at` (an index into the deleted-inclusive
    /// array; None: append), don't select it, keep the tool.
    New { element: Element, insert_at: Option<usize> },
    /// Restyle the element with this id (one undoable step).
    Restyle(String),
    Nothing,
    Toast(BucketFillToast),
}

/// `fill` (App.bucketFill.ts) without touching the scene. `hit` is
/// `getElementAtPosition` at the point; `top_frame_at_point` is
/// `getTopLayerFrameAtSceneCoords`, used by owner-less fills.
pub fn bucket_fill(point: Point, elements_including_deleted: &[Element], map: &dyn ElementsMap, hit: Option<&Element>, style: &BucketFillStyle, top_frame_at_point: Option<String>) -> BucketFillOutcome {
    let restyle = |e: &Element| if restyle_needed(e, style) { BucketFillOutcome::Restyle(e.id.clone()) } else { BucketFillOutcome::Nothing };
    let result = match compute_bucket_fill_polygon(point, elements_including_deleted, map, &DEFAULT_BUCKET_FILL_OPTIONS) {
        Ok(r) => r,
        Err(reason) => {
            // no region, but the click landed on paint (an orphaned fill, a
            // hand-drawn strokeless polygon): restyling it beats a toast
            if let Some(h) = hit && is_bucket_fill_compatible(h) { return restyle(h); }
            return match reason {
                BucketFillFailureReason::TooComplex => BucketFillOutcome::Toast(BucketFillToast::TooComplex),
                BucketFillFailureReason::OpenRegion | BucketFillFailureReason::TooSmall | BucketFillFailureReason::InvalidPolygon => BucketFillOutcome::Toast(BucketFillToast::NoRegion),
                // clicking empty canvas shouldn't nag
                BucketFillFailureReason::NoOwner => BucketFillOutcome::Nothing,
            };
        }
    };
    // re-clicking a filled region restyles instead of stacking a duplicate
    if let Some(h) = hit && is_restylable_fill(h, &result.scene_points, map) { return restyle(h); }

    let (width, height) = get_size_from_points(&result.scene_points);
    // linear elements are normalized so points[0] is [0, 0]
    let [ox, oy] = result.scene_points[0];
    let points: Vec<Point> = result.scene_points.iter().map(|p| [p[0] - ox, p[1] - oy]).collect();
    let owner = result.owner_id.as_deref().and_then(|id| map.get_element(id));
    // owner-less fills take their frame from the click and only a group
    // shared by every boundary
    let frame_id = match owner { Some(o) if o.is_frame_like() => Some(o.id.clone()), Some(o) => o.frame_id.clone(), None => top_frame_at_point };
    let group_ids = match owner {
        Some(o) => o.group_ids.clone(),
        None => result.boundary_element_ids.iter().filter_map(|id| map.get_element(id).map(|e| &e.group_ids))
            .fold(None, |common: Option<Vec<String>>, g| Some(match common { None => g.clone(), Some(c) => c.into_iter().filter(|x| g.contains(x)).collect() }))
            .unwrap_or_default(),
    };
    let element = new_linear_element(ElementOpts {
        x: ox, y: oy, width, height, stroke_color: "transparent".into(), background_color: get_bucket_fill_background_color(&style.background_color),
        fill_style: style.fill_style, stroke_width: 1., stroke_style: StrokeStyle::Solid, roughness: 0., roundness: None, opacity: style.opacity,
        frame_id, group_ids, ..Default::default()
    }, points, Some(true));
    // resolve the relative placement against the deleted-inclusive array
    let insert_at = elements_including_deleted.iter().position(|e| e.id == result.insertion.element_id)
        .map(|i| if result.insertion.placement == Placement::Above { i + 1 } else { i });
    BucketFillOutcome::New { element, insert_at }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::new_element::new_element;

    #[test]
    fn transparent_falls_back_to_green() {
        assert_eq!(get_bucket_fill_background_color("transparent"), "#b2f2bb");
        assert_eq!(get_bucket_fill_background_color("#a5d8ff"), "#a5d8ff");
    }

    #[test]
    fn cycle_order() {
        assert_eq!(next_bucket_fill_background_color("#ffc9c9"), "#b2f2bb");
        assert_eq!(next_bucket_fill_background_color("#b2f2bb"), "#a5d8ff");
        assert_eq!(next_bucket_fill_background_color("#a5d8ff"), "#ffec99");
        assert_eq!(next_bucket_fill_background_color("#ffec99"), "#ffc9c9");
        // transparent is green, so next is blue
        assert_eq!(next_bucket_fill_background_color("transparent"), "#a5d8ff");
        // white and anything else not a keyboard pick: the first
        assert_eq!(next_bucket_fill_background_color("#ffffff"), "#ffc9c9");
        assert_eq!(next_bucket_fill_background_color("#123456"), "#ffc9c9");
    }

    fn fill(bg: &str) -> Element {
        new_linear_element(ElementOpts { background_color: bg.into(), stroke_color: "transparent".into(), ..Default::default() },
            vec![[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., 0.]], Some(true))
    }

    #[test]
    fn restyle_no_op() {
        let style = BucketFillStyle { background_color: "transparent".into(), fill_style: FillStyle::Solid, opacity: 100. };
        assert!(!restyle_needed(&fill("#b2f2bb"), &style));
        assert!(restyle_needed(&fill("#ffc9c9"), &style));
        assert!(restyle_needed(&fill("#b2f2bb"), &BucketFillStyle { fill_style: FillStyle::Hachure, ..style.clone() }));
        assert!(restyle_needed(&fill("#b2f2bb"), &BucketFillStyle { opacity: 50., ..style }));
    }

    fn rect() -> Element { new_element(ElementType::Rectangle, ElementOpts { width: 100., height: 100., group_ids: vec!["g".into()], ..Default::default() }) }
    fn style() -> BucketFillStyle { BucketFillStyle { background_color: "#ffc9c9".into(), fill_style: FillStyle::Solid, opacity: 100. } }

    #[test]
    fn fill_creates_polygon_below_owner() {
        let els = vec![rect()];
        let BucketFillOutcome::New { element, insert_at } = bucket_fill([50., 50.], &els, &els, Some(&els[0]), &style(), None) else { panic!() };
        assert_eq!(insert_at, Some(0));
        assert!(is_bucket_fill_compatible(&element));
        assert_eq!((element.background_color.as_str(), element.stroke_width, element.roughness), ("#ffc9c9", 1., 0.));
        assert_eq!(element.group_ids, vec!["g".to_string()]);
        assert_eq!(element.points().unwrap()[0], [0., 0.]);
        assert!((polygon_area(element.points().unwrap(), 0.) - 10000.).abs() < 50.);
    }

    #[test]
    fn refill_restyles_or_does_nothing() {
        let r = rect();
        let els = vec![r.clone()];
        let BucketFillOutcome::New { element, .. } = bucket_fill([50., 50.], &els, &els, None, &style(), None) else { panic!() };
        let els = vec![element.clone(), r];
        assert_eq!(bucket_fill([50., 50.], &els, &els, Some(&element), &style(), None), BucketFillOutcome::Nothing);
        let blue = BucketFillStyle { background_color: "#a5d8ff".into(), ..style() };
        assert_eq!(bucket_fill([50., 50.], &els, &els, Some(&element), &blue, None), BucketFillOutcome::Restyle(element.id.clone()));
    }

    #[test]
    fn open_canvas_is_silent() {
        let els: Vec<Element> = vec![];
        assert_eq!(bucket_fill([5., 5.], &els, &els, None, &style(), None), BucketFillOutcome::Nothing);
    }
}
