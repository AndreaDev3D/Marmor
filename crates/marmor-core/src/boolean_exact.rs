//! Exact-predicate arrangement boolean: the fallback for operand pairs the fast tolerance-guided
//! kernel cannot close (dense curved surfaces crossing each other, long chains of nearly collinear
//! seam points on a flat face).
//!
//! The fast kernel splits every triangle on its own by the planes of the triangles it meets and
//! stitches the fragments back together by distance. This kernel never stitches:
//! 1. Both operands are snapped to a shared 2^30 integer grid, so every orientation test is an
//!    exact `i128` determinant. Whether an edge crosses a triangle is then one answer per
//!    (edge, triangle), the same for both triangles sharing the edge and for both triangles
//!    sharing an edge of the crossed one (zero ties are broken in the edge's canonical direction).
//! 2. Every crossing point is created once, keyed by (edge, triangle), and shared by index by
//!    all four triangles around it. Two crossing triangles get one constraint segment between
//!    two such points.
//! 3. Each crossed triangle is cut along its constraint chains into polygons (chains run from
//!    boundary to boundary, closed loops become holes) which are ear-clipped. Any combinatorial
//!    triangulation of those polygons keeps the result closed, whatever the round-off.
//! 4. Fragments are grouped into patches across every edge that is not a constraint; a patch is
//!    inside or outside the other solid as a whole, decided by the length-weighted vote of the
//!    constraint segments on its rim (and by ray parity for patches that touch none).
//!
//! Operands in exactly degenerate position (edges crossing edges all along the seam) are retried
//! with the tool's snapped vertices moved a few grid steps (about 1e-9 of the model). It gives up
//! (`None`) on what it does not handle: overlapping coplanar faces, branching seams, a result
//! that is not a closed oriented manifold. The caller then carries on with its nudged retries.

use crate::fmath::Fmath;
use super::{
    coplanar_tris_overlap, count_bad_or_unoriented_edges, extract_tris, intern_tags, simplify_coplanar_mesh,
    unfold_coplanar_slivers, BoolOp, SrcPlanes, Tri, TriBvh,
};
use crate::math::{Aabb, Vec3};
use crate::mesh::{Face, Material, PolyMesh};
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

type Q = [i64; 3];
type TagTable = Vec<SmallVec<[String; 2]>>;
/// (endpoint, endpoint, index of the other operand's triangle)
type Seg = (u32, u32, u32);

const GRID: f64 = (1u64 << 30) as f64;
const MAX_POLY: usize = 6000;
/// Whole-tool shifts, in grid steps, that break exact ties without bending the tool.
const IMPRINT_SHIFTS: [[i64; 3]; 2] = [[6, 10, 14], [-14, 6, 10]];

#[path = "boolean_exact_open.rs"]
mod open;
#[path = "boolean_exact_contact.rs"]
mod contact;
pub(crate) use open::exact_score;

thread_local! {
    /// Why the last attempt on this thread gave up.
    static LAST_GIVE_UP: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    /// Set when the operands' surfaces touch exactly somewhere (the plain attempt's seam came out
    /// inconsistent and only a moved tool could build one), until taken.
    static EXACT_CONTACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Which attempt closed the last exact boolean on this thread ("plain", "contact", "moved").
    static LAST_STAGE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    /// Why the contact attempt of the last exact boolean on this thread declined ("" if it did not run).
    static CONTACT_DECLINE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

/// Test hook: the exact kernel alone on `a` and `b` (no fast kernel first), and which attempt
/// closed it: "plain", "contact" (exact contacts, nothing moved), "moved" (shifted or jittered
/// tool), or "" when it gave up (then also why). After "moved", the reason is why the contact
/// attempt declined ("" when it did not run).
#[doc(hidden)]
pub fn exact_boolean_for_tests(a: &PolyMesh, b: &PolyMesh, op: BoolOp) -> (Option<PolyMesh>, &'static str, &'static str) {
    LAST_STAGE.with(|c| c.set(""));
    CONTACT_DECLINE.with(|c| c.set(""));
    let m = exact_boolean(a, b, op, None, 1, &[], &[]);
    let stage = LAST_STAGE.with(std::cell::Cell::get);
    let why = if stage == "moved" { CONTACT_DECLINE.with(std::cell::Cell::get) } else { LAST_GIVE_UP.with(std::cell::Cell::get) };
    (m, stage, why)
}

/// Takes whether a boolean on this thread, since the last call, met operands whose surfaces touch
/// exactly (a section, edge or face of the tool lying in a face of the part). Such a contact is
/// cut on a tool moved about 1e-8 of the model, which can leave slivers that thin along it: a
/// caller reporting a folded result names this as its cause.
pub fn take_exact_contact() -> bool {
    EXACT_CONTACT.with(|c| c.replace(false))
}

/// Puts back a record taken with [`take_exact_contact`] (an op running another op inside it keeps
/// its own record across the inner op, like `restore_folded_result`).
#[doc(hidden)]
pub fn restore_exact_contact() {
    EXACT_CONTACT.with(|c| c.set(true));
}

/// Give up, saying why when `MARMOR_BOOL_TRACE` is set (the caller falls back to nudged retries).
fn give_up<T>(why: &'static str) -> Option<T> {
    if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
        eprintln!("exact boolean gave up: {why}");
    }
    LAST_GIVE_UP.with(|c| c.set(why));
    None
}

/// Give-up reasons that mean the seam's topology came out inconsistent: exact ties (the operands
/// touching), not a shape the kernel declines.
const TIE_REASONS: [&str; 7] = [
    "seam point with a wrong number of segments",
    "triangle pair meeting in more than two points",
    "seam chain revisits a point",
    "seam chain doubles back",
    "seam chain ends in two different regions",
    "seam chain starts and ends at one rim point",
    "broken seam loop",
];

/// Exact sign of `((b - a) x (c - a)) . (d - a)`: positive when `d` lies on the side the normal
/// of triangle `abc` points to. Coordinates are within +-2^30, so the result fits `i128`.
#[inline]
fn orient3d(a: &Q, b: &Q, c: &Q, d: &Q) -> i128 {
    let (bx, by, bz) = ((b[0] - a[0]) as i128, (b[1] - a[1]) as i128, (b[2] - a[2]) as i128);
    let (cx, cy, cz) = ((c[0] - a[0]) as i128, (c[1] - a[1]) as i128, (c[2] - a[2]) as i128);
    let (dx, dy, dz) = ((d[0] - a[0]) as i128, (d[1] - a[1]) as i128, (d[2] - a[2]) as i128);
    bx * (cy * dz - cz * dy) - by * (cx * dz - cz * dx) + bz * (cx * dy - cy * dx)
}

/// Zero ties count as positive: a vertex lying exactly in a plane is treated as just above it.
#[inline]
fn sgn(v: i128) -> i8 {
    if v < 0 {
        -1
    } else {
        1
    }
}

#[inline]
fn ekey(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | (hi as u64)
}

struct Side {
    tris: Vec<Tri>,
    idx: Vec<[u32; 3]>,
    pos: Vec<Vec3>,
    q: Vec<Q>,
    /// Source face of each triangle, and each input vertex's snapped id (used by `exact_imprint`).
    face: Vec<u32>,
    vid: Vec<u32>,
}

