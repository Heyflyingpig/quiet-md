// Goldens for crates/core/tests/board_autoshape.rs and board_embed.rs: the
// recognizer of Excalidraw `element/src/convertToShape.ts` (with the
// `math/src/pca.ts`, `polygon.ts` and `segment.ts` it uses) and the link
// rules of `element/src/embeddable.ts` @ 3a317b5, transcribed below with the
// types stripped and run on Node's own `URL`.
// usage: node autoshape_gen.cjs <out dir>   (writes autoshape.json, embed.json)
const fs = require("fs");
const path = require("path");

// ---- math (pca.ts, polygon.ts, segment.ts)
const PRECISION = 10e-5;
const vectorNormalize = (v) => { const m = Math.hypot(v[0], v[1]); return m === 0 ? [0, 0] : [v[0] / m, v[1] / m]; };
const vectorNormal = (v) => [v[1], -v[0]];
function centroid(points) { let cx = 0, cy = 0; for (const [x, y] of points) { cx += x; cy += y; } return [cx / points.length, cy / points.length]; }
function principalAxes(points) {
  const c = centroid(points);
  let m20 = 0, m02 = 0, m11 = 0;
  for (const [x, y] of points) { const dx = x - c[0], dy = y - c[1]; m20 += dx * dx; m02 += dy * dy; m11 += dx * dy; }
  m20 /= points.length; m02 /= points.length; m11 /= points.length;
  const trace = m20 + m02, diff = Math.hypot(m20 - m02, 2 * m11);
  const majorVariance = (trace + diff) / 2, minorVariance = (trace - diff) / 2;
  let major;
  if (Math.abs(m11) > Number.EPSILON) major = vectorNormalize([majorVariance - m02, m11]);
  else major = m20 >= m02 ? [1, 0] : [0, 1];
  return { centroid: c, major, minor: vectorNormal(major), majorVariance, minorVariance };
}
function principalCoords(points, axes, scale = 1) {
  const { centroid: c, major, minor } = axes;
  return points.map(([x, y]) => { const dx = x - c[0], dy = y - c[1]; return [(dx * major[0] + dy * major[1]) * scale, (dx * minor[0] + dy * minor[1]) * scale]; });
}
function orientPrincipalAxes(points, axes) {
  const u = principalCoords(points, axes).map(([uu]) => uu);
  if (skewness(u) <= 0) return axes;
  const major = [-axes.major[0], -axes.major[1]];
  return { ...axes, major, minor: vectorNormal(major) };
}
const elongation = (axes) => (axes.majorVariance > 0 ? axes.minorVariance / axes.majorVariance : 1);
function standardizedMoment(values, order) {
  const n = values.length; let mean = 0; for (const v of values) mean += v; mean /= n;
  let variance = 0, moment = 0;
  for (const v of values) { const d = v - mean; variance += d * d; moment += d ** order; }
  variance /= n; moment /= n;
  const sigma = Math.sqrt(variance);
  return sigma > Number.EPSILON ? moment / sigma ** order : 0;
}
const skewness = (v) => standardizedMoment(v, 3);
const kurtosis = (v) => standardizedMoment(v, 4);
const pointsEqual = (a, b, t = PRECISION) => Math.abs(a[0] - b[0]) < t && Math.abs(a[1] - b[1]) < t;
function polygonSignedArea(polygon, tolerance = PRECISION) {
  const pts = pointsEqual(polygon[0], polygon[polygon.length - 1], tolerance) ? polygon.slice(0, -1) : polygon;
  let sum = 0;
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) sum += pts[j][0] * pts[i][1] - pts[i][0] * pts[j][1];
  return sum / 2;
}
const polygonArea = (p, t = PRECISION) => Math.abs(polygonSignedArea(p, t));
function convexHull(points) {
  if (points.length < 3) return [...points];
  const sorted = [...points].sort((a, b) => (a[0] === b[0] ? a[1] - b[1] : a[0] - b[0]));
  const cross = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const half = (pts) => { const chain = []; for (const p of pts) { while (chain.length >= 2 && cross(chain[chain.length - 2], chain[chain.length - 1], p) <= 0) chain.pop(); chain.push(p); } chain.pop(); return chain; };
  const hull = [...half(sorted), ...half([...sorted].reverse())];
  return hull.length >= 3 ? hull : [...points];
}
function lineSegmentClosestParameter([x, y], [[x1, y1], [x2, y2]]) {
  const A = x - x1, B = y - y1, C = x2 - x1, D = y2 - y1;
  const dot = A * C + B * D, len_sq = C * C + D * D;
  let param = 0; if (len_sq !== 0) param = dot / len_sq;
  return Math.max(0, Math.min(1, param));
}
const distanceToLineSegment = (p, l) => { const t = lineSegmentClosestParameter(p, l); const q = [l[0][0] + t * (l[1][0] - l[0][0]), l[0][1] + t * (l[1][1] - l[0][1])]; return Math.hypot(q[0] - p[0], q[1] - p[1]); };
function getBoundsFromPoints(points) {
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const [x, y] of points) { minX = Math.min(minX, x); minY = Math.min(minY, y); maxX = Math.max(maxX, x); maxY = Math.max(maxY, y); }
  return [minX, minY, maxX, maxY];
}

