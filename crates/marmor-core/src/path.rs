//! Curve paths (parity backlog C1, C3): Bezier splines with handles, curve primitives and
//! operations on paths.
//!
//! A path is a polyline `Vec<Vec3>`. A closed (cyclic) path repeats its first point at the end,
//! which is what `tube`, `sweep` and `extrude2d` read as a loop. Every function here returns a
//! new path and refuses input it cannot handle (too few points, non-finite numbers, a fillet or
//! an offset that would make the path cross itself) with a message instead of a broken result.

use crate::fmath::Fmath;
use crate::math::Vec3;
use std::f64::consts::PI;

/// Most points any path function returns (keeps scripts from building runaway polylines).
pub const MAX_PATH_POINTS: usize = 8192;

/// Relative tolerance under which two path points count as the same point.
const SAME_REL: f64 = 1e-9;

fn check_points(path: &[Vec3], what: &str, min: usize) -> Result<(), String> {
    if path.len() < min {
        return Err(format!("{what}: needs at least {min} path points (got {})", path.len()));
    }
    if let Some(i) = path.iter().position(|p| !p.is_finite()) {
        return Err(format!("{what}: path point {i} is not finite"));
    }
    Ok(())
}

fn check_len(out: Vec<Vec3>, what: &str) -> Result<Vec<Vec3>, String> {
    if out.len() > MAX_PATH_POINTS {
        return Err(format!("{what}: result has {} points (limit {MAX_PATH_POINTS}); lower segs or n", out.len()));
    }
    Ok(out)
}

/// Size scale of a path, for relative tolerances.
fn scale_of(path: &[Vec3]) -> f64 {
    let Some(&first) = path.first() else { return 1e-12 };
    let (mut lo, mut hi) = (first, first);
    for &p in path {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (hi - lo).len().fmax(1e-12)
}

/// Distance under which two points of `path` count as the same point (relative to its size,
/// with a floor relative to its coordinates so rounding noise on a tiny path is still merged).
fn same_tol(path: &[Vec3]) -> f64 {
    let mag = path.iter().map(|p| p.x.abs().fmax(p.y.abs()).fmax(p.z.abs())).fold(0.0, f64::fmax);
    SAME_REL * scale_of(path) + 1e-12 * mag
}

/// True when the path ends where it starts (a closed loop; the last point repeats the first).
pub fn is_closed(path: &[Vec3]) -> bool {
    path.len() >= 4 && (path[0] - path[path.len() - 1]).len() <= same_tol(path)
}

/// The distinct points of a path: a closed path without its repeated last point.
fn open_points(path: &[Vec3]) -> (Vec<Vec3>, bool) {
    if is_closed(path) {
        (path[..path.len() - 1].to_vec(), true)
    } else {
        (path.to_vec(), false)
    }
}

/// Repeat the first point at the end when `closed`.
fn close_if(mut pts: Vec<Vec3>, closed: bool) -> Vec<Vec3> {
    if closed {
        if let Some(&first) = pts.first() {
            pts.push(first);
        }
    }
    pts
}

/// Drop consecutive repeated points (they carry no direction).
fn dedup(path: Vec<Vec3>) -> Vec<Vec3> {
    let tol = same_tol(&path);
    let mut out: Vec<Vec3> = Vec::with_capacity(path.len());
    for p in path {
        if out.last().is_none_or(|q| (p - *q).len() > tol) {
            out.push(p);
        }
    }
    out
}

/// Total polyline length (a closed path includes its closing segment).
pub fn path_length(path: &[Vec3]) -> f64 {
    path.windows(2).map(|w| (w[1] - w[0]).len()).sum()
}

// ---------------------------------------------------------------------------------------------
// C1: Bezier splines with handles
// ---------------------------------------------------------------------------------------------

/// Blender's Bezier handle types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleType {
    /// Smooth handles computed from the neighbouring knots (Blender "Automatic").
    Auto,
    /// The handle points a third of the way to the neighbouring knot (Blender "Vector").
    Vector,
    /// The handle keeps its length but lines up with the other handle through the knot.
    Aligned,
    /// The handle is used exactly as given.
    Free,
}

