//! Blender's Triangulate quad methods (Beauty, Fixed, Fixed Alternate, Shortest Diagonal,
//! Longest Diagonal); checked against Blender 5.1 on skewed non-planar quads.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;

/// How a quad is split (Blender's `quad_method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadMethod {
    Beauty,
    Fixed,
    FixedAlternate,
    ShortestDiagonal,
    LongestDiagonal,
}

impl QuadMethod {
    pub fn parse(s: &str) -> Option<QuadMethod> {
        Some(match s.to_ascii_lowercase().as_str() {
            "beauty" => QuadMethod::Beauty,
            "fixed" => QuadMethod::Fixed,
            "fixed_alternate" | "alternate" => QuadMethod::FixedAlternate,
            "shortest" | "shortest_diagonal" => QuadMethod::ShortestDiagonal,
            "longest" | "longest_diagonal" => QuadMethod::LongestDiagonal,
            _ => return None,
        })
    }
}

/// 2D coordinates in the plane of `n` (Blender's `axis_dominant_v3_to_m3`).
fn project(n: Vec3, p: Vec3) -> (f64, f64) {
    let f = n.x * n.x + n.y * n.y;
    let r1 = if f > 1e-35 {
        let d = 1.0 / f.sqrt();
        Vec3::new(n.y * d, -n.x * d, 0.0)
    } else {
        Vec3::new(if n.z >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0)
    };
    let r2 = n.cross(r1);
    (r1.dot(p), r2.dot(p))
}