// ---- convertToShape.ts
const RESAMPLE_N = 64, RECOGNITION_MIN_SCREEN_SIZE = 25, CLOSED_GAP_MAX_RATIO = 0.15, LINEAR_MAX_ELONGATION = 0.25, ARROWHEAD_ZONE_RATIO = 0.5,
  LINEAR_MAX_SHAFT_DEVIATION = 0.15, ARROW_MIN_SKEW = 0.3, CLOSED_SHAPE_MAX_DISTANCE = 1.5, TURN_WINDOW = 3;
function resample(pts, n) {
  let totalLen = 0;
  for (let i = 1; i < pts.length; i++) totalLen += Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]);
  const interval = totalLen / (n - 1);
  let accumulated = 0; const result = [pts[0]]; let prev = pts[0];
  for (let i = 1; i < pts.length; i++) {
    const curr = pts[i]; const segLen = Math.hypot(curr[0] - prev[0], curr[1] - prev[1]);
    if (accumulated + segLen >= interval) {
      let remaining = interval - accumulated;
      while (remaining <= segLen + 1e-10) {
        const t = remaining / segLen;
        const newPt = [prev[0] + t * (curr[0] - prev[0]), prev[1] + t * (curr[1] - prev[1])];
        result.push(newPt);
        if (result.length === n) return result;
        prev = newPt; accumulated = 0; remaining += interval;
      }
      accumulated = segLen - (remaining - interval);
    } else accumulated += segLen;
    prev = curr;
  }
  while (result.length < n) result.push(pts[pts.length - 1]);
  return result;
}
function shaftDeviationRatio(pts) {
  const start = pts[0]; let tip = start, tipDistance = 0;
  for (const p of pts) { const d = Math.hypot(p[0] - start[0], p[1] - start[1]); if (d > tipDistance) { tipDistance = d; tip = p; } }
  if (tipDistance === 0) return 0;
  const chord = [start, tip]; let maxDeviation = 0;
  for (const p of pts) { const tipDist = Math.hypot(p[0] - tip[0], p[1] - tip[1]); if (tipDist <= ARROWHEAD_ZONE_RATIO * tipDistance) continue; maxDeviation = Math.max(maxDeviation, distanceToLineSegment(p, chord)); }
  return maxDeviation / tipDistance;
}
function windowedTurns(pts) {
  const turns = [];
  for (let i = TURN_WINDOW; i < pts.length - TURN_WINDOW; i++) {
    const [ax, ay] = pts[i - TURN_WINDOW], [bx, by] = pts[i], [cx, cy] = pts[i + TURN_WINDOW];
    const v1x = bx - ax, v1y = by - ay, v2x = cx - bx, v2y = cy - by;
    turns.push(Math.abs(Math.atan2(v1x * v2y - v1y * v2x, v1x * v2x + v1y * v2y)));
  }
  return turns;
}
function cornerTurnShare(pts) {
  const turns = windowedTurns(pts); const total = turns.reduce((s, t) => s + t, 0);
  if (total === 0) return 0;
  const taken = new Array(turns.length).fill(false); let top4 = 0;
  for (let corner = 0; corner < 4; corner++) {
    let peak = -1, peakTurn = 0;
    for (let i = 0; i < turns.length; i++) if (!taken[i] && turns[i] > peakTurn) { peakTurn = turns[i]; peak = i; }
    if (peak < 0) break;
    for (let i = peak - TURN_WINDOW; i <= peak + TURN_WINDOW; i++) if (i >= 0 && i < turns.length && !taken[i]) { top4 += turns[i]; taken[i] = true; }
  }
  return top4 / total;
}
function extractFeatures(points) {
  const pts = resample(points, RESAMPLE_N);
  let pathLength = 0;
  for (let i = 1; i < pts.length; i++) pathLength += Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]);
  const gap = Math.hypot(pts[pts.length - 1][0] - pts[0][0], pts[pts.length - 1][1] - pts[0][1]);
  const axes = orientPrincipalAxes(pts, principalAxes(pts));
  const majorProjection = principalCoords(pts, axes).map(([u]) => u);
  const hull = convexHull(pts);
  const [minX, minY, maxX, maxY] = getBoundsFromPoints(pts);
  const boxArea = (maxX - minX) * (maxY - minY);
  return {
    gapRatio: pathLength > 0 ? gap / pathLength : 0, elongation: elongation(axes), majorSkew: skewness(majorProjection),
    hullFillRatio: boxArea > 0 ? polygonArea(hull) / boxArea : 0, cornerTurnShare: cornerTurnShare(pts),
    kurtosisProduct: kurtosis(pts.map(([x]) => x)) * kurtosis(pts.map(([, y]) => y)), shaftDeviationRatio: shaftDeviationRatio(pts),
  };
}
const PROTOS = [
  { type: "rectangle", hullFillRatio: 1, cornerTurnShare: 0.95, kurtosisProduct: 1.83 },
  { type: "diamond", hullFillRatio: 0.5, cornerTurnShare: 0.95, kurtosisProduct: 3.24 },
  { type: "ellipse", hullFillRatio: Math.PI / 4, cornerTurnShare: 0.55, kurtosisProduct: 2.25 },
];
function classifyClosedStroke(f) {
  let best = "freedraw", bestDistance = CLOSED_SHAPE_MAX_DISTANCE;
  for (const p of PROTOS) {
    const d = Math.hypot((f.hullFillRatio - p.hullFillRatio) / 0.2, (f.cornerTurnShare - p.cornerTurnShare) / 0.2, (f.kurtosisProduct - p.kurtosisProduct) / 0.7);
    if (d < bestDistance) { bestDistance = d; best = p.type; }
  }
  return best;
}
function classifyOpenStroke(f) {
  if (f.elongation > LINEAR_MAX_ELONGATION || f.shaftDeviationRatio > LINEAR_MAX_SHAFT_DEVIATION) return "freedraw";
  return Math.abs(f.majorSkew) >= ARROW_MIN_SKEW ? "arrow" : "line";
}
const classify = (f) => (f.gapRatio > CLOSED_GAP_MAX_RATIO ? classifyOpenStroke(f) : classifyClosedStroke(f));
function getArrowEndpoint(points, [minX, minY, maxX, maxY], start) {
  const w = maxX - minX, h = maxY - minY;
  if (w === 0 && h === 0) return points[points.length - 1];
  const per = [[minX, minY], [(minX + maxX) / 2, minY], [maxX, minY], [maxX, (minY + maxY) / 2], [maxX, maxY], [(minX + maxX) / 2, maxY], [minX, maxY], [minX, (minY + maxY) / 2]];
  let idealDist = -1, ideal = [maxX, maxY];
  for (const pp of per) { const d = Math.hypot(pp[0] - start[0], pp[1] - start[1]); if (d > idealDist) { idealDist = d; ideal = pp; } }
  let bestDist = Infinity, best = points[points.length - 1];
  for (const pt of points) { const d = Math.hypot(pt[0] - ideal[0], pt[1] - ideal[1]); if (d < bestDist) { bestDist = d; best = pt; } }
  return best;
}
function recognizeShape(points, previousIsArrow, zoom = 1) {
  const boundingBox = getBoundsFromPoints(points);
  const [minX, minY, maxX, maxY] = boundingBox;
  const maxDim = Math.max(maxX - minX, maxY - minY);
  if (points.length < 3 || maxDim * zoom < RECOGNITION_MIN_SCREEN_SIZE) return { type: "freedraw", boundingBox };
  const recognized = classify(extractFeatures(points));
  return { type: previousIsArrow && recognized !== "arrow" ? "freedraw" : recognized, boundingBox };
}