fn build_side(
    mesh: &PolyMesh,
    quant: &dyn Fn(Vec3) -> Q,
    extra_tag: Option<&str>,
    mat_remap: &[u16],
    tag_table: &mut TagTable,
    jitter: u32,
) -> Side {
    let mut canon: HashMap<Q, u32> = crate::hash::map_for(mesh.verts.len());
    let mut pos: Vec<Vec3> = Vec::with_capacity(mesh.verts.len());
    let mut q: Vec<Q> = Vec::with_capacity(mesh.verts.len());
    let mut vid: Vec<u32> = Vec::with_capacity(mesh.verts.len());
    for &v in &mesh.verts {
        let k = quant(v);
        let id = *canon.entry(k).or_insert_with(|| {
            pos.push(v);
            q.push(k);
            (pos.len() - 1) as u32
        });
        vid.push(id);
    }
    if jitter > 0 {
        // Break exact ties (edges meeting edges, vertices lying in faces) by moving every snapped
        // vertex a few grid steps, about 1e-9 of the model: far below any modelling tolerance, and
        // only the predicates see it (the output keeps the original positions).
        for (i, qq) in q.iter_mut().enumerate() {
            for (ax, c) in qq.iter_mut().enumerate() {
                let mut h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ ((ax as u64 + 1) << 56) ^ ((jitter as u64) << 40);
                h ^= h >> 31;
                h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                h ^= h >> 29;
                *c += (h % 7) as i64 - 3 + if h & 0x100 == 0 { 4 } else { -4 } * jitter as i64;
            }
        }
    }
    let mut tris = Vec::with_capacity(mesh.faces.len() * 2);
    let mut idx = Vec::with_capacity(mesh.faces.len() * 2);
    let mut face = Vec::with_capacity(mesh.faces.len() * 2);
    let face_tris = mesh.kernel_triangles();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let tid = intern_tags(&f.tags, extra_tag, tag_table);
        let mid = if mat_remap.is_empty() {
            f.mat_id
        } else {
            mat_remap.get(f.mat_id as usize).copied().unwrap_or(0)
        };
        for &[a, b, c] in &face_tris[fi] {
            let (ia, ib, ic) = (vid[a], vid[b], vid[c]);
            if ia == ib || ib == ic || ia == ic {
                continue;
            }
            let (v0, v1, v2) = (pos[ia as usize], pos[ib as usize], pos[ic as usize]);
            // Never drop a triangle (that would open the surface): a zero-area one crosses nothing
            // under the exact tests and passes through with its patch.
            let t = Tri::from_verts_rel(v0, v1, v2, tid, f.lineage, mid).unwrap_or(Tri {
                v: [v0, v1, v2],
                normal: Vec3::Z,
                w: v0.z,
                aabb: Aabb { min: v0.min(v1).min(v2), max: v0.max(v1).max(v2) },
                centroid: (v0 + v1 + v2) * (1.0 / 3.0),
                tag_idx: tid,
                lineage: f.lineage,
                mat_id: mid,
            });
            tris.push(t);
            idx.push([ia, ib, ic]);
            face.push(fi as u32);
        }
    }
    Side { tris, idx, pos, q, face, vid }
}

/// Does the line through `p -> q` (given in the edge's canonical direction) pass through
/// triangle `t`? Exact. A line that meets an edge of `t` exactly is claimed by the one triangle
/// that runs along that edge in its canonical (low id -> high id) direction.
fn pierces(p: &Q, q: &Q, t: &[u32; 3], tq: &[Q]) -> bool {
    let mut pos = 0;
    for k in 0..3 {
        let (i, j) = (t[k], t[(k + 1) % 3]);
        let (lo, hi, flip) = if i < j { (i, j, false) } else { (j, i, true) };
        let mut s = sgn(orient3d(p, q, &tq[lo as usize], &tq[hi as usize]));
        if flip {
            s = -s;
        }
        if s > 0 {
            pos += 1;
        }
    }
    pos == 3 || pos == 0
}

/// Crossing points of one operand's edges with the other operand's triangles.
#[derive(Default)]
struct EdgePoints {
    /// (edge key, other triangle) -> global point id
    ids: HashMap<(u64, u32), u32>,
    /// edge key -> points on it as (parameter from the low-id end, global id)
    on_edge: HashMap<u64, Vec<(f64, u32)>>,
}

impl EdgePoints {
    fn get(&mut self, lo: u32, hi: u32, other_tri: u32, side: &Side, tq: [&Q; 3], gpos: &mut Vec<Vec3>) -> u32 {
        let key = ekey(lo, hi);
        if let Some(&id) = self.ids.get(&(key, other_tri)) {
            return id;
        }
        let dp = orient3d(tq[0], tq[1], tq[2], &side.q[lo as usize]) as f64;
        let dq = orient3d(tq[0], tq[1], tq[2], &side.q[hi as usize]) as f64;
        let den = dp - dq;
        let t = if den == 0.0 { 0.5 } else { (dp / den).clamp(0.0, 1.0) };
        let id = gpos.len() as u32;
        gpos.push(side.pos[lo as usize].lerp(side.pos[hi as usize], t));
        self.ids.insert((key, other_tri), id);
        self.on_edge.entry(key).or_default().push((t, id));
        id
    }
}

/// Re-place the crossing points of `side`'s edges where the edge meets the other triangle's plane
/// in the unmoved (float, unsnapped, unshifted) geometry. The combinatorics stay those of the
/// moved geometry; only the positions change, by about the move. A tool vertex lying exactly in
/// a face of the part then gives its crossing points that vertex's position (`t` = 0 or 1), so
/// the needles between them weld away instead of standing a few grid steps off the face.
fn place_on_unmoved(pts: &EdgePoints, side: &Side, other: &Side, gpos: &mut [Vec3]) {
    for (&(key, ot), &id) in &pts.ids {
        let (lo, hi) = ((key >> 32) as usize, (key & 0xffff_ffff) as usize);
        let (p, q) = (side.pos[lo], side.pos[hi]);
        let t = &other.tris[ot as usize].v;
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let (d0, d1) = (n.dot(p - t[0]), n.dot(q - t[0]));
        let den = d0 - d1;
        if den != 0.0 && den.is_finite() {
            gpos[id as usize] = p.lerp(q, (d0 / den).clamp(0.0, 1.0));
        }
    }
}

struct Sub {
    v: [u32; 3],
    src: u32,
}

#[inline]
fn cross2(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn poly_area2(poly: &[u32], p2: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    let mut s = 0.0;
    for i in 0..n {
        let (a, b) = (p2[poly[i] as usize], p2[poly[(i + 1) % n] as usize]);
        s += a[0] * b[1] - b[0] * a[1];
    }
    s
}

fn point_in_poly(p: [f64; 2], poly: &[u32], p2: &[[f64; 2]]) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (p2[poly[i] as usize], p2[poly[(i + 1) % n] as usize]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x > p[0] {
                inside = !inside;
            }
        }
    }
    inside
}

#[inline]
fn segs_cross(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let (o1, o2) = (cross2(a, b, c), cross2(a, b, d));
    let (o3, o4) = (cross2(c, d, a), cross2(c, d, b));
    ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0)) && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
}

/// Ear-clip a counter-clockwise, possibly weakly simple (bridged) polygon. Always emits a full
/// combinatorial triangulation, so shared edges stay shared even where round-off blurs an ear.
fn ear_clip(poly: &[u32], p2: &[[f64; 2]], out: &mut Vec<[u32; 3]>) {
    let mut v: Vec<u32> = poly.to_vec();
    while v.len() > 3 {
        let n = v.len();
        let scan_all = n <= 40;
        let mut best = usize::MAX;
        let mut best_q = 0.0f64;
        let mut fall = 0usize;
        let mut fall_cr = f64::NEG_INFINITY;
        for i in 0..n {
            let (ia, ib, ic) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
            if ia == ic || ia == ib || ib == ic {
                best = i;
                break;
            }
            let (a, b, c) = (p2[ia as usize], p2[ib as usize], p2[ic as usize]);
            let cr = cross2(a, b, c);
            if cr > fall_cr {
                fall_cr = cr;
                fall = i;
            }
            let e = |u: [f64; 2], w: [f64; 2]| (u[0] - w[0]).powi(2) + (u[1] - w[1]).powi(2);
            let long2 = e(a, b).fmax(e(b, c)).fmax(e(c, a)).fmax(1e-300);
            let tol = 1e-9 * long2;
            if cr <= tol {
                continue;
            }
            let mut blocked = false;
            for &ip in &v {
                if ip == ia || ip == ib || ip == ic {
                    continue;
                }
                let p = p2[ip as usize];
                // Points of a collinear run lie on the would-be diagonal to within round-off: they block.
                if cross2(a, b, p) >= -tol && cross2(b, c, p) >= -tol && cross2(c, a, p) >= -tol {
                    let near = |q: [f64; 2]| (p[0] - q[0]).abs() + (p[1] - q[1]).abs() < 1e-15;
                    if !(near(a) || near(b) || near(c)) {
                        blocked = true;
                        break;
                    }
                }
            }
            if blocked {
                continue;
            }
            let q = cr / long2;
            if q > best_q {
                best_q = q;
                best = i;
                // Large polygons take the first well-shaped ear; needles only when nothing else is left.
                if !scan_all && q > 0.02 {
                    break;
                }
            }
        }
        if best == usize::MAX {
            best = fall;
        }
        let (ia, ib, ic) = (v[(best + n - 1) % n], v[best], v[(best + 1) % n]);
        if ia != ib && ib != ic && ia != ic {
            out.push([ia, ib, ic]);
        }
        v.remove(best);
        // A spike a-b-a leaves the same vertex twice in a row once b is gone.
        let n = v.len();
        if n >= 2 {
            let j = best % n;
            let prev = (j + n - 1) % n;
            if v[j] == v[prev] {
                v.remove(j);
            }
        }
    }
    if v.len() == 3 && v[0] != v[1] && v[1] != v[2] && v[0] != v[2] {
        out.push([v[0], v[1], v[2]]);
    }
}