fn cross_tri(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (a.0 - b.0) * (b.1 - c.1) + (a.1 - b.1) * (c.0 - b.0)
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Blender's `BLI_polyfill_beautify_quad_rotate_calc`: how much better the 1-3 diagonal (0-based)
/// is than the 0-2 one (`None` when the quad cannot be split along 1-3).
fn beauty_gain_13(v: [(f64, f64); 4]) -> Option<f64> {
    let [v1, v2, v3, v4] = v;
    let a234 = cross_tri(v2, v3, v4);
    let a241 = cross_tri(v2, v4, v1);
    let a123 = cross_tri(v1, v2, v3);
    let a134 = cross_tri(v1, v3, v4);
    if (a123 >= 0.0) != (a134 >= 0.0) || a123.abs() <= f64::EPSILON || a134.abs() <= f64::EPSILON {
        return None;
    }
    if (a234 >= 0.0) != (a241 >= 0.0) {
        return None;
    }
    let (l12, l23, l34, l41, l13, l24) = (dist(v1, v2), dist(v2, v3), dist(v3, v4), dist(v4, v1), dist(v1, v3), dist(v2, v4));
    let f13 = a123 / (l12 + l23 + l13) + a134 / (l34 + l41 + l13);
    let f24 = a234 / (l23 + l34 + l24) + a241 / (l41 + l12 + l24);
    Some(f24 - f13)
}

/// Positive when the 1-3 diagonal (0-based) is the better split.
/// An exact tie (a rectangle, any cocircular quad) takes the 1-3 diagonal, as Blender's
/// `split_24 = cost > 0` test does when its float arithmetic gives 0.
fn beauty_prefers_13(v: [(f64, f64); 4]) -> bool {
    let perimeter: f64 = v.iter().zip(v.iter().cycle().skip(1)).map(|(a, b)| dist(*a, *b)).sum();
    beauty_gain_13(v).is_some_and(|g| g > -1e-12 * perimeter)
}

/// Blender's `BLI_polyfill_beautify_quad_rotate_calc_ex` (lock_degenerate off) as a gain:
/// Positive when the 1-3 diagonal (0-based) beats 0-2, with the quad's area (Blender's `r_area`).
/// `f64::MAX` = "always rotate" (the 0-2 split is unusable).
fn ngon_gain(v: [(f64, f64); 4]) -> Option<(f64, f64)> {
    const EPS_ZERO_AREA: f64 = 1e-12;
    let [v1, v2, v3, v4] = v;
    let a234 = cross_tri(v2, v3, v4);
    let a241 = cross_tri(v2, v4, v1);
    let a123 = cross_tri(v1, v2, v3);
    let a134 = cross_tri(v1, v3, v4);
    let area = (a234.abs() + a241.abs() + a123.abs() + a134.abs()) / 8.0;
    // The new split (1-3: triangles 234, 241) must be usable; an unusable current one (0-2:
    // triangles 123, 134) is always rotated away.
    if (a234 >= 0.0) != (a241 >= 0.0) || a234.abs() <= EPS_ZERO_AREA || a241.abs() <= EPS_ZERO_AREA {
        return None;
    }
    if (a123 >= 0.0) != (a134 >= 0.0) || a123.abs() <= EPS_ZERO_AREA || a134.abs() <= EPS_ZERO_AREA {
        return Some((f64::MAX, area));
    }
    let (l12, l23, l34, l41, l13, l24) = (dist(v1, v2), dist(v2, v3), dist(v3, v4), dist(v4, v1), dist(v1, v3), dist(v2, v4));
    let f13 = a123.abs() / (l12 + l23 + l13) + a134.abs() / (l34 + l41 + l13);
    let f24 = a234.abs() / (l23 + l34 + l24) + a241.abs() / (l41 + l12 + l24);
    Some((f24 - f13, area))
}

/// Blender's `BLI_polyfill_beautify`: rotate the inner diagonals of an ear-clipped polygon
/// (`tris`, local corner indices, wound like the polygon) best improvement first, until no
/// rotation improves the triangles by more than Blender's `1e-6 * max(area, 1)`. `pts` are the
/// corners projected to the polygon's plane. Blender also takes the float-rounding "gains" of
/// exact ties (a regular polygon's cocircular quads) on its first pass; Marmor leaves ties alone.
pub fn polyfill_beautify(pts: &[(f64, f64)], tris: &mut [[usize; 3]]) {
    let n = pts.len();
    let boundary = |a: usize, b: usize| (a + 1) % n == b || (b + 1) % n == a;
    for _ in 0..(4 * n * n) {
        let mut best: Option<(f64, usize, usize, [usize; 4])> = None;
        for t1 in 0..tris.len() {
            for e in 0..3 {
                let (a, c) = (tris[t1][e], tris[t1][(e + 1) % 3]);
                if boundary(a, c) || a > c {
                    continue;
                }
                let b = tris[t1][(e + 2) % 3];
                // The other triangle holds the edge as (c, a).
                let Some((t2, d)) = tris.iter().enumerate().find_map(|(t2, t)| {
                    (0..3).find(|&k| t[k] == c && t[(k + 1) % 3] == a).map(|k| (t2, t[(k + 2) % 3]))
                }) else {
                    continue;
                };
                // Quad (a, d, c, b) wound like the triangles (a, c, b) and (c, a, d).
                let q = [a, d, c, b];
                if let Some((g, area)) = ngon_gain(q.map(|i| pts[i])) {
                    if g > 1e-6 * area.fmax(1.0) && best.is_none_or(|bb| g > bb.0) {
                        best = Some((g, t1, t2, q));
                    }
                }
            }
        }
        let Some((_, t1, t2, [a, d, c, b])) = best else { break };
        tris[t1] = [a, d, b];
        tris[t2] = [d, c, b];
    }
}

/// Blender's `span_tri_v2_sign`: 1 convex, 0 tangential, -1 concave (for a clockwise polygon).
fn span_sign(v1: (f64, f64), v2: (f64, f64), v3: (f64, f64)) -> i8 {
    // area_tri_signed_v2_alt_2x(v3, v2, v1) = (v2 - v3) x (v1 - v3)
    let a = (v2.0 - v3.0) * (v1.1 - v3.1) - (v1.0 - v3.0) * (v2.1 - v3.1);
    i8::from(a > 0.0) - i8::from(a < 0.0)
}

/// Blender's `BLI_polyfill_calc` (ear clipping with its clip-even and sweep orders) on a polygon
/// whose corners `pts` wind clockwise, as `BM_face_triangulate` projects them. Triangles are
/// (previous, ear, next) in corner indices, wound like the polygon.
pub fn blender_polyfill(pts: &[(f64, f64)]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut sign: Vec<i8> = (0..n).map(|i| span_sign(pts[prev[i]], pts[i], pts[next[i]])).collect();
    let mut concave = sign.iter().filter(|&&s| s != 1).count();
    let (mut head, mut count) = (0usize, n);
    let (mut ear_init, mut reverse) = (0usize, false);
    let mut tris = Vec::with_capacity(n - 2);
    while count > 3 {
        let ear = {
            let check = |e: usize, accept: i8, sign: &[i8], next: &[usize], prev: &[usize]| -> bool {
                if concave == 0 {
                    return true;
                }
                if sign[e] != accept {
                    return false;
                }
                let (v1, v2, v3) = (pts[prev[e]], pts[e], pts[next[e]]);
                let mut checked = 0;
                let mut c = next[next[e]];
                while c != prev[e] {
                    if sign[c] != 1 {
                        let v = pts[c];
                        if span_sign(v3, v1, v) != -1 && span_sign(v1, v2, v) != -1 && span_sign(v2, v3, v) != -1 {
                            return false;
                        }
                        checked += 1;
                        if checked == concave {
                            break;
                        }
                    }
                    c = next[c];
                }
                true
            };
            let mut found = None;
            'pass: for accept in [1i8, 0] {
                let mut e = ear_init;
                for _ in 0..count {
                    if check(e, accept, &sign, &next, &prev) {
                        found = Some(e);
                        break 'pass;
                    }
                    e = if reverse { prev[e] } else { next[e] };
                }
            }
            found.unwrap_or_else(|| {
                // Degenerate polygon: the first corner that is not concave (else the last tried).
                let mut e = ear_init;
                for _ in 0..count {
                    if sign[e] != -1 {
                        return e;
                    }
                    e = next[e];
                }
                e
            })
        };
        if sign[ear] != 1 {
            concave -= 1;
        }
        let (p, q) = (prev[ear], next[ear]);
        tris.push([p, ear, q]);
        next[p] = q;
        prev[q] = p;
        if head == ear {
            head = q;
        }
        count -= 1;
        for x in [p, q] {
            if sign[x] != 1 {
                sign[x] = span_sign(pts[prev[x]], pts[x], pts[next[x]]);
                if sign[x] == 1 {
                    concave -= 1;
                }
            }
        }
        ear_init = if reverse { prev[p] } else { next[q] };
        if sign[ear_init] != 1 {
            ear_init = if reverse { prev[ear_init] } else { next[ear_init] };
            reverse = !reverse;
        }
    }
    if count == 3 {
        tris.push([head, next[head], next[next[head]]]);
    }
    tris
}