// ---- strokes (drawShape.test.tsx's helpers, plus noisy and other ones)
const mulberry = (seed) => { let v = seed >>> 0; return () => { v += 0x6d2b79f5; let n = v; n = Math.imul(n ^ (n >>> 15), n | 1); n ^= n + Math.imul(n ^ (n >>> 7), n | 61); return ((n ^ (n >>> 14)) >>> 0) / 4294967296; }; };
const rectanglePath = (x, y, w, h) => {
  const p = []; const s = 10;
  for (let i = x; i <= x + w; i += s) p.push([i, y]);
  for (let i = y; i <= y + h; i += s) p.push([x + w, i]);
  for (let i = x + w; i >= x; i -= s) p.push([i, y + h]);
  for (let i = y + h; i >= y; i -= s) p.push([x, i]);
  p.push([x, y]); return p;
};
const seg = (from, to, steps) => { const p = []; for (let i = 0; i <= steps; i++) p.push([from[0] + ((to[0] - from[0]) * i) / steps, from[1] + ((to[1] - from[1]) * i) / steps]); return p; };
const arrowPath = (x1, y1, x2, y2) => {
  const tip = [x2, y2]; const length = Math.hypot(x2 - x1, y2 - y1); const ux = (x2 - x1) / length, uy = (y2 - y1) / length;
  const hl = length * 0.3, ha = Math.PI / 6;
  const arm = (s) => [x2 - hl * (ux * Math.cos(ha) - s * uy * Math.sin(ha)), y2 - hl * (uy * Math.cos(ha) + s * ux * Math.sin(ha))];
  return [...seg([x1, y1], tip, 20), ...seg(tip, arm(1), 8), ...seg(arm(1), tip, 8), ...seg(tip, arm(-1), 8)];
};
const circlePath = (cx, cy, r) => { const p = []; for (let a = 0; a <= Math.PI * 2 + 0.1; a += 0.15) p.push([cx + Math.cos(a) * r, cy + Math.sin(a) * r]); return p; };
const ellipsePath = (cx, cy, rx, ry, n = 60) => { const p = []; for (let i = 0; i <= n; i++) { const a = (i / n) * Math.PI * 2; p.push([cx + Math.cos(a) * rx, cy + Math.sin(a) * ry]); } return p; };
const diamondPath = (cx, cy, w, h) => [...seg([cx, cy - h / 2], [cx + w / 2, cy], 12), ...seg([cx + w / 2, cy], [cx, cy + h / 2], 12).slice(1), ...seg([cx, cy + h / 2], [cx - w / 2, cy], 12).slice(1), ...seg([cx - w / 2, cy], [cx, cy - h / 2], 12).slice(1)];
const noisy = (pts, amp, seed) => { const r = mulberry(seed); return pts.map(([x, y]) => [x + (r() - 0.5) * amp, y + (r() - 0.5) * amp]); };
const zigzag = () => { const p = []; for (let i = 0; i <= 12; i++) p.push([100 + i * 20, i % 2 ? 100 : 160]); return p; };
const elbow = () => [...seg([100, 100], [300, 100], 20), ...seg([300, 100], [300, 300], 20).slice(1)];
const arc = () => { const p = []; for (let i = 0; i <= 30; i++) { const a = Math.PI * (i / 30); p.push([200 + Math.cos(a) * 100, 200 - Math.sin(a) * 100]); } return p; };
const triangle = () => [...seg([100, 300], [200, 100], 15), ...seg([200, 100], [300, 300], 15).slice(1), ...seg([300, 300], [100, 300], 15).slice(1)];
const overshootRect = () => [...rectanglePath(100, 100, 300, 160), [110, 100], [125, 102]];