impl HandleType {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Ok(Self::Auto),
            "vector" | "vec" => Ok(Self::Vector),
            "aligned" | "align" => Ok(Self::Aligned),
            "free" => Ok(Self::Free),
            other => Err(format!("unknown handle type '{other}' (auto, vector, aligned, free)")),
        }
    }
}

/// One Bezier knot: the point, optional handle positions and the type of each handle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BezierKnot {
    pub p: Vec3,
    pub left: Option<Vec3>,
    pub right: Option<Vec3>,
    pub left_type: HandleType,
    pub right_type: HandleType,
}

impl BezierKnot {
    /// A knot with automatic handles.
    pub fn auto(p: Vec3) -> Self {
        Self { p, left: None, right: None, left_type: HandleType::Auto, right_type: HandleType::Auto }
    }
    /// A knot with both handles given and used as they are.
    pub fn free(p: Vec3, left: Vec3, right: Vec3) -> Self {
        Self { p, left: Some(left), right: Some(right), left_type: HandleType::Free, right_type: HandleType::Free }
    }
}

/// Resolve every knot's (left, right) handle positions the way Blender does
/// (`BKE_nurb_handle_calc`): automatic handles from the neighbouring knots (scaled by Blender's
/// 2.5614 circle factor), vector handles a third of the way to the neighbour, aligned handles
/// turned to line up with the other handle (both aligned: along `right - left`), free handles
/// as given. An open spline's end knots see a mirrored neighbour, as in Blender.
pub fn bezier_handles(knots: &[BezierKnot], cyclic: bool) -> Result<Vec<(Vec3, Vec3)>, String> {
    let n = knots.len();
    if n < 2 {
        return Err(format!("spline: needs at least 2 knots (got {n})"));
    }
    for (i, k) in knots.iter().enumerate() {
        let finite = k.p.is_finite() && k.left.is_none_or(Vec3::is_finite) && k.right.is_none_or(Vec3::is_finite);
        if !finite {
            return Err(format!("spline: knot {i} is not finite"));
        }
        for (side, t, h) in [("left", k.left_type, k.left), ("right", k.right_type, k.right)] {
            if t == HandleType::Free && h.is_none() {
                return Err(format!("spline: knot {i} has a free {side} handle but no handle point; give (p, left, right)"));
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let k = knots[i];
        let p2 = k.p;
        let prev = if i > 0 { Some(knots[i - 1].p) } else if cyclic { Some(knots[n - 1].p) } else { None };
        let next = if i + 1 < n { Some(knots[i + 1].p) } else if cyclic { Some(knots[0].p) } else { None };
        let (p1, p3) = match (prev, next) {
            (Some(a), Some(b)) => (a, b),
            (None, Some(b)) => (p2 * 2.0 - b, b),
            (Some(a), None) => (a, p2 * 2.0 - a),
            (None, None) => (p2, p2),
        };
        let dvec_a = p2 - p1;
        let dvec_b = p3 - p2;
        let len_a = if dvec_a.len() > 0.0 { dvec_a.len() } else { 1.0 };
        let len_b = if dvec_b.len() > 0.0 { dvec_b.len() } else { 1.0 };
        let tvec = dvec_b / len_b + dvec_a / len_a;
        let tl = tvec.len() * 2.5614;
        let auto_l = if tl > 0.0 { p2 - tvec * (len_a / tl) } else { p2 };
        let auto_r = if tl > 0.0 { p2 + tvec * (len_b / tl) } else { p2 };
        let base = |t: HandleType, given: Option<Vec3>, auto: Vec3, vector: Vec3| match t {
            HandleType::Auto => auto,
            HandleType::Vector => vector,
            HandleType::Aligned | HandleType::Free => given.unwrap_or(auto),
        };
        let mut left = base(k.left_type, k.left, auto_l, p2 - dvec_a / 3.0);
        let mut right = base(k.right_type, k.right, auto_r, p2 + dvec_b / 3.0);
        let (lv, rv) = (left - p2, right - p2);
        match (k.left_type == HandleType::Aligned, k.right_type == HandleType::Aligned) {
            (true, true) => {
                let d = right - left;
                if d.len() > 0.0 {
                    let d = d.normalized();
                    left = p2 - d * lv.len();
                    right = p2 + d * rv.len();
                }
            }
            (true, false) if rv.len() > 0.0 => left = p2 - rv.normalized() * lv.len(),
            (false, true) if lv.len() > 0.0 => right = p2 - lv.normalized() * rv.len(),
            _ => {}
        }
        out.push((left, right));
    }
    Ok(out)
}

fn cubic(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f64) -> Vec3 {
    let u = 1.0 - t;
    p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
}

/// Evaluate a Bezier spline to a path: `resolution` steps per segment (Blender's
/// `resolution_u`, default 12). A cyclic spline gets a closing segment and its path ends on its
/// first point.
pub fn eval_bezier_spline(knots: &[BezierKnot], cyclic: bool, resolution: usize) -> Result<Vec<Vec3>, String> {
    let handles = bezier_handles(knots, cyclic)?;
    let res = resolution.clamp(1, 1024);
    let n = knots.len();
    let segs = if cyclic { n } else { n - 1 };
    let mut out = Vec::with_capacity(segs * res + 1);
    for s in 0..segs {
        let e = (s + 1) % n;
        let (a, b) = (knots[s].p, knots[e].p);
        let (ha, hb) = (handles[s].1, handles[e].0);
        for k in 0..res {
            out.push(cubic(a, ha, hb, b, k as f64 / res as f64));
        }
    }
    out.push(if cyclic { knots[0].p } else { knots[n - 1].p });
    let out = dedup(out);
    if out.len() < 2 {
        return Err("spline: all knots are at the same point".into());
    }
    check_len(out, "spline")
}

// ---------------------------------------------------------------------------------------------
// C3: curve primitives (XY plane, centred on the origin)
// ---------------------------------------------------------------------------------------------

fn positive(v: f64, name: &str, what: &str) -> Result<f64, String> {
    if v.is_finite() && v > 1e-12 {
        Ok(v)
    } else {
        Err(format!("{what}: {name} must be > 0 (got {v})"))
    }
}

/// Closed circle of radius `r` with `segs` sides, counter-clockwise from +X.
pub fn circle_path(r: f64, segs: usize) -> Result<Vec<Vec3>, String> {
    positive(r, "r", "circle_path")?;
    if !(3..=MAX_PATH_POINTS).contains(&segs) {
        return Err(format!("circle_path: segs must be 3..={MAX_PATH_POINTS} (got {segs})"));
    }
    let pts = (0..segs)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / segs as f64;
            Vec3::new(r * a.fcos(), r * a.fsin(), 0.0)
        })
        .collect();
    Ok(close_if(pts, true))
}