/// The corners of face `fi` projected to its plane, wound clockwise (Blender's
/// `axis_dominant_v3_to_m3_negate`).
fn face_points_cw(mesh: &PolyMesh, fi: usize) -> Vec<(f64, f64)> {
    let f = &mesh.faces[fi];
    let n = f.verts.len();
    let mut nrm = Vec3::ZERO;
    for (k, &v) in f.verts.iter().enumerate() {
        nrm += mesh.verts[v].cross(mesh.verts[f.verts[(k + 1) % n]]);
    }
    let nrm = nrm.normalized();
    let mut pts: Vec<(f64, f64)> = f.verts.iter().map(|&v| project(nrm, mesh.verts[v])).collect();
    let mut twice_area = 0.0;
    for (k, a) in pts.iter().enumerate() {
        let b = pts[(k + 1) % n];
        twice_area += a.0 * b.1 - b.0 * a.1;
    }
    if twice_area > 0.0 {
        for p in &mut pts {
            p.0 = -p.0;
        }
    }
    pts
}

/// Blender's `BM_face_calc_tessellation` with `use_fixed_quad` off: a triangle as it is, anything
/// larger ear-clipped on its projection along the face normal `nrm` (BMesh keeps the stored normal
/// of the shape before an operator moved the corners). Triangles index into `pts`.
pub(crate) fn tessellate_face(nrm: Vec3, pts: &[Vec3]) -> Vec<[usize; 3]> {
    if pts.len() == 3 {
        return vec![[0, 1, 2]];
    }
    let mut p2: Vec<(f64, f64)> = pts.iter().map(|&p| project(nrm, p)).collect();
    let n = p2.len();
    let twice_area: f64 = (0..n).map(|k| p2[k].0 * p2[(k + 1) % n].1 - p2[(k + 1) % n].0 * p2[k].1).sum();
    if twice_area > 0.0 {
        for p in &mut p2 {
            p.0 = -p.0;
        }
    }
    blender_polyfill(&p2)
}