const strokes = [
  ["rectangle", rectanglePath(100, 100, 200, 120)],
  ["rectangle tall", rectanglePath(50, 40, 80, 260)],
  ["rectangle noisy", noisy(rectanglePath(100, 100, 240, 150), 6, 1)],
  ["rectangle overshoot", overshootRect()],
  ["circle", circlePath(300, 300, 80)],
  ["ellipse wide", ellipsePath(200, 200, 160, 70)],
  ["ellipse noisy", noisy(ellipsePath(200, 200, 120, 90), 5, 2)],
  ["diamond", diamondPath(200, 200, 200, 160)],
  ["diamond noisy", noisy(diamondPath(200, 200, 220, 220), 5, 3)],
  ["arrow", arrowPath(100, 100, 400, 300)],
  ["arrow left", arrowPath(500, 200, 150, 220)],
  ["arrow short", arrowPath(100, 100, 140, 120)],
  ["line", seg([100, 100], [400, 400], 30)],
  ["line wobbly", noisy(seg([100, 300], [500, 280], 40), 4, 4)],
  ["zigzag", zigzag()],
  ["elbow", elbow()],
  ["arc", arc()],
  ["triangle", triangle()],
  ["tiny", [[100, 100], [105, 102], [110, 100], [108, 106]]],
  ["two points", [[0, 0], [100, 100]]],
];
const r6 = (v) => Math.round(v * 1e9) / 1e9;
const autoshape = strokes.map(([name, points]) => {
  const rec = recognizeShape(points, false, 1);
  const out = { name, points, type: rec.type, boundingBox: rec.boundingBox, afterArrow: recognizeShape(points, true, 1).type, zoomedOut: recognizeShape(points, false, 0.1).type };
  if (points.length >= 3) { const f = extractFeatures(points); out.features = Object.fromEntries(Object.entries(f).map(([k, v]) => [k, r6(v)])); }
  if (rec.type === "arrow") out.arrowEnd = getArrowEndpoint(points, rec.boundingBox, points[0]);
  return out;
});
const pca = [[[0, 0], [10, 1], [20, 3], [30, 2], [40, 5]], [[0, 0], [0, 10], [0, 20]], [[1, 1], [3, 7], [-2, 4], [5, -3], [0, 0], [9, 9]]].map((pts) => {
  const a = principalAxes(pts); const o = orientPrincipalAxes(pts, a);
  return { points: pts, centroid: a.centroid, major: a.major, majorVariance: a.majorVariance, minorVariance: a.minorVariance, orientedMajor: o.major, elongation: elongation(a),
    skewness: skewness(pts.map((p) => p[0])), kurtosis: kurtosis(pts.map((p) => p[1])), hullArea: polygonArea(convexHull(pts)) };
});