/// Open arc of radius `r` from `start` to `end` degrees (counter-clockwise when end > start).
pub fn arc_path(r: f64, start_deg: f64, end_deg: f64, segs: usize) -> Result<Vec<Vec3>, String> {
    positive(r, "r", "arc_path")?;
    let span = end_deg - start_deg;
    if !span.is_finite() || span.abs() < 1e-9 || span.abs() > 360.0 + 1e-9 {
        return Err(format!("arc_path: end - start must be non-zero and at most 360 degrees (got {span})"));
    }
    if !(1..=MAX_PATH_POINTS).contains(&segs) {
        return Err(format!("arc_path: segs must be 1..={MAX_PATH_POINTS} (got {segs})"));
    }
    let pts: Vec<Vec3> = (0..=segs)
        .map(|i| {
            let a = (start_deg + span * i as f64 / segs as f64).to_radians();
            Vec3::new(r * a.fcos(), r * a.fsin(), 0.0)
        })
        .collect();
    Ok(pts)
}

/// Spiral from radius `r0` to `r1` over `turns` turns (counter-clockwise from +X), rising
/// `height` in total: an Archimedean spiral when flat, a helix when `r0 == r1`.
pub fn spiral_path(r0: f64, r1: f64, turns: f64, height: f64, segs_per_turn: usize) -> Result<Vec<Vec3>, String> {
    if !r0.is_finite() || !r1.is_finite() || r0 < 0.0 || r1 < 0.0 || r0.fmax(r1) <= 1e-12 {
        return Err(format!("spiral_path: radii must be >= 0 and not both 0 (got r0={r0}, r1={r1})"));
    }
    positive(turns, "turns", "spiral_path")?;
    if !height.is_finite() {
        return Err("spiral_path: height must be finite".into());
    }
    if !(3..=1024).contains(&segs_per_turn) {
        return Err(format!("spiral_path: segs must be 3..=1024 per turn (got {segs_per_turn})"));
    }
    let n = ((turns * segs_per_turn as f64).ceil() as usize).max(2);
    if n + 1 > MAX_PATH_POINTS {
        return Err(format!("spiral_path: {} points exceed the limit {MAX_PATH_POINTS}", n + 1));
    }
    Ok((0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let a = 2.0 * PI * turns * t;
            let r = r0 + (r1 - r0) * t;
            Vec3::new(r * a.fcos(), r * a.fsin(), height * t)
        })
        .collect())
}