/// True when the quad `q` is split along its 1-3 diagonal (else 0-2).
pub fn split_13(m: &PolyMesh, q: [usize; 4], method: QuadMethod) -> bool {
    let p = q.map(|i| m.verts[i]);
    let d02 = (p[0] - p[2]).len_sq();
    let d13 = (p[1] - p[3]).len_sq();
    match method {
        QuadMethod::Fixed => false,
        QuadMethod::FixedAlternate => true,
        // Blender keeps the 1-3 diagonal unless the other one is strictly shorter (longer); a
        // tie (a rectangle) within rounding takes 1-3 too.
        QuadMethod::ShortestDiagonal => d13 <= d02 + 1e-12 * (d02 + d13),
        QuadMethod::LongestDiagonal => d13 >= d02 - 1e-12 * (d02 + d13),
        QuadMethod::Beauty => {
            let mut n = Vec3::ZERO;
            for i in 0..4 {
                n += p[i].cross(p[(i + 1) % 4]);
            }
            let n = n.normalized();
            beauty_prefers_13(p.map(|x| project(n, x)))
        }
    }
}

/// How a face of five or more corners is split (Blender's `ngon_method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NgonMethod {
    /// Ear clipping, then the inner diagonals rotated for the best-shaped triangles (default).
    Beauty,
    /// Ear clipping only.
    Clip,
}

impl NgonMethod {
    pub fn parse(s: &str) -> Option<NgonMethod> {
        Some(match s.to_ascii_lowercase().as_str() {
            "beauty" => NgonMethod::Beauty,
            "clip" | "ear_clip" => NgonMethod::Clip,
            _ => return None,
        })
    }
}

/// `triangulate(min_verts, quad_method=, ngon_method=)`: quads split by `method`, larger faces by
/// ear clipping, with Blender's Beauty pass when `ngon` is [`NgonMethod::Beauty`].
pub fn triangulate_ex(mesh: &PolyMesh, min_verts: usize, method: QuadMethod, ngon: NgonMethod) -> Result<PolyMesh, String> {
    let mut out = triangulate(mesh, min_verts, method)?;
    // Re-split every face of 5+ corners as Blender: its ear clipping, then (Beauty) the rotations.
    let mut faces = Vec::with_capacity(out.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        if n < 5 || n < min_verts {
            continue;
        }
        let pts = face_points_cw(mesh, fi);
        let mut tris = blender_polyfill(&pts);
        if tris.len() != n - 2 {
            continue;
        }
        if ngon == NgonMethod::Beauty {
            polyfill_beautify(&pts, &mut tris);
        }
        let has_uvs = f.uvs.len() == n;
        for [a, b, c] in tris {
            let mut nf = f.clone();
            nf.verts = SmallVec::from_slice(&[f.verts[a], f.verts[b], f.verts[c]]);
            nf.uvs = if has_uvs { vec![f.uvs[a], f.uvs[b], f.uvs[c]] } else { Vec::new() };
            faces.push((fi, nf));
        }
    }
    if faces.is_empty() {
        fix_clashes(mesh, &mut out, min_verts)?;
        return Ok(out);
    }
    // Keep everything that did not come from a 5+ face, then the re-split faces in order.
    let mut kept = Vec::with_capacity(out.faces.len());
    let mut it = faces.into_iter().peekable();
    let mut out_idx = 0usize;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        let produced = if n < min_verts { 1 } else if n == 4 { 2 } else { n - 2 };
        if n >= 5 && n >= min_verts && it.peek().is_some_and(|(src, _)| *src == fi) {
            while it.peek().is_some_and(|(src, _)| *src == fi) {
                if let Some((_, nf)) = it.next() {
                    kept.push(nf);
                }
            }
        } else {
            kept.extend(out.faces[out_idx..out_idx + produced].iter().cloned());
        }
        out_idx += produced;
    }
    out.faces = kept;
    fix_clashes(mesh, &mut out, min_verts)?;
    Ok(out)
}

