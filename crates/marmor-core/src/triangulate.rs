//! Polygon triangulation shared by every consumer: `PolyMesh::triangulate_face` (modelling,
//! booleans, checks, volume) and `PolyMesh::triangulate_face_out` (exports and the renderer).
//!
//! Rules (both)
//! * The face is projected onto the plane of its Newell normal, so a face keeps its own winding and
//!   every triangle has the face's orientation. A non-planar face is triangulated in that projection
//!   with plain ear clipping (earcut order) in both, so every consumer sees the same surface.
//! * Quads: split at the one reflex corner (concave) or at the one straight (collinear) corner, so
//!   no zero-area triangle; convex quads, planar or not, use the shorter 3D diagonal unless it leaves
//!   a sliver (an angle under ~1 degree) and the other diagonal does better. A bow-tie keeps the
//!   shorter diagonal.
//! * n-gons: ear clipping that only clips strictly convex corners (never a straight one, so a
//!   collinear run never gets a zero-area triangle) whose triangle holds no other corner (corners
//!   at the same position, as in bridged hole-polygons, do not block). In earcut order on a flat
//!   face a needle waits until no other ear is left: an ear under 1e-6 of its longest side high,
//!   or one whose new diagonal passes within the weld tolerance (1e-6 of the face's size) of another
//!   corner (a nearly straight run of corners, as on a bent face), since the boolean's weld would
//!   delete such a sliver and leave a hole to patch. Among needles the largest turn goes first
//!   (never an inverted one).
//! * A valid (simple or weakly simple) polygon gives `n - 2` triangles with positive area that tile
//!   it exactly: no zero-area triangle, no overlap. Degenerate input (self-crossing outlines) still
//!   gives `n - 2` triangles so every edge stays covered; a zero-area n-gon gives none.
//!
//! Output (`triangulate_face_out`) on a flat face (out of plane by at most 1e-6 of its size, the
//! weld tolerance): the best-shaped ear first, then Lawson flips of
//! interior diagonals towards the constrained Delaunay triangulation (polygon and bridge edges never
//! flip; a flip needs both new triangles properly convex). This only changes diagonals inside a flat
//! face, so the surface is exactly the one the modelling code and the checks see; it removes the
//! needles of fans across collinear runs. (Modelling keeps the earcut diagonals on flat faces too:
//! the boolean kernel's arrangement, and so fillet, groove and bevel results, depend on them.)
//!
//! Both are pure functions of the corner positions (no hashing): the same in every run and in
//! every export format.

use crate::fmath::Fmath;
use crate::math::Vec3;
use smallvec::SmallVec;
use std::sync::{Mutex, OnceLock};

pub type Tri = [usize; 3];

