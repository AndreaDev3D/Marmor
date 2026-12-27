//! Curves & 2D Sketch Extrusion with Holes:
//! - Bezier & clamped uniform B-Spline / NURBS 3D curve evaluators (Cox-de Boor)
//! - 2D polygon extrusion with arbitrary inner holes (mutual-visibility bridge + ear-clipping)
//! - Variable-scale & twist 3D rail sweep (`make_sweep_advanced`)

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::smallvec;

/// Evaluate a Bezier curve (De Casteljau) across `segs` segments.
pub fn eval_bezier_3d(ctrl: &[Vec3], segs: usize) -> Result<Vec<Vec3>, String> {
    if ctrl.len() < 2 {
        return Err("bezier requires at least 2 control points".into());
    }
    if ctrl.len() > 64 {
        return Err("bezier exceeds 64 control points".into());
    }
    let segs = segs.clamp(4, 128);
    let mut out = Vec::with_capacity(segs + 1);
    let mut work = Vec::with_capacity(ctrl.len());
    for i in 0..=segs {
        let t = (i as f64) / (segs as f64);
        work.clear();
        work.extend_from_slice(ctrl);
        let mut n = work.len();
        while n > 1 {
            for j in 0..(n - 1) {
                work[j] = work[j] * (1.0 - t) + work[j + 1] * t;
            }
            n -= 1;
        }
        out.push(work[0]);
    }
    Ok(out)
}

/// Evaluate a clamped uniform B-Spline / NURBS curve (Cox-de Boor) of `degree` (1..=5).
pub fn eval_nurbs_3d(ctrl: &[Vec3], weights: Option<&[f64]>, degree: usize, segs: usize) -> Result<Vec<Vec3>, String> {
    let n = ctrl.len();
    if n < 2 {
        return Err("nurbs requires at least 2 control points".into());
    }
    if n > 128 {
        return Err("nurbs exceeds 128 control points".into());
    }
    let p = degree.clamp(1, (n - 1).min(5));
    let segs = segs.clamp(4, 128);

    // Clamped uniform knot vector of length n + p + 1
    let m = n + p;
    let mut knots = vec![0.0f64; m + 1];
    let internal = m - 2 * p;
    for (i, knot) in knots.iter_mut().enumerate().take(m + 1) {
        if i <= p {
            *knot = 0.0;
        } else if i >= m - p {
            *knot = 1.0;
        } else {
            *knot = ((i - p) as f64) / (internal.max(1) as f64);
        }
    }

    let mut out = Vec::with_capacity(segs + 1);
    for s in 0..=segs {
        let u = if s == segs { 1.0 - 1e-12 } else { (s as f64) / (segs as f64) };
        // Cox-de Boor basis evaluation
        let mut basis = vec![0.0f64; n];
        for i in 0..n {
            if u >= knots[i] && u < knots[i + 1] {
                basis[i] = 1.0;
            }
        }
        for d in 1..=p {
            let mut next = vec![0.0f64; n];
            for i in 0..n {
                let d1 = knots[i + d] - knots[i];
                let t1 = if d1.abs() > 1e-12 { ((u - knots[i]) / d1) * basis[i] } else { 0.0 };
                let t2 = if i + 1 < n {
                    let d2 = knots[i + d + 1] - knots[i + 1];
                    if d2.abs() > 1e-12 { ((knots[i + d + 1] - u) / d2) * basis[i + 1] } else { 0.0 }
                } else {
                    0.0
                };
                next[i] = t1 + t2;
            }
            basis = next;
        }
        let mut num = Vec3::ZERO;
        let mut den = 0.0f64;
        for i in 0..n {
            let w = weights.and_then(|ws| ws.get(i).copied()).unwrap_or(1.0).fmax(1e-6);
            let bw = basis[i] * w;
            num += ctrl[i] * bw;
            den += bw;
        }
        out.push(if den.abs() > 1e-12 { num / den } else { ctrl[n - 1] });
    }
    if let Some(last) = out.last_mut() {
        *last = ctrl[n - 1];
    }
    Ok(out)
}

/// One parametric direction of a tensor-product B-spline: degree, knot vector, and the parameter
/// samples with their basis-function values (`n` control points, wrapped ones included).
struct SplineDir {
    /// basis values per sample, `n` entries each (wrapped control points folded back onto the originals)
    samples: Vec<Vec<f64>>,
}