/// Splice a clockwise hole into its counter-clockwise outer polygon through the shortest
/// bridge that crosses no polygon edge.
fn bridge_hole(outer: &mut Vec<u32>, hole: &[u32], others: &[Vec<u32>], p2: &[[f64; 2]]) -> Option<()> {
    let mut pairs: Vec<(f64, u32, u32)> = Vec::with_capacity(outer.len() * hole.len());
    for (oi, &o) in outer.iter().enumerate() {
        for (hi, &h) in hole.iter().enumerate() {
            let (a, b) = (p2[o as usize], p2[h as usize]);
            pairs.push(((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2), oi as u32, hi as u32));
        }
    }
    pairs.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let crosses = |poly: &[u32], o: u32, h: u32| -> bool {
        let n = poly.len();
        let (a, b) = (p2[o as usize], p2[h as usize]);
        (0..n).any(|k| {
            let (u, w) = (poly[k], poly[(k + 1) % n]);
            u != o && w != o && u != h && w != h && segs_cross(a, b, p2[u as usize], p2[w as usize])
        })
    };
    for &(_, oi, hi) in pairs.iter().take(400) {
        let (o, h) = (outer[oi as usize], hole[hi as usize]);
        if crosses(outer, o, h) || crosses(hole, o, h) || others.iter().any(|p| crosses(p, o, h)) {
            continue;
        }
        let (oi, hi) = (oi as usize, hi as usize);
        let mut merged = Vec::with_capacity(outer.len() + hole.len() + 2);
        merged.extend_from_slice(&outer[..=oi]);
        merged.extend_from_slice(&hole[hi..]);
        merged.extend_from_slice(&hole[..=hi]);
        merged.extend_from_slice(&outer[oi..]);
        *outer = merged;
        return Some(());
    }
    None
}

/// Index of the longest edge of face `fi` when the face is a needle (height under 1e-6 of it).
fn needle_edge(m: &PolyMesh, fi: usize) -> Option<usize> {
    let v = &m.faces[fi].verts;
    let p = [m.verts[v[0]], m.verts[v[1]], m.verts[v[2]]];
    let mut long = 0;
    let mut l2 = -1.0;
    for k in 0..3 {
        let d = (p[(k + 1) % 3] - p[k]).len_sq();
        if d > l2 {
            l2 = d;
            long = k;
        }
    }
    let area2 = (p[1] - p[0]).cross(p[2] - p[0]).len();
    (area2 <= 1e-6 * l2).then_some(long)
}

fn has_needles(m: &PolyMesh) -> bool {
    (0..m.faces.len()).any(|fi| needle_edge(m, fi).is_some())
}

/// Remove needle triangles (apex on its longest edge) by flipping that edge: the needle `(a, b, c)`
/// with `b` on `a-c` and its neighbour `(a, c, d)` become `(a, b, d)` and `(b, c, d)`, which is the
/// neighbour split at `b`. No geometry moves and every other edge keeps its two faces.
fn flip_slivers(m: &mut PolyMesh) {
    for _pass in 0..12 {
        let mut edge_faces: HashMap<u64, SmallVec<[u32; 2]>> = crate::hash::map_for(m.faces.len() * 3 / 2);
        for (fi, f) in m.faces.iter().enumerate() {
            for k in 0..3 {
                edge_faces.entry(ekey(f.verts[k] as u32, f.verts[(k + 1) % 3] as u32)).or_default().push(fi as u32);
            }
        }
        let mut touched = vec![false; m.faces.len()];
        let mut added: HashSet<u64> = HashSet::default();
        let mut any = false;
        for fi in 0..m.faces.len() {
            if touched[fi] {
                continue;
            }
            let Some(k) = needle_edge(m, fi) else { continue };
            let v = m.faces[fi].verts.clone();
            // Needle (c, a, b) with its longest edge c -> a; the neighbour runs a -> c.
            let (c, a, b) = (v[k], v[(k + 1) % 3], v[(k + 2) % 3]);
            let Some(inc) = edge_faces.get(&ekey(a as u32, c as u32)) else { continue };
            if inc.len() != 2 {
                continue;
            }
            let fj = if inc[0] as usize == fi { inc[1] as usize } else { inc[0] as usize };
            if fj == fi || touched[fj] || needle_edge(m, fj).is_some() {
                continue;
            }
            let w = m.faces[fj].verts.clone();
            let Some(pos) = (0..3).find(|&i| w[i] == a && w[(i + 1) % 3] == c) else { continue };
            let d = w[(pos + 2) % 3];
            // Split the neighbour only where both halves keep its facing. Where a straight seam
            // runs along a planar quad, the apex can lie a hair beyond the long edge (float
            // placement of nearly collinear seam points); splitting there would turn one half
            // over across the seam (a groove on a lofted hull, groove_lang).
            let (pa, pb, pc, pd) = (m.verts[a], m.verts[b], m.verts[c], m.verts[d]);
            let nj = (pc - pa).cross(pd - pa);
            if (pb - pa).cross(pd - pa).dot(nj) <= 0.0 || (pc - pb).cross(pd - pb).dot(nj) <= 0.0 {
                continue;
            }
            let new_edge = ekey(b as u32, d as u32);
            if d == b || edge_faces.contains_key(&new_edge) || !added.insert(new_edge) {
                continue;
            }
            let mut f1 = m.faces[fj].clone();
            f1.verts = SmallVec::from_slice(&[a, b, d]);
            f1.uvs.clear();
            m.faces[fj].verts = SmallVec::from_slice(&[b, c, d]);
            m.faces[fj].uvs.clear();
            m.faces[fi] = f1;
            touched[fi] = true;
            touched[fj] = true;
            any = true;
        }
        if !any {
            break;
        }
    }
}