#[inline]
fn turn(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

#[inline]
fn d2(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

/// Shape quality of a triangle: 1 for equilateral, 0 for degenerate (4·sqrt3·area / sum of squared sides).
#[inline]
fn quality(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    let s = d2(a, b) + d2(b, c) + d2(c, a);
    if s <= 0.0 {
        0.0
    } else {
        2.0 * 3f64.sqrt() * turn(a, b, c) / s
    }
}

/// `quality` of a triangle in 3D (unsigned).
#[inline]
fn quality3(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let s = (b - a).len_sq() + (c - b).len_sq() + (a - c).len_sq();
    if s <= 0.0 {
        0.0
    } else {
        2.0 * 3f64.sqrt() * (b - a).cross(c - a).len() / s
    }
}

/// Raw (unnormalised) Newell normal of a polygon, origin-shifted to the first corner.
pub fn newell(pts: &[Vec3]) -> Vec3 {
    let n = pts.len();
    let mut norm = Vec3::ZERO;
    if n < 3 {
        return norm;
    }
    let o = pts[0];
    for i in 0..n {
        let a = pts[i] - o;
        let b = pts[(i + 1) % n] - o;
        norm.x += (a.y - b.y) * (a.z + b.z);
        norm.y += (a.z - b.z) * (a.x + b.x);
        norm.z += (a.x - b.x) * (a.y + b.y);
    }
    norm
}

/// Triangulation for exports and rendering (best ears and Delaunay flips on flat faces); returns
/// corner-index triples.
pub fn triangulate(pts3: &[Vec3]) -> SmallVec<[Tri; 2]> {
    remembered(pts3, true)
}

/// Triangulation for modelling and checks (earcut order everywhere); returns corner-index triples.
pub fn triangulate_stable(pts3: &[Vec3]) -> SmallVec<[Tri; 2]> {
    remembered(pts3, false)
}

/// A polygon cut before.
struct Known {
    shaped: bool,
    pts: Box<[Vec3]>,
    tris: SmallVec<[Tri; 2]>,
}

/// Cutting a polygon takes a time that grows with the square of its corners or worse, and every
/// step of a script reads the same large faces several times over: what was cut stays known until
/// another polygon needs its place.
fn remembered(pts3: &[Vec3], shaped: bool) -> SmallVec<[Tri; 2]> {
    use std::hash::Hasher;
    const PLACES: usize = 8192;
    static KNOWN: OnceLock<Vec<Mutex<Option<Known>>>> = OnceLock::new();
    if !(6..=2048).contains(&pts3.len()) {
        return triangulate_with(pts3, shaped, &|_, _| false);
    }
    let mut h = crate::hash::Mix::default();
    h.write_u8(u8::from(shaped));
    for p in pts3 {
        h.write_u64(p.x.to_bits());
        h.write_u64(p.y.to_bits());
        h.write_u64(p.z.to_bits());
    }
    let place = &KNOWN.get_or_init(|| (0..PLACES).map(|_| Mutex::new(None)).collect())[h.finish() as usize % PLACES];
    let same = |k: &&Known| k.shaped == shaped && k.pts.len() == pts3.len() && k.pts.iter().zip(pts3).all(|(a, b)| a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits() && a.z.to_bits() == b.z.to_bits());
    if let Some(k) = place.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(same) {
        return k.tris.clone();
    }
    let tris = triangulate_with(pts3, shaped, &|_, _| false);
    *place.lock().unwrap_or_else(|e| e.into_inner()) = Some(Known { shaped, pts: pts3.into(), tris: tris.clone() });
    tris
}

/// Triangulation that avoids the diagonals `forbid(i, j)` (corner indices) where the polygon
/// allows another clean split; used to keep two faces from cutting the same diagonal.
pub fn triangulate_avoiding(pts3: &[Vec3], shaped: bool, forbid: &dyn Fn(usize, usize) -> bool) -> SmallVec<[Tri; 2]> {
    triangulate_with(pts3, shaped, forbid)
}

fn triangulate_with(pts3: &[Vec3], shaped: bool, forbid: &dyn Fn(usize, usize) -> bool) -> SmallVec<[Tri; 2]> {
    let n = pts3.len();
    let mut out: SmallVec<[Tri; 2]> = SmallVec::new();
    if n < 3 {
        return out;
    }
    if n == 3 {
        out.push([0, 1, 2]);
        return out;
    }
    let nrm = newell(pts3);
    let len = nrm.len();
    let shorter_diag = || usize::from((pts3[0] - pts3[2]).len_sq() > (pts3[1] - pts3[3]).len_sq());
    if len.partial_cmp(&1e-15) != Some(std::cmp::Ordering::Greater) || !len.is_finite() {
        // Zero-area face (all corners collinear, or micro-scale): a quad still gets the
        // shorter-diagonal split so it is never dropped; a larger degenerate polygon gives nothing.
        if n == 4 {
            let k = shorter_diag();
            out.push([k, k + 1, (k + 2) % 4]);
            out.push([k, (k + 2) % 4, (k + 3) % 4]);
        }
        return out;
    }
    let normal = nrm / len;
    let u_axis = if normal.x.abs() < 0.9 { normal.cross(Vec3::X) } else { normal.cross(Vec3::Y) }.normalized();
    let v_axis = normal.cross(u_axis).normalized();
    let mut c = Vec3::ZERO;
    for &p in pts3 {
        c += p;
    }
    c = c / n as f64;
    let pts: SmallVec<[(f64, f64); 16]> = pts3
        .iter()
        .map(|&p| {
            let d = p - c;
            (d.dot(u_axis), d.dot(v_axis))
        })
        .collect();
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for &(x, y) in &pts {
        lo = (lo.0.fmin(x), lo.1.fmin(y));
        hi = (hi.0.fmax(x), hi.1.fmax(y));
    }
    let span = (hi.0 - lo.0).fmax(hi.1 - lo.1).fmax(1e-300);
    // Area-unit tolerance for "on the line" (relative to the face size).
    let eps = span * span * 1e-12;
    // A corner is straight when its turn is within angle ~1e-9 rad (or `eps`) of zero.
    let flat = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| -> bool {
        turn(a, b, c) <= eps.fmax(1e-9 * (d2(a, b) * d2(b, c)).sqrt())
    };

    if n == 4 {
        let corner = |k: usize| (pts[(k + 3) % 4], pts[k], pts[(k + 1) % 4]);
        let reflex: SmallVec<[usize; 4]> = (0..4)
            .filter(|&k| {
                let (a, b, c) = corner(k);
                turn(a, b, c) < -eps
            })
            .collect();
        let straight: SmallVec<[usize; 4]> = (0..4)
            .filter(|&k| {
                let (a, b, c) = corner(k);
                let t = turn(a, b, c);
                t >= -eps && flat(a, b, c)
            })
            .collect();
        // Split at a reflex corner (concave quad) or at a straight corner (a triangle with a point
        // on one side); otherwise the shorter diagonal. Two reflex corners = self-crossing bow-tie:
        // shorter diagonal so self-intersection checks still see the fold.
        let k = match (reflex.as_slice(), straight.as_slice()) {
            ([k], _) => *k,
            ([], [k]) => *k,
            ([], []) => {
                // Convex: shorter diagonal, unless it leaves a sliver (an angle under ~1 degree, e.g.
                // a nearly straight corner) and the other diagonal does better.
                let k = shorter_diag();
                let worst = |k: usize| {
                    let q = |a: usize, b: usize, c: usize| quality3(pts3[a], pts3[b], pts3[c]);
                    q(k, k + 1, (k + 2) % 4).fmin(q(k, (k + 2) % 4, (k + 3) % 4))
                };
                let (wk, wo) = (worst(k), worst(1 - k));
                if wk < 0.03 && wo > wk * 1.5 { 1 - k } else { k }
            }
            _ => shorter_diag(),
        };
        // A forbidden diagonal (another face cuts it too) gives way to the other one, unless
        // the quad is concave there (the other split would fold).
        let k = if reflex.is_empty() && forbid(k, (k + 2) % 4) && !forbid((k + 1) % 4, (k + 3) % 4) { (k + 1) % 4 } else { k };
        out.push([k, (k + 1) % 4, (k + 2) % 4]);
        out.push([k, (k + 2) % 4, (k + 3) % 4]);
        return out;
    }

    // A warped face (and every face in modelling) keeps plain ear-clipping order: the first clean
    // ear from the start. Output on a flat face takes the best-shaped ear, then flips towards Delaunay.
    // (On a warped face other diagonals would change the surface itself.)
    let warp = pts3.iter().map(|&p| (p - c).dot(normal).abs()).fold(0.0, f64::fmax);
    // Flat within the weld tolerance (1e-6 of the size): another diagonal moves the surface less
    // than two points the engine already treats as one.
    let flat_face = warp <= 1e-6 * span;
    let same = |p: (f64, f64), q: (f64, f64)| d2(p, q) <= eps;
    let mut poly: Vec<usize> = (0..n).collect();
    let mut tris: Vec<Tri> = Vec::with_capacity(n - 2);
    // Small polygons pick the best-shaped ear each step (O(n^3), n <= 64); larger ones take the first
    // decent ear walking on from the last clip (earcut order) and rely on the flip pass for shape.
    let first_ear = !(shaped && flat_face);
    let exhaustive = n <= 64 && !first_ear;
    let mut start = 0usize;
    while poly.len() > 3 {
        let m = poly.len();
        let ear_at = |i: usize, avoid: bool, needles: bool| -> Option<f64> {
            let (ip, ic, inx) = (poly[(i + m - 1) % m], poly[i], poly[(i + 1) % m]);
            let (a, b, c) = (pts[ip], pts[ic], pts[inx]);
            if flat(a, b, c) || (avoid && m > 3 && forbid(ip, inx)) {
                return None;
            }
            let tol = eps;
            // Needles wait until no other ear is left (a bent hull wall in old_latch: its nearly
            // straight run of corners gave needles 5e-8 mm high; the boolean's weld deleted one and
            // patching the hole folded the next, so every later cut went to the exact kernel):
            // * an ear under 1e-6 of its own longest side high; relative to the ear, not to the
            //   face, so a small but well-shaped ear is not put off (that broke a grooved loft
            //   hull's cut, groove_lang);
            // * an ear whose new diagonal c -> a passes within the weld tolerance (1e-6 of the
            //   face's size) of another corner (on that wall the far corners were clipped first
            //   and left the run on its own, with nothing but needles to clip);
            // * only on a face flat within the weld tolerance, in earcut order: on a warped face
            //   another diagonal would change the surface itself.
            let tiered = first_ear && flat_face;
            let wait = tiered && !needles;
            let band = if wait { (1e-6 * span * d2(c, a).sqrt()).fmax(tol) } else { tol };
            if wait && turn(a, b, c) <= 1e-6 * d2(a, b).fmax(d2(b, c)).fmax(d2(c, a)) {
                return None;
            }
            for &jj in poly.iter().take(m) {
                if jj == ip || jj == ic || jj == inx {
                    continue;
                }
                let p = pts[jj];
                if same(p, a) || same(p, b) || same(p, c) {
                    continue;
                }
                if turn(a, b, p) >= -tol && turn(b, c, p) >= -tol && turn(c, a, p) >= -band {
                    return None;
                }
            }
            // Among needles (the last resort) the largest turn wins.
            Some(if tiered && needles { turn(a, b, c) } else { quality(a, b, c) })
        };
        let choose = |avoid: bool, needles: bool| -> Option<(usize, f64)> {
            let mut pick: Option<(usize, f64)> = None;
            if exhaustive {
                for i in 0..m {
                    if let Some(q) = ear_at(i, avoid, needles) {
                        if pick.is_none_or(|(_, bq)| q > bq) {
                            pick = Some((i, q));
                        }
                    }
                }
            } else {
                for s in 0..m {
                    let i = (start + s) % m;
                    if let Some(q) = ear_at(i, avoid, needles) {
                        if pick.is_none_or(|(_, bq)| q > bq) {
                            pick = Some((i, q));
                        }
                        // Earcut order takes the first clean ear; among needles it looks at all of
                        // them for the largest turn.
                        let stop = if first_ear { !(needles && flat_face) } else { q >= 0.1 };
                        if stop {
                            break;
                        }
                    }
                }
            }
            pick
        };
        // Avoid forbidden diagonals while a clean ear allows it; needles last.
        let pick = choose(true, false)
            .or_else(|| choose(false, false))
            .or_else(|| choose(true, true))
            .or_else(|| choose(false, true));
        let i = match pick {
            Some((i, _)) => i,
            None => {
                // No clean ear (self-touching or degenerate outline): clip the corner with the
                // largest turn, so the damage stays local and every edge stays covered.
                (0..m)
                    .max_by(|&x, &y| {
                        let tx = turn(pts[poly[(x + m - 1) % m]], pts[poly[x]], pts[poly[(x + 1) % m]]);
                        let ty = turn(pts[poly[(y + m - 1) % m]], pts[poly[y]], pts[poly[(y + 1) % m]]);
                        tx.total_cmp(&ty).then(y.cmp(&x))
                    })
                    .unwrap_or(0)
            }
        };
        tris.push([poly[(i + m - 1) % m], poly[i], poly[(i + 1) % m]]);
        poly.remove(i);
        start = if first_ear { 0 } else { i % poly.len() };
    }
    tris.push([poly[0], poly[1], poly[2]]);
    if shaped && flat_face {
        delaunay_flips(&pts, &mut tris, eps, forbid);
    }
    out.extend(tris);
    out
}

/// Lawson flips of interior diagonals towards the constrained Delaunay triangulation. A polygon edge
/// (corners `i`, `i + 1`) is never flipped; a flip needs both new triangles strictly convex.
fn delaunay_flips(pts: &[(f64, f64)], tris: &mut [Tri], eps: f64, forbid: &dyn Fn(usize, usize) -> bool) {
    let n = pts.len();
    let boundary = |a: usize, b: usize| (a + 1) % n == b || (b + 1) % n == a;
    let mut edges: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(tris.len() * 3);
    let mut dirty = vec![false; tris.len()];
    for _pass in 0..(n + 8) {
        edges.clear();
        for (t, tri) in tris.iter().enumerate() {
            for s in 0..3 {
                let (a, b) = (tri[s], tri[(s + 1) % 3]);
                if !boundary(a, b) {
                    edges.push((a.min(b), a.max(b), t, s));
                }
            }
        }
        edges.sort_unstable();
        dirty.iter_mut().for_each(|d| *d = false);
        let mut flipped = false;
        let mut k = 0;
        while k + 1 < edges.len() {
            let (e0, e1) = (edges[k], edges[k + 1]);
            if (e0.0, e0.1) != (e1.0, e1.1) {
                k += 1;
                continue;
            }
            k += 2;
            let (t0, s0, t1, s1) = (e0.2, e0.3, e1.2, e1.3);
            if t0 == t1 || dirty[t0] || dirty[t1] {
                continue;
            }
            // Triangle t0 = (a, b, c) with shared edge a->b; t1 = (b, a, d).
            let a = tris[t0][s0];
            let b = tris[t0][(s0 + 1) % 3];
            let c = tris[t0][(s0 + 2) % 3];
            if tris[t1][s1] != b || tris[t1][(s1 + 1) % 3] != a {
                continue; // inconsistent orientation (degenerate input): leave it
            }
            let d = tris[t1][(s1 + 2) % 3];
            if c == d || forbid(c, d) {
                continue;
            }
            let (pa, pb, pc, pd) = (pts[a], pts[b], pts[c], pts[d]);
            // New triangles (c, a, d) and (d, b, c) must both be properly convex.
            let l2 = d2(pa, pb).fmax(d2(pc, pd));
            let tol_t = eps.fmax(1e-9 * l2);
            if turn(pc, pa, pd) <= tol_t || turn(pd, pb, pc) <= tol_t {
                continue;
            }
            if in_circle(pa, pb, pc, pd) <= 1e-9 * l2 * l2 {
                continue;
            }
            tris[t0] = [c, a, d];
            tris[t1] = [d, b, c];
            dirty[t0] = true;
            dirty[t1] = true;
            flipped = true;
        }
        if !flipped {
            break;
        }
    }
}

/// > 0 when `d` lies strictly inside the circumcircle of the counter-clockwise triangle (a, b, c).
fn in_circle(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> f64 {
    let (adx, ady) = (a.0 - d.0, a.1 - d.1);
    let (bdx, bdy) = (b.0 - d.0, b.1 - d.1);
    let (cdx, cdy) = (c.0 - d.0, c.1 - d.1);
    let ad = adx * adx + ady * ady;
    let bd = bdx * bdx + bdy * bdy;
    let cd = cdx * cdx + cdy * cdy;
    adx * (bdy * cd - bd * cdy) - ady * (bdx * cd - bd * cdx) + ad * (bdx * cdy - bdy * cdx)
}

/// Triangles of one face (corner indices); a zero-area face gets a fan so every edge stays covered.
fn face_tris(m: &crate::mesh::PolyMesh, fi: usize, shaped: bool, forbid: &dyn Fn(usize, usize) -> bool) -> SmallVec<[Tri; 2]> {
    let fv = &m.faces[fi].verts;
    let n = fv.len();
    let pts: SmallVec<[Vec3; 16]> = fv.iter().map(|&v| m.verts[v]).collect();
    let mut t = triangulate_with(&pts, shaped, forbid);
    if n >= 3 && t.len() != n - 2 {
        t = (1..n - 1).map(|i| [0, i, i + 1]).collect();
    }
    t
}

/// Triangles of every face of a mesh (corner indices per face), with no clash between faces:
/// [`resolve_clashes`] then the checks it makes. `shaped` = the export triangulation.
pub fn mesh_triangles(m: &crate::mesh::PolyMesh, shaped: bool) -> Result<Vec<SmallVec<[Tri; 2]>>, String> {
    let mut tris: Vec<Option<SmallVec<[Tri; 2]>>> = (0..m.faces.len()).map(|fi| Some(face_tris(m, fi, shaped, &|_, _| false))).collect();
    resolve_clashes(m, &mut tris, shaped)?;
    Ok(tris.into_iter().map(Option::unwrap_or_default).collect())
}

#[inline]
fn pair(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Diagonals (vertex pairs, sorted, deduplicated) a face's triangles add.
fn diagonals(m: &crate::mesh::PolyMesh, fi: usize, t: &[Tri]) -> Vec<(usize, usize)> {
    let fv = &m.faces[fi].verts;
    let n = fv.len();
    let mut d: Vec<(usize, usize)> = Vec::new();
    for tri in t {
        for s in 0..3 {
            let (a, b) = (tri[s], tri[(s + 1) % 3]);
            if (a + 1) % n == b || (b + 1) % n == a {
                continue;
            }
            let g = pair(fv[a], fv[b]);
            if g.0 != g.1 {
                d.push(g);
            }
        }
    }
    d.sort_unstable();
    d.dedup();
    d
}

/// Make per-face triangulations (corner indices; `None` = face kept whole) agree across faces.
///
/// Two faces may share more than one edge (a path through a vertex only they use) or two
/// corners that no edge joins; triangulated on their own, both can cut the same diagonal, and the
/// triangle mesh then has an edge used four times or the same triangle twice. Each face whose
/// diagonal is also another face's diagonal, or an edge of the mesh, is split again avoiding
/// those (it has other clean splits whenever its polygon allows). Then the result is checked:
/// every face edge covered once, every diagonal once each way inside its face, no diagonal shared
/// with another face or an edge, no triangle twice. A failure is an error naming the place.
pub fn resolve_clashes(m: &crate::mesh::PolyMesh, tris: &mut [Option<SmallVec<[Tri; 2]>>], shaped: bool) -> Result<(), String> {
    use std::collections::BTreeMap;
    // Mesh edges with their faces; a diagonal clashes with an edge of another face (a face's own
    // repeated corners, as in a bridged hole, do not count).
    let mut edges: Vec<((usize, usize), usize)> = Vec::new();
    for (fi, f) in m.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            if a != b {
                edges.push((pair(a, b), fi));
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let edge_of_other = |p: (usize, usize), fi: usize| {
        let start = edges.partition_point(|e| e.0 < p);
        edges[start..].iter().take_while(|e| e.0 == p).any(|e| e.1 != fi)
    };
    // Every diagonal with the faces that cut it.
    let mut all: Vec<((usize, usize), usize)> = Vec::new();
    for (fi, t) in tris.iter().enumerate() {
        if let Some(t) = t {
            all.extend(diagonals(m, fi, t).into_iter().map(|d| (d, fi)));
        }
    }
    all.sort_unstable();
    let clash_faces = |all: &[((usize, usize), usize)]| -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < all.len() {
            let mut j = i + 1;
            while j < all.len() && all[j].0 == all[i].0 {
                j += 1;
            }
            if j - i > 1 || all[i..j].iter().any(|e| edge_of_other(e.0, e.1)) {
                out.extend(all[i..j].iter().map(|e| e.1));
            }
            i = j;
        }
        out.sort_unstable();
        out.dedup();
        out
    };
    let mut clashing = clash_faces(&all);
    if !clashing.is_empty() {
        let mut map: BTreeMap<(usize, usize), SmallVec<[usize; 2]>> = BTreeMap::new();
        for &(d, fi) in &all {
            map.entry(d).or_default().push(fi);
        }
        for _round in 0..4 {
            if clashing.is_empty() {
                break;
            }
            for &fi in &clashing {
                let Some(old) = tris[fi].clone() else { continue };
                let fv = &m.faces[fi].verts;
                let new = {
                    let forbid = |i: usize, j: usize| {
                        let g = pair(fv[i], fv[j]);
                        g.0 != g.1 && (edge_of_other(g, fi) || map.get(&g).is_some_and(|fs| fs.iter().any(|&f| f != fi)))
                    };
                    face_tris(m, fi, shaped, &forbid)
                };
                for d in diagonals(m, fi, &old) {
                    if let Some(fs) = map.get_mut(&d) {
                        fs.retain(|f| *f != fi);
                        if fs.is_empty() {
                            map.remove(&d);
                        }
                    }
                }
                for d in diagonals(m, fi, &new) {
                    map.entry(d).or_default().push(fi);
                }
                tris[fi] = Some(new);
            }
            let flat: Vec<((usize, usize), usize)> = map.iter().flat_map(|(d, fs)| fs.iter().map(move |&f| (*d, f))).collect();
            clashing = clash_faces(&flat);
        }
    }
    let at = |a: usize, b: usize| {
        let (p, q) = (m.verts[a], m.verts[b]);
        format!("({:.5}, {:.5}, {:.5})-({:.5}, {:.5}, {:.5})", p.x, p.y, p.z, q.x, q.y, q.z)
    };
    if let Some(&fi) = clashing.first() {
        let d = tris[fi].as_ref().map(|t| diagonals(m, fi, t)).unwrap_or_default();
        let place = d.iter().find(|g| edge_of_other(**g, fi) || clashing.iter().any(|&f| f != fi && tris[f].as_ref().is_some_and(|t| diagonals(m, f, t).contains(g))));
        let loc = place.map(|g| format!(" at {}", at(g.0, g.1))).unwrap_or_default();
        return Err(format!(
            "triangulation: face {fi} cannot be split into triangles without reusing an edge of a neighbouring face{loc} (the triangle mesh would not be closed); merge the nearly coincident vertices there (merge_by_distance) or dissolve the short edge"
        ));
    }
    // Checks: each face's triangles tile its outline (every edge once, diagonals once each way).
    let mut dir: Vec<(usize, usize)> = Vec::new();
    for (fi, t) in tris.iter().enumerate() {
        let Some(t) = t else { continue };
        let n = m.faces[fi].verts.len();
        if n < 3 {
            continue;
        }
        dir.clear();
        for tri in t.iter() {
            for s in 0..3 {
                dir.push((tri[s], tri[(s + 1) % 3]));
            }
        }
        dir.sort_unstable();
        let ok = dir.windows(2).all(|w| w[0] != w[1])
            && (0..n).all(|i| dir.binary_search(&(i, (i + 1) % n)).is_ok() && dir.binary_search(&((i + 1) % n, i)).is_err())
            && dir.iter().all(|&(a, b)| (a + 1) % n == b || dir.binary_search(&(b, a)).is_ok());
        if !ok {
            let fv = &m.faces[fi].verts;
            return Err(format!("triangulation: face {fi} ({n} corners, first at {}) does not split into triangles that cover it exactly", at(fv[0], fv[1 % n])));
        }
    }
    // No triangle twice (a triangle of a split face equal to another triangle).
    let mut keys: Vec<([usize; 3], usize, bool)> = Vec::new();
    for (fi, t) in tris.iter().enumerate() {
        let fv = &m.faces[fi].verts;
        match t {
            Some(t) => {
                for tri in t.iter() {
                    let mut k = [fv[tri[0]], fv[tri[1]], fv[tri[2]]];
                    k.sort_unstable();
                    keys.push((k, fi, fv.len() > 3));
                }
            }
            None if fv.len() == 3 => {
                let mut k = [fv[0], fv[1], fv[2]];
                k.sort_unstable();
                keys.push((k, fi, false));
            }
            None => {}
        }
    }
    keys.sort_unstable();
    for w in keys.windows(2) {
        if w[0].0 == w[1].0 && (w[0].2 || w[1].2) {
            let k = w[0].0;
            return Err(format!(
                "triangulation: faces {} and {} give the same triangle at {} (the triangle mesh would not be closed); merge the nearly coincident vertices there (merge_by_distance)",
                w[0].1,
                w[1].1,
                at(k[0], k[1])
            ));
        }
    }
    Ok(())
}