/// Closed star with `points` tips on radius `r_out` and notches on `r_in`, first tip on +Y.
pub fn star_path(points: usize, r_out: f64, r_in: f64) -> Result<Vec<Vec3>, String> {
    positive(r_out, "r_out", "star_path")?;
    positive(r_in, "r_in", "star_path")?;
    if !(2..=1024).contains(&points) {
        return Err(format!("star_path: points must be 2..=1024 (got {points})"));
    }
    let pts = (0..2 * points)
        .map(|i| {
            let a = PI / 2.0 + PI * i as f64 / points as f64;
            let r = if i % 2 == 0 { r_out } else { r_in };
            Vec3::new(r * a.fcos(), r * a.fsin(), 0.0)
        })
        .collect();
    Ok(close_if(pts, true))
}

/// Closed rectangle `sx` by `sy`, counter-clockwise, with corners rounded to radius `r`
/// (`segs` steps per corner); `r = 0` gives sharp corners.
pub fn rect_path(sx: f64, sy: f64, r: f64, segs: usize) -> Result<Vec<Vec3>, String> {
    positive(sx, "sx", "rect_path")?;
    positive(sy, "sy", "rect_path")?;
    if !r.is_finite() || r < 0.0 || r > 0.5 * sx.fmin(sy) + 1e-12 {
        return Err(format!("rect_path: r must be between 0 and half the shorter side {} (got {r})", 0.5 * sx.fmin(sy)));
    }
    let (hx, hy) = (0.5 * sx, 0.5 * sy);
    if r <= 1e-12 {
        return Ok(close_if(
            vec![Vec3::new(hx, -hy, 0.0), Vec3::new(hx, hy, 0.0), Vec3::new(-hx, hy, 0.0), Vec3::new(-hx, -hy, 0.0)],
            true,
        ));
    }
    if !(1..=256).contains(&segs) {
        return Err(format!("rect_path: segs must be 1..=256 per corner (got {segs})"));
    }
    let corners = [(hx - r, -hy + r, -90.0), (hx - r, hy - r, 0.0), (-hx + r, hy - r, 90.0), (-hx + r, -hy + r, 180.0)];
    let mut pts = Vec::with_capacity(4 * (segs + 1));
    for (cx, cy, a0) in corners {
        for k in 0..=segs {
            let a = (a0 + 90.0 * k as f64 / segs as f64).to_radians();
            pts.push(Vec3::new(cx + r * a.fcos(), cy + r * a.fsin(), 0.0));
        }
    }
    // Full-round sides (r = half a side) leave coincident points where two arcs meet.
    let mut pts = dedup(pts);
    if pts.len() > 1 && (pts[0] - pts[pts.len() - 1]).len() <= SAME_REL * sx.fmax(sy) {
        pts.pop();
    }
    Ok(close_if(pts, true))
}