// ---- embeddable.ts (getEmbedLink without its cache; srcdocs left out)
const RE_YOUTUBE = /^(?:http(?:s)?:\/\/)?(?:www\.)?youtu(?:be\.com|\.be)\/(embed\/|watch\?v=|shorts\/|live\/|playlist\?list=|embed\/videoseries\?list=)?([a-zA-Z0-9_-]+)/;
const RE_VIMEO = /^(?:http(?:s)?:\/\/)?(?:(?:w){3}\.)?(?:player\.)?vimeo\.com\/(?:video\/)?([^?\s]+)(?:\?.*)?$/;
const RE_FIGMA = /^https:\/\/(?:www\.)?figma\.com/;
const RE_GH_GIST = /^https:\/\/gist\.github\.com\/([\w_-]+)\/([\w_-]+)/;
const RE_GH_GIST_EMBED = /^<script[\s\S]*?\ssrc=["'](https:\/\/gist\.github\.com\/.*?)\.js["']/i;
const RE_MSFORMS = /^(?:https?:\/\/)?forms\.microsoft\.com\//;
const RE_TWITTER = /(?:https?:\/\/)?(?:(?:w){3}\.)?(?:twitter|x)\.com\/[^/]+\/status\/(\d+)/;
const RE_TWITTER_EMBED = /^<blockquote[\s\S]*?\shref=["'](https?:\/\/(?:twitter|x)\.com\/[^"']*)/i;
const RE_VALTOWN = /^https:\/\/(?:www\.)?val\.town\/(v|embed)\/[a-zA-Z_$][0-9a-zA-Z_$]+\.[a-zA-Z_$][0-9a-zA-Z_$]+/;
const RE_GENERIC_EMBED = /^<(?:iframe|blockquote)[\s\S]*?\s(?:src|href)=["']([^"']*)["'][\s\S]*?>$/i;
const RE_GIPHY = /giphy.com\/(?:clips|embed|gifs)\/[a-zA-Z0-9]*?-?([a-zA-Z0-9]+)(?:[^a-zA-Z0-9]|$)/;
const RE_REDDIT = /^(?:http(?:s)?:\/\/)?(?:www\.)?reddit\.com\/r\/([a-zA-Z0-9_]+)\/comments\/([a-zA-Z0-9_]+)\/([a-zA-Z0-9_]+)\/?(?:\?[^#\s]*)?(?:#[^\s]*)?$/;
const RE_REDDIT_EMBED = /^<blockquote[\s\S]*?\shref=["'](https?:\/\/(?:www\.)?reddit\.com\/[^"']*)/i;
const RE_INSTAGRAM = /^(?:https?:\/\/)?(?:www\.)?instagram\.com\/(?:[\w.]+\/)?(p|reels?|tv)\/([\w-]+)/;
const parseYouTubeLikeTimestamp = (url) => {
  let timeParam;
  try { const u = new URL(url.startsWith("http") ? url : `https://${url}`); timeParam = u.searchParams.get("t") || u.searchParams.get("start"); }
  catch (e) { const m = url.match(/[?&#](?:t|start)=([^&#\s]+)/); timeParam = m?.[1]; }
  if (!timeParam) return 0;
  if (/^\d+$/.test(timeParam)) return parseInt(timeParam, 10);
  const m = timeParam.match(/^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$/);
  if (!m) return 0;
  const [, h = "0", mi = "0", s = "0"] = m;
  return parseInt(h) * 3600 + parseInt(mi) * 60 + parseInt(s);
};
const parseGoogleDriveVideoLink = (url) => {
  try {
    const u = new URL(url.startsWith("http") ? url : `https://${url}`);
    if (u.hostname.replace(/^www\./, "") !== "drive.google.com") return null;
    let fileId = null; const pm = u.pathname.match(/^\/file\/d\/([^/]+)(?:\/|$)/);
    if (pm?.[1]) fileId = pm[1]; else if (u.pathname === "/open" || u.pathname === "/uc") fileId = u.searchParams.get("id");
    if (!fileId || !/^[a-zA-Z0-9_-]+$/.test(fileId)) return null;
    const rk = u.searchParams.get("resourcekey"); const ts = parseYouTubeLikeTimestamp(u.toString());
    return { fileId, resourceKey: rk && /^[a-zA-Z0-9_-]+$/.test(rk) ? rk : undefined, timestamp: ts > 0 ? ts : undefined };
  } catch (e) { return null; }
};
const ALLOWED_DOMAINS = new Set(["youtube.com", "youtu.be", "vimeo.com", "player.vimeo.com", "drive.google.com", "figma.com", "link.excalidraw.com", "gist.github.com", "twitter.com", "x.com", "*.simplepdf.eu", "stackblitz.com", "val.town", "giphy.com", "reddit.com", "forms.microsoft.com", "instagram.com"]);
const ALLOW_SAME_ORIGIN = new Set(["youtube.com", "youtu.be", "vimeo.com", "player.vimeo.com", "drive.google.com", "figma.com", "twitter.com", "x.com", "*.simplepdf.eu", "stackblitz.com", "reddit.com", "forms.microsoft.com", "instagram.com"]);
const matchHostname = (url, allowed) => {
  try {
    const { hostname } = new URL(url); const bare = hostname.replace(/^www\./, "");
    if (allowed instanceof Set) { if (ALLOWED_DOMAINS.has(bare)) return bare; const w = bare.replace(/^([^.]+)/, "*"); if (ALLOWED_DOMAINS.has(w)) return w; return null; }
  } catch (e) {}
  return null;
};
const getEmbedLink = (link) => {
  if (!link) return null;
  const originalLink = link;
  const allowSameOrigin = ALLOW_SAME_ORIGIN.has(matchHostname(link, ALLOW_SAME_ORIGIN) || "");
  let type = "generic"; let ar = { w: 560, h: 840 };
  const yt = link.match(RE_YOUTUBE);
  if (yt?.[2]) {
    const st = parseYouTubeLikeTimestamp(originalLink); const time = st > 0 ? `&start=${st}` : ``; const portrait = link.includes("shorts");
    switch (yt[1]) {
      case "embed/": case "watch?v=": case "shorts/": link = `https://www.youtube.com/embed/${yt[2]}?enablejsapi=1${time}`; break;
      case "playlist?list=": case "embed/videoseries?list=": link = `https://www.youtube.com/embed/videoseries?list=${yt[2]}&enablejsapi=1${time}`; break;
      default: link = `https://www.youtube.com/embed/${yt[2]}?enablejsapi=1${time}`;
    }
    return { link, intrinsicSize: portrait ? { w: 315, h: 560 } : { w: 560, h: 315 }, type: "video", allowSameOrigin, error: false };
  }
  const vm = link.match(RE_VIMEO);
  if (vm?.[1]) { const t = vm[1]; return { link: `https://player.vimeo.com/video/${t}?api=1`, intrinsicSize: { w: 560, h: 315 }, type: "video", allowSameOrigin, error: !/^\d+$/.test(t) }; }
  const gd = parseGoogleDriveVideoLink(link);
  if (gd) {
    const sp = new URLSearchParams(); if (gd.resourceKey) sp.set("resourcekey", gd.resourceKey); if (gd.timestamp) sp.set("t", `${gd.timestamp}`);
    const s = sp.toString();
    return { link: `https://drive.google.com/file/d/${gd.fileId}/preview${s ? `?${s}` : ""}`, intrinsicSize: { w: 560, h: 315 }, type: "video", allowSameOrigin, error: false };
  }
  if (link.match(RE_FIGMA)) return { link: `https://www.figma.com/embed?embed_host=share&url=${encodeURIComponent(link)}`, intrinsicSize: { w: 550, h: 550 }, type: "generic", allowSameOrigin, error: false };
  const ig = link.match(RE_INSTAGRAM);
  if (ig) { const [, pt, sc] = ig; return { link: `https://www.instagram.com/${pt === "reels" ? "reel" : pt}/${sc}/embed/`, intrinsicSize: { w: 400, h: 720 }, type, allowSameOrigin, error: false }; }
  const vl = link.match(RE_VALTOWN);
  if (vl) return { link: vl[1] === "embed" ? vl[0] : vl[0].replace("/v", "/embed"), intrinsicSize: ar, type, allowSameOrigin, error: false };
  if (RE_MSFORMS.test(link) && !link.includes("embed=true")) link += link.includes("?") ? "&embed=true" : "?embed=true";
  if (RE_TWITTER.test(link)) return { link: null, intrinsicSize: { w: 480, h: 480 }, type: "document", allowSameOrigin, error: false };
  if (RE_REDDIT.test(link)) return { link: null, intrinsicSize: { w: 480, h: 480 }, type: "document", allowSameOrigin, error: false };
  if (RE_GH_GIST.test(link)) return { link: null, intrinsicSize: { w: 550, h: 720 }, type: "document", allowSameOrigin, error: false };
  return { link, intrinsicSize: ar, type, allowSameOrigin, error: false };
};
const maybeParseEmbedSrc = (str) => {
  const tw = str.match(RE_TWITTER_EMBED); if (tw && tw.length === 2) return tw[1];
  const rd = str.match(RE_REDDIT_EMBED); if (rd && rd.length === 2) return rd[1];
  const gi = str.match(RE_GH_GIST_EMBED); if (gi && gi.length === 2) return gi[1];
  if (RE_GIPHY.test(str)) return `https://giphy.com/embed/${RE_GIPHY.exec(str)[1]}`;
  const m = str.match(RE_GENERIC_EMBED); if (m && m.length === 2) return m[1];
  return str;
};
const urls = [
  "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "https://youtu.be/dQw4w9WgXcQ?t=120", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s", "https://www.youtube.com/shorts/dQw4w9WgXcQ?t=30",
  "https://www.youtube.com/live/dQw4w9WgXcQ?si=abc&t=30", "https://www.youtube.com/playlist?list=PLrAXtmRdnEQy1KbG5lbfgQ0-PKQY6FKYZ&t=60", "https://www.youtube.com/embed/videoseries?list=PLx",
  "youtube.com/watch?v=abc_DEF-1", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=abc", "https://www.youtube.com/watch?v=x&t=%31%30",
  "https://vimeo.com/123456", "https://player.vimeo.com/video/123456?h=abc", "https://vimeo.com/channels/staffpicks/123",
  "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz123456/view?resourcekey=0-abcdef123456&t=9", "https://drive.google.com/open?id=1AbC", "https://drive.google.com/uc?export=download&id=X_y-z",
  "https://www.figma.com/file/abc/Name?node-id=1%3A2&t=x y", "https://www.instagram.com/world_record_egg/p/BsOGulcndj-/", "https://instagram.com/reels/DSu-vbYDDlf/?igsh=MWQ1",
  "https://www.val.town/v/user.fn", "https://val.town/embed/user.fn", "https://forms.microsoft.com/r/abc", "https://forms.microsoft.com/r/abc?x=1",
  "https://twitter.com/user/status/123456", "https://x.com/u/status/9", "https://www.reddit.com/r/rust/comments/abc/title_here/", "https://gist.github.com/user/abcdef",
  "https://stackblitz.com/edit/x", "https://foo.simplepdf.eu/doc", "https://link.excalidraw.com/l/abc", "https://example.com/page", "https://WWW.YouTube.com/watch?v=abc",
  "http://user:pw@giphy.com:8080/gifs/funny-cat-AbC123", "mailto:a@b.c", "not a url", "",
];
const embedCodes = [
  `<blockquote class="twitter-tweet"><p>hi</p><a href="https://twitter.com/user/status/123?ref=x">x</a></blockquote>`,
  `<blockquote class="reddit-embed-bq" data-embed-height="316"><a href="https://www.reddit.com/r/a/comments/b/c/">c</a></blockquote>`,
  `<script src="https://gist.github.com/user/abc.js"></script>`,
  `<iframe src="https://giphy.com/embed/AbC123" width="480"></iframe>`,
  `https://giphy.com/gifs/funny-cat-AbC123`,
  `<iframe width="560" height="315" src="https://www.youtube.com/embed/x" frameborder="0"></iframe>`,
  `just text`,
];
const embed = {
  links: urls.map((u) => ({ url: u, embed: getEmbedLink(u), validated: !!(u && matchHostname(u, ALLOWED_DOMAINS)), timestamp: u ? parseYouTubeLikeTimestamp(u) : 0 })),
  codes: embedCodes.map((c) => ({ code: c, src: maybeParseEmbedSrc(c) })),
};

const dir = process.argv[2];
fs.writeFileSync(path.join(dir, "autoshape.json"), JSON.stringify({ strokes: autoshape, pca }));
fs.writeFileSync(path.join(dir, "embed.json"), JSON.stringify(embed, null, 0));