/// Two faces that share more than one edge (a path through a vertex only they use) can both cut
/// the same diagonal, giving the same triangle twice and an edge used four times. Re-split such
/// faces so they agree ([`crate::triangulate::resolve_clashes`]); `out` holds each source face's
/// triangles in face order (1 face kept whole below `min_verts`, 2 per quad, n - 2 otherwise).
fn fix_clashes(mesh: &PolyMesh, out: &mut PolyMesh, min_verts: usize) -> Result<(), String> {
    let produced = |n: usize| if n < min_verts { 1 } else if n == 4 { 2 } else { n.saturating_sub(2) };
    if mesh.faces.iter().map(|f| produced(f.verts.len())).sum::<usize>() != out.faces.len() {
        return Ok(());
    }
    let mut tris: Vec<Option<SmallVec<[[usize; 3]; 2]>>> = Vec::with_capacity(mesh.faces.len());
    let mut start = 0usize;
    let mut ranges = Vec::with_capacity(mesh.faces.len());
    for f in &mesh.faces {
        let n = f.verts.len();
        let k = produced(n);
        ranges.push(start..start + k);
        let local = |v: usize| f.verts.iter().position(|&w| w == v);
        let mut t: Option<SmallVec<[[usize; 3]; 2]>> = None;
        if n >= min_verts && n > 3 && f.verts.iter().enumerate().all(|(i, v)| !f.verts[..i].contains(v)) {
            t = out.faces[start..start + k]
                .iter()
                .map(|of| match of.verts.as_slice() {
                    [a, b, c] => Some([local(*a)?, local(*b)?, local(*c)?]),
                    _ => None,
                })
                .collect::<Option<SmallVec<[[usize; 3]; 2]>>>();
        }
        tris.push(t);
        start += k;
    }
    let before = tris.clone();
    crate::triangulate::resolve_clashes(mesh, &mut tris, false).map_err(|e| format!("triangulate: {e}"))?;
    if before == tris {
        return Ok(());
    }
    let mut faces = Vec::with_capacity(out.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        let r = ranges[fi].clone();
        match (&tris[fi], &before[fi]) {
            (Some(t), Some(b)) if t != b => {
                let tmpl = out.faces[r.start].clone();
                let has_uvs = f.uvs.len() == f.verts.len();
                for &[a, b, c] in t.iter() {
                    let mut nf = tmpl.clone();
                    nf.verts = SmallVec::from_slice(&[f.verts[a], f.verts[b], f.verts[c]]);
                    nf.uvs = if has_uvs { vec![f.uvs[a], f.uvs[b], f.uvs[c]] } else { Vec::new() };
                    faces.push(nf);
                }
            }
            _ => faces.extend(out.faces[r].iter().cloned()),
        }
    }
    out.faces = faces;
    Ok(())
}

/// `triangulate(min_verts, quad_method=)`: quads split by `method`, larger faces as
/// [`crate::mesh_tools::triangulate`] (ear clipping).
pub fn triangulate(mesh: &PolyMesh, min_verts: usize, method: QuadMethod) -> Result<PolyMesh, String> {
    if min_verts < 4 {
        return Err(format!("triangulate: min_verts must be 4 or more (got {min_verts}); triangles are already triangles"));
    }
    let mut out = crate::mesh_tools::triangulate(mesh, min_verts.max(5))?;
    if min_verts > 4 {
        return Ok(out);
    }
    // Re-split the quads (kept whole above) with the chosen method.
    let mut faces = Vec::with_capacity(out.faces.len() * 2);
    for f in std::mem::take(&mut out.faces) {
        if f.verts.len() != 4 {
            faces.push(f);
            continue;
        }
        let q = [f.verts[0], f.verts[1], f.verts[2], f.verts[3]];
        let tris: [[usize; 3]; 2] = if split_13(&out, q, method) { [[0, 1, 3], [1, 2, 3]] } else { [[0, 1, 2], [0, 2, 3]] };
        let has_uvs = f.uvs.len() == 4;
        for t in tris {
            let mut nf = f.clone();
            nf.verts = SmallVec::from_slice(&[q[t[0]], q[t[1]], q[t[2]]]);
            nf.uvs = if has_uvs { vec![f.uvs[t[0]], f.uvs[t[1]], f.uvs[t[2]]] } else { Vec::new() };
            faces.push(nf);
        }
    }
    out.faces = faces;
    Ok(out)
}