// ---------------------------------------------------------------------------------------------
// C3: operations on paths
// ---------------------------------------------------------------------------------------------

/// Cumulative arc length at each point.
fn cumulative(path: &[Vec3]) -> Vec<f64> {
    let mut acc = Vec::with_capacity(path.len());
    let mut s = 0.0;
    acc.push(0.0);
    for w in path.windows(2) {
        s += (w[1] - w[0]).len();
        acc.push(s);
    }
    acc
}

/// The point at arc length `s` along the path.
fn point_at(path: &[Vec3], cum: &[f64], s: f64) -> Vec3 {
    let total = cum[cum.len() - 1];
    if s <= 0.0 {
        return path[0];
    }
    if s >= total {
        return path[path.len() - 1];
    }
    let k = cum.partition_point(|&c| c <= s).clamp(1, path.len() - 1);
    let seg = cum[k] - cum[k - 1];
    let t = if seg > 0.0 { (s - cum[k - 1]) / seg } else { 0.0 };
    path[k - 1].lerp(path[k], t)
}

/// Resample to `n` points spaced evenly by arc length (a closed path keeps `n` distinct points
/// plus its closing point). Like Blender's Resample Curve node in Count mode.
pub fn resample(path: &[Vec3], n: usize) -> Result<Vec<Vec3>, String> {
    check_points(path, "resample", 2)?;
    let closed = is_closed(path);
    let min = if closed { 3 } else { 2 };
    if n < min || n > MAX_PATH_POINTS {
        return Err(format!("resample: n must be {min}..={MAX_PATH_POINTS} (got {n})"));
    }
    let cum = cumulative(path);
    let total = cum[cum.len() - 1];
    if total <= 0.0 {
        return Err("resample: the path has zero length".into());
    }
    let steps = if closed { n } else { n - 1 };
    let pts: Vec<Vec3> = (0..n).map(|i| point_at(path, &cum, total * i as f64 / steps as f64)).collect();
    Ok(close_if(pts, closed))
}

/// Resample with points about `length` apart (the count is rounded so the spacing is even).
pub fn resample_length(path: &[Vec3], length: f64) -> Result<Vec<Vec3>, String> {
    check_points(path, "resample", 2)?;
    positive(length, "length", "resample")?;
    let total = path_length(path);
    let closed = is_closed(path);
    let steps = (total / length).round().fmax(if closed { 3.0 } else { 1.0 });
    if steps > MAX_PATH_POINTS as f64 {
        return Err(format!("resample: length {length} gives more than {MAX_PATH_POINTS} points"));
    }
    resample(path, if closed { steps as usize } else { steps as usize + 1 })
}