/// Cox-de Boor: all `knots.len() - p - 1` basis functions of degree `p` at `u`.
pub(crate) fn bspline_basis(knots: &[f64], p: usize, u: f64) -> Vec<f64> {
    let count = knots.len() - p - 1;
    // degree-0 span; the last non-empty span is closed so u = domain end still lands in it
    let mut span = None;
    for i in 0..knots.len() - 1 {
        if knots[i] < knots[i + 1] && u >= knots[i] && u <= knots[i + 1] {
            span = Some(i);
            if u < knots[i + 1] {
                break;
            }
        }
    }
    let mut basis = vec![0.0f64; knots.len() - 1];
    if let Some(i) = span {
        basis[i] = 1.0;
    }
    for d in 1..=p {
        let mut next = vec![0.0f64; knots.len() - 1 - d];
        for (i, slot) in next.iter_mut().enumerate() {
            let d1 = knots[i + d] - knots[i];
            let d2 = knots[i + d + 1] - knots[i + 1];
            let a = if d1 > 1e-15 { (u - knots[i]) / d1 * basis[i] } else { 0.0 };
            let b = if d2 > 1e-15 { (knots[i + d + 1] - u) / d2 * basis[i + 1] } else { 0.0 };
            *slot = a + b;
        }
        basis = next;
    }
    basis.truncate(count);
    basis
}

impl SplineDir {
    /// `n` control points along this direction. Open: clamped uniform knots, `segs + 1` samples from end to end
    /// (the surface passes through the boundary control points). Closed: uniform periodic B-spline over the
    /// `n` points (C^(p-1) all round), `segs` samples (the seam sample is not repeated).
    fn new(n: usize, degree: usize, segs: usize, closed: bool) -> Self {
        let p = degree;
        let mut samples = Vec::new();
        if closed {
            let m = n + p; // wrapped control points
            let knots: Vec<f64> = (0..=m + p).map(|i| i as f64).collect();
            for s in 0..segs {
                let u = p as f64 + n as f64 * s as f64 / segs as f64;
                let b = bspline_basis(&knots, p, u);
                let mut folded = vec![0.0f64; n];
                for (j, v) in b.iter().enumerate() {
                    folded[j % n] += v;
                }
                samples.push(folded);
            }
        } else {
            let m = n + p;
            let internal = (m - 2 * p).max(1) as f64;
            let knots: Vec<f64> = (0..=m)
                .map(|i| if i <= p { 0.0 } else if i >= m - p { 1.0 } else { (i - p) as f64 / internal })
                .collect();
            for s in 0..=segs {
                samples.push(bspline_basis(&knots, p, s as f64 / segs as f64));
            }
        }
        Self { samples }
    }
}

/// Evaluate a tensor-product NURBS surface on a regular parameter grid.
///
/// `ctrl` is the control net, one row per v (rows) with the same number of points per row (u, columns);
/// `weights` (optional) has the same shape, every weight > 0. `degree` and `segs` are (u, v). The surface is
/// clamped (it interpolates the four boundary curves of the net) unless `closed_u`, which makes each row a
/// periodic loop (smooth all the way round, no seam). The result is a point grid for `make_sheet`: `segs.1 + 1`
/// rows of `segs.0 + 1` points (`segs.0` when closed, the seam column is not repeated).
pub fn eval_nurbs_surface(
    ctrl: &[Vec<Vec3>],
    weights: Option<&[Vec<f64>]>,
    degree: (usize, usize),
    segs: (usize, usize),
    closed_u: bool,
) -> Result<Vec<Vec<Vec3>>, String> {
    let rows = ctrl.len();
    if rows < 2 {
        return Err("nurbs_surface needs at least 2 rows of control points".into());
    }
    let cols = ctrl[0].len();
    let min_cols = if closed_u { 3 } else { 2 };
    if cols < min_cols {
        return Err(format!("nurbs_surface needs at least {min_cols} control points per row (got {cols})"));
    }
    if rows > 64 || cols > 64 {
        return Err(format!("nurbs_surface control net too large ({rows}x{cols} > 64x64)"));
    }
    for (r, row) in ctrl.iter().enumerate() {
        if row.len() != cols {
            return Err(format!("nurbs_surface row {r} has {} points, expected {cols} like row 0", row.len()));
        }
        if row.iter().any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite()) {
            return Err("nurbs_surface control net contains non-finite coordinates".into());
        }
    }
    if let Some(w) = weights {
        if w.len() != rows || w.iter().any(|row| row.len() != cols) {
            return Err(format!("nurbs_surface weights must have the control net's shape ({rows}x{cols})"));
        }
        if w.iter().flatten().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err("nurbs_surface weights must be finite and > 0".into());
        }
    }
    let pu = degree.0.clamp(1, (cols - 1).min(5));
    let pv = degree.1.clamp(1, (rows - 1).min(5));
    let su = segs.0.clamp(if closed_u { 3 } else { 1 }, 256);
    let sv = segs.1.clamp(1, 256);
    let du = SplineDir::new(cols, pu, su, closed_u);
    let dv = SplineDir::new(rows, pv, sv, false);
    let w_at = |r: usize, c: usize| weights.map_or(1.0, |w| w[r][c]);

    let mut grid = Vec::with_capacity(dv.samples.len());
    for bv in &dv.samples {
        let mut row = Vec::with_capacity(du.samples.len());
        for bu in &du.samples {
            let mut num = Vec3::ZERO;
            let mut den = 0.0f64;
            for (r, &nv) in bv.iter().enumerate() {
                if nv == 0.0 {
                    continue;
                }
                for (c, &nu) in bu.iter().enumerate() {
                    if nu == 0.0 {
                        continue;
                    }
                    let k = nv * nu * w_at(r, c);
                    num += ctrl[r][c] * k;
                    den += k;
                }
            }
            if den <= 1e-300 {
                return Err("nurbs_surface: degenerate basis (zero denominator)".into());
            }
            row.push(num / den);
        }
        grid.push(row);
    }
    Ok(grid)
}