/// Collapse the edges shorter than `tol` (merging the higher id into the lower: input vertices
/// come first, so a crossing point moves onto the vertex it stands beside). An edge collapses only
/// when the two triangles on it are its endpoints' only common neighbours (the mesh stays a closed
/// manifold), no surviving triangle turns over, and the moved point stays on the surface of every
/// triangle that keeps it: no further from that triangle's source plane than it already was (plus
/// rounding), or, without a source, within 1e-9 of the size of the triangle's own plane (the rule
/// of `simplify_coplanar_mesh`). Returns whether anything collapsed.
fn collapse_short_edges(m: &mut PolyMesh, tol: f64, src: Option<&SrcPlanes>) -> bool {
    let tol2 = tol * tol;
    let size = m.aabb().size().len();
    let (round_tol, own_plane_tol) = (1e-12 * size, 1e-9 * size);
    let mut any = false;
    for _pass in 0..8 {
        let mut vf: Vec<SmallVec<[u32; 8]>> = vec![SmallVec::new(); m.verts.len()];
        for (fi, f) in m.faces.iter().enumerate() {
            for &v in &f.verts {
                vf[v].push(fi as u32);
            }
        }
        let mut touched = vec![false; m.verts.len()];
        let mut dead = vec![false; m.faces.len()];
        let mut changed = false;
        for fi in 0..m.faces.len() {
            if dead[fi] {
                continue;
            }
            for k in 0..3 {
                let (a, b) = (m.faces[fi].verts[k], m.faces[fi].verts[(k + 1) % 3]);
                if touched[a] || touched[b] || (m.verts[a] - m.verts[b]).len_sq() > tol2 {
                    continue;
                }
                let (keep, gone) = if a < b { (a, b) } else { (b, a) };
                let ring = |v: usize| -> HashSet<usize> { vf[v].iter().flat_map(|&f| m.faces[f as usize].verts.iter().copied()).filter(|&w| w != v).collect() };
                let shared: Vec<u32> = vf[gone].iter().copied().filter(|&f| m.faces[f as usize].verts.contains(&keep)).collect();
                if shared.len() != 2 {
                    continue;
                }
                let common: HashSet<usize> = ring(keep).intersection(&ring(gone)).copied().collect();
                let opposite: HashSet<usize> = shared
                    .iter()
                    .flat_map(|&f| m.faces[f as usize].verts.iter().copied())
                    .filter(|&w| w != keep && w != gone)
                    .collect();
                if common != opposite || opposite.len() != 2 {
                    continue;
                }
                let turns = vf[gone].iter().any(|&f| {
                    if shared.contains(&f) {
                        return false;
                    }
                    let v = &m.faces[f as usize].verts;
                    let p = |i: usize| m.verts[v[i]];
                    let q = |i: usize| if v[i] == gone { m.verts[keep] } else { m.verts[v[i]] };
                    let before = (p(1) - p(0)).cross(p(2) - p(0));
                    let after = (q(1) - q(0)).cross(q(2) - q(0));
                    // Zero-area needles around the point (twins of it) have no side to turn to.
                    before.dot(after) < 0.0
                });
                if turns {
                    continue;
                }
                let leaves_surface = vf[gone].iter().any(|&f| {
                    if shared.contains(&f) {
                        return false;
                    }
                    let face = &m.faces[f as usize];
                    let c = [m.verts[face.verts[0]], m.verts[face.verts[1]], m.verts[face.verts[2]]];
                    let (from, to) = (m.verts[gone], m.verts[keep]);
                    match src.and_then(|s| s.plane(face.lineage, c)) {
                        Some((n, d)) => (n.dot(to) - d).abs() > (n.dot(from) - d).abs() + round_tol,
                        None => {
                            let n = (c[1] - c[0]).cross(c[2] - c[0]).normalized();
                            (n.dot(to) - n.dot(c[0])).abs() > own_plane_tol
                        }
                    }
                });
                if leaves_surface {
                    continue;
                }
                for &f in &shared {
                    dead[f as usize] = true;
                }
                for &f in &vf[gone] {
                    if !dead[f as usize] {
                        for w in m.faces[f as usize].verts.iter_mut() {
                            if *w == gone {
                                *w = keep;
                            }
                        }
                        m.faces[f as usize].uvs.clear();
                    }
                }
                for &f in vf[keep].iter().chain(vf[gone].iter()) {
                    for &w in &m.faces[f as usize].verts {
                        touched[w] = true;
                    }
                }
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
        any = true;
        let mut i = 0;
        m.faces.retain(|_| {
            i += 1;
            !dead[i - 1]
        });
    }
    if any {
        m.compact_unused_verts();
    }
    any
}

struct Region {
    outer: Vec<u32>,
    holes: Vec<Vec<u32>>,
}

/// Cut one triangle along its constraint segments and triangulate the pieces.
/// `boundary` is the triangle's rim as global ids (corners plus the crossing points on its edges,
/// counter-clockwise). Appends sub-triangles (global ids, the triangle's own winding).
fn subdivide(boundary: &[u32], segs: &[Seg], normal: Vec3, gpos: &[Vec3], out: &mut Vec<[u32; 3]>) -> Option<()> {
    // Local numbering and a winding-preserving projection onto the dominant plane.
    let mut gids: Vec<u32> = boundary.to_vec();
    let mut local: HashMap<u32, u32> = crate::hash::map_for(boundary.len() + segs.len() * 2);
    for (i, &g) in boundary.iter().enumerate() {
        if local.insert(g, i as u32).is_some() {
            return give_up("a rim point listed twice");
        }
    }
    let nb = boundary.len() as u32;
    for &(p, q, _) in segs {
        for g in [p, q] {
            local.entry(g).or_insert_with(|| {
                gids.push(g);
                (gids.len() - 1) as u32
            });
        }
    }
    let (ax, ay, az) = (normal.x.abs(), normal.y.abs(), normal.z.abs());
    let proj = |p: Vec3| -> [f64; 2] {
        if ax >= ay && ax >= az {
            if normal.x > 0.0 { [p.y, p.z] } else { [p.z, p.y] }
        } else if ay >= az {
            if normal.y > 0.0 { [p.z, p.x] } else { [p.x, p.z] }
        } else if normal.z > 0.0 {
            [p.x, p.y]
        } else {
            [p.y, p.x]
        }
    };
    let p2: Vec<[f64; 2]> = gids.iter().map(|&g| proj(gpos[g as usize])).collect();

    let n = gids.len();
    let mut adj: Vec<SmallVec<[u32; 2]>> = vec![SmallVec::new(); n];
    for &(p, q, _) in segs {
        let (lp, lq) = (local[&p], local[&q]);
        if lp == lq {
            continue;
        }
        if adj[lp as usize].contains(&lq) {
            continue;
        }
        adj[lp as usize].push(lq);
        adj[lq as usize].push(lp);
    }
    for (i, a) in adj.iter().enumerate() {
        let on_rim = (i as u32) < nb;
        if (on_rim && a.len() > 1) || (!on_rim && a.len() != 2) {
            if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
                eprintln!("  point {} at {:?} rim={on_rim} segs={}", gids[i], gpos[gids[i] as usize], a.len());
            }
            return give_up("seam point with a wrong number of segments");
        }
    }

    let mut regions: Vec<Region> = vec![Region { outer: (0..nb).collect(), holes: Vec::new() }];
    let mut visited = vec![false; n];
    // Chains from rim point to rim point split a region in two.
    for s in 0..nb {
        if visited[s as usize] || adj[s as usize].len() != 1 {
            continue;
        }
        let mut chain: Vec<u32> = vec![s];
        let (mut prev, mut cur) = (s, adj[s as usize][0]);
        visited[s as usize] = true;
        loop {
            if visited[cur as usize] || chain.len() > n {
                return give_up("seam chain revisits a point");
            }
            visited[cur as usize] = true;
            chain.push(cur);
            if cur < nb {
                break;
            }
            let a = &adj[cur as usize];
            let next = if a[0] == prev { a[1] } else { a[0] };
            if next == prev {
                return give_up("seam chain doubles back");
            }
            prev = cur;
            cur = next;
        }
        let t = cur;
        let Some((ri, i, j)) = regions.iter().enumerate().find_map(|(ri, r)| {
            let i = r.outer.iter().position(|&x| x == s)?;
            let j = r.outer.iter().position(|&x| x == t)?;
            Some((ri, i, j))
        }) else {
            return give_up("seam chain ends in two different regions");
        };
        if i == j {
            return give_up("seam chain starts and ends at one rim point");
        }
        let outer = std::mem::take(&mut regions[ri].outer);
        let walk = |from: usize, to: usize| -> Vec<u32> {
            let mut w = Vec::new();
            let mut k = from;
            loop {
                w.push(outer[k]);
                if k == to {
                    break;
                }
                k = (k + 1) % outer.len();
            }
            w
        };
        let inner = &chain[1..chain.len() - 1];
        let mut p1 = walk(i, j);
        p1.extend(inner.iter().rev());
        let mut p2_ = walk(j, i);
        p2_.extend(inner.iter());
        regions[ri].outer = p1;
        regions.push(Region { outer: p2_, holes: Vec::new() });
    }
    // Closed loops inside the triangle: a hole in the region around them and a region of their own.
    let mut loops: Vec<(f64, Vec<u32>)> = Vec::new();
    for s in nb..n as u32 {
        if visited[s as usize] {
            continue;
        }
        let mut lp: Vec<u32> = vec![s];
        visited[s as usize] = true;
        let (mut prev, mut cur) = (s, adj[s as usize][0]);
        while cur != s {
            if visited[cur as usize] || cur < nb || lp.len() > n {
                return give_up("broken seam loop");
            }
            visited[cur as usize] = true;
            lp.push(cur);
            let a = &adj[cur as usize];
            let next = if a[0] == prev { a[1] } else { a[0] };
            prev = cur;
            cur = next;
        }
        if lp.len() < 3 {
            return give_up("seam loop of fewer than 3 points");
        }
        let mut area = poly_area2(&lp, &p2);
        if area < 0.0 {
            lp.reverse();
            area = -area;
        }
        loops.push((area, lp));
    }
    loops.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, lp) in loops {
        let probe = p2[lp[0] as usize];
        let mut best: Option<(f64, usize)> = None;
        for (ri, r) in regions.iter().enumerate() {
            if r.outer.len() >= 3 && point_in_poly(probe, &r.outer, &p2) {
                let ar = poly_area2(&r.outer, &p2).abs();
                if best.is_none_or(|(ba, _)| ar < ba) {
                    best = Some((ar, ri));
                }
            }
        }
        let Some((_, ri)) = best else {
            return give_up("seam loop outside every region");
        };
        let mut hole = lp.clone();
        hole.reverse();
        regions[ri].holes.push(hole);
        regions.push(Region { outer: lp, holes: Vec::new() });
    }

    let mut tris: Vec<[u32; 3]> = Vec::new();
    for r in &mut regions {
        if r.outer.len() < 3 {
            continue;
        }
        if r.outer.len() + r.holes.iter().map(Vec::len).sum::<usize>() > MAX_POLY {
            return give_up("polygon too large");
        }
        let mut holes = std::mem::take(&mut r.holes);
        while let Some(h) = holes.pop() {
            if bridge_hole(&mut r.outer, &h, &holes, &p2).is_none() {
                return give_up("no bridge into a hole");
            }
        }
        ear_clip(&r.outer, &p2, &mut tris);
    }
    out.extend(tris.iter().map(|t| [gids[t[0] as usize], gids[t[1] as usize], gids[t[2] as usize]]));
    Some(())
}