/// The part of the path between length factors `start` and `end` (0 = first point, 1 = last;
/// Blender's bevel start / end factors and Trim Curve node). The result is open.
pub fn trim(path: &[Vec3], start: f64, end: f64) -> Result<Vec<Vec3>, String> {
    check_points(path, "trim", 2)?;
    if !(start.is_finite() && end.is_finite() && (0.0..=1.0).contains(&start) && (0.0..=1.0).contains(&end) && end > start) {
        return Err(format!("trim: need 0 <= start < end <= 1 (got start={start}, end={end})"));
    }
    let cum = cumulative(path);
    let total = cum[cum.len() - 1];
    if total <= 0.0 {
        return Err("trim: the path has zero length".into());
    }
    let (s0, s1) = (start * total, end * total);
    let mut out = vec![point_at(path, &cum, s0)];
    for (i, &c) in cum.iter().enumerate() {
        if c > s0 && c < s1 {
            out.push(path[i]);
        }
    }
    out.push(point_at(path, &cum, s1));
    let out = dedup(out);
    if out.len() < 2 {
        return Err("trim: the trimmed part is too short".into());
    }
    Ok(out)
}

/// The path run the other way (Blender "Switch Direction").
pub fn reverse(path: &[Vec3]) -> Vec<Vec3> {
    path.iter().rev().copied().collect()
}

/// Insert `cuts` evenly spaced points into every segment (Blender Subdivide with cuts).
pub fn subdivide_path(path: &[Vec3], cuts: usize) -> Result<Vec<Vec3>, String> {
    check_points(path, "subdivide_path", 2)?;
    if cuts > 64 {
        return Err(format!("subdivide_path: n must be 0..=64 cuts per segment (got {cuts})"));
    }
    let mut out = Vec::with_capacity(path.len() * (cuts + 1));
    for w in path.windows(2) {
        for k in 0..=cuts {
            out.push(w[0].lerp(w[1], k as f64 / (cuts + 1) as f64));
        }
    }
    out.push(path[path.len() - 1]);
    check_len(out, "subdivide_path")
}

/// Laplacian smoothing: each pass moves every point `factor` of the way to the midpoint of its
/// neighbours; an open path keeps its end points, a closed one smooths all the way round.
pub fn smooth_path(path: &[Vec3], factor: f64, iterations: usize) -> Result<Vec<Vec3>, String> {
    check_points(path, "smooth_path", 2)?;
    if !factor.is_finite() || !(0.0..=1.0).contains(&factor) {
        return Err(format!("smooth_path: factor must be 0..=1 (got {factor})"));
    }
    if iterations > 500 {
        return Err(format!("smooth_path: iterations must be 0..=500 (got {iterations})"));
    }
    let (mut pts, closed) = open_points(path);
    let n = pts.len();
    for _ in 0..iterations {
        let prev = pts.clone();
        for i in 0..n {
            let (a, b) = if closed {
                (prev[(i + n - 1) % n], prev[(i + 1) % n])
            } else if i == 0 || i + 1 == n {
                continue;
            } else {
                (prev[i - 1], prev[i + 1])
            };
            pts[i] = prev[i].lerp((a + b) * 0.5, factor);
        }
    }
    Ok(close_if(pts, closed))
}