pub(crate) fn poly_area_2d(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    let mut a = 0.0;
    for i in 0..n {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[(i + 1) % n];
        a += x0 * y1 - x1 * y0;
    }
    0.5 * a
}

fn cross2d(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn pt_in_tri_2d(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let c1 = cross2d(a, b, p);
    let c2 = cross2d(b, c, p);
    let c3 = cross2d(c, a, p);
    c1 >= -1e-11 && c2 >= -1e-11 && c3 >= -1e-11
}

pub(crate) fn segs_properly_intersect(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let d1 = cross2d(a, b, c);
    let d2 = cross2d(a, b, d);
    let d3 = cross2d(c, d, a);
    let d4 = cross2d(c, d, b);
    ((d1 > 1e-11 && d2 < -1e-11) || (d1 < -1e-11 && d2 > 1e-11))
        && ((d3 > 1e-11 && d4 < -1e-11) || (d3 < -1e-11 && d4 > 1e-11))
}

fn ear_clip_2d(poly: &[(f64, f64)], indices: &[usize]) -> Vec<[usize; 3]> {
    let mut rem: Vec<usize> = (0..poly.len()).collect();
    let mut tris = Vec::with_capacity(poly.len().saturating_sub(2));
    let mut guard = poly.len() * poly.len() + 16;
    while rem.len() > 3 && guard > 0 {
        guard -= 1;
        let m = rem.len();
        let mut clipped = false;
        for i in 0..m {
            let ip = rem[(i + m - 1) % m];
            let ic = rem[i];
            let inx = rem[(i + 1) % m];
            let a = poly[ip];
            let b = poly[ic];
            let c = poly[inx];
            if cross2d(a, b, c) <= 1e-11 {
                continue;
            }
            let mut has_inside = false;
            for &k in &rem {
                if k == ip || k == ic || k == inx { continue; }
                let pk = poly[k];
                // Ignore bridge duplicate coordinates
                if (pk.0 - a.0).abs() < 1e-10 && (pk.1 - a.1).abs() < 1e-10 { continue; }
                if (pk.0 - b.0).abs() < 1e-10 && (pk.1 - b.1).abs() < 1e-10 { continue; }
                if (pk.0 - c.0).abs() < 1e-10 && (pk.1 - c.1).abs() < 1e-10 { continue; }
                if pt_in_tri_2d(pk, a, b, c) {
                    has_inside = true;
                    break;
                }
            }
            if !has_inside {
                if indices[ip] != indices[ic] && indices[ic] != indices[inx] && indices[inx] != indices[ip] {
                    tris.push([indices[ip], indices[ic], indices[inx]]);
                }
                rem.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Degenerate/collinear fallback: clip best positive-area corner
            let mut best_i = 0usize;
            let mut best_a = -1e30;
            for i in 0..m {
                let a = cross2d(poly[rem[(i + m - 1) % m]], poly[rem[i]], poly[rem[(i + 1) % m]]);
                if a > best_a {
                    best_a = a;
                    best_i = i;
                }
            }
            let ip = rem[(best_i + m - 1) % m];
            let ic = rem[best_i];
            let inx = rem[(best_i + 1) % m];
            if indices[ip] != indices[ic] && indices[ic] != indices[inx] && indices[inx] != indices[ip] {
                tris.push([indices[ip], indices[ic], indices[inx]]);
            }
            rem.remove(best_i);
        }
    }
    if rem.len() == 3 {
        let (a, b, c) = (indices[rem[0]], indices[rem[1]], indices[rem[2]]);
        if a != b && b != c && c != a {
            tris.push([a, b, c]);
        }
    }
    tris
}

/// Ray-casting point-in-polygon test in 2D (even-odd rule).
pub(crate) fn pt_in_poly_2d(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let n = poly.len();
    let mut inside = false;
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let cond = (yi > p.1) != (yj > p.1);
        if cond {
            let x_int = (xj - xi) * (p.1 - yi) / (yj - yi) + xi;
            if p.0 < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

pub(crate) type HoleLoop2d = (Vec<(f64, f64)>, Vec<usize>);

/// Whether the corner `o` (between `prev` and `next`, solid on the left) opens towards `h`.
fn corner_opens_to(prev: (f64, f64), o: (f64, f64), next: (f64, f64), h: (f64, f64)) -> bool {
    let after = cross2d(o, next, h) > 1e-11;
    let before = cross2d(prev, o, h) > 1e-11;
    if cross2d(prev, o, next) > 1e-11 {
        after && before
    } else {
        after || before
    }
}

/// Whether the corner `p` lies on the way from `a` to `b`, away from both ends.
fn on_the_way(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> bool {
    let d = (b.0 - a.0, b.1 - a.1);
    let len2 = d.0 * d.0 + d.1 * d.1;
    let t = (p.0 - a.0) * d.0 + (p.1 - a.1) * d.1;
    let off = cross2d(a, b, p);
    t > 1e-9 * len2 && t < (1.0 - 1e-9) * len2 && off * off <= 1e-18 * len2 * len2
}

/// Join clockwise holes to their counter-clockwise outer polygon with one bridge each. `loops[0]` is
/// the outer polygon; the answer walks the joined outline as `(loop, point)`.
///
/// A corner that already carries a bridge stands in the outline twice, once on each side of it: only
/// the copy that opens towards the new hole may take the next bridge, or the outline crosses itself.
fn join_holes_2d(loops: &[&[(f64, f64)]]) -> Vec<(usize, usize)> {
    let at = |(l, i): (usize, usize)| loops[l][i];
    let mut joined: Vec<(usize, usize)> = (0..loops[0].len()).map(|i| (0, i)).collect();
    // Holes in order of their rightmost point, so an earlier bridge rarely stands in a later one's way.
    let mut order: Vec<(usize, usize, f64)> = loops
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(l, h)| {
            let (j, p) = h.iter().enumerate().max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))?;
            Some((l, j, p.0))
        })
        .collect();
    order.sort_by(|a, b| b.2.total_cmp(&a.2));

    for (nth, &(l, start, _)) in order.iter().enumerate() {
        let hole = loops[l];
        let (sn, hn) = (joined.len(), hole.len());
        let hp = hole[start];
        let (h_prev, h_next) = (hole[(start + hn - 1) % hn], hole[(start + 1) % hn]);
        // The closest corner in sight, corners to the right first.
        let mut near: Vec<(f64, usize)> = (0..sn)
            .map(|oi| {
                let op = at(joined[oi]);
                let (dx, dy) = (op.0 - hp.0, op.1 - hp.1);
                ((dx * dx + dy * dy) * if dx < -1e-9 { 10.0 } else { 1.0 }, oi)
            })
            .collect();
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let in_sight = |oi: usize| -> bool {
            let op = at(joined[oi]);
            let hit = |a: (f64, f64), b: (f64, f64)| segs_properly_intersect(hp, op, a, b) || on_the_way(hp, op, a);
            corner_opens_to(at(joined[(oi + sn - 1) % sn]), op, at(joined[(oi + 1) % sn]), hp)
                && corner_opens_to(h_prev, hp, h_next, op)
                && !(0..sn).any(|e| hit(at(joined[e]), at(joined[(e + 1) % sn])))
                && !(0..hn).any(|e| hit(hole[e], hole[(e + 1) % hn]))
                && !order[nth + 1..].iter().any(|&(o, ..)| {
                    let other = loops[o];
                    (0..other.len()).any(|e| hit(other[e], other[(e + 1) % other.len()]))
                })
        };
        let best = near.iter().find(|&&(_, oi)| in_sight(oi)).or(near.first()).map_or(0, |n| n.1);
        let mut next = Vec::with_capacity(sn + hn + 2);
        next.extend_from_slice(&joined[..=best]);
        next.extend((0..=hn).map(|k| (l, (start + k) % hn)));
        next.extend_from_slice(&joined[best..]);
        joined = next;
    }
    joined
}

/// Triangulate a CCW 2D outer polygon with zero or more CW inner holes, returning
/// triangle index triples using the caller's mesh vertex indices.
pub(crate) fn triangulate_polygon_with_holes_2d(
    outer_pts: &[(f64, f64)],
    outer_idx: &[usize],
    holes: &[HoleLoop2d],
) -> Vec<[usize; 3]> {
    if outer_pts.len() < 3 || outer_pts.len() != outer_idx.len() {
        return Vec::new();
    }
    let mut loops: Vec<&[(f64, f64)]> = vec![outer_pts];
    let mut index: Vec<&[usize]> = vec![outer_idx];
    for (pts, idx) in holes.iter().filter(|(p, i)| p.len() >= 3 && p.len() == i.len()) {
        loops.push(pts);
        index.push(idx);
    }
    let joined = join_holes_2d(&loops);
    let pts: Vec<(f64, f64)> = joined.iter().map(|&(l, i)| loops[l][i]).collect();
    let idx: Vec<usize> = joined.iter().map(|&(l, i)| index[l][i]).collect();
    ear_clip_2d(&pts, &idx)
}

/// Most holes one `extrude2d` takes.
pub const MAX_EXTRUDE_HOLES: usize = 512;

/// Extrude a 2D polygon with arbitrary inner holes along Z in `[z0, z1]` into a 100% watertight solid!
/// Uses mutual-visibility hole bridging (sorted by rightmost hole vertex) + ear-clipping triangulation.
pub fn make_extrude_2d_with_holes(
    outer_in: &[(f64, f64)],
    holes_in: &[Vec<(f64, f64)>],
    z0: f64,
    z1: f64,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if outer_in.len() < 3 {
        return Err("extrude2d requires at least 3 outer polygon points".into());
    }
    if holes_in.len() > MAX_EXTRUDE_HOLES {
        return Err(format!("extrude2d takes at most {MAX_EXTRUDE_HOLES} holes, not {}", holes_in.len()));
    }
    let (z_lo, z_hi) = if z0 <= z1 { (z0, z1) } else { (z1, z0) };
    if (z_hi - z_lo).abs() < 1e-6 {
        return Err("extrude2d height must be non-zero".into());
    }

    let mut outer = outer_in.to_vec();
    if poly_area_2d(&outer) < 0.0 {
        outer.reverse(); // CCW
    }

    let mut holes: Vec<Vec<(f64, f64)>> = Vec::with_capacity(holes_in.len());
    for h in holes_in {
        if h.len() < 3 {
            return Err("each hole polygon must have >= 3 points".into());
        }
        let mut hv = h.clone();
        if poly_area_2d(&hv) > 0.0 {
            hv.reverse(); // CW for inner holes
        }
        holes.push(hv);
    }

    // Add all bottom and top vertices directly to PolyMesh
    let mut m = PolyMesh::new();
    let mut bot_loops: Vec<Vec<usize>> = Vec::with_capacity(1 + holes.len());
    let mut top_loops: Vec<Vec<usize>> = Vec::with_capacity(1 + holes.len());

    let mut add_loop = |pts: &[(f64, f64)]| -> (Vec<usize>, Vec<usize>) {
        let mut bl = Vec::with_capacity(pts.len());
        let mut tl = Vec::with_capacity(pts.len());
        for &(x, y) in pts {
            bl.push(m.add_vert(Vec3::new(x, y, z_lo)));
            tl.push(m.add_vert(Vec3::new(x, y, z_hi)));
        }
        (bl, tl)
    };
    let (ob, ot) = add_loop(&outer);
    bot_loops.push(ob);
    top_loops.push(ot);
    for h in &holes {
        let (hb, ht) = add_loop(h);
        bot_loops.push(hb);
        top_loops.push(ht);
    }

    // Build side walls: outer (CCW -> outward) and inner holes (CW -> inward toward hole cavity!)
    // Blender's extruded-curve UVs: U = point / points round each loop in Blender's order
    // (clockwise outside, counter-clockwise in holes: Marmor's reversed), V 0 at the low end and
    // 1 at the high end; the caps take Blender's cap rule over all the loops in turn.
    let mut cap_index: crate::hash::HashMap<usize, usize> = crate::hash::HashMap::default();
    let mut cap_total = 0usize;
    for (li, (bl, tl)) in bot_loops.iter().zip(top_loops.iter()).enumerate() {
        let k = bl.len();
        let tag = if li == 0 { "side" } else { "hole" };
        for i in 0..k {
            let ni = (i + 1) % k;
            let fi = m.add_face(smallvec![bl[i], bl[ni], tl[ni], tl[i]], op_id, Some(tag));
            let (ai, aj) = crate::gen_uvs::reversed_pair(i, k);
            let uv = |a: usize, v: usize| crate::gen_uvs::surf(a, k, v, 1);
            crate::gen_uvs::set(&mut m, fi, vec![uv(ai, 0), uv(aj, 0), uv(aj, 1), uv(ai, 1)]);
            cap_index.insert(bl[i], cap_total + k - 1 - i);
            cap_index.insert(tl[i], cap_total + k - 1 - i);
        }
        cap_total += k;
    }
    let cap_uvs = |f: &[usize]| -> Vec<[f32; 2]> { f.iter().map(|v| crate::gen_uvs::cap(cap_index[v], cap_total)).collect() };

    let mut loops: Vec<&[(f64, f64)]> = vec![&outer];
    loops.extend(holes.iter().map(Vec::as_slice));
    let joined = join_holes_2d(&loops);
    let stitched_pts: Vec<(f64, f64)> = joined.iter().map(|&(l, i)| loops[l][i]).collect();
    let stitched_top: Vec<usize> = joined.iter().map(|&(l, i)| top_loops[l][i]).collect();
    let stitched_bot: Vec<usize> = joined.iter().map(|&(l, i)| bot_loops[l][i]).collect();

    // Triangulate top cap (CCW -> +Z) and bottom cap (CW -> -Z)
    let top_tris = ear_clip_2d(&stitched_pts, &stitched_top);
    let bot_tris = ear_clip_2d(&stitched_pts, &stitched_bot);
    for [a, b, c] in top_tris {
        let fi = m.add_face(smallvec![a, b, c], op_id, Some("top"));
        crate::gen_uvs::set(&mut m, fi, cap_uvs(&[a, b, c]));
    }
    for [a, b, c] in bot_tris {
        let fi = m.add_face(smallvec![a, c, b], op_id, Some("bottom"));
        crate::gen_uvs::set(&mut m, fi, cap_uvs(&[a, c, b]));
    }

    m.ensure_outward_winding();
    Ok(m)
}

/// Advanced 3D rail sweep supporting linear taper (`scale_end`) and progressive twist (`twist_deg`).
pub fn make_sweep_advanced(
    profile_2d: &[(f64, f64)],
    path: &[Vec3],
    scale_end: f64,
    twist_deg: f64,
    closed: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if profile_2d.len() < 3 {
        return Err("sweep requires >= 3 profile points".into());
    }
    if path.len() < 2 {
        return Err("sweep requires >= 2 path points".into());
    }
    if path.len() > 256 {
        return Err("sweep path exceeds 256 points".into());
    }
    // Profile y points up (+Z on a path along +X), like Blender's bevel object.
    let mut prof: Vec<(f64, f64)> = profile_2d.iter().map(|&(x, y)| (x, -y)).collect();
    let rev = poly_area_2d(&prof) < 0.0;
    if rev {
        prof.reverse();
    }
    let n = path.len();
    let mut m = PolyMesh::new();
    let twist_rad = twist_deg.to_radians();
    let sc_end = scale_end.clamp(0.05, 10.0);
    let rings = crate::primitives::add_sweep_rings(&mut m, path, closed, Vec3::Z, "sweep", &|i| {
        let u = (i as f64) / ((n - 1).max(1) as f64);
        let sc = 1.0 + (sc_end - 1.0) * u;
        let (st, ct) = (twist_rad * u).fsin_cos();
        prof.iter().map(|&(px, py)| ((px * ct - py * st) * sc, (px * st + py * ct) * sc)).collect()
    })?;

    crate::primitives::sweep_walls_and_caps(&mut m, &rings, closed, rev, op_id);
    m.ensure_outward_winding();
    Ok(m)
}