/// Subdivide every triangle of one operand; returns the fragments and, per fragment, its vote:
/// positive when the constraint segments on its rim say it lies inside the other solid.
fn split_side(
    side: &Side,
    base: u32,
    pts: &EdgePoints,
    segs: &HashMap<u32, Vec<Seg>>,
    other: &Side,
    gpos: &[Vec3],
) -> Option<(Vec<Sub>, Vec<f64>)> {
    let mut subs: Vec<Sub> = Vec::with_capacity(side.tris.len() + segs.len() * 4);
    let mut votes: Vec<f64> = Vec::with_capacity(subs.capacity());
    let mut boundary: Vec<u32> = Vec::new();
    let mut pieces: Vec<[u32; 3]> = Vec::new();
    let mut seg_of: HashMap<u64, u32> = HashMap::default();
    let none: Vec<Seg> = Vec::new();
    for (ti, t) in side.idx.iter().enumerate() {
        let tsegs = segs.get(&(ti as u32)).unwrap_or(&none);
        let lists: [Option<&Vec<(f64, u32)>>; 3] =
            [0, 1, 2].map(|k| pts.on_edge.get(&ekey(t[k], t[(k + 1) % 3])));
        if tsegs.is_empty() && lists.iter().all(Option::is_none) {
            subs.push(Sub { v: [base + t[0], base + t[1], base + t[2]], src: ti as u32 });
            votes.push(0.0);
            continue;
        }
        boundary.clear();
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            boundary.push(base + i);
            if let Some(l) = lists[k] {
                if i < j {
                    boundary.extend(l.iter().map(|&(_, id)| id));
                } else {
                    boundary.extend(l.iter().rev().map(|&(_, id)| id));
                }
            }
        }
        pieces.clear();
        let tri = &side.tris[ti];
        subdivide(&boundary, tsegs, tri.normal, gpos, &mut pieces)?;
        seg_of.clear();
        for &(p, q, o) in tsegs {
            seg_of.insert(ekey(p, q), o);
        }
        for pc in &pieces {
            let mut vote = 0.0;
            for k in 0..3 {
                let (u, w) = (pc[k], pc[(k + 1) % 3]);
                if let Some(&o) = seg_of.get(&ekey(u, w)) {
                    // The fragment lies to the left of u -> w (seen against the normal).
                    let left = tri.normal.cross(gpos[w as usize] - gpos[u as usize]);
                    vote -= left.dot(other.tris[o as usize].normal);
                }
            }
            subs.push(Sub { v: *pc, src: ti as u32 });
            votes.push(vote);
        }
    }
    Some((subs, votes))
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

/// Inside / outside the other solid, per fragment: one answer per patch of fragments connected
/// across non-constraint edges.
fn classify(
    subs: &[Sub],
    votes: &[f64],
    constraints: &HashSet<u64>,
    gpos: &[Vec3],
    other: &Side,
    other_bvh: &TriBvh,
) -> Option<Vec<bool>> {
    let n = subs.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(n * 3);
    for (si, s) in subs.iter().enumerate() {
        for k in 0..3 {
            edges.push((ekey(s.v[k], s.v[(k + 1) % 3]), si as u32));
        }
    }
    edges.sort_unstable();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i == 2 && !constraints.contains(&edges[i].0) {
            let (a, b) = (find(&mut parent, edges[i].1), find(&mut parent, edges[i + 1].1));
            if a != b {
                parent[a as usize] = b;
            }
        }
        i = j;
    }
    let mut pos = vec![0.0f64; n];
    let mut neg = vec![0.0f64; n];
    let mut rep: Vec<(f64, u32)> = vec![(-1.0, 0); n];
    for si in 0..n {
        let r = find(&mut parent, si as u32) as usize;
        if votes[si] > 0.0 {
            pos[r] += votes[si];
        } else {
            neg[r] -= votes[si];
        }
        let s = &subs[si];
        let (a, b, c) = (gpos[s.v[0] as usize], gpos[s.v[1] as usize], gpos[s.v[2] as usize]);
        let area = (b - a).cross(c - a).len_sq();
        if area > rep[r].0 {
            rep[r] = (area, si as u32);
        }
    }
    let mut decided: Vec<Option<bool>> = vec![None; n];
    let mut inside = vec![false; n];
    for (si, inside_si) in inside.iter_mut().enumerate() {
        let r = find(&mut parent, si as u32) as usize;
        let d = match decided[r] {
            Some(d) => d,
            None => {
                let (p, q) = (pos[r], neg[r]);
                let d = if p + q > 1e-12 {
                    if p.fmin(q) > 0.05 * p.fmax(q) {
                        return give_up("patch with conflicting inside/outside votes");
                    }
                    p > q
                } else {
                    let s = &subs[rep[r].1 as usize];
                    let c = (gpos[s.v[0] as usize] + gpos[s.v[1] as usize] + gpos[s.v[2] as usize]) * (1.0 / 3.0);
                    other_bvh.point_inside(&other.tris, c)
                };
                decided[r] = Some(d);
                d
            }
        };
        *inside_si = d;
    }
    Some(inside)
}

pub(super) fn exact_boolean(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_tag: Option<&str>,
    op_id: u32,
    merged_mats: &[Material],
    b_mat_remap: &[u16],
) -> Option<PolyMesh> {
    // Operands in exactly degenerate position (shared symmetry planes, edges crossing edges all
    // along the seam, a ring of the tool lying in a flat face of the part) can leave the seam
    // topology ambiguous. Retry first with the whole tool shifted a few grid steps in a generic
    // direction: the tool keeps its own flat faces and rings, so a ring lying in a face of the part
    // moves off it all to one side. Moving each vertex on its own instead would zig-zag such a ring
    // across the face, and the many tiny seam loops that leaves collapse onto the face once the
    // points take their real positions (faces passing through each other). Per-vertex jitter is
    // the last resort, for ties a shift keeps (edges crossing edges along the shift direction).
    // Overlapping coplanar faces are not a tie to break: stop at once.
    // Whatever the plain attempt fails on (a tie, a touch it counts as no contact, a fold) is
    // first cut exactly where the surfaces touch (`contact`): one point per geometric point and
    // an exact in/out test at each seam segment, nothing moved. Only what that declines goes on
    // to the moved tool.
    let mut coplanar = false;
    for attempt in 0..6 {
        if attempt == 1 {
            let traced = std::env::var_os("MARMOR_BOOL_TRACE").is_some();
            if traced {
                eprintln!("exact contact attempt: running");
            }
            if let Some(m) = contact::contact_attempt(a, b, op, b_tag, op_id, merged_mats, b_mat_remap) {
                if traced {
                    eprintln!("exact contact attempt: closed");
                }
                LAST_STAGE.with(|c| c.set("contact"));
                return Some(m);
            }
            let why = LAST_GIVE_UP.with(std::cell::Cell::get);
            CONTACT_DECLINE.with(|c| c.set(why));
            if traced {
                eprintln!("exact contact attempt: declined ({why})");
            }
        }
        if let Some(m) = exact_attempt(a, b, op, b_tag, op_id, merged_mats, b_mat_remap, attempt, &mut coplanar) {
            if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
                eprintln!("exact boolean closed at attempt {attempt}");
            }
            LAST_STAGE.with(|c| c.set(if attempt == 0 { "plain" } else { "moved" }));
            return Some(m);
        }
        if coplanar {
            break;
        }
        if attempt == 0 && TIE_REASONS.contains(&LAST_GIVE_UP.with(std::cell::Cell::get)) {
            EXACT_CONTACT.with(|c| c.set(true));
        }
    }
    None
}