/// Round every corner with a tangent arc of radius `r` (`segs` steps per arc). A corner whose
/// neighbouring segments are too short for `r` gets the largest radius that fits (reported in
/// the returned count of reduced corners). Straight-through points are kept as they are.
pub fn fillet_path(path: &[Vec3], r: f64, segs: usize) -> Result<(Vec<Vec3>, usize), String> {
    check_points(path, "fillet_path", 3)?;
    positive(r, "r", "fillet_path")?;
    if !(1..=256).contains(&segs) {
        return Err(format!("fillet_path: segs must be 1..=256 (got {segs})"));
    }
    let (pts, closed) = open_points(path);
    let pts = dedup(pts);
    let n = pts.len();
    if n < 3 {
        return Err("fillet_path: needs at least 3 distinct points".into());
    }
    let seg_len = |i: usize| (pts[(i + 1) % n] - pts[i]).len();
    // Each segment gives at most half its length to each of its two corners.
    let corner = |i: usize| -> Option<(f64, Vec3, Vec3)> {
        if !closed && (i == 0 || i + 1 == n) {
            return None;
        }
        let a = pts[(i + n - 1) % n];
        let b = pts[i];
        let c = pts[(i + 1) % n];
        let (d0, d1) = ((b - a).normalized(), (c - b).normalized());
        let cos_t = d0.dot(d1).clamp(-1.0, 1.0);
        let theta = cos_t.facos(); // turn angle
        if theta < 1e-6 {
            return None;
        }
        Some((theta, d0, d1))
    };
    let mut out = Vec::new();
    let mut reduced = 0usize;
    for (i, &b) in pts.iter().enumerate().take(n) {
        let Some((theta, d0, d1)) = corner(i) else {
            out.push(b);
            continue;
        };
        if theta > PI - 1e-6 {
            return Err(format!("fillet_path: the path turns straight back at point {i}; a fillet cannot round a 180-degree turn"));
        }
        let half_t = (theta * 0.5).ftan();
        let prev_len = seg_len((i + n - 1) % n);
        let next_len = seg_len(i);
        let room_prev = if !closed && i == 1 { prev_len } else { 0.5 * prev_len };
        let room_next = if !closed && i + 2 == n { next_len } else { 0.5 * next_len };
        let mut t = r * half_t;
        if t > room_prev.fmin(room_next) {
            t = room_prev.fmin(room_next);
            reduced += 1;
        }
        let rr = t / half_t;
        let p_in = b - d0 * t;
        let p_out = b + d1 * t;
        // Arc centre: from the tangent point, perpendicular to d0 towards the inside of the turn.
        let inward = (d1 - d0 * d0.dot(d1)).normalized();
        let centre = p_in + inward * rr;
        let (u0, u1) = (p_in - centre, p_out - centre);
        for k in 0..=segs {
            let s = k as f64 / segs as f64;
            // Spherical interpolation between the two radius vectors (angle = theta).
            let w0 = ((1.0 - s) * theta).fsin() / theta.fsin();
            let w1 = (s * theta).fsin() / theta.fsin();
            out.push(centre + u0 * w0 + u1 * w1);
        }
    }
    let out = dedup(close_if(out, closed));
    Ok((check_len(out, "fillet_path")?, reduced))
}

/// Signed area of the path's XY projection (counter-clockwise > 0).
fn signed_area_xy(pts: &[Vec3]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        a.x * b.y - b.x * a.y
    }).sum::<f64>() * 0.5
}

fn seg_cross_2d(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> bool {
    crate::curves::segs_properly_intersect((a.x, a.y), (b.x, b.y), (c.x, c.y), (d.x, d.y))
}

/// True when two non-adjacent segments of the (XY-projected) polyline cross.
pub fn self_crosses_xy(pts: &[Vec3], closed: bool) -> bool {
    let n = pts.len();
    let segs = if closed { n } else { n.saturating_sub(1) };
    for i in 0..segs {
        for j in i + 2..segs {
            if closed && i == 0 && j == segs - 1 {
                continue;
            }
            if seg_cross_2d(pts[i], pts[(i + 1) % n], pts[j], pts[(j + 1) % n]) {
                return true;
            }
        }
    }
    false
}

/// Offset the path by `d` in the XY plane (z kept per point), with mitred corners. Open paths
/// move to the left of their direction for `d > 0`; closed loops move outward for `d > 0`
/// whatever their winding. Very sharp outer corners are bevelled (two points) instead of a long
/// spike. Refuses an offset that would make a segment flip over or the path cross itself.
pub fn offset_path(path: &[Vec3], d: f64) -> Result<Vec<Vec3>, String> {
    check_points(path, "offset_path", 2)?;
    if !d.is_finite() {
        return Err("offset_path: d must be finite".into());
    }
    let (pts, closed) = open_points(path);
    let pts = dedup(pts);
    let n = pts.len();
    if n < 2 || (closed && n < 3) {
        return Err("offset_path: needs at least 2 distinct points (3 for a loop)".into());
    }
    let d = if closed && signed_area_xy(&pts) > 0.0 { -d } else { d };
    let seg_count = if closed { n } else { n - 1 };
    let mut normals = Vec::with_capacity(seg_count);
    for k in 0..seg_count {
        let t = pts[(k + 1) % n] - pts[k];
        let l = t.x.fhypot(t.y);
        if l <= 1e-12 * scale_of(&pts) {
            return Err(format!("offset_path: segment {k} has no extent in the XY plane (offset_path works in XY)"));
        }
        normals.push(Vec3::new(-t.y / l, t.x / l, 0.0));
    }
    let mut out: Vec<Vec3> = Vec::with_capacity(n + 4);
    let mut owner: Vec<usize> = Vec::with_capacity(n + 4);
    for i in 0..n {
        let incoming = if closed { Some(normals[(i + n - 1) % n]) } else if i > 0 { Some(normals[i - 1]) } else { None };
        let outgoing = if closed || i + 1 < n { Some(normals[i.min(seg_count - 1)]) } else { None };
        let p = pts[i];
        match (incoming, outgoing) {
            (Some(a), Some(b)) => {
                let m = a + b;
                let ml = m.len();
                let cos_half = if ml > 1e-12 { (m / ml).dot(a) } else { 0.0 };
                // Is this corner on the outer side of the offset (the offset opens a gap)?
                let turn = a.x * b.y - a.y * b.x; // >0: left turn
                let outer = turn * d < 0.0;
                if cos_half < 0.25 && outer || ml <= 1e-12 {
                    out.push(p + a * d);
                    out.push(p + b * d);
                    owner.extend([i, i]);
                } else {
                    out.push(p + (m / ml) * (d / cos_half.fmax(1e-6)));
                    owner.push(i);
                }
            }
            (Some(a), None) | (None, Some(a)) => {
                out.push(p + a * d);
                owner.push(i);
            }
            (None, None) => {}
        }
    }
    // Every offset segment between two different source points must still run the same way.
    let m = out.len();
    let checks = if closed { m } else { m - 1 };
    for k in 0..checks {
        let (i0, i1) = (owner[k], owner[(k + 1) % m]);
        if i0 == i1 {
            continue;
        }
        let src = pts[i1] - pts[i0];
        let off = out[(k + 1) % m] - out[k];
        if src.x * off.x + src.y * off.y <= 0.0 {
            return Err(format!(
                "offset_path: offset {} is larger than the path allows near point {i0} (a segment would flip over); use a smaller offset",
                d.abs()
            ));
        }
    }
    if self_crosses_xy(&out, closed) {
        return Err(format!("offset_path: offsetting by {} makes the path cross itself; use a smaller offset", d.abs()));
    }
    Ok(close_if(out, closed))
}

/// Join paths end to end into one (Blender Join): where a path ends on the next one's start the
/// shared point is kept once, otherwise a straight segment links them.
pub fn join_paths(paths: &[Vec<Vec3>]) -> Result<Vec<Vec3>, String> {
    if paths.is_empty() {
        return Err("join_paths: needs at least one path".into());
    }
    let mut out: Vec<Vec3> = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        check_points(p, &format!("join_paths: path {i}"), 1)?;
        out.extend_from_slice(p);
    }
    let out = dedup(out);
    if out.len() < 2 {
        return Err("join_paths: the joined path has fewer than 2 distinct points".into());
    }
    check_len(out, "join_paths")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_circle_is_close_to_round() {
        let knots: Vec<BezierKnot> = (0..4)
            .map(|i| {
                let a = PI / 2.0 * i as f64;
                BezierKnot::auto(Vec3::new(a.fcos(), a.fsin(), 0.0))
            })
            .collect();
        let p = eval_bezier_spline(&knots, true, 16).expect("spline");
        assert!(is_closed(&p));
        for q in &p {
            assert!((q.len() - 1.0).abs() < 2e-3, "radius {}", q.len());
        }
    }
}