#[expect(clippy::too_many_arguments, reason = "the fast kernel's run() arguments plus the retry state")]
fn exact_attempt(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_tag: Option<&str>,
    op_id: u32,
    merged_mats: &[Material],
    b_mat_remap: &[u16],
    attempt: u32,
    coplanar: &mut bool,
) -> Option<PolyMesh> {
    // Attempt 0 is the plain snap; 1-2 shift the whole tool (same vectors as `exact_imprint`);
    // 3 and later move each tool vertex on its own.
    let (shift, jitter) = match attempt {
        0 => ([0; 3], 0),
        1 => (IMPRINT_SHIFTS[0], 0),
        2 => (IMPRINT_SHIFTS[1], 0),
        n => ([0; 3], n - 2),
    };
    let (bb_a, bb_b) = (a.aabb(), b.aabb());
    if !bb_a.is_valid() || !bb_b.is_valid() {
        return give_up("invalid bounds");
    }
    let lo = bb_a.min.min(bb_b.min);
    let hi = bb_a.max.max(bb_b.max);
    let center = (lo + hi) * 0.5;
    let ext = hi - lo;
    let half = 0.5 * ext.x.fmax(ext.y).fmax(ext.z);
    if !half.is_finite() || half <= 0.0 {
        return give_up("degenerate extent");
    }
    let k = GRID / (half * 1.0001);
    let quant = move |v: Vec3| -> Q {
        [((v.x - center.x) * k).round() as i64, ((v.y - center.y) * k).round() as i64, ((v.z - center.z) * k).round() as i64]
    };

    let mut tag_table: TagTable = Vec::with_capacity(16);
    let sa = build_side(a, &quant, None, &[], &mut tag_table, 0);
    let mut sb = build_side(b, &quant, b_tag, b_mat_remap, &mut tag_table, jitter);
    if sa.tris.is_empty() || sb.tris.is_empty() {
        return give_up("empty operand");
    }
    for q in &mut sb.q {
        for ax in 0..3 {
            q[ax] += shift[ax];
        }
    }
    let (na, nb) = (sa.pos.len() as u32, sb.pos.len() as u32);
    let mut gpos: Vec<Vec3> = Vec::with_capacity((na + nb) as usize * 2);
    gpos.extend_from_slice(&sa.pos);
    gpos.extend_from_slice(&sb.pos);
    let bvh_a = TriBvh::build(&sa.tris);
    let bvh_b = TriBvh::build(&sb.tris);

    let mut pts_a = EdgePoints::default();
    let mut pts_b = EdgePoints::default();
    let mut segs_a: HashMap<u32, Vec<Seg>> = HashMap::default();
    let mut segs_b: HashMap<u32, Vec<Seg>> = HashMap::default();
    let mut constraints: HashSet<u64> = HashSet::default();
    let mut cands: Vec<u32> = Vec::with_capacity(64);
    // The candidates come from the unsnapped triangles; the predicates see them snapped, shifted
    // and jittered by up to about 30 grid steps, so the boxes are padded by that much.
    let pad = 32.0 * half / GRID;
    for (ia, ta) in sa.tris.iter().enumerate() {
        bvh_b.query_aabb(&ta.aabb, pad, &mut cands);
        if cands.is_empty() {
            continue;
        }
        let ai = sa.idx[ia];
        let qa = [&sa.q[ai[0] as usize], &sa.q[ai[1] as usize], &sa.q[ai[2] as usize]];
        for &ib in &cands {
            let bi = sb.idx[ib as usize];
            let qb = [&sb.q[bi[0] as usize], &sb.q[bi[1] as usize], &sb.q[bi[2] as usize]];
            let da = [orient3d(qb[0], qb[1], qb[2], qa[0]), orient3d(qb[0], qb[1], qb[2], qa[1]), orient3d(qb[0], qb[1], qb[2], qa[2])];
            let s_a = da.map(sgn);
            let tb = &sb.tris[ib as usize];
            // Faces overlapping in one plane are not a crossing (and no tie to break): they stay with
            // the fast kernel's coplanar rules. Tested on the unsnapped triangles, whatever the jitter.
            if ta.normal.dot(tb.normal).abs() > 1.0 - 1e-10
                && (tb.normal.dot(ta.v[0]) - tb.w).abs() < 1e-7
                && coplanar_tris_overlap(ta, tb)
            {
                *coplanar = true;
                return give_up("coplanar overlapping triangles");
            }
            if s_a[0] == s_a[1] && s_a[1] == s_a[2] {
                continue;
            }
            let db = [orient3d(qa[0], qa[1], qa[2], qb[0]), orient3d(qa[0], qa[1], qa[2], qb[1]), orient3d(qa[0], qa[1], qa[2], qb[2])];
            let s_b = db.map(sgn);
            if s_b[0] == s_b[1] && s_b[1] == s_b[2] {
                continue;
            }
            let mut hit: SmallVec<[u32; 4]> = SmallVec::new();
            for e in 0..3 {
                let f = (e + 1) % 3;
                if s_a[e] != s_a[f] {
                    let (p, q) = if ai[e] < ai[f] { (ai[e], ai[f]) } else { (ai[f], ai[e]) };
                    if pierces(&sa.q[p as usize], &sa.q[q as usize], &bi, &sb.q) {
                        let id = pts_a.get(p, q, ib, &sa, qb, &mut gpos);
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
                if s_b[e] != s_b[f] {
                    let (p, q) = if bi[e] < bi[f] { (bi[e], bi[f]) } else { (bi[f], bi[e]) };
                    if pierces(&sb.q[p as usize], &sb.q[q as usize], &ai, &sa.q) {
                        let id = pts_b.get(p, q, ia as u32, &sb, qa, &mut gpos);
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
            }
            match hit.len() {
                0 | 1 => {}
                2 => {
                    segs_a.entry(ia as u32).or_default().push((hit[0], hit[1], ib));
                    segs_b.entry(ib).or_default().push((hit[0], hit[1], ia as u32));
                    constraints.insert(ekey(hit[0], hit[1]));
                }
                _ => return give_up("triangle pair meeting in more than two points"),
            }
        }
    }
    if constraints.is_empty() {
        return give_up("no crossing found");
    }
    for l in pts_a.on_edge.values_mut().chain(pts_b.on_edge.values_mut()) {
        l.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    }

    let (subs_a, votes_a) = split_side(&sa, 0, &pts_a, &segs_a, &sb, &gpos)?;
    let (subs_b, votes_b) = split_side(&sb, na, &pts_b, &segs_b, &sa, &gpos)?;
    let in_a = classify(&subs_a, &votes_a, &constraints, &gpos, &sb, &bvh_b)?;
    let in_b = classify(&subs_b, &votes_b, &constraints, &gpos, &sa, &bvh_a)?;

    let mut m = PolyMesh::new();
    m.verts = gpos;
    if attempt > 0 {
        // The pieces were cut and sorted on the moved tool, where the points agree with the
        // combinatorics. The result keeps that topology but puts its points back on the real
        // surfaces (float plane crossings on the unmoved operands), so no face stands off its
        // source plane by the move; a seam running along a vertex or edge of the part then leaves
        // zero-size needles there, which are collapsed below.
        place_on_unmoved(&pts_a, &sa, &sb, &mut m.verts);
        place_on_unmoved(&pts_b, &sb, &sa, &mut m.verts);
    }
    push_kept(&mut m, op, &subs_a, &in_a, &sa.tris, &subs_b, &in_b, &sb.tris);
    finish(m, a, b, attempt, half, op_id, merged_mats, &tag_table)
}

/// Adds the fragments the operation keeps (the tool's flipped for a difference).
#[expect(clippy::too_many_arguments, reason = "both operands' fragments, classes and source triangles")]
fn push_kept(m: &mut PolyMesh, op: BoolOp, subs_a: &[Sub], in_a: &[bool], tris_a: &[Tri], subs_b: &[Sub], in_b: &[bool], tris_b: &[Tri]) {
    m.faces.reserve(subs_a.len() + subs_b.len());
    let push = |m: &mut PolyMesh, s: &Sub, t: &Tri, flip: bool| {
        let v = if flip { [s.v[0], s.v[2], s.v[1]] } else { s.v };
        let mut f = Face::new(SmallVec::from_slice(&[v[0] as usize, v[1] as usize, v[2] as usize]), t.lineage, t.tag_idx);
        f.mat_id = t.mat_id;
        m.faces.push(f);
    };
    for (s, &inside) in subs_a.iter().zip(in_a) {
        let keep = if matches!(op, BoolOp::Intersect) { inside } else { !inside };
        if keep {
            push(m, s, &tris_a[s.src as usize], false);
        }
    }
    for (s, &inside) in subs_b.iter().zip(in_b) {
        let (keep, flip) = match op {
            BoolOp::Union => (!inside, false),
            BoolOp::Difference => (inside, true),
            BoolOp::Intersect => (inside, false),
        };
        if keep {
            push(m, s, &tris_b[s.src as usize], flip);
        }
    }
}

/// Checks the assembled result, cleans its slivers and merges coplanar fragments back (shared by
/// the plain, moved and exact-contact attempts; `attempt > 0` = a moved tool).
#[expect(clippy::too_many_arguments, reason = "the operands, the attempt and the output attributes")]
fn finish(
    mut m: PolyMesh,
    a: &PolyMesh,
    b: &PolyMesh,
    attempt: u32,
    half: f64,
    op_id: u32,
    merged_mats: &[Material],
    tag_table: &TagTable,
) -> Option<PolyMesh> {
    if m.faces.is_empty() {
        return give_up("empty result");
    }
    m.compact_unused_verts();
    if count_bad_or_unoriented_edges(&m) != 0 {
        return give_up("result not a closed oriented manifold");
    }
    // Ear clipping leaves needle fragments where seam points are (nearly) collinear, and an edge
    // that meets another edge exactly leaves two crossing points at one place: flip the needles
    // away, merge the twins, and keep each step only if the mesh stays closed.
    // A moved tool leaves needles of its own: where a tool ring lies in a face of the part, the
    // moved arrangement has seam points within the size of the move (about 2e-8 of the model) of
    // the ring, which sit on it once placed on the real surfaces. Collapse those short edges onto
    // the ring first, keeping the mesh closed and every point on its faces' source planes.
    if attempt > 0 && has_needles(&m) {
        let step = half * 1.0001 / GRID;
        let (ta, tb) = (extract_tris(a, None, &[], &mut Vec::new()), extract_tris(b, None, &[], &mut Vec::new()));
        let mut collapsed = m.clone();
        let did = collapse_short_edges(&mut collapsed, 32.0 * step, Some(&SrcPlanes::new(&ta, &tb)));
        let bad = count_bad_or_unoriented_edges(&collapsed);
        if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
            eprintln!("  short-edge collapse: {did}, faces {} -> {}, bad edges {bad}", m.faces.len(), collapsed.faces.len());
        }
        if did && bad == 0 {
            m = collapsed;
        }
    }
    flip_slivers(&mut m);
    if has_needles(&m) {
        let mut welded = m.clone();
        welded.weld_and_clean(2e-9);
        if !welded.faces.is_empty() && count_bad_or_unoriented_edges(&welded) == 0 {
            flip_slivers(&mut welded);
            m = welded;
        }
    }
    if count_bad_or_unoriented_edges(&m) != 0 {
        return give_up("sliver clean-up broke the mesh");
    }
    // Merge the coplanar fragments back (same passes as the fast kernel), if that keeps it closed.
    if m.faces.len() > 24 {
        let mut simple = m.clone();
        unfold_coplanar_slivers(&mut simple);
        // The operands' own triangles give each face its source plane (see the fast kernel).
        let (ta, tb) = (extract_tris(a, None, &[], &mut Vec::new()), extract_tris(b, None, &[], &mut Vec::new()));
        simplify_coplanar_mesh(&mut simple, Some(&SrcPlanes::new(&ta, &tb)));
        unfold_coplanar_slivers(&mut simple);
        if !simple.faces.is_empty() && count_bad_or_unoriented_edges(&simple) == 0 {
            m = simple;
        }
    }
    for f in &mut m.faces {
        let tid = f.op_id as usize;
        f.op_id = op_id;
        if let Some(tags) = tag_table.get(tid) {
            f.tags = tags.clone();
        }
    }
    m.materials = merged_mats.to_vec();
    m.smooth_angle_deg = a.smooth_angle_deg;
    m.weighted_normals = a.weighted_normals;
    Some(m)
}

/// Knife / imprint: cut `a`'s surface along its intersection with `b`'s surface and keep every
/// fragment of `a` (nothing of `b`), each marked inside (`frag_class == 1`) or outside `b`.
/// The tool's snapped vertices are always moved `jitter >= 1` grid steps so that `a`'s vertices
/// lying exactly in a face of `b` never make ties; crossing points are then placed with float
/// plane distances on the unmoved geometry. `Err` starting with `"coplanar"` means a face of `b`
/// overlaps a face of `a` in one plane (no retry helps).
pub(crate) fn exact_imprint(a: &PolyMesh, b: &PolyMesh, attempt: u32) -> Result<crate::knife::Arrangement, String> {
    // Attempts 1-2 shift the whole tool a few grid steps in a generic direction (a tool edge lying
    // in a face of the part then stays straight instead of zig-zagging across it); later attempts
    // move each tool vertex on its own.
    let (shift, jitter) = match attempt {
        0 | 1 => (IMPRINT_SHIFTS[0], 0),
        2 => (IMPRINT_SHIFTS[1], 0),
        n => ([0; 3], n - 2),
    };
    let fail = |why: &str| -> String {
        if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
            eprintln!("exact imprint gave up: {why}");
        }
        why.to_string()
    };
    let (bb_a, bb_b) = (a.aabb(), b.aabb());
    if !bb_a.is_valid() || !bb_b.is_valid() {
        return Err(fail("invalid bounds"));
    }
    let lo = bb_a.min.min(bb_b.min);
    let hi = bb_a.max.max(bb_b.max);
    let center = (lo + hi) * 0.5;
    let ext = hi - lo;
    let half = 0.5 * ext.x.fmax(ext.y).fmax(ext.z);
    if !half.is_finite() || half <= 0.0 {
        return Err(fail("degenerate extent"));
    }
    let k = GRID / (half * 1.0001);
    let quant = move |v: Vec3| -> Q {
        [((v.x - center.x) * k).round() as i64, ((v.y - center.y) * k).round() as i64, ((v.z - center.z) * k).round() as i64]
    };
    let mut tag_table: TagTable = Vec::with_capacity(16);
    let sa = build_side(a, &quant, None, &[], &mut tag_table, 0);
    let mut sb = build_side(b, &quant, None, &[], &mut tag_table, jitter);
    if sa.tris.is_empty() || sb.tris.is_empty() {
        return Err(fail("empty operand"));
    }
    for q in &mut sb.q {
        for ax in 0..3 {
            q[ax] += shift[ax];
        }
    }
    let (na, nb) = (sa.pos.len() as u32, sb.pos.len() as u32);
    let mut gpos: Vec<Vec3> = Vec::with_capacity((na + nb) as usize * 2);
    gpos.extend_from_slice(&sa.pos);
    gpos.extend_from_slice(&sb.pos);
    let bvh_b = TriBvh::build(&sb.tris);

    let mut pts_a = EdgePoints::default();
    let mut pts_b = EdgePoints::default();
    let mut segs_a: HashMap<u32, Vec<Seg>> = HashMap::default();
    let mut constraints: HashSet<u64> = HashSet::default();
    let mut cands: Vec<u32> = Vec::with_capacity(64);
    for (ia, ta) in sa.tris.iter().enumerate() {
        bvh_b.query_aabb(&ta.aabb, 1e-9, &mut cands);
        let ai = sa.idx[ia];
        let qa = [&sa.q[ai[0] as usize], &sa.q[ai[1] as usize], &sa.q[ai[2] as usize]];
        for &ib in &cands {
            let bi = sb.idx[ib as usize];
            let qb = [&sb.q[bi[0] as usize], &sb.q[bi[1] as usize], &sb.q[bi[2] as usize]];
            let tb = &sb.tris[ib as usize];
            if ta.normal.dot(tb.normal).abs() > 1.0 - 1e-10
                && (tb.normal.dot(ta.v[0]) - tb.w).abs() < 1e-7 * half.fmax(1.0)
                && coplanar_tris_overlap(ta, tb)
            {
                return Err(fail("coplanar: a face of the tool lies in the plane of a face of the part"));
            }
            let s_a = [0, 1, 2].map(|i| sgn(orient3d(qb[0], qb[1], qb[2], qa[i])));
            if s_a[0] == s_a[1] && s_a[1] == s_a[2] {
                continue;
            }
            let s_b = [0, 1, 2].map(|i| sgn(orient3d(qa[0], qa[1], qa[2], qb[i])));
            if s_b[0] == s_b[1] && s_b[1] == s_b[2] {
                continue;
            }
            let mut hit: SmallVec<[u32; 4]> = SmallVec::new();
            for e in 0..3 {
                let f = (e + 1) % 3;
                if s_a[e] != s_a[f] {
                    let (p, q) = if ai[e] < ai[f] { (ai[e], ai[f]) } else { (ai[f], ai[e]) };
                    if pierces(&sa.q[p as usize], &sa.q[q as usize], &bi, &sb.q) {
                        let id = pts_a.get(p, q, ib, &sa, qb, &mut gpos);
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
                if s_b[e] != s_b[f] {
                    let (p, q) = if bi[e] < bi[f] { (bi[e], bi[f]) } else { (bi[f], bi[e]) };
                    if pierces(&sb.q[p as usize], &sb.q[q as usize], &ai, &sa.q) {
                        let id = pts_b.get(p, q, ia as u32, &sb, qa, &mut gpos);
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
            }
            match hit.len() {
                0 | 1 => {}
                2 => {
                    segs_a.entry(ia as u32).or_default().push((hit[0], hit[1], ib));
                    constraints.insert(ekey(hit[0], hit[1]));
                }
                _ => return Err(fail("triangle pair meeting in more than two points")),
            }
        }
    }
    for l in pts_a.on_edge.values_mut() {
        l.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    }
    // Place the crossing points with float plane distances on the unmoved geometry: points on an
    // edge of `a` stay on that edge, points where an edge of `b` pierces a triangle of `a` lie in
    // that triangle's plane, so the imprint never moves `a`'s surface.
    place_on_unmoved(&pts_a, &sa, &sb, &mut gpos);
    place_on_unmoved(&pts_b, &sb, &sa, &mut gpos);
    let mut kind = vec![0u8; gpos.len()];
    for &id in pts_a.ids.values() {
        kind[id as usize] = 1;
    }
    for &id in pts_b.ids.values() {
        kind[id as usize] = 2;
    }
    let tri_split: Vec<bool> = sa
        .idx
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            segs_a.contains_key(&(ti as u32)) || (0..3).any(|k| pts_a.on_edge.contains_key(&ekey(t[k], t[(k + 1) % 3])))
        })
        .collect();
    let (subs, votes) = split_side(&sa, 0, &pts_a, &segs_a, &sb, &gpos).ok_or_else(|| fail("could not split a triangle"))?;
    let inside = classify(&subs, &votes, &constraints, &gpos, &sb, &bvh_b).ok_or_else(|| fail("ambiguous inside/outside"))?;
    Ok(crate::knife::Arrangement {
        verts: gpos,
        kind,
        vid: sa.vid,
        tri_face: sa.face,
        tri_split,
        frags: subs.iter().map(|s| s.v).collect(),
        frag_tri: subs.iter().map(|s| s.src).collect(),
        frag_class: inside.iter().map(|&i| u8::from(i)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::{make_box, make_cylinder, make_sphere};
    use std::f64::consts::PI;
    use crate::fmath::Fmath;

    fn run(a: &PolyMesh, b: &PolyMesh, op: BoolOp) -> PolyMesh {
        let m = exact_boolean(a, b, op, None, 1, &[], &[]).expect("exact boolean gave up");
        assert_eq!(count_bad_or_unoriented_edges(&m), 0, "result must be a closed oriented manifold");
        m
    }

    /// A + B = (A u B) + (A n B) and A = (A - B) + (A n B): the three results share one arrangement.
    fn assert_volume_identities(a: &PolyMesh, b: &PolyMesh) -> f64 {
        let (va, vb) = (a.signed_volume(), b.signed_volume());
        let i = run(a, b, BoolOp::Intersect).signed_volume();
        let u = run(a, b, BoolOp::Union).signed_volume();
        let d = run(a, b, BoolOp::Difference).signed_volume();
        assert!((u + i - va - vb).abs() < 1e-9 * (va + vb), "union {u} + intersection {i} != {va} + {vb}");
        assert!((d + i - va).abs() < 1e-9 * va, "difference {d} + intersection {i} != {va}");
        i
    }

    #[test]
    fn dense_spheres_in_general_position() {
        let a = make_sphere(1.0, 64, 32, 0);
        let mut b = make_sphere(1.0, 64, 32, 0);
        let off = Vec3::new(0.9, 0.13, 0.07);
        b.translate(off);
        let lens = assert_volume_identities(&a, &b);
        let d = off.len();
        let exact = PI * (4.0 + d) * (2.0 - d).powi(2) / 12.0;
        assert!((lens - exact).abs() < 0.02 * exact, "lens volume {lens} vs {exact}");
    }

    /// Cut from a curved loft, every face of the result stays on the plane of the operand
    /// triangle it was cut from. The clean-up groups faces within about 0.08 degrees as one
    /// plane, and the loft's neighbouring faces meet at less than that; a point moved across such
    /// a crease would bend the faces around it off the loft, so two parts cut from one surface
    /// would no longer share it.
    #[test]
    fn clean_up_keeps_faces_on_their_source_triangles() {
        let mut secs = Vec::new();
        for i in 0..=8 {
            let z = -2.0 + 0.5 * f64::from(i);
            let rx = 0.8 + 0.35 * (z * PI / 4.0).fcos();
            let ry = 0.6 + 0.25 * (z * PI / 4.0).fcos();
            let ring: Vec<(f64, f64)> = (0..48)
                .map(|k| {
                    let a = 2.0 * PI * f64::from(k) / 48.0;
                    (rx * a.fcos(), ry * a.fsin())
                })
                .collect();
            secs.push((z, ring));
        }
        let hull = crate::primitives::make_loft(&secs, 48, 1).expect("loft");
        let mut hole = make_cylinder(0.25, 4.0, 32, 2);
        hole.rotate_deg(0.0, 90.0, 0.0);
        let (a, _) = crate::face_restore::stamp_sources(&hull, 0);
        let (b, _) = crate::face_restore::stamp_sources(&hole, 1);
        let _keep = super::super::KeepVerts::set(&[&a, &b]);
        let m = run(&a, &b, BoolOp::Difference);
        let size = m.aabb().size().len();
        let (ta, tb) = (extract_tris(&a, None, &[], &mut Vec::new()), extract_tris(&b, None, &[], &mut Vec::new()));
        let planes = SrcPlanes::new(&ta, &tb);
        let mut worst = 0.0f64;
        for f in &m.faces {
            let p: Vec<Vec3> = f.verts.iter().map(|&v| m.verts[v]).collect();
            let (n, d) = planes.plane(f.lineage, [p[0], p[1], p[2]]).expect("every face has its source");
            worst = p.iter().map(|q| (n.dot(*q) - d).abs()).fold(worst, f64::fmax);
        }
        // What remains is the exact kernel's own: crossing points rounded to f64 and its 2e-9 weld
        // (2.4e-10 of the size here). The fast kernel's clean-up moved points across this loft's
        // creases by 1e-7 to 1e-5 of the size before it checked the source planes.
        assert!(worst <= 1e-9 * size, "a face left its source triangle's plane by {worst:e} ({:e} of the size)", worst / size);
    }

    #[test]
    fn crossing_cylinders_sharing_their_symmetry_planes() {
        // Same segment count, axes meeting at right angles: every seam vertex is an exact
        // edge-on-edge crossing, the case the tie-breaking rules exist for.
        let a = make_cylinder(1.0, 4.0, 32, 0);
        let mut b = make_cylinder(1.0, 4.0, 32, 0);
        b.rotate_deg(90.0, 0.0, 0.0);
        let steinmetz = assert_volume_identities(&a, &b);
        assert!((steinmetz - 16.0 / 3.0).abs() < 0.03 * 16.0 / 3.0, "bicylinder volume {steinmetz}");
    }

    #[test]
    fn closed_seam_loops_inside_large_faces() {
        // The bore passes through the two big faces of the plate without touching their edges:
        // each seam is a closed loop inside a single triangle pair.
        let a = make_box(4.0, 4.0, 1.0, 0);
        let mut b = make_cylinder(0.5, 3.0, 24, 0);
        b.translate(Vec3::new(0.31, 0.17, 0.0));
        let m = run(&a, &b, BoolOp::Difference);
        let bore = 0.5 * 24.0 * 0.25 * (2.0 * PI / 24.0).fsin();
        assert!((m.signed_volume() - (16.0 - bore)).abs() < 1e-9, "plate with bore volume {}", m.signed_volume());
        assert_volume_identities(&a, &b);
    }

    #[test]
    fn thin_c_shaped_groove_in_a_flat_face() {
        // A narrow arc-shaped slot through a plate: long, concave seam loops inside two big triangles,
        // which must be bridged and ear-clipped without folding any triangle over another.
        let a = make_box(4.0, 4.0, 1.0, 0);
        let ring = crate::primitives::make_pipe(1.5, 1.45, 3.0, 72, 0).expect("pipe");
        let mut half = make_box(4.0, 2.0, 4.0, 0);
        half.translate(Vec3::new(0.13, 1.07, 0.0));
        let slot = super::super::boolean_op(&ring, &half, BoolOp::Intersect, None, 1).expect("slot");
        let m = run(&a, &slot, BoolOp::Difference);
        assert!(!super::super::has_self_intersections(&m), "the plate must not fold over itself");
        let v = a.signed_volume() - run(&a, &slot, BoolOp::Intersect).signed_volume();
        assert!((m.signed_volume() - v).abs() < 1e-9, "volume {} vs {v}", m.signed_volume());
    }
}
