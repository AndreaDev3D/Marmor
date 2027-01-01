//! Ultra-fast, zero-HashMap, tolerance-guided BVH-localized CSG boolean engine
//! with deterministic repair pipeline and perturbation retry.
//!
//! Algorithm (inspired by Zhou et al. 2016 "Mesh Arrangements for Solid Geometry"):
//! 1. Normalize operands into a shared unit cube around their combined AABB center so all
//!    floating-point tolerances stay scale-invariant across arbitrary part dimensions.
//! 2. Build lightweight flat binary AABB-BVHs over triangles of A and B (~20-50 us).
//! 3. Partition A into A_hit (triangles whose AABB overlaps at least one triangle of B)
//!    and A_far (guaranteed non-intersecting!). Do the same for B -> B_hit, B_far.
//! 4. Classify A_far against solid B (and B_far against solid A) in O(log N) per triangle
//!    using BVH-accelerated ray-parity / Generalized Winding Number (no splitting ever!).
//! 5. Subdivide ONLY each triangle `ta` in A_hit against ONLY the ~2-8 triangles `tb` of B
//!    that actually overlap `ta`'s AABB (and vice versa for B_hit) using stack-inline
//!    `SmallVec<[Vec3; 8]>` polygons — zero global BSP fragmentation, zero String clones!
//! 6. Classify each tiny subdivided fragment via BVH winding number (with coplanar
//!    normal tie-breaking when a fragment lies on a face of the opposing mesh).
//! 7. Sort-based spatial vertex welding + deterministic opposing-tri cancellation +
//!    spatial-grid T-junction elimination + seam snapping + folded-flap pruning.
//! 8. Deterministic perturbation retry (nudged `(shift, scale, turn)` attempts) on grazing curved
//!    seams, when the exact kernel declines. A result built on the nudged tool is put back on the
//!    operands' true surfaces point by point; one that collapses there (the parts meet along an
//!    edge or at a point, so the nudge only opened a neck) or crosses itself is refused, so no
//!    accepted result keeps nudged positions. Then un-normalizing back to world coordinates.

use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::{Face, LineageId, PolyMesh};
use crate::timing;
use smallvec::SmallVec;
use crate::hash::HashSet;
use std::collections::BTreeMap;
use std::f64::consts::PI;

#[path = "boolean_exact.rs"]
mod exact;
pub(crate) use exact::exact_imprint;
pub use exact::{exact_boolean_for_tests, restore_exact_contact, take_exact_contact};
pub(crate) use exact::exact_score;
#[path = "boolean_gap.rs"]
mod gap;
pub use gap::{close_hairline_gaps, hairline_shift};

const PLANE_EPS: f64 = 1e-7;
/// How far a nearly parallel triangle's corners may lie off the other's plane for the pair to be
/// taken as coplanar: the distance `classify_point_vs_mesh` takes as on the plane. In the kernel's
/// space: 1e-5 of the largest extent of the two operands together (of the thinnest operand
/// dimension times `BOOL_FEATURE_RATIO` when the operands' sizes are far apart), or 1e-5 model
/// units when that extent lies between 0.25 and 8 and the operands are near the origin.
const COPLANAR_DIST: f64 = 1e-5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOp {
    Union,
    Difference,
    Intersect,
}

#[derive(Debug, Clone, Copy)]
struct Tri {
    v: [Vec3; 3],
    normal: Vec3,
    w: f64,
    aabb: Aabb,
    centroid: Vec3,
    tag_idx: u32,
    lineage: LineageId,
    mat_id: u16,
}

impl Tri {
    #[inline]
    fn from_verts(v0: Vec3, v1: Vec3, v2: Vec3, tag_idx: u32, lineage: LineageId, mat_id: u16) -> Option<Self> {
        let n = (v1 - v0).cross(v2 - v0);
        let l = n.len();
        if l < 1e-13 {
            return None;
        }
        let normal = n / l;
        let w = normal.dot(v0);
        let aabb = Aabb {
            min: v0.min(v1).min(v2),
            max: v0.max(v1).max(v2),
        };
        let centroid = (v0 + v1 + v2) * (1.0 / 3.0);
        Some(Self {
            v: [v0, v1, v2],
            normal,
            w,
            aabb,
            centroid,
            tag_idx,
            lineage,
            mat_id,
        })
    }

    /// Scale-invariant triangle builder: normalizes edge lengths before cross product so valid
    /// micro-scale or macro-scale triangles are never dropped by an absolute area threshold.
    #[inline]
    fn from_verts_rel(v0: Vec3, v1: Vec3, v2: Vec3, tag_idx: u32, lineage: LineageId, mat_id: u16) -> Option<Self> {
        let e1 = v1 - v0;
        let e2 = v2 - v0;
        let max_c = e1.x.abs().fmax(e1.y.abs()).fmax(e1.z.abs())
            .fmax(e2.x.abs()).fmax(e2.y.abs()).fmax(e2.z.abs());
        if !max_c.is_finite() || max_c <= 0.0 {
            return None;
        }
        let inv = 1.0 / max_c;
        let n = (e1 * inv).cross(e2 * inv);
        let l = n.len();
        if !l.is_finite() || l < 1e-13 {
            return None;
        }
        let normal = n / l;
        let w = normal.dot(v0);
        let aabb = Aabb {
            min: v0.min(v1).min(v2),
            max: v0.max(v1).max(v2),
        };
        let centroid = (v0 + v1 + v2) * (1.0 / 3.0);
        Some(Self {
            v: [v0, v1, v2],
            normal,
            w,
            aabb,
            centroid,
            tag_idx,
            lineage,
            mat_id,
        })
    }
}

/// Flat array-backed binary AABB-BVH (64B node = 1 cache line) for O(log N) overlap & ray queries.
struct BvhNode {
    aabb: Aabb,
    left: u32,  // if count > 0, start index into `indices`; else left child node index
    right: u32, // right child node index (unused for leaf)
    count: u32, // > 0 => leaf
}

struct TriBvh {
    nodes: Vec<BvhNode>,
    indices: Vec<u32>,
    root_aabb: Aabb,
    uniform_ray_pad: bool,
}

impl TriBvh {
    fn build(tris: &[Tri]) -> Self {
        let n = tris.len();
        if n == 0 {
            return Self {
                nodes: Vec::new(),
                indices: Vec::new(),
                root_aabb: Aabb::empty(),
                uniform_ray_pad: true,
            };
        }
        let mut indices: Vec<u32> = (0..n as u32).collect();
        // Side by side in memory: the triangles themselves are large and read out of order.
        let centroids: Vec<Vec3> = tris.iter().map(|t| t.centroid).collect();
        let mut nodes = Vec::with_capacity(n / 2 + 2);
        Self::build_rec(tris, &centroids, &mut indices, &mut nodes, 0);
        let root_aabb = nodes[0].aabb;
        let uniform_ray_pad = root_aabb.size().len_sq() <= 100.0;
        Self {
            nodes,
            indices,
            root_aabb,
            uniform_ray_pad,
        }
    }

    /// The subtree over `indices`, which begin at `start` in the tree's list, added to `nodes`.
    fn build_rec(tris: &[Tri], centroids: &[Vec3], indices: &mut [u32], nodes: &mut Vec<BvhNode>, start: usize) -> u32 {
        let count = indices.len();
        let node_idx = nodes.len() as u32;
        nodes.push(BvhNode { aabb: Aabb::empty(), left: start as u32, right: 0, count: count as u32 });
        if count <= 8 {
            let aabb = &mut nodes[node_idx as usize].aabb;
            for &idx in indices.iter() {
                let t = &tris[idx as usize];
                aabb.min = aabb.min.min(t.aabb.min);
                aabb.max = aabb.max.max(t.aabb.max);
            }
            return node_idx;
        }
        let mut cmin = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut cmax = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &idx in indices.iter() {
            cmin = cmin.min(centroids[idx as usize]);
            cmax = cmax.max(centroids[idx as usize]);
        }
        let ext = cmax - cmin;
        let axis = if ext.x >= ext.y && ext.x >= ext.z {
            0
        } else if ext.y >= ext.z {
            1
        } else {
            2
        };
        let mid = count / 2;
        indices.select_nth_unstable_by(mid, |&a, &b| {
            let ca = centroids[a as usize];
            let cb = centroids[b as usize];
            let (va, vb) = match axis {
                0 => (ca.x, cb.x),
                1 => (ca.y, cb.y),
                _ => (ca.z, cb.z),
            };
            va.total_cmp(&vb).then_with(|| a.cmp(&b))
        });
        let (il, ir) = indices.split_at_mut(mid);
        let left = node_idx + 1;
        let right = if count > 3_000 {
            // The right half on its own, then moved behind the left one.
            let sub = |ix: &mut [u32], at: usize| {
                let mut n = Vec::with_capacity(ix.len() / 2 + 2);
                Self::build_rec(tris, centroids, ix, &mut n, at);
                n
            };
            let (r, ()) = crate::par::both(true, || sub(ir, start + mid), || { Self::build_rec(tris, centroids, il, nodes, start); });
            let base = nodes.len() as u32;
            nodes.extend(r.into_iter().map(|mut n| {
                if n.count == 0 {
                    n.left += base;
                    n.right += base;
                }
                n
            }));
            base
        } else {
            Self::build_rec(tris, centroids, il, nodes, start);
            Self::build_rec(tris, centroids, ir, nodes, start + mid)
        };
        let (a, b) = (nodes[left as usize].aabb, nodes[right as usize].aabb);
        nodes[node_idx as usize] = BvhNode { aabb: Aabb { min: a.min.min(b.min), max: a.max.max(b.max) }, left, right, count: 0 };
        node_idx
    }

    /// Collect all triangle indices whose AABB overlaps `query` (within `eps`).
    fn query_aabb(&self, query: &Aabb, eps: f64, out: &mut Vec<u32>) {
        out.clear();
        if self.nodes.is_empty() {
            return;
        }
        let qmin = query.min - Vec3::splat(eps);
        let qmax = query.max + Vec3::splat(eps);
        let rb = &self.root_aabb;
        if rb.max.x < qmin.x || rb.min.x > qmax.x
            || rb.max.y < qmin.y || rb.min.y > qmax.y
            || rb.max.z < qmin.z || rb.min.z > qmax.z
        {
            return;
        }
        let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
        stack.push(0);
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            let nb = &node.aabb;
            if nb.max.x < qmin.x || nb.min.x > qmax.x
                || nb.max.y < qmin.y || nb.min.y > qmax.y
                || nb.max.z < qmin.z || nb.min.z > qmax.z
            {
                continue;
            }
            if node.count > 0 {
                let s = node.left as usize;
                let e = s + node.count as usize;
                out.extend_from_slice(&self.indices[s..e]);
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
    }

    /// Fast O(log N) exact ray-parity inside test along a non-axis-aligned golden-ratio ray.
    /// If ray 1 grazes an edge/vertex, tries a second independent irrational ray in O(log N)
    /// before falling back to exact Generalized Winding Number.
    fn point_inside(&self, tris: &[Tri], p: Vec3) -> bool {
        if self.nodes.is_empty() || !self.root_aabb.overlaps(&Aabb { min: p, max: p }, 1e-6) {
            return false;
        }
        const RAYS: [(Vec3, Vec3); 2] = [
            (
                Vec3 { x: 0.7310552815, y: 0.5178911243, z: 0.4442371891 },
                Vec3 { x: 1.0 / 0.7310552815, y: 1.0 / 0.5178911243, z: 1.0 / 0.4442371891 },
            ),
            (
                Vec3 { x: 0.3917284512, y: 0.8129471638, z: 0.4309184726 },
                Vec3 { x: 1.0 / 0.3917284512, y: 1.0 / 0.8129471638, z: 1.0 / 0.4309184726 },
            ),
        ];

        let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
        if self.uniform_ray_pad {
            // Fast branchless uniform-pad path (99.9% of normalized CSG calls): pre-shift `p` once!
            let p_lo = p + Vec3::splat(1e-4);
            let p_hi = p - Vec3::splat(1e-4);
            for &(ray_dir, inv_dir) in &RAYS {
                let mut hits = 0u32;
                let mut grazing = false;
                stack.clear();
                stack.push(0);
                while let Some(ni) = stack.pop() {
                    let node = &self.nodes[ni as usize];
                    if !ray_hits_aabb_preshifted(p_lo, p_hi, inv_dir, &node.aabb) {
                        continue;
                    }
                    if node.count > 0 {
                        let s = node.left as usize;
                        let e = s + node.count as usize;
                        for &ti in &self.indices[s..e] {
                            let lt = &tris[ti as usize];
                            if !ray_hits_aabb_preshifted(p_lo, p_hi, inv_dir, &lt.aabb) {
                                continue;
                            }
                            match ray_tri_intersect(p, ray_dir, lt.v[0], lt.v[1], lt.v[2]) {
                                RayHit::Hit => hits += 1,
                                RayHit::Graze => {
                                    grazing = true;
                                    break;
                                }
                                RayHit::Miss => {}
                            }
                        }
                        if grazing {
                            break;
                        }
                    } else {
                        stack.push(node.left);
                        stack.push(node.right);
                    }
                }
                if !grazing {
                    return (hits & 1) == 1;
                }
            }
        } else {
            for &(ray_dir, inv_dir) in &RAYS {
                let mut hits = 0u32;
                let mut grazing = false;
                stack.clear();
                stack.push(0);
                while let Some(ni) = stack.pop() {
                    let node = &self.nodes[ni as usize];
                    if !ray_hits_aabb_padded(p, inv_dir, &node.aabb, aabb_ray_pad(&node.aabb)) {
                        continue;
                    }
                    if node.count > 0 {
                        let s = node.left as usize;
                        let e = s + node.count as usize;
                        for &ti in &self.indices[s..e] {
                            let lt = &tris[ti as usize];
                            if !ray_hits_aabb_padded(p, inv_dir, &lt.aabb, aabb_ray_pad(&lt.aabb)) {
                                continue;
                            }
                            match ray_tri_intersect(p, ray_dir, lt.v[0], lt.v[1], lt.v[2]) {
                                RayHit::Hit => hits += 1,
                                RayHit::Graze => {
                                    grazing = true;
                                    break;
                                }
                                RayHit::Miss => {}
                            }
                        }
                        if grazing {
                            break;
                        }
                    } else {
                        stack.push(node.left);
                        stack.push(node.right);
                    }
                }
                if !grazing {
                    return (hits & 1) == 1;
                }
            }
        }
        // Exact Generalized Winding Number fallback (Jacobson et al. 2013)
        winding_number(tris, p).abs() > 0.5
    }
}

#[inline(always)]
fn ray_hits_aabb_preshifted(p_lo: Vec3, p_hi: Vec3, inv_d: Vec3, bb: &Aabb) -> bool {
    let tx0 = (bb.min.x - p_lo.x) * inv_d.x;
    let tx1 = (bb.max.x - p_hi.x) * inv_d.x;
    let ty0 = (bb.min.y - p_lo.y) * inv_d.y;
    let ty1 = (bb.max.y - p_hi.y) * inv_d.y;
    let tz0 = (bb.min.z - p_lo.z) * inv_d.z;
    let tz1 = (bb.max.z - p_hi.z) * inv_d.z;
    let tmin = tx0.fmax(ty0).fmax(tz0).fmax(0.0);
    let tmax = tx1.fmin(ty1).fmin(tz1);
    tmax >= tmin
}

#[expect(
    dead_code,
    reason = "kept as branchless reference helper alongside ray_hits_aabb_dist"
)]
#[inline]
fn ray_hits_aabb(p: Vec3, inv_d: Vec3, bb: &Aabb) -> bool {
    // Since inv_d > 0 on all 3 axes, tmin/tmax are branchless!
    let tx0 = (bb.min.x - p.x) * inv_d.x;
    let tx1 = (bb.max.x - p.x) * inv_d.x;
    let ty0 = (bb.min.y - p.y) * inv_d.y;
    let ty1 = (bb.max.y - p.y) * inv_d.y;
    let tz0 = (bb.min.z - p.z) * inv_d.z;
    let tz1 = (bb.max.z - p.z) * inv_d.z;
    let tmin = tx0.fmax(ty0).fmax(tz0);
    let tmax = tx1.fmin(ty1).fmin(tz1);
    tmax >= tmin.fmax(0.0) - 1e-9
}

/// Exact equivalent of `1e-4_f64.max(1e-5 * bb.size().len())` without calling `sqrt()`
/// when `len_sq <= 100.0` (the 99.9% case in normalized CSG space).
#[inline]
fn aabb_ray_pad(bb: &Aabb) -> f64 {
    let len_sq = bb.size().len_sq();
    if len_sq > 100.0 {
        1e-5 * len_sq.sqrt()
    } else {
        1e-4
    }
}

/// Conservative padded slab test (pad >> all ray_tri_intersect tolerances) used as a
/// pure Miss-prefilter: never rejects a triangle that could report Hit or Graze.
#[inline]
fn ray_hits_aabb_padded(p: Vec3, inv_d: Vec3, bb: &Aabb, pad: f64) -> bool {
    let tx0 = (bb.min.x - p.x - pad) * inv_d.x;
    let tx1 = (bb.max.x - p.x + pad) * inv_d.x;
    let ty0 = (bb.min.y - p.y - pad) * inv_d.y;
    let ty1 = (bb.max.y - p.y + pad) * inv_d.y;
    let tz0 = (bb.min.z - p.z - pad) * inv_d.z;
    let tz1 = (bb.max.z - p.z + pad) * inv_d.z;
    let tmin = tx0.fmax(ty0).fmax(tz0).fmax(0.0);
    let tmax = tx1.fmin(ty1).fmin(tz1);
    tmax >= tmin
}

enum RayHit {
    Miss,
    Hit,
    Graze,
}

#[inline]
fn ray_tri_intersect(orig: Vec3, dir: Vec3, v0: Vec3, v1: Vec3, v2: Vec3) -> RayHit {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-11 {
        // Ray parallel to triangle plane
        let dist = (orig - v0).dot(e1.cross(e2).normalized()).abs();
        return if dist < 1e-7 { RayHit::Graze } else { RayHit::Miss };
    }
    let f = 1.0 / a;
    let s = orig - v0;
    let u = f * s.dot(h);
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return RayHit::Miss;
    }
    let q = s.cross(e1);
    let v = f * dir.dot(q);
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return RayHit::Miss;
    }
    let t = f * e2.dot(q);
    if t < -1e-6 {
        return RayHit::Miss;
    }
    if t < 1e-6 || u < 1e-6 || v < 1e-6 || u + v > 1.0 - 1e-6 {
        return RayHit::Graze;
    }
    RayHit::Hit
}

/// Half solid angle `atan2(det, denom)` subtended by triangle `t` at `p`
/// (Van Oosterom & Strackee; sum over a closed mesh equals `2*PI * winding_number`).
#[inline]
fn tri_half_solid_angle(t: &Tri, p: Vec3) -> f64 {
    let a = t.v[0] - p;
    let b = t.v[1] - p;
    let c = t.v[2] - p;
    let la = a.len();
    let lb = b.len();
    let lc = c.len();
    let det = a.dot(b.cross(c));
    let denom = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    det.fatan2(denom)
}

fn winding_number(tris: &[Tri], p: Vec3) -> f64 {
    let mut sum = 0.0;
    for t in tris {
        sum += tri_half_solid_angle(t, p);
    }
    sum / (2.0 * PI)
}

/// Compute the 1D interval `[min, max]` along `dir` where triangle `v` intersects a plane
/// given vertex signed distances `d` to that plane. Returns `None` if all vertices are
/// strictly on one side of the plane.
#[inline]
fn tri_plane_interval(v: &[Vec3; 3], d: [f64; 3], dir: Vec3) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut any = false;
    for i in 0..3 {
        let di = d[i];
        if di.abs() <= PLANE_EPS {
            let t = dir.dot(v[i]);
            lo = lo.fmin(t);
            hi = hi.fmax(t);
            any = true;
        }
        let j = (i + 1) % 3;
        let dj = d[j];
        if (di > PLANE_EPS && dj < -PLANE_EPS) || (di < -PLANE_EPS && dj > PLANE_EPS) {
            let s = (di / (di - dj)).clamp(0.0, 1.0);
            let p = v[i].lerp(v[j], s);
            let t = dir.dot(p);
            lo = lo.fmin(t);
            hi = hi.fmax(t);
            any = true;
        }
    }
    if any { Some((lo, hi)) } else { None }
}

/// Fast 2D Separating Axis Test for two coplanar triangles sharing normal `n`.
#[inline]
fn coplanar_tris_overlap(ta: &Tri, tb: &Tri) -> bool {
    let n = ta.normal;
    for (p, q) in [(ta, tb), (tb, ta)] {
        for i in 0..3 {
            let a = p.v[i];
            let b = p.v[(i + 1) % 3];
            let c = p.v[(i + 2) % 3];
            // Outward normal in plane
            let mut en = (b - a).cross(n);
            if en.dot(c - a) > 0.0 {
                en = -en;
            }
            let l = en.len();
            if l < 1e-12 {
                continue;
            }
            let en = en / l;
            let w = en.dot(a);
            if en.dot(q.v[0]) - w > PLANE_EPS
                && en.dot(q.v[1]) - w > PLANE_EPS
                && en.dot(q.v[2]) - w > PLANE_EPS
            {
                return false;
            }
        }
    }
    true
}

type PolyVerts = SmallVec<[Vec3; 8]>;

/// Split a convex polygon (moved by value with cached AABB — zero clones when unsplit!) by plane
/// `(n, w)` ONLY IF its AABB overlaps `cut_aabb` AND its cut segment along `line_dir` overlaps
/// `[seg_lo, seg_hi]` (within `1e-5`). Prevents O(k^2) distant shattering!
#[inline]
#[expect(
    clippy::too_many_arguments,
    reason = "hot inner-loop plane clipper taking precomputed plane, segment, and AABB bounds"
)]
fn split_poly_by_plane_guarded(
    poly: PolyVerts,
    p_bb: Aabb,
    n: Vec3,
    w: f64,
    line_dir: Vec3,
    seg_lo: f64,
    seg_hi: f64,
    cut_aabb: &Aabb,
    out: &mut Vec<(PolyVerts, Aabb)>,
) {
    if !p_bb.overlaps(cut_aabb, 1e-5) {
        out.push((poly, p_bb));
        return;
    }
    let len = poly.len();
    let mut has_pos = false;
    let mut has_neg = false;
    let mut dists: SmallVec<[f64; 8]> = SmallVec::with_capacity(len);
    for &v in &poly {
        let d = n.dot(v) - w;
        dists.push(d);
        if d > PLANE_EPS {
            has_pos = true;
        } else if d < -PLANE_EPS {
            has_neg = true;
        }
    }
    if !(has_pos && has_neg) {
        out.push((poly, p_bb));
        return;
    }

    // Fast pre-check: compute the cut interval [p_lo, p_hi] AND cache crossing points so we never divide/lerp twice!
    let mut p_lo = f64::INFINITY;
    let mut p_hi = f64::NEG_INFINITY;
    let mut crossings: SmallVec<[(usize, Vec3); 2]> = SmallVec::new();
    for i in 0..len {
        let di = dists[i];
        if di.abs() <= PLANE_EPS {
            let t = line_dir.dot(poly[i]);
            p_lo = p_lo.fmin(t);
            p_hi = p_hi.fmax(t);
        }
        let j = (i + 1) % len;
        let dj = dists[j];
        if (di > PLANE_EPS && dj < -PLANE_EPS) || (di < -PLANE_EPS && dj > PLANE_EPS) {
            let s = (di / (di - dj)).clamp(0.0, 1.0);
            let p = poly[i].lerp(poly[j], s);
            crossings.push((i, p));
            let t = line_dir.dot(p);
            p_lo = p_lo.fmin(t);
            p_hi = p_hi.fmax(t);
        }
    }
    if p_hi < seg_lo - 1e-5 || p_lo > seg_hi + 1e-5 {
        out.push((poly, p_bb));
        return;
    }

    let mut front: PolyVerts = SmallVec::with_capacity(len + 1);
    let mut back: PolyVerts = SmallVec::with_capacity(len + 1);
    let mut f_bb = Aabb::empty();
    let mut b_bb = Aabb::empty();
    let mut c_cursor = 0usize;
    for i in 0..len {
        let di = dists[i];
        let vi = poly[i];
        if di >= -PLANE_EPS {
            front.push(vi);
            f_bb.include(vi);
        }
        if di <= PLANE_EPS {
            back.push(vi);
            b_bb.include(vi);
        }
        if c_cursor < crossings.len() && crossings[c_cursor].0 == i {
            let p = crossings[c_cursor].1;
            c_cursor += 1;
            front.push(p);
            f_bb.include(p);
            back.push(p);
            b_bb.include(p);
        }
    }
    if front.len() >= 3 {
        out.push((front, f_bb));
    }
    if back.len() >= 3 {
        out.push((back, b_bb));
    }
}

struct CutPlane {
    n: Vec3,
    w: f64,
    line_dir: Vec3,
    seg_lo: f64,
    seg_hi: f64,
    aabb: Aabb,
}

/// Clip a single triangle `ta` against ONLY the deduplicated local planes of opposing triangles
/// `other_tris[cand]` that ACTUALLY intersect `ta` in 3D (Möller 1997 interval test + plane merge).
fn subdivide_tri_local(
    ta: &Tri,
    cands: &[u32],
    other_tris: &[Tri],
    scratch_a: &mut Vec<(PolyVerts, Aabb)>,
    scratch_b: &mut Vec<(PolyVerts, Aabb)>,
    cuts: &mut Vec<CutPlane>,
    coplanar_cands: &mut Vec<u32>,
) -> bool {
    scratch_a.clear();
    cuts.clear();
    coplanar_cands.clear();

    for &ci in cands {
        let tb = &other_tris[ci as usize];
        let d0 = ta.normal.dot(tb.v[0]) - ta.w;
        let d1 = ta.normal.dot(tb.v[1]) - ta.w;
        let d2 = ta.normal.dot(tb.v[2]) - ta.w;
        if (d0 > PLANE_EPS && d1 > PLANE_EPS && d2 > PLANE_EPS)
            || (d0 < -PLANE_EPS && d1 < -PLANE_EPS && d2 < -PLANE_EPS)
        {
            continue;
        }
        let dot_n = ta.normal.dot(tb.normal).abs();
        // Coplanar only when each triangle also lies on the other's plane: a nearly parallel
        // pair that crosses (a tooth's tip land 0.2 mm off a chain band's face, tilted by
        // 0.05 degrees) is cut along its crossing line below, not along the other's edges.
        let near = |t: &Tri, o: &Tri| o.v.iter().all(|&p| (t.normal.dot(p) - t.w).abs() <= COPLANAR_DIST);
        if dot_n > 1.0 - 1e-6 && near(ta, tb) && near(tb, ta) {
            if !coplanar_tris_overlap(ta, tb) {
                continue;
            }
            coplanar_cands.push(ci);
            for ei in 0..3 {
                let va = tb.v[ei];
                let vb = tb.v[(ei + 1) % 3];
                let edge = vb - va;
                let elen = edge.len();
                if elen < 1e-12 {
                    continue;
                }
                let edge_dir = edge / elen;
                let en = edge.cross(tb.normal).normalized();
                if en.len_sq() < 1e-12 {
                    continue;
                }
                let ew = en.dot(va);
                let s0 = edge_dir.dot(va);
                let s1 = edge_dir.dot(vb);
                let (seg_lo, seg_hi) = if s0 <= s1 { (s0, s1) } else { (s1, s0) };
                let ebb = Aabb { min: va.min(vb), max: va.max(vb) };
                push_or_merge_cut(cuts, en, ew, edge_dir, seg_lo, seg_hi, ebb);
            }
        } else {
            let e0 = tb.normal.dot(ta.v[0]) - tb.w;
            let e1 = tb.normal.dot(ta.v[1]) - tb.w;
            let e2 = tb.normal.dot(ta.v[2]) - tb.w;
            if (e0 > PLANE_EPS && e1 > PLANE_EPS && e2 > PLANE_EPS)
                || (e0 < -PLANE_EPS && e1 < -PLANE_EPS && e2 < -PLANE_EPS)
            {
                continue;
            }
            let line_dir = ta.normal.cross(tb.normal);
            let llen = line_dir.len();
            if llen < 1e-12 {
                continue;
            }
            let line_dir = line_dir / llen;
            let Some((tb_lo, tb_hi)) = tri_plane_interval(&tb.v, [d0, d1, d2], line_dir) else {
                continue;
            };
            let Some((ta_lo, ta_hi)) = tri_plane_interval(&ta.v, [e0, e1, e2], line_dir) else {
                continue;
            };
            if ta_hi < tb_lo - 1e-5 || tb_hi < ta_lo - 1e-5 {
                continue;
            }
            push_or_merge_cut(cuts, tb.normal, tb.w, line_dir, tb_lo, tb_hi, tb.aabb);
        }
    }

    if cuts.is_empty() {
        return false;
    }

    let mut init: PolyVerts = SmallVec::new();
    init.extend_from_slice(&ta.v);
    scratch_a.push((init, ta.aabb));

    let mut did_split = false;
    for cut in cuts.iter() {
        // Hard OOM guard on pathological/self-intersecting fuzzed meshes
        if scratch_a.len() >= 4096 {
            break;
        }
        let prev_len = scratch_a.len();
        scratch_b.clear();
        for (p, p_bb) in scratch_a.drain(..) {
            split_poly_by_plane_guarded(p, p_bb, cut.n, cut.w, cut.line_dir, cut.seg_lo, cut.seg_hi, &cut.aabb, scratch_b);
        }
        if scratch_b.len() > prev_len {
            did_split = true;
        }
        std::mem::swap(scratch_a, scratch_b);
    }
    did_split
}

#[inline]
fn push_or_merge_cut(
    cuts: &mut Vec<CutPlane>,
    mut n: Vec3,
    mut w: f64,
    mut line_dir: Vec3,
    mut seg_lo: f64,
    mut seg_hi: f64,
    aabb: Aabb,
) {
    // Canonicalize normal sign so coplanar opposing tris merge cleanly
    let flip = if n.x.abs() > 1e-7 {
        n.x < 0.0
    } else if n.y.abs() > 1e-7 {
        n.y < 0.0
    } else {
        n.z < 0.0
    };
    if flip {
        n = -n;
        w = -w;
    }
    for c in cuts.iter_mut() {
        if c.n.dot(n) > 1.0 - 1e-8 && (c.w - w).abs() < 1e-6 {
            // Same plane! Align line_dir sign and merge interval if overlapping/adjacent
            let d = c.line_dir.dot(line_dir);
            if d.abs() > 1.0 - 1e-6 {
                if d < 0.0 {
                    let (lo, hi) = (-seg_hi, -seg_lo);
                    seg_lo = lo;
                    seg_hi = hi;
                    line_dir = -line_dir;
                }
                if seg_hi >= c.seg_lo - 1e-4 && seg_lo <= c.seg_hi + 1e-4 {
                    c.seg_lo = c.seg_lo.fmin(seg_lo);
                    c.seg_hi = c.seg_hi.fmax(seg_hi);
                    c.aabb.min = c.aabb.min.min(aabb.min);
                    c.aabb.max = c.aabb.max.max(aabb.max);
                    return;
                }
            }
        }
    }
    cuts.push(CutPlane { n, w, line_dir, seg_lo, seg_hi, aabb });
}

#[inline]
fn point_in_tri_3d(p: Vec3, t: &Tri) -> bool {
    let e0 = t.v[1] - t.v[0];
    let e1 = t.v[2] - t.v[1];
    let e2 = t.v[0] - t.v[2];
    let c0 = e0.cross(p - t.v[0]).dot(t.normal);
    let c1 = e1.cross(p - t.v[1]).dot(t.normal);
    let c2 = e2.cross(p - t.v[2]).dot(t.normal);
    if c0 >= 0.0 && c1 >= 0.0 && c2 >= 0.0 {
        return true;
    }
    // Outside, `p` is in when within 1e-7 of an edge, the edge itself and not its line: past a
    // needle's sharp corner both long edges' lines stay that close for far longer than the needle.
    let q = p - t.normal * (t.normal.dot(p) - t.w);
    [(t.v[0], e0), (t.v[1], e1), (t.v[2], e2)].into_iter().any(|(a, e)| {
        let s = (q - a).dot(e) / e.len_sq().fmax(1e-300);
        (q - (a + e * s.clamp(0.0, 1.0))).len_sq() <= 1e-14
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Loc {
    Outside,
    Inside,
    CoplanarSame,
    CoplanarOpp,
}

fn classify_point_vs_mesh(
    p: Vec3,
    n_p: Vec3,
    other_tris: &[Tri],
    other_bvh: &TriBvh,
    local_cands: &[u32],
) -> Loc {
    // Check if `p` lies on a coplanar triangle of `other`, by the normal test `subdivide_tri_local`
    // splits with: a nearly parallel pair it cut along their crossing line is classified by winding
    // on both sides of it, never as coplanar on the fragments that happen to lie within 1e-5 of it.
    for &ci in local_cands {
        let tb = &other_tris[ci as usize];
        let dn = n_p.dot(tb.normal);
        if dn.abs() > 1.0 - 1e-6
            && (tb.normal.dot(p) - tb.w).abs() < COPLANAR_DIST
            && point_in_tri_3d(p, tb)
        {
            return if dn > 0.0 {
                Loc::CoplanarSame
            } else {
                Loc::CoplanarOpp
            };
        }
    }
    if other_bvh.point_inside(other_tris, p) {
        Loc::Inside
    } else {
        Loc::Outside
    }
}

/// Decide whether a fragment from side A (is_a=true) or side B (is_a=false) is kept,
/// and whether its winding should be flipped.
#[inline]
fn keep_decision(op: BoolOp, is_a: bool, loc: Loc) -> Option<bool> {
    match (op, is_a, loc) {
        // Union: keep A outside B (plus coplanar-same on A); keep B strictly outside A
        (BoolOp::Union, true, Loc::Outside | Loc::CoplanarSame) => Some(false),
        (BoolOp::Union, false, Loc::Outside) => Some(false),

        // Difference (A - B): keep A outside B (plus coplanar-opp on A); keep B inside A (flipped!)
        (BoolOp::Difference, true, Loc::Outside | Loc::CoplanarOpp) => Some(false),
        (BoolOp::Difference, false, Loc::Inside) => Some(true),

        // Intersect (A ∩ B): keep A inside B (plus coplanar-same on A); keep B strictly inside A
        (BoolOp::Intersect, true, Loc::Inside | Loc::CoplanarSame) => Some(false),
        (BoolOp::Intersect, false, Loc::Inside) => Some(false),

        _ => None,
    }
}

struct OutTri {
    v: [Vec3; 3],
    tag_idx: u32,
    lineage: LineageId,
    mat_id: u16,
}

fn emit_poly_tris(poly: &PolyVerts, normal: Vec3, flip: bool, tag_idx: u32, lineage: LineageId, mat_id: u16, out: &mut Vec<OutTri>) {
    // Deduplicate & drop strictly collinear boundary points
    let mut pts: PolyVerts = SmallVec::with_capacity(poly.len());
    for &v in poly {
        if pts.last().is_none_or(|&prev| (v - prev).len_sq() > 1e-14) {
            pts.push(v);
        }
    }
    while pts.len() > 1
        && pts
            .first()
            .zip(pts.last())
            .is_some_and(|(&first, &last)| (first - last).len_sq() <= 1e-14)
    {
        pts.pop();
    }
    let mut changed = true;
    while changed && pts.len() >= 3 {
        changed = false;
        let n = pts.len();
        for i in 0..n {
            let prev = pts[(i + n - 1) % n];
            let curr = pts[i];
            let next = pts[(i + 1) % n];
            let seg = next - prev;
            let sl = seg.len();
            let h = if sl > 1e-12 {
                (curr - prev).cross(seg).len() / sl
            } else {
                0.0
            };
            if h < 1e-7 {
                pts.remove(i);
                changed = true;
                break;
            }
        }
    }
    if pts.len() < 3 {
        return;
    }
    if pts.len() == 3 {
        let (a, b, c) = if flip { (pts[0], pts[2], pts[1]) } else { (pts[0], pts[1], pts[2]) };
        let area2 = (b - a).cross(c - a).len();
        let max_e = (b - a).len().fmax((c - b).len()).fmax((a - c).len()).fmax(1e-12);
        if area2 / max_e > 1e-8 {
            out.push(OutTri { v: [a, b, c], tag_idx, lineage, mat_id });
        }
        return;
    }
    // Max-min-height ear triangulation of convex polygon
    while pts.len() > 3 {
        let k = pts.len();
        let mut best_i = 0;
        let mut best_h = -1.0f64;
        for i in 0..k {
            let a = pts[(i + k - 1) % k];
            let b = pts[i];
            let c = pts[(i + 1) % k];
            let cross = (b - a).cross(c - a);
            if cross.dot(normal) <= 0.0 {
                continue;
            }
            let area2 = cross.len();
            let max_e = (b - a).len().fmax((c - b).len()).fmax((a - c).len()).fmax(1e-12);
            let h = area2 / max_e;
            if h > best_h {
                best_h = h;
                best_i = i;
            }
        }
        let a = pts[(best_i + k - 1) % k];
        let b = pts[best_i];
        let c = pts[(best_i + 1) % k];
        if best_h > 1e-8 {
            let v = if flip { [a, c, b] } else { [a, b, c] };
            out.push(OutTri { v, tag_idx, lineage, mat_id });
        }
        pts.remove(best_i);
    }
    let (a, b, c) = if flip { (pts[0], pts[2], pts[1]) } else { (pts[0], pts[1], pts[2]) };
    let area2 = (b - a).cross(c - a).len();
    let max_e = (b - a).len().fmax((c - b).len()).fmax((a - c).len()).fmax(1e-12);
    if area2 / max_e > 1e-8 {
        out.push(OutTri { v: [a, b, c], tag_idx, lineage, mat_id });
    }
}

fn intern_tags(
    tags: &SmallVec<[String; 2]>,
    extra_tag: Option<&str>,
    tag_table: &mut Vec<SmallVec<[String; 2]>>,
) -> u32 {
    // Fast-path lookup against existing unique tag sets (typically only 4-10 per mesh!)
    let Some(et) = extra_tag else {
        if let Some(pos) = tag_table.iter().position(|existing| existing.as_slice() == tags.as_slice()) {
            return pos as u32;
        }
        let id = tag_table.len() as u32;
        tag_table.push(tags.clone());
        return id;
    };
    let has_et = tags.iter().any(|x| x == et);
    if has_et {
        if let Some(pos) = tag_table.iter().position(|existing| existing.as_slice() == tags.as_slice()) {
            return pos as u32;
        }
        let id = tag_table.len() as u32;
        tag_table.push(tags.clone());
        return id;
    }
    let mut full = tags.clone();
    full.push(et.to_string());
    if let Some(pos) = tag_table.iter().position(|existing| existing.as_slice() == full.as_slice()) {
        return pos as u32;
    }
    let id = tag_table.len() as u32;
    tag_table.push(full);
    id
}

fn extract_tris(
    mesh: &PolyMesh,
    extra_tag: Option<&str>,
    mat_remap: &[u16],
    tag_table: &mut Vec<SmallVec<[String; 2]>>,
) -> Vec<Tri> {
    let mut out = Vec::with_capacity(mesh.faces.len() * 2);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let tid = intern_tags(&f.tags, extra_tag, tag_table);
        let mid = if mat_remap.is_empty() {
            f.mat_id
        } else {
            mat_remap.get(f.mat_id as usize).copied().unwrap_or(0)
        };
        for [a, b, c] in mesh.triangulate_face(fi) {
            if let Some(tri) = Tri::from_verts(mesh.verts[a], mesh.verts[b], mesh.verts[c], tid, f.lineage, mid) {
                out.push(tri);
            }
        }
    }
    out
}

fn process_csg_side(
    src_tris: &[Tri],
    other_tris: &[Tri],
    other_bvh: &TriBvh,
    op: BoolOp,
    is_a: bool,
) -> Vec<OutTri> {
    let mut out_tris: Vec<OutTri> = Vec::with_capacity(src_tris.len());
    let mut cands: Vec<u32> = Vec::with_capacity(32);
    let mut scratch_a: Vec<(PolyVerts, Aabb)> = Vec::with_capacity(16);
    let mut scratch_b: Vec<(PolyVerts, Aabb)> = Vec::with_capacity(16);
    let mut cuts: Vec<CutPlane> = Vec::with_capacity(16);
    let mut coplanar_cands: Vec<u32> = Vec::with_capacity(8);
    let root_bb = other_bvh.root_aabb;

    for t in src_tris {
        // Ultra-fast root-AABB rejection: guaranteed strictly outside opposing solid -> zero BVH/ray work!
        if !t.aabb.overlaps(&root_bb, 1e-5) {
            if let Some(flip) = keep_decision(op, is_a, Loc::Outside) {
                let v = if flip { [t.v[0], t.v[2], t.v[1]] } else { t.v };
                out_tris.push(OutTri { v, tag_idx: t.tag_idx, lineage: t.lineage, mat_id: t.mat_id });
            }
            continue;
        }
        other_bvh.query_aabb(&t.aabb, 1e-5, &mut cands);
        if cands.is_empty() {
            let loc = if other_bvh.point_inside(other_tris, t.centroid) {
                Loc::Inside
            } else {
                Loc::Outside
            };
            if let Some(flip) = keep_decision(op, is_a, loc) {
                let v = if flip { [t.v[0], t.v[2], t.v[1]] } else { t.v };
                out_tris.push(OutTri { v, tag_idx: t.tag_idx, lineage: t.lineage, mat_id: t.mat_id });
            }
            continue;
        }
        subdivide_tri_local(t, &cands, other_tris, &mut scratch_a, &mut scratch_b, &mut cuts, &mut coplanar_cands);
        if scratch_a.is_empty() {
            // No cutting plane intersected `t` — classify `t.centroid` directly without polygon emission
            let loc = classify_point_vs_mesh(t.centroid, t.normal, other_tris, other_bvh, &coplanar_cands);
            if let Some(flip) = keep_decision(op, is_a, loc) {
                let v = if flip { [t.v[0], t.v[2], t.v[1]] } else { t.v };
                out_tris.push(OutTri { v, tag_idx: t.tag_idx, lineage: t.lineage, mat_id: t.mat_id });
            }
            continue;
        }
        for (poly, _) in &scratch_a {
            let mut c = Vec3::ZERO;
            for &v in poly {
                c += v;
            }
            c = c / (poly.len() as f64);
            let loc = classify_point_vs_mesh(c, t.normal, other_tris, other_bvh, &coplanar_cands);
            if let Some(flip) = keep_decision(op, is_a, loc) {
                emit_poly_tris(poly, t.normal, flip, t.tag_idx, t.lineage, t.mat_id, &mut out_tris);
            }
        }
    }
    out_tris
}

/// Precomputed operand-A state (`tris_a`, `bvh_a`, material remap, tag table prefix) so
/// perturbation retries only re-triangulate and re-index perturbed operand B.
struct PreparedCsgA<'a> {
    a: &'a PolyMesh,
    tris_a: Vec<Tri>,
    bvh_a: TriBvh,
    tag_table: Vec<SmallVec<[String; 2]>>,
    tag_table_a_len: usize,
    merged_mats: Vec<crate::mesh::Material>,
    b_mat_remap: Vec<u16>,
}

impl<'a> PreparedCsgA<'a> {
    fn new(a: &'a PolyMesh, b: &PolyMesh) -> Self {
        // Merge material palettes from A and B (invariant across vertex perturbations of B)
        let mut merged_mats = a.materials.clone();
        let mut b_mat_remap: Vec<u16> = Vec::new();
        if !b.materials.is_empty() {
            if merged_mats.is_empty() && !a.faces.is_empty() {
                merged_mats.push(crate::mesh::Material::default());
            }
            for bm in &b.materials {
                if let Some(pos) = merged_mats.iter().position(|m| m == bm) {
                    b_mat_remap.push(pos as u16);
                } else {
                    let idx = merged_mats.len() as u16;
                    merged_mats.push(bm.clone());
                    b_mat_remap.push(idx);
                }
            }
        }

        let mut tag_table: Vec<SmallVec<[String; 2]>> = Vec::with_capacity(16);
        let tris_a = extract_tris(a, None, &[], &mut tag_table);
        let tag_table_a_len = tag_table.len();
        let bvh_a = TriBvh::build(&tris_a);

        Self {
            a,
            tris_a,
            bvh_a,
            tag_table,
            tag_table_a_len,
            merged_mats,
            b_mat_remap,
        }
    }

    /// The faces of a result that can cross another one although the operands do not: all but the
    /// pieces of A whose points the kernel left where they were. Two of those lie on A's surface.
    fn touched(&self, res: &PolyMesh) -> Vec<bool> {
        let of_a = SrcPlanes::new(&self.tris_a, &[]);
        KEEP_VERTS.with(|k| {
            let k = k.borrow();
            let still: Vec<bool> = res.verts.iter().map(|p| k.contains(&vert_bits(*p))).collect();
            res.faces.iter().map(|f| !(f.verts.iter().all(|&v| still[v]) && of_a.side_of(f.lineage) == Some(0))).collect()
        })
    }

    fn run(&mut self, b: &PolyMesh, op: BoolOp, b_tag: Option<&str>, op_id: u32) -> (PolyMesh, usize) {
        if self.tris_a.is_empty() {
            let m = match op {
                BoolOp::Union => b.clone(),
                BoolOp::Difference | BoolOp::Intersect => PolyMesh::new(),
            };
            let bad = count_bad_edges(&m);
            return (m, bad);
        }

        self.tag_table.truncate(self.tag_table_a_len);
        let tris_b = extract_tris(b, b_tag, &self.b_mat_remap, &mut self.tag_table);
        if tris_b.is_empty() {
            let m = match op {
                BoolOp::Union | BoolOp::Difference => self.a.clone(),
                BoolOp::Intersect => PolyMesh::new(),
            };
            let bad = count_bad_edges(&m);
            return (m, bad);
        }

        let bvh_b = TriBvh::build(&tris_b);
        let tris_a = &self.tris_a;
        let bvh_a = &self.bvh_a;

        // Both sides at once when there is enough to do.
        let (mut out_tris, out_b) = crate::par::both(
            tris_a.len() + tris_b.len() >= 2_000,
            || process_csg_side(tris_a, &tris_b, &bvh_b, op, true),
            || process_csg_side(&tris_b, tris_a, bvh_a, op, false),
        );
        out_tris.extend(out_b);

        let _timed = timing::stage("boolean: stitch");
        let (mut m, bad) = assemble_clean_mesh(out_tris, &self.tag_table, op_id, &SrcPlanes::new(&self.tris_a, &tris_b));
        m.materials = self.merged_mats.clone();
        m.smooth_angle_deg = self.a.smooth_angle_deg;
        m.weighted_normals = self.a.weighted_normals;
        (m, bad)
    }
}

/// Farthest the kernel's own clean-up moves a point (in normalized coordinates): the weld and the
/// seam repair merge points up to the last step of `repair_seam_micro_edges`, plus margin.
const SNAP_MAX_MOVE: f64 = 2.5e-4;

/// Points of the result that lie on two or more source planes (a crossing of a face of A with a
/// face of B) but were moved off them by the kernel: a crossing computed next to a rim corner and
/// welded off the tool's wall, or a rim corner the seam repair merged into a crossing beside it.
/// Each goes back to the planes' common line or point, so every face stays on its source plane.
/// Returns how many points moved, the largest move and how many moves were refused.
fn snap_to_source_planes(m: &mut PolyMesh, src: &SrcPlanes) -> (usize, f64, usize) {
    let keep: Vec<bool> = KEEP_VERTS.with(|k| {
        let k = k.borrow();
        m.verts.iter().map(|p| !k.is_empty() && k.contains(&vert_bits(*p))).collect()
    });
    // A flat source face gives its plane. A warped face (a lofted or subdivided quad) gives the
    // plane of the kernel triangle the result face lies in (the one nearest its centroid), and only
    // to points that also lie on a face of the other operand: a crossing of a tool edge with the
    // warped surface. The kernel splits by each triangle's whole plane, so such a crossing can come
    // out on the plane of the neighbouring triangle of the same quad (1e-4 rad apart on a fine
    // loft), whichever came first in the cut order, which follows the last bits of the input.
    let mut lineages: Vec<LineageId> = m.faces.iter().map(|f| f.lineage).collect();
    lineages.sort_unstable();
    lineages.dedup();
    let planes: Vec<Option<Plane>> = lineages.iter().map(|&l| src.flat_plane(l, 1e-10)).collect();
    let sides: Vec<Option<usize>> = lineages.iter().map(|&l| src.side_of(l)).collect();
    let mut vpl: Vec<SmallVec<[Plane; 4]>> = vec![SmallVec::new(); m.verts.len()];
    let mut warped: Vec<SmallVec<[Plane; 2]>> = vec![SmallVec::new(); m.verts.len()];
    let mut on_side = vec![[false; 2]; m.verts.len()];
    let push = |list: &mut SmallVec<[Plane; 4]>, (n, d): Plane| {
        if !list.iter().any(|&(n2, d2)| n2.dot(n) > 1.0 - 1e-12 && (d2 - d).abs() <= 1e-12) {
            list.push((n, d));
        }
    };
    let face_li: Vec<Option<usize>> = m
        .faces
        .iter()
        .map(|f| if f.verts.len() == 3 { lineages.binary_search(&f.lineage).ok() } else { None })
        .collect();
    for (f, li) in m.faces.iter().zip(&face_li) {
        let Some(side) = li.and_then(|li| sides[li]) else { continue };
        for &v in &f.verts {
            on_side[v][side] = true;
        }
    }
    for (f, li) in m.faces.iter().zip(&face_li) {
        let Some(li) = *li else { continue };
        if sides[li].is_none() {
            continue;
        }
        if let Some(pl) = planes[li] {
            for &v in &f.verts {
                push(&mut vpl[v], pl);
            }
        } else if f.verts.iter().any(|&v| on_side[v][0] && on_side[v][1]) {
            let c = (m.verts[f.verts[0]] + m.verts[f.verts[1]] + m.verts[f.verts[2]]) * (1.0 / 3.0);
            let Some((n, d)) = src.containing_plane(f.lineage, c) else { continue };
            for &v in &f.verts {
                if !warped[v].iter().any(|&(n2, d2)| n2.dot(n) > 1.0 - 1e-12 && (d2 - d).abs() <= 1e-12) {
                    warped[v].push((n, d));
                }
            }
        }
    }
    for (v, w) in warped.into_iter().enumerate() {
        if on_side[v][0] && on_side[v][1] {
            for pl in w {
                push(&mut vpl[v], pl);
            }
        }
    }
    snap_points_to_planes(m, &vpl, &keep, SNAP_MAX_MOVE)
}

/// Moves each point not in `keep` that has two or more planes in `vpl` to the nearest point on all
/// of them, when that is at most `max_d` away. All moves are made together; then a triangle turned
/// over by them is put back (its moved points return), unless it ends flat (a sliver whose points
/// all lie on one line in the true geometry: a crossing beside a rim corner and the corner may
/// come out with either sign before the move and flat after it) or is a sliver no higher than the
/// moves (a rim that bends by 0.006 degrees at a warped quad's diagonal, put back on its true
/// side). Flat and turned-over slivers are then flipped away ([`flip_flat_slivers`]); one that
/// cannot be puts its points back. Returns how many points moved, the largest move and how many
/// moves were put back.
fn snap_points_to_planes(m: &mut PolyMesh, vpl: &[SmallVec<[Plane; 4]>], keep: &[bool], max_d: f64) -> (usize, f64, usize) {
    let old = m.verts.clone();
    let mut moved_v = vec![false; m.verts.len()];
    let mut any = false;
    for (v, pl) in vpl.iter().enumerate() {
        if keep.get(v).copied().unwrap_or(false) || pl.len() < 2 {
            continue;
        }
        let p = m.verts[v];
        let Some(x) = project_onto_planes(p, pl, 1e-9) else { continue };
        let d = (x - p).len();
        if d <= 1e-13 || d > max_d {
            continue;
        }
        m.verts[v] = x;
        moved_v[v] = true;
        any = true;
    }
    if !any {
        return (0, 0.0, 0);
    }
    let mut refused = 0usize;
    let mut flipped = 0usize;
    // A turned-over triangle puts its moved points back, which can turn a neighbour over: repeat.
    // A first round lets turned-over slivers stand for the flip; when one cannot be flipped away,
    // a second round starts again from the moves, with none allowed to stand. The faces are kept
    // for it only once a sliver is let stand (they change only in the flip).
    let start = (m.verts.clone(), moved_v.clone());
    let mut start_faces: Option<Vec<Face>> = None;
    for round in 0..2 {
        let sliver_ok = round == 0;
        if round == 1 {
            let Some(faces) = start_faces.take() else { break };
            m.faces = faces;
            (m.verts, moved_v) = start.clone();
            (refused, flipped) = (0, 0);
        }
        for _ in 0..8 {
            let mut back = false;
            for f in &m.faces {
                if f.verts.len() != 3 || !f.verts.iter().any(|&v| moved_v[v]) {
                    continue;
                }
                let [a, b, c] = [f.verts[0], f.verts[1], f.verts[2]];
                let n0 = (old[b] - old[a]).cross(old[c] - old[a]);
                let (pa, pb, pc) = (m.verts[a], m.verts[b], m.verts[c]);
                let n1 = (pb - pa).cross(pc - pa);
                let longest = (pb - pa).len_sq().fmax((pc - pb).len_sq()).fmax((pa - pc).len_sq()).sqrt();
                let flat = n1.len() <= 1e-12 * longest;
                // A sliver no higher than the moves that turned it over (a crossing put back across
                // the chord of two rim points beside it) is flipped away below instead.
                let shift = f.verts.iter().filter(|&&v| moved_v[v]).map(|&v| (m.verts[v] - old[v]).len()).fold(0.0, f64::fmax);
                let sliver = sliver_ok && longest > 0.0 && n1.len() / longest <= 2.0 * shift;
                if n1.dot(n0) < 0.0 && !flat && sliver && start_faces.is_none() {
                    start_faces = Some(m.faces.clone());
                }
                if n1.dot(n0) < 0.0 && !flat && !sliver {
                    for &v in &f.verts {
                        if moved_v[v] {
                            moved_v[v] = false;
                            refused += 1;
                            back = true;
                        }
                    }
                }
            }
            if !back {
                break;
            }
            for (v, &mv) in moved_v.iter().enumerate() {
                if !mv {
                    m.verts[v] = old[v];
                }
            }
        }
        flipped += flip_flat_slivers(m, &moved_v, &old);
        let turned = m.faces.iter().any(|f| {
            f.verts.len() == 3 && f.verts.iter().any(|&v| moved_v[v]) && {
                let [a, b, c] = [f.verts[0], f.verts[1], f.verts[2]];
                let n0 = (old[b] - old[a]).cross(old[c] - old[a]);
                let (pa, pb, pc) = (m.verts[a], m.verts[b], m.verts[c]);
                let n1 = (pb - pa).cross(pc - pa);
                let longest = (pb - pa).len_sq().fmax((pc - pb).len_sq()).fmax((pa - pc).len_sq()).sqrt();
                n1.dot(n0) < 0.0 && n1.len() > 1e-12 * longest
            }
        });
        if !turned {
            break;
        }
        if round == 0 && std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
            eprintln!("boolean: a turned-over sliver could not be flipped away, its moves put back");
        }
    }
    if flipped > 0 && std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
        eprintln!("boolean: {flipped} flat or turned-over slivers flipped away");
    }
    let (mut moved, mut largest) = (0usize, 0.0f64);
    for (v, &mv) in moved_v.iter().enumerate() {
        if mv {
            moved += 1;
            largest = largest.fmax((m.verts[v] - old[v]).len());
        }
    }
    (moved, largest, refused)
}

/// Removes the triangles the snap left flat (a point put on the line between two others) or
/// turned over (a point put just past that line, against its corners before the snap, `old`):
/// each is flipped with its neighbour across its long edge `a-c`, `(a, b, c) + (a, c, d)` becoming
/// `(a, b, d) + (b, c, d)`. With `b` on `a-c` (or just inside the neighbour) the two new triangles
/// cover the neighbour, so both take its source, tags and material. Returns how many it flipped.
fn flip_flat_slivers(m: &mut PolyMesh, moved: &[bool], old: &[Vec3]) -> usize {
    let is_flat = |m: &PolyMesh, f: &[usize]| {
        let (pa, pb, pc) = (m.verts[f[0]], m.verts[f[1]], m.verts[f[2]]);
        let longest = (pb - pa).len_sq().fmax((pc - pb).len_sq()).fmax((pa - pc).len_sq()).sqrt();
        let n1 = (pb - pa).cross(pc - pa);
        let n0 = (old[f[1]] - old[f[0]]).cross(old[f[2]] - old[f[0]]);
        longest > 0.0 && (n1.len() <= 1e-12 * longest || n1.dot(n0) < 0.0)
    };
    let flats: Vec<usize> = (0..m.faces.len())
        .filter(|&fi| {
            let f = &m.faces[fi].verts;
            f.len() == 3 && f.iter().any(|&v| moved.get(v).copied().unwrap_or(false)) && is_flat(m, f)
        })
        .collect();
    if flats.is_empty() {
        return 0;
    }
    let mut flipped = 0usize;
    // Directed edge -> face, for the faces' neighbours.
    let mut half: crate::hash::HashMap<(usize, usize), usize> = crate::hash::map_for(m.faces.len() * 3);
    for (fi, f) in m.faces.iter().enumerate() {
        if f.verts.len() == 3 {
            for k in 0..3 {
                half.insert((f.verts[k], f.verts[(k + 1) % 3]), fi);
            }
        }
    }
    for fi in flats {
        let f = m.faces[fi].verts.clone();
        if f.len() != 3 || !is_flat(m, &f) {
            continue;
        }
        // The corner between the other two: a -> b -> c with b inside a-c.
        let Some(k) = (0..3).find(|&k| {
            let (a, b, c) = (m.verts[f[(k + 2) % 3]], m.verts[f[k]], m.verts[f[(k + 1) % 3]]);
            let t = (b - a).dot(c - a) / (c - a).len_sq().fmax(1e-300);
            t > 0.0 && t < 1.0
        }) else {
            continue;
        };
        let (a, b, c) = (f[(k + 2) % 3], f[k], f[(k + 1) % 3]);
        let Some(&ni) = half.get(&(a, c)) else { continue };
        if ni == fi || m.faces[ni].verts.len() != 3 {
            continue;
        }
        let nf = &m.faces[ni].verts;
        let Some(j) = (0..3).find(|&j| nf[j] == a && nf[(j + 1) % 3] == c) else { continue };
        let d = nf[(j + 2) % 3];
        if d == b || half.contains_key(&(b, d)) || half.contains_key(&(d, b)) {
            continue;
        }
        let (pa, pb, pc, pd) = (m.verts[a], m.verts[b], m.verts[c], m.verts[d]);
        let n0 = (pc - pa).cross(pd - pa);
        if (pb - pa).cross(pd - pa).dot(n0) <= 0.0 || (pc - pb).cross(pd - pb).dot(n0) <= 0.0 {
            continue;
        }
        let neighbour = m.faces[ni].clone();
        for (x, y) in [(a, b), (b, c), (c, a)] {
            half.remove(&(x, y));
        }
        for (x, y) in [(a, c), (c, d), (d, a)] {
            half.remove(&(x, y));
        }
        let mut f1 = neighbour.clone();
        f1.verts = SmallVec::from_slice(&[a, b, d]);
        let mut f2 = neighbour;
        f2.verts = SmallVec::from_slice(&[b, c, d]);
        for (x, y) in [(a, b), (b, d), (d, a)] {
            half.insert((x, y), fi);
        }
        for (x, y) in [(b, c), (c, d), (d, b)] {
            half.insert((x, y), ni);
        }
        m.faces[fi] = f1;
        m.faces[ni] = f2;
        flipped += 1;
    }
    flipped
}

fn assemble_clean_mesh(
    out_tris: Vec<OutTri>,
    tag_table: &[SmallVec<[String; 2]>],
    op_id: u32,
    src: &SrcPlanes,
) -> (PolyMesh, usize) {
    let mut m = PolyMesh::new();
    m.verts.reserve(out_tris.len() * 3);
    m.faces.reserve(out_tris.len());
    // Stash `ot.tag_idx` in `f.op_id` while running weld/cancel/T-junction/simplify so zero heap
    // `String` tag clones occur for intermediate or collapsed faces; materialize tags once at end.
    for ot in out_tris {
        let base = m.verts.len();
        m.verts.push(ot.v[0]);
        m.verts.push(ot.v[1]);
        m.verts.push(ot.v[2]);
        let mut f = Face::new(SmallVec::from_slice(&[base, base + 1, base + 2]), ot.lineage, ot.tag_idx);
        f.mat_id = ot.mat_id;
        m.faces.push(f);
    }

    m.weld_and_clean(1e-6);
    cancel_opposing_and_dup_tris(&mut m);
    let mut bad = count_bad_or_unoriented_edges(&m);
    if bad > 0 {
        eliminate_t_junctions(&mut m, 1e-5);
        cancel_opposing_and_dup_tris(&mut m);
        bad = count_bad_or_unoriented_edges(&m);
        if bad > 0 {
            repair_seam_micro_edges(&mut m);
            prune_folded_flaps(&mut m);
            m.compact_unused_verts();
            bad = count_bad_or_unoriented_edges(&m);
            if bad > 0 && bad <= 24 && seal_micro_tri_holes(&mut m) {
                bad = count_bad_or_unoriented_edges(&m);
            }
            if bad > 0 && count_bad_edges(&m) == 0 {
                fix_isolated_flipped_faces(&mut m);
                bad = count_bad_or_unoriented_edges(&m);
            }
        }
    }
    if bad == 0 {
        let (moved, largest, refused) = snap_to_source_planes(&mut m, src);
        if moved + refused > 0 && std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
            eprintln!("boolean: {moved} points put back on their source planes (largest move {largest:.1e}, normalized), {refused} moves put back (a triangle would turn over)");
        }
    }
    if bad == 0 && m.faces.len() > 12 {
        unfold_coplanar_slivers(&mut m);
    }
    if bad == 0 && m.faces.len() > 24 {
        simplify_coplanar_mesh(&mut m, Some(src));
        unfold_coplanar_slivers(&mut m);
    }
    for f in &mut m.faces {
        let tid = f.op_id as usize;
        f.op_id = op_id;
        if let Some(tags) = tag_table.get(tid) {
            f.tags = tags.clone();
        }
    }
    (m, bad)
}

/// Seal isolated 3-edge micro-sliver boundary holes `(a -> b -> c -> a)` left when `emit_poly_tris`
/// drops a near-collinear seam triangle (height < 1e-4). Adds the matching closing triangle `[a, c, b]`
/// (inheriting material/tag from the longest adjacent edge), which `unfold_coplanar_slivers` then
/// immediately edge-flips into two healthy triangles.
fn seal_micro_tri_holes(mesh: &mut PolyMesh) -> bool {
    let nf = mesh.faces.len();
    if nf < 4 {
        return false;
    }
    let mut half_edges: Vec<(u64, usize, usize, u32)> = Vec::with_capacity(nf * 3);
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.verts.len() != 3 {
            continue;
        }
        for ei in 0..3 {
            let u = f.verts[ei];
            let v = f.verts[(ei + 1) % 3];
            if u == v {
                continue;
            }
            let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
            half_edges.push(((lo << 32) | hi, u, v, fi as u32));
        }
    }
    half_edges.sort_unstable_by_key(|&(ek, _, _, fi)| (ek, fi));

    // Collect strictly naked boundary half-edges `(u -> v)` (undirected count == 1)
    let mut b_edges: Vec<(usize, usize, u32)> = Vec::new();
    let mut i = 0;
    while i < half_edges.len() {
        let ek = half_edges[i].0;
        let mut j = i + 1;
        while j < half_edges.len() && half_edges[j].0 == ek {
            j += 1;
        }
        if j - i == 1 {
            b_edges.push((half_edges[i].1, half_edges[i].2, half_edges[i].3));
        }
        i = j;
    }
    if b_edges.len() < 3 || b_edges.len() > 48 {
        return false;
    }

    // Match 3-cycles `(a -> b), (b -> c), (c -> a)` where each vertex has unique outgoing edge
    let mut used = vec![false; b_edges.len()];
    let mut added = false;
    for i0 in 0..b_edges.len() {
        if used[i0] {
            continue;
        }
        let (a, b, f0) = b_edges[i0];
        let Some(i1) = (0..b_edges.len()).find(|&k| !used[k] && b_edges[k].0 == b) else {
            continue;
        };
        let (_, c, f1) = b_edges[i1];
        if c == a || c == b {
            continue;
        }
        let Some(i2) = (0..b_edges.len()).find(|&k| !used[k] && b_edges[k].0 == c && b_edges[k].1 == a) else {
            continue;
        };
        let f2 = b_edges[i2].2;
        let pa = mesh.verts[a];
        let pb = mesh.verts[b];
        let pc = mesh.verts[c];
        let e0 = (pb - pa).len();
        let e1 = (pc - pb).len();
        let e2 = (pa - pc).len();
        let max_e = e0.fmax(e1).fmax(e2).fmax(1e-12);
        let h = (pb - pa).cross(pc - pa).len() / max_e;
        // Only seal genuine micro-sliver seam holes (height < 1e-4)
        if h < 1e-4 {
            let src_fi = if e0 >= e1 && e0 >= e2 {
                f0 as usize
            } else if e1 >= e2 {
                f1 as usize
            } else {
                f2 as usize
            };
            let src = &mesh.faces[src_fi];
            let mut nf_face = Face::new(SmallVec::from_slice(&[a, c, b]), src.lineage, src.op_id);
            nf_face.mat_id = src.mat_id;
            mesh.faces.push(nf_face);
            used[i0] = true;
            used[i1] = true;
            used[i2] = true;
            added = true;
        }
    }
    added
}

/// On a closed undirected 2-manifold (`NM == 0 && B == 0`), flip any isolated triangle whose 3
/// edges ALL share the same half-edge direction as their manifold neighbors (e.g., a micro-sliver
/// whose vertices were snapped past collinearity). Subsequent `unfold_coplanar_slivers` then
/// replaces any resulting 180°-folded coplanar pair with two properly oriented triangles.
fn fix_isolated_flipped_faces(mesh: &mut PolyMesh) {
    let nf = mesh.faces.len();
    if nf < 4 {
        return;
    }
    let mut half_edges: Vec<(u64, u32, u8)> = Vec::with_capacity(nf * 3);
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.verts.len() != 3 {
            continue;
        }
        for ei in 0..3 {
            let u = f.verts[ei];
            let v = f.verts[(ei + 1) % 3];
            if u == v {
                continue;
            }
            if u < v {
                half_edges.push((((u as u64) << 32) | (v as u64), fi as u32, 0));
            } else {
                half_edges.push((((v as u64) << 32) | (u as u64), fi as u32, 1));
            }
        }
    }
    half_edges.sort_unstable_by_key(|&(ek, fi, _)| (ek, fi));
    let mut bad_edge_cnt = vec![0u8; nf];
    let mut i = 0;
    while i < half_edges.len() {
        let ek = half_edges[i].0;
        let mut j = i + 1;
        while j < half_edges.len() && half_edges[j].0 == ek {
            j += 1;
        }
        if j - i == 2 && half_edges[i].2 == half_edges[i + 1].2 {
            bad_edge_cnt[half_edges[i].1 as usize] += 1;
            bad_edge_cnt[half_edges[i + 1].1 as usize] += 1;
        }
        i = j;
    }
    for (fi, &cnt) in bad_edge_cnt.iter().enumerate() {
        if cnt == 3 && mesh.faces[fi].verts.len() == 3 {
            mesh.faces[fi].verts.swap(1, 2);
        }
    }
}

/// Unfold 180°-folded coplanar sliver triangles across shared interior manifold edges via exact
/// zero-geometry-change edge flips `(a, b) -> (c, d)`. Preserves manifoldness, winding, and volume
/// while eliminating self-intersections caused by seam snapping across ultra-thin coplanar wedges.
fn unfold_coplanar_slivers(mesh: &mut PolyMesh) {
    let nf = mesh.faces.len();
    if nf < 4 {
        return;
    }
    for _pass in 0..4 {
        // Build sorted undirected edge -> incident face list (zero HashMap)
        let mut edge_inc: Vec<(u64, u32, u8)> = Vec::with_capacity(nf * 3);
        for (fi, f) in mesh.faces.iter().enumerate() {
            if f.verts.len() != 3 {
                continue;
            }
            for ei in 0..3 {
                let u = f.verts[ei];
                let v = f.verts[(ei + 1) % 3];
                if u == v {
                    continue;
                }
                let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
                edge_inc.push(((lo << 32) | hi, fi as u32, ei as u8));
            }
        }
        edge_inc.sort_unstable();
        let has_edge = |u: usize, v: usize| -> bool {
            let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
            let ek = (lo << 32) | hi;
            edge_inc.binary_search_by_key(&ek, |&(k, _, _)| k).is_ok()
        };

        let mut flipped_face = vec![false; nf];
        let mut added_edges: Vec<u64> = Vec::new();
        let mut flipped_any = false;

        let mut i = 0;
        while i < edge_inc.len() {
            let ek = edge_inc[i].0;
            let mut j = i + 1;
            while j < edge_inc.len() && edge_inc[j].0 == ek {
                j += 1;
            }
            if j - i == 2 {
                let f1 = edge_inc[i].1 as usize;
                let e1 = edge_inc[i].2 as usize;
                let f2 = edge_inc[i + 1].1 as usize;
                let e2 = edge_inc[i + 1].2 as usize;
                if !flipped_face[f1]
                    && !flipped_face[f2]
                    && mesh.faces[f1].mat_id == mesh.faces[f2].mat_id
                    && mesh.faces[f1].op_id == mesh.faces[f2].op_id
                {
                    let a = mesh.faces[f1].verts[e1];
                    let b = mesh.faces[f1].verts[(e1 + 1) % 3];
                    let c = mesh.faces[f1].verts[(e1 + 2) % 3];
                    let a2 = mesh.faces[f2].verts[e2];
                    let b2 = mesh.faces[f2].verts[(e2 + 1) % 3];
                    let d = mesh.faces[f2].verts[(e2 + 2) % 3];
                    // Must be consistently opposed half-edges: f1 has (a -> b), f2 has (b -> a)
                    if a2 == b && b2 == a && c != d {
                        let pa = mesh.verts[a];
                        let pb = mesh.verts[b];
                        let pc = mesh.verts[c];
                        let pd = mesh.verts[d];
                        let n1 = (pb - pa).cross(pc - pa);
                        let n2 = (pa - pb).cross(pd - pb);
                        let l1 = n1.len();
                        let l2 = n2.len();
                        // Detect either:
                        // (1) 180°-folded coplanar pair (opposite normals on the same plane), OR
                        // (2) Zero-area / collinear bridge sliver lying on the shared edge of a larger
                        //     coplanar triangle (which blocks direct vertex sharing across a rim!).
                        let is_folded = l1 > 1e-18 && l2 > 1e-18 && n1.dot(n2) < -(1.0 - 1e-4) * l1 * l2;
                        let is_collinear_cap =
                            (l1 > 1e-14 && l2 <= 1e-10 * l1) || (l2 > 1e-14 && l1 <= 1e-10 * l2);
                        if is_folded || is_collinear_cap {
                            let n_true = if l2 >= l1 { n2 / l2 } else { n1 / l1 };
                            let plane_ok = (pc - pa).dot(n_true).abs() < 1e-6
                                && (pd - pa).dot(n_true).abs() < 1e-6;
                            if plane_ok {
                                let nt1 = (pd - pa).cross(pc - pa);
                                let nt2 = (pb - pd).cross(pc - pd);
                                let lt1 = nt1.len();
                                let lt2 = nt2.len();
                                let min_a = if is_folded {
                                    1e-12 * l1.fmax(l2)
                                } else {
                                    (1e-10 * l1.fmax(l2)).fmax(l1.fmin(l2) * 10.0)
                                };
                                if lt1 > min_a
                                    && lt2 > min_a
                                    && nt1.dot(n_true) > lt1 * (1.0 - 1e-4)
                                    && nt2.dot(n_true) > lt2 * (1.0 - 1e-4)
                                    && !has_edge(c, d)
                                {
                                    let (lo, hi) = if c < d { (c as u64, d as u64) } else { (d as u64, c as u64) };
                                    let new_ek = (lo << 32) | hi;
                                    if !added_edges.contains(&new_ek) {
                                        mesh.faces[f1].verts = SmallVec::from_slice(&[a, d, c]);
                                        mesh.faces[f2].verts = SmallVec::from_slice(&[d, b, c]);
                                        flipped_face[f1] = true;
                                        flipped_face[f2] = true;
                                        added_edges.push(new_ek);
                                        flipped_any = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            i = j;
        }
        if !flipped_any {
            break;
        }
    }
}

thread_local! {
    /// Vertices of the operands of the boolean running on this thread (exact bit patterns in the
    /// kernel's coordinates): the coplanar clean-up keeps them, so `boolean_op` can restore the
    /// operands' polygons afterwards.
    static KEEP_VERTS: std::cell::RefCell<crate::hash::HashSet<[u64; 3]>> = std::cell::RefCell::new(crate::hash::HashSet::default());
}

fn vert_bits(p: Vec3) -> [u64; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// Sets [`KEEP_VERTS`] for the life of the guard.
struct KeepVerts;

impl KeepVerts {
    fn set(meshes: &[&PolyMesh]) -> Self {
        KEEP_VERTS.with(|k| {
            let mut k = k.borrow_mut();
            k.clear();
            for m in meshes {
                k.extend(m.verts.iter().map(|&p| vert_bits(p)));
            }
        });
        KeepVerts
    }
}

impl Drop for KeepVerts {
    fn drop(&mut self) {
        KEEP_VERTS.with(|k| k.borrow_mut().clear());
    }
}

/// A plane as unit normal and offset (`n . p = d` on the plane).
type Plane = (Vec3, f64);

/// The operands' triangles as the kernel split them, each with its source face's stamp in the
/// lineage ([`crate::face_restore::stamp_sources`]) and its plane. Every face of the result is a
/// piece of one of them, so that plane is the surface the face must stay on, free of the rounding
/// and welding that moved the result's own points.
struct SrcPlanes<'a> {
    sides: [&'a [Tri]; 2],
}

impl<'a> SrcPlanes<'a> {
    fn new(a: &'a [Tri], b: &'a [Tri]) -> Self {
        // Looked up by binary search on the stamp, so each side must be in stamp order (it is:
        // the kernel splits the stamped faces in order); a side that is not gets no planes.
        let pick = |t: &'a [Tri]| if t.windows(2).all(|w| w[0].lineage <= w[1].lineage) { t } else { &t[..0] };
        Self { sides: [pick(a), pick(b)] }
    }

    /// The plane of the source triangle a result face with these corners was cut from: of its
    /// source face's triangles, the one the corners lie closest to (or the first one they lie on, to
    /// within rounding: a flat face cut by many tools has thousands of triangles in one plane).
    /// `None` for a face without a source stamp.
    fn plane(&self, lineage: LineageId, corners: [Vec3; 3]) -> Option<Plane> {
        if !crate::face_restore::is_source_stamp(lineage) {
            return None;
        }
        /// A hundredth of the deviation the callers let pass, in the kernel's unit-sized frame.
        const ON_PLANE: f64 = 1e-14;
        let dev = |t: &Tri| corners.iter().map(|p| (t.normal.dot(*p) - t.w).abs()).fold(0.0, f64::fmax);
        let mut best: Option<(&Tri, f64)> = None;
        for side in self.sides {
            let lo = side.partition_point(|t| t.lineage < lineage);
            for t in side[lo..].iter().take_while(|t| t.lineage == lineage) {
                let d = dev(t);
                if d <= ON_PLANE {
                    return Some((t.normal, t.w));
                }
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((t, d));
                }
            }
        }
        best.map(|(t, _)| (t.normal, t.w))
    }

    /// Which operand (0: A, 1: B) the source face with this stamp belongs to.
    fn side_of(&self, lineage: LineageId) -> Option<usize> {
        if !crate::face_restore::is_source_stamp(lineage) {
            return None;
        }
        (0..2).find(|&s| {
            let side = self.sides[s];
            let lo = side.partition_point(|t| t.lineage < lineage);
            side.get(lo).is_some_and(|t| t.lineage == lineage)
        })
    }

    /// The plane of the triangle of this source face nearest `p` (a result face's centroid, which
    /// lies inside the triangle it was cut from). Nearer than the face's other triangles by at
    /// least its distance from their common edge; where that is too small to tell, both planes
    /// give the same point to within the snap's tolerance. Equal distances keep the first.
    fn containing_plane(&self, lineage: LineageId, p: Vec3) -> Option<Plane> {
        if !crate::face_restore::is_source_stamp(lineage) {
            return None;
        }
        let mut best: Option<(&Tri, f64)> = None;
        for side in self.sides {
            let lo = side.partition_point(|t| t.lineage < lineage);
            for t in side[lo..].iter().take_while(|t| t.lineage == lineage) {
                let d = (crate::spatial::closest_pt_on_tri(p, t.v[0], t.v[1], t.v[2]) - p).len_sq();
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((t, d));
                }
            }
        }
        best.map(|(t, _)| (t.normal, t.w))
    }

    /// The plane of a source face that is flat: every corner of its triangles within `tol` of the
    /// plane of its largest triangle. `None` for a warped face (a lofted or subdivided quad), whose
    /// triangles are on different planes, and for a face without a source stamp.
    fn flat_plane(&self, lineage: LineageId, tol: f64) -> Option<Plane> {
        if !crate::face_restore::is_source_stamp(lineage) {
            return None;
        }
        let tris = || {
            self.sides.into_iter().flat_map(move |side| {
                let lo = side.partition_point(|t| t.lineage < lineage);
                side[lo..].iter().take_while(move |t| t.lineage == lineage)
            })
        };
        let area = |t: &Tri| (t.v[1] - t.v[0]).cross(t.v[2] - t.v[0]).len_sq();
        let big = tris().max_by(|a, b| area(a).total_cmp(&area(b)))?;
        let flat = tris().all(|t| t.v.iter().all(|p| (big.normal.dot(*p) - big.w).abs() <= tol));
        flat.then_some((big.normal, big.w))
    }
}

fn simplify_coplanar_mesh(mesh: &mut PolyMesh, src: Option<&SrcPlanes>) {
    let nv = mesh.verts.len();
    let nf = mesh.faces.len();
    if nf < 12 || nv < 8 {
        return;
    }
    let mut alive = vec![true; nf];
    let mut f_norm: Vec<Vec3> = Vec::with_capacity(nf);
    // Each face's own plane offset and its source plane, so a collapse can check that the point
    // it moves stays on the surface of every face that keeps it (see below).
    let mut f_off: Vec<f64> = Vec::with_capacity(nf);
    let mut f_src: Vec<Option<Plane>> = Vec::with_capacity(nf);
    let size = mesh.aabb().size().len();
    // A face with a source plane may not end further from it than the point already was, plus
    // rounding. A face without one (a mesh simplified outside a boolean) keeps the point on its
    // own plane, which carries the rounding of the face's corners, within a tight bound.
    let round_tol = 1e-12 * size;
    let own_plane_tol = 1e-9 * size;
    let mut v_faces: Vec<SmallVec<[u32; 8]>> = vec![SmallVec::new(); nv];
    let keep: Vec<bool> = KEEP_VERTS.with(|k| {
        let k = k.borrow();
        mesh.verts.iter().map(|p| !k.is_empty() && k.contains(&vert_bits(*p))).collect()
    });

    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.verts.len() != 3 {
            alive[fi] = false;
            f_norm.push(Vec3::ZERO);
            f_off.push(0.0);
            f_src.push(None);
            continue;
        }
        let a = mesh.verts[f.verts[0]];
        let b = mesh.verts[f.verts[1]];
        let c = mesh.verts[f.verts[2]];
        let n = (b - a).cross(c - a).normalized();
        f_norm.push(n);
        f_off.push(n.dot(a));
        f_src.push(src.and_then(|s| s.plane(f.lineage, [a, b, c])));
        for &vi in &f.verts {
            v_faces[vi].push(fi as u32);
        }
    }

    let mut total_collapsed = 0usize;
    let mut nbrs_u: SmallVec<[usize; 16]> = SmallVec::new();
    let mut nbrs_v: SmallVec<[usize; 16]> = SmallVec::new();
    // Track which vertices are dirty (need re-checking) and which have dead faces to prune.
    let mut dirty_v = vec![true; nv];
    let mut needs_prune = vec![false; nv];

    for _pass in 0..3 {
        let mut pass_collapsed = 0usize;
        for u in 0..nv {
            if !dirty_v[u] {
                continue;
            }
            dirty_v[u] = false;
            if needs_prune[u] {
                v_faces[u].retain(|fi| alive[*fi as usize]);
                needs_prune[u] = false;
            }
            if v_faces[u].len() < 3 {
                continue;
            }
            // Check distinct plane normals & consistent material across incident faces of `u`
            let mut planes: SmallVec<[Vec3; 3]> = SmallVec::new();
            // The operands' own vertices stay, so their polygons can be restored afterwards.
            if keep[u] {
                continue;
            }
            let mat0 = mesh.faces[v_faces[u][0] as usize].mat_id;
            let mut skip = false;
            for &fi32 in &v_faces[u] {
                let fi = fi32 as usize;
                if mesh.faces[fi].mat_id != mat0 {
                    skip = true;
                    break;
                }
                let n = f_norm[fi];
                if n.len_sq() < 0.5 {
                    skip = true;
                    break;
                }
                if !planes.iter().any(|p| p.dot(n) > 1.0 - 1e-6) {
                    if planes.len() >= 2 {
                        // Corner with >=3 distinct planes: preserve exact geometry!
                        skip = true;
                        break;
                    }
                    planes.push(n);
                }
            }
            if skip || planes.is_empty() {
                continue;
            }

            // Collect deterministic sorted neighbor vertices of `u`
            nbrs_u.clear();
            for &fi32 in &v_faces[u] {
                for &vi in &mesh.faces[fi32 as usize].verts {
                    if vi != u && !nbrs_u.contains(&vi) {
                        nbrs_u.push(vi);
                    }
                }
            }
            nbrs_u.sort_unstable();

            let pu = mesh.verts[u];
            let mut target_v = None;
            let mut shared_pair = [0usize; 2];

            'try_nbr: for &v in &nbrs_u {
                let dir = mesh.verts[v] - pu;
                let dlen = dir.len();
                if dlen < 1e-10 {
                    continue;
                }
                let udir = dir / dlen;
                // Exact zero-error plane/ridge constraint
                if planes.iter().any(|p| p.dot(udir).abs() > 1e-5) {
                    continue;
                }
                // Count shared alive faces between u and v (must be exactly 2)
                let mut scnt = 0usize;
                for &fi32 in &v_faces[u] {
                    let fv = &mesh.faces[fi32 as usize].verts;
                    if fv[0] == v || fv[1] == v || fv[2] == v {
                        if scnt < 2 {
                            shared_pair[scnt] = fi32 as usize;
                        }
                        scnt += 1;
                    }
                }
                if scnt != 2 {
                    continue;
                }

                // Only prune `v_faces[v]` when one of `v`'s faces was actually killed
                if needs_prune[v] {
                    v_faces[v].retain(|fi| alive[*fi as usize]);
                    needs_prune[v] = false;
                }
                nbrs_v.clear();
                for &fi32 in &v_faces[v] {
                    for &vi in &mesh.faces[fi32 as usize].verts {
                        if vi != v && !nbrs_v.contains(&vi) {
                            nbrs_v.push(vi);
                        }
                    }
                }
                let common = nbrs_u.iter().filter(|x| nbrs_v.contains(x)).count();
                if common != 2 {
                    continue;
                }

                // Ensure every remaining triangle incident to `u` stays valid & unflipped after `u -> v`
                let pv = mesh.verts[v];
                for &fi32 in &v_faces[u] {
                    let fi = fi32 as usize;
                    if fi == shared_pair[0] || fi == shared_pair[1] {
                        continue;
                    }
                    let fv = &mesh.faces[fi].verts;
                    let a = if fv[0] == u { pv } else { mesh.verts[fv[0]] };
                    let b = if fv[1] == u { pv } else { mesh.verts[fv[1]] };
                    let c = if fv[2] == u { pv } else { mesh.verts[fv[2]] };
                    let cross = (b - a).cross(c - a);
                    let cl = cross.len();
                    if cl < 1e-10 || cross.dot(f_norm[fi]) < cl * (1.0 - 1e-4) {
                        continue 'try_nbr;
                    }
                    // The moved point must stay on the surface this face was cut from. The plane
                    // test above takes faces within about 0.08 degrees for one plane, and
                    // neighbouring faces of a fine loft or sweep, or of a subdivided surface, meet
                    // at less than that: moving a point across such a crease bends the faces
                    // around it off their source surface, so two parts cut from one surface no
                    // longer share it. The source plane is exact, so the kernel's own rounding and
                    // welding (already in `pu`) is allowed but no new deviation.
                    let off_surface = match f_src[fi] {
                        Some((n, d)) => (n.dot(pv) - d).abs() > (n.dot(pu) - d).abs() + round_tol,
                        None => (f_norm[fi].dot(pv) - f_off[fi]).abs() > own_plane_tol,
                    };
                    if off_surface {
                        continue 'try_nbr;
                    }
                }

                target_v = Some(v);
                break;
            }

            if let Some(v) = target_v {
                alive[shared_pair[0]] = false;
                alive[shared_pair[1]] = false;
                for &dead_fi in &shared_pair {
                    for &vi in &mesh.faces[dead_fi].verts {
                        needs_prune[vi] = true;
                        dirty_v[vi] = true;
                    }
                }
                let moved: SmallVec<[u32; 8]> = std::mem::take(&mut v_faces[u]);
                for fi32 in moved {
                    let fi = fi32 as usize;
                    if !alive[fi] {
                        continue;
                    }
                    for vi in &mut mesh.faces[fi].verts {
                        if *vi == u {
                            *vi = v;
                        } else {
                            dirty_v[*vi] = true;
                        }
                    }
                    v_faces[v].push(fi32);
                }
                dirty_v[v] = true;
                pass_collapsed += 1;
                total_collapsed += 1;
            }
        }
        if pass_collapsed == 0 {
            break;
        }
    }

    if total_collapsed > 0 {
        let mut idx = 0usize;
        mesh.faces.retain(|_| {
            let keep = alive[idx];
            idx += 1;
            keep
        });
        mesh.compact_unused_verts();
    }
}

/// Fast sort-based count of boundary + non-manifold edges (zero HashMaps).
fn count_bad_edges(mesh: &PolyMesh) -> usize {
    if mesh.faces.is_empty() {
        return 1;
    }
    let mut edges: Vec<u64> = Vec::with_capacity(mesh.faces.len() * 3);
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let u = f.verts[i];
            let v = f.verts[(i + 1) % n];
            if u != v {
                let (a, b) = if u < v { (u, v) } else { (v, u) };
                edges.push(((a as u64) << 32) | (b as u64));
            }
        }
    }
    edges.sort_unstable();
    let mut bad = 0usize;
    let mut i = 0;
    let m = edges.len();
    while i < m {
        let e = edges[i];
        let mut j = i + 1;
        while j < m && edges[j] == e {
            j += 1;
        }
        if j - i != 2 {
            bad += 1;
        }
        i = j;
    }
    bad
}

/// Sort-based deterministic opposing/duplicate triangle cancellation (16B packed entries, zero String clones).
fn cancel_opposing_and_dup_tris(mesh: &mut PolyMesh) {
    let mut old_faces: Vec<Option<Face>> = mesh.faces.drain(..).map(Some).collect();
    // Pack ([a, b, c]: [u32; 3], idx_sign: u32) = 16 bytes (half the size of ([usize; 3], u32, i32))
    let mut entries: Vec<([u32; 3], u32)> = Vec::with_capacity(old_faces.len());
    for (idx, opt_f) in old_faces.iter().enumerate() {
        let Some(f) = opt_f.as_ref() else {
            continue;
        };
        if f.verts.len() != 3 {
            continue;
        }
        let [a, b, c] = [f.verts[0], f.verts[1], f.verts[2]];
        if a == b || b == c || c == a {
            continue;
        }
        let (key, sign) = canonical_tri(a, b, c);
        let idx_sign = ((idx as u32) << 1) | if sign > 0 { 1 } else { 0 };
        entries.push(([key[0] as u32, key[1] as u32, key[2] as u32], idx_sign));
    }
    entries.sort_unstable_by(|x, y| x.0.cmp(&y.0).then_with(|| (x.1 >> 1).cmp(&(y.1 >> 1))));

    mesh.faces.reserve(entries.len());
    let mut i = 0;
    while i < entries.len() {
        let key = entries[i].0;
        let rep_idx = (entries[i].1 >> 1) as usize;
        let mut cnt: i32 = if (entries[i].1 & 1) != 0 { 1 } else { -1 };
        let mut j = i + 1;
        while j < entries.len() && entries[j].0 == key {
            cnt += if (entries[j].1 & 1) != 0 { 1 } else { -1 };
            j += 1;
        }
        if cnt != 0 {
            if let Some(mut f) = old_faces[rep_idx].take() {
                let [a, b, c] = [key[0] as usize, key[1] as usize, key[2] as usize];
                f.verts = if cnt > 0 {
                    SmallVec::from_slice(&[a, b, c])
                } else {
                    SmallVec::from_slice(&[a, c, b])
                };
                mesh.faces.push(f);
            }
        }
        i = j;
    }
}

#[inline]
fn canonical_tri(a: usize, b: usize, c: usize) -> ([usize; 3], i32) {
    let rot = if a <= b && a <= c {
        [a, b, c]
    } else if b <= a && b <= c {
        [b, c, a]
    } else {
        [c, a, b]
    };
    if rot[1] < rot[2] {
        (rot, 1)
    } else {
        ([rot[0], rot[2], rot[1]], -1)
    }
}

/// Fast single-pass packed-u64 boundary edge & vertex extraction (zero HashMaps).
fn collect_bad_edges_and_verts(mesh: &PolyMesh) -> (Vec<u64>, Vec<usize>, Vec<bool>) {
    let mut edges: Vec<u64> = Vec::with_capacity(mesh.faces.len() * 3);
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let u = f.verts[i];
            let v = f.verts[(i + 1) % n];
            if u != v {
                let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
                edges.push((lo << 32) | hi);
            }
        }
    }
    edges.sort_unstable();
    let mut bad_edges: Vec<u64> = Vec::new();
    let mut bad_verts: Vec<usize> = Vec::new();
    let mut bad_mask = vec![false; mesh.verts.len()];
    let mut i = 0;
    while i < edges.len() {
        let e = edges[i];
        let mut j = i + 1;
        while j < edges.len() && edges[j] == e {
            j += 1;
        }
        if j - i != 2 {
            bad_edges.push(e);
            let u = (e >> 32) as usize;
            let v = (e & 0xFFFF_FFFF) as usize;
            if !bad_mask[u] {
                bad_mask[u] = true;
                bad_verts.push(u);
            }
            if !bad_mask[v] {
                bad_mask[v] = true;
                bad_verts.push(v);
            }
        }
        i = j;
    }
    bad_verts.sort_unstable();
    (bad_edges, bad_verts, bad_mask)
}

struct PtBvhNode {
    aabb: Aabb,
    left: u32,
    right: u32,
    count: u32,
}

/// Compact 3D point-BVH over boundary vertex indices for O(log B + k) T-junction queries.
struct PointBvh {
    nodes: Vec<PtBvhNode>,
    verts: Vec<usize>,
}

impl PointBvh {
    fn build(positions: &[Vec3], indices: &[usize]) -> Self {
        let mut verts = indices.to_vec();
        let mut nodes = Vec::with_capacity(verts.len() / 4 + 1);
        if !verts.is_empty() {
            let len = verts.len();
            Self::build_node(positions, &mut verts, 0, len, &mut nodes);
        }
        Self { nodes, verts }
    }

    fn build_node(
        positions: &[Vec3],
        verts: &mut [usize],
        start: usize,
        end: usize,
        nodes: &mut Vec<PtBvhNode>,
    ) -> u32 {
        let mut aabb = Aabb::empty();
        for &vi in &verts[start..end] {
            aabb.include(positions[vi]);
        }
        let node_idx = nodes.len() as u32;
        let count = end - start;
        if count <= 8 {
            nodes.push(PtBvhNode {
                aabb,
                left: start as u32,
                right: 0,
                count: count as u32,
            });
            return node_idx;
        }
        let ext = aabb.size();
        let axis = if ext.x >= ext.y && ext.x >= ext.z {
            0
        } else if ext.y >= ext.z {
            1
        } else {
            2
        };
        let mid = start + count / 2;
        verts[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            let pa = positions[a];
            let pb = positions[b];
            let (ca, cb) = match axis {
                0 => (pa.x, pb.x),
                1 => (pa.y, pb.y),
                _ => (pa.z, pb.z),
            };
            ca.total_cmp(&cb).then_with(|| a.cmp(&b))
        });
        nodes.push(PtBvhNode {
            aabb,
            left: 0,
            right: 0,
            count: 0,
        });
        let left = Self::build_node(positions, verts, start, mid, nodes);
        let right = Self::build_node(positions, verts, mid, end, nodes);
        nodes[node_idx as usize].left = left;
        nodes[node_idx as usize].right = right;
        node_idx
    }

    fn query_aabb(&self, q: &Aabb, pad: f64, out: &mut Vec<usize>) {
        out.clear();
        if self.nodes.is_empty() {
            return;
        }
        let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
        stack.push(0);
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if !node.aabb.overlaps(q, pad) {
                continue;
            }
            if node.count > 0 {
                let s = node.left as usize;
                let e = s + node.count as usize;
                out.extend_from_slice(&self.verts[s..e]);
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
    }
}

/// 3D point-BVH incremental T-junction resolver: splits boundary/unmatched triangle edges passing
/// through seam vertices, with an automatic full-edge fallback if a pinch sits on an interior edge.
fn eliminate_t_junctions(mesh: &mut PolyMesh, seg_tol: f64) {
    let seg_tol_sq = seg_tol * seg_tol;
    let end_tol_sq = (seg_tol * 0.25).fmax(1e-6).powi(2);
    let pad = seg_tol.fmax(1e-4);
    let max_faces = (mesh.faces.len() * 4 + 2048).min(250_000);
    let mut prev_bverts: Vec<usize> = Vec::new();
    let mut face_is_new: Vec<bool> = vec![true; mesh.faces.len()];
    let mut cand_verts: Vec<usize> = Vec::with_capacity(32);
    let mut bad_edges_only = true;

    for pass in 0..8 {
        if mesh.faces.len() >= max_faces {
            return;
        }
        let (bad_edges, bverts, bad_mask) = collect_bad_edges_and_verts(mesh);
        if bverts.is_empty() {
            return;
        }
        let bvh_all = if bverts.len() > 16 {
            Some(PointBvh::build(&mesh.verts, &bverts))
        } else {
            None
        };
        let bvh_new = if pass > 0 && !bad_edges_only {
            let new_bv: Vec<usize> = bverts
                .iter()
                .copied()
                .filter(|vi| prev_bverts.binary_search(vi).is_err())
                .collect();
            if new_bv.is_empty() {
                None
            } else {
                Some(PointBvh::build(&mesh.verts, &new_bv))
            }
        } else {
            None
        };

        let mut new_faces: Vec<Face> = Vec::with_capacity(mesh.faces.len() + 64);
        let mut next_is_new: Vec<bool> = Vec::with_capacity(mesh.faces.len() + 64);
        let mut did_split = false;

        // When scanning interior (`count == 2`) edges in the `!bad_edges_only` fallback, collect
        // proposals first and only split a non-bad edge if BOTH incident triangles split it at the
        // exact same vertex list. Half-splitting a manifold edge always breaks topology.
        type DeferredSplit = (usize, SmallVec<[usize; 4]>, bool);
        let mut deferred_splits: Vec<Option<DeferredSplit>> = if !bad_edges_only {
            vec![None; mesh.faces.len()]
        } else {
            Vec::new()
        };

        let nf_cur = mesh.faces.len();
        let mut old_faces = if bad_edges_only {
            std::mem::take(&mut mesh.faces)
        } else {
            Vec::new()
        };

        for fi_old in 0..nf_cur {
            let f_ref: &Face = if bad_edges_only { &old_faces[fi_old] } else { &mesh.faces[fi_old] };
            let is_new = face_is_new.get(fi_old).copied().unwrap_or(true);
            if f_ref.verts.len() != 3 || (bad_edges_only && new_faces.len() >= max_faces) {
                if bad_edges_only {
                    new_faces.push(std::mem::replace(&mut old_faces[fi_old], Face::new(SmallVec::new(), 0, 0)));
                    next_is_new.push(false);
                }
                continue;
            }
            let tri = [f_ref.verts[0], f_ref.verts[1], f_ref.verts[2]];
            let mut edge_bad_flags = [true; 3];
            let mut bad_edge_cnt = 3usize;
            if bad_edges_only {
                // O(1) reject: ~95% of faces have zero boundary vertices and cannot own a T-junction edge!
                if !bad_mask[tri[0]] && !bad_mask[tri[1]] && !bad_mask[tri[2]] {
                    new_faces.push(std::mem::replace(&mut old_faces[fi_old], Face::new(SmallVec::new(), 0, 0)));
                    next_is_new.push(false);
                    continue;
                }
                bad_edge_cnt = 0;
                for ei in 0..3 {
                    let u = tri[ei];
                    let v = tri[(ei + 1) % 3];
                    let is_bad = bad_mask[u] && bad_mask[v] && {
                        let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
                        bad_edges.binary_search(&((lo << 32) | hi)).is_ok()
                    };
                    edge_bad_flags[ei] = is_bad;
                    if is_bad {
                        bad_edge_cnt += 1;
                    }
                }
                if bad_edge_cnt == 0 {
                    new_faces.push(std::mem::replace(&mut old_faces[fi_old], Face::new(SmallVec::new(), 0, 0)));
                    next_is_new.push(false);
                    continue;
                }
            }
            if !bad_edges_only && !is_new && bvh_new.is_none() {
                continue;
            }
            let p0 = mesh.verts[tri[0]];
            let p1 = mesh.verts[tri[1]];
            let p2 = mesh.verts[tri[2]];
            // Use tight edge AABB when only 1 edge is bad (avoids pulling unrelated verts on long slivers!)
            let query_bb = if bad_edge_cnt == 1 {
                let ei = if edge_bad_flags[0] { 0 } else if edge_bad_flags[1] { 1 } else { 2 };
                let a = mesh.verts[tri[ei]];
                let b = mesh.verts[tri[(ei + 1) % 3]];
                Aabb { min: a.min(b), max: a.max(b) }
            } else {
                Aabb {
                    min: p0.min(p1).min(p2),
                    max: p0.max(p1).max(p2),
                }
            };
            let verts_slice: &[usize] = if !bad_edges_only && !is_new {
                bvh_new
                    .as_ref()
                    .expect("bvh_new is built whenever !bad_edges_only")
                    .query_aabb(&query_bb, pad, &mut cand_verts);
                &cand_verts
            } else if let Some(ref bvh) = bvh_all {
                bvh.query_aabb(&query_bb, pad, &mut cand_verts);
                &cand_verts
            } else {
                &bverts
            };
            if verts_slice.is_empty() {
                if bad_edges_only {
                    new_faces.push(std::mem::replace(&mut old_faces[fi_old], Face::new(SmallVec::new(), 0, 0)));
                    next_is_new.push(false);
                }
                continue;
            }

            let n_orig = (p1 - p0).cross(p2 - p0);
            let orig_area2_sq = n_orig.len_sq();
            if orig_area2_sq < 1e-24 {
                if bad_edges_only {
                    new_faces.push(std::mem::replace(&mut old_faces[fi_old], Face::new(SmallVec::new(), 0, 0)));
                    next_is_new.push(false);
                }
                continue;
            }
            let min_dot = 1e-10 * orig_area2_sq;

            type EdgeSplitProposal = (usize, SmallVec<[(f64, usize); 4]>);
            let mut best_edge: Option<EdgeSplitProposal> = None;
            for ei in 0..3 {
                if !edge_bad_flags[ei] {
                    continue;
                }
                let a = mesh.verts[tri[ei]];
                let b = mesh.verts[tri[(ei + 1) % 3]];
                let c_pt = mesh.verts[tri[(ei + 2) % 3]];
                let ab = b - a;
                let ab_len_sq = ab.len_sq();
                if ab_len_sq < end_tol_sq * 4.0 {
                    continue;
                }
                let e_min = a.min(b) - Vec3::splat(pad);
                let e_max = a.max(b) + Vec3::splat(pad);
                // Endpoint exclusion as a fraction of the edge, capped to an absolute length so a
                // very long edge (large part, small cutter) still accepts seam vertices near its ends.
                let t_eps = (1e-5_f64).fmin(1e-5 / ab_len_sq.sqrt());
                let mut hits: SmallVec<[(f64, usize); 4]> = SmallVec::new();
                for &bv in verts_slice {
                    if bv == tri[0] || bv == tri[1] || bv == tri[2] {
                        continue;
                    }
                    let q = mesh.verts[bv];
                    if q.x < e_min.x || q.x > e_max.x || q.y < e_min.y || q.y > e_max.y || q.z < e_min.z || q.z > e_max.z {
                        continue;
                    }
                    // Reject vertices already within snap distance of edge endpoints (prevents sliver cascades!)
                    if (q - a).len_sq() <= end_tol_sq || (q - b).len_sq() <= end_tol_sq {
                        continue;
                    }
                    let t = (q - a).dot(ab) / ab_len_sq;
                    if t > t_eps && t < 1.0 - t_eps {
                        let proj = a + ab * t;
                        if (q - proj).len_sq() < seg_tol_sq {
                            hits.push((t, bv));
                        }
                    }
                }
                if !hits.is_empty() {
                    hits.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.cmp(&y.1)));
                    // Deduplicate hits that are too close together along the edge
                    let mut filtered: SmallVec<[(f64, usize); 4]> = SmallVec::new();
                    for &(t, bv) in &hits {
                        if filtered.last().is_none_or(|&(_, prev_bv)| {
                            (mesh.verts[bv] - mesh.verts[prev_bv]).len_sq() > end_tol_sq
                        }) {
                            filtered.push((t, bv));
                        }
                    }
                    // Orientation guard: reject any split that would invert or collapse a sub-triangle!
                    if !filtered.is_empty() {
                        let mut valid_orient = true;
                        let mut prev_pt = a;
                        for &(_, bv) in &filtered {
                            let cur_pt = mesh.verts[bv];
                            if (cur_pt - prev_pt).cross(c_pt - prev_pt).dot(n_orig) <= min_dot {
                                valid_orient = false;
                                break;
                            }
                            prev_pt = cur_pt;
                        }
                        if valid_orient && (b - prev_pt).cross(c_pt - prev_pt).dot(n_orig) <= min_dot {
                            valid_orient = false;
                        }
                        if valid_orient {
                            best_edge = Some((ei, filtered));
                            break;
                        }
                    }
                }
            }

            if bad_edges_only {
                let f = std::mem::replace(&mut old_faces[fi_old], Face::new(SmallVec::new(), 0, 0));
                if let Some((ei, hits)) = best_edge {
                    did_split = true;
                    let a = tri[ei];
                    let b = tri[(ei + 1) % 3];
                    let c = tri[(ei + 2) % 3];
                    let mut prev = a;
                    for &(_, bv) in &hits {
                        let mut nf = f.clone();
                        nf.verts = SmallVec::from_slice(&[prev, bv, c]);
                        new_faces.push(nf);
                        next_is_new.push(true);
                        prev = bv;
                    }
                    let mut last_f = f;
                    last_f.verts = SmallVec::from_slice(&[prev, b, c]);
                    new_faces.push(last_f);
                    next_is_new.push(true);
                } else {
                    new_faces.push(f);
                    next_is_new.push(false);
                }
            } else if let Some((ei, hits)) = best_edge {
                let u = tri[ei];
                let v = tri[(ei + 1) % 3];
                let is_bad = bad_mask[u] && bad_mask[v] && {
                    let (lo, hi) = if u < v { (u as u64, v as u64) } else { (v as u64, u as u64) };
                    bad_edges.binary_search(&((lo << 32) | hi)).is_ok()
                };
                let hit_ids: SmallVec<[usize; 4]> = hits.iter().map(|&(_, bv)| bv).collect();
                deferred_splits[fi_old] = Some((ei, hit_ids, is_bad));
            }
        }

        if !bad_edges_only {
            // Pair-match proposed splits on interior (`!is_bad`) edges: only commit if BOTH
            // incident faces propose splitting the same edge at the exact same vertices.
            let mut interior_props: Vec<(u64, usize, SmallVec<[usize; 4]>)> = Vec::new();
            for (fi, prop) in deferred_splits.iter().enumerate() {
                if let Some((ei, hit_ids, false)) = prop {
                    let fv = &mesh.faces[fi].verts;
                    let u = fv[*ei];
                    let v = fv[(*ei + 1) % 3];
                    let (ek, canon_hits) = if u < v {
                        (((u as u64) << 32) | (v as u64), hit_ids.clone())
                    } else {
                        let mut rev = hit_ids.clone();
                        rev.reverse();
                        (((v as u64) << 32) | (u as u64), rev)
                    };
                    interior_props.push((ek, fi, canon_hits));
                }
            }
            interior_props.sort_unstable_by_key(|&(ek, fi, _)| (ek, fi));
            let mut k = 0;
            while k < interior_props.len() {
                let ek = interior_props[k].0;
                let mut m = k + 1;
                while m < interior_props.len() && interior_props[m].0 == ek {
                    m += 1;
                }
                let matched_pair = (m - k) == 2 && interior_props[k].2 == interior_props[k + 1].2;
                if !matched_pair {
                    for item in &interior_props[k..m] {
                        deferred_splits[item.1] = None;
                    }
                }
                k = m;
            }

            for (fi_old, f) in mesh.faces.drain(..).enumerate() {
                if new_faces.len() < max_faces {
                    if let Some((ei, hit_ids, _)) = &deferred_splits[fi_old] {
                        did_split = true;
                        let tri = [f.verts[0], f.verts[1], f.verts[2]];
                        let a = tri[*ei];
                        let b = tri[(*ei + 1) % 3];
                        let c = tri[(*ei + 2) % 3];
                        let mut prev = a;
                        for &bv in hit_ids {
                            let mut nf = f.clone();
                            nf.verts = SmallVec::from_slice(&[prev, bv, c]);
                            new_faces.push(nf);
                            next_is_new.push(true);
                            prev = bv;
                        }
                        let mut last_f = f;
                        last_f.verts = SmallVec::from_slice(&[prev, b, c]);
                        new_faces.push(last_f);
                        next_is_new.push(true);
                        continue;
                    }
                }
                new_faces.push(f);
                next_is_new.push(false);
            }
        }
        mesh.faces = new_faces;
        face_is_new = next_is_new;
        prev_bverts = bverts;
        if !did_split {
            if bad_edges_only {
                // Rare fallback: check interior edges in case a seam vertex sits on a count==2 edge.
                bad_edges_only = false;
                face_is_new.fill(true);
                continue;
            }
            break;
        }
    }
}

fn repair_seam_micro_edges(mesh: &mut PolyMesh) {
    for &snap_tol in &[5e-6_f64, 2e-5_f64, 8e-5_f64, 2e-4_f64] {
        let mut blist = collect_bad_edges_and_verts(mesh).1;
        if blist.is_empty() {
            return;
        }
        // Sort by X for O(B log B) spatial sweep instead of O(B^2) pairwise checks
        blist.sort_unstable_by(|&a, &b| {
            mesh.verts[a]
                .x
                .total_cmp(&mesh.verts[b].x)
                .then_with(|| a.cmp(&b))
        });
        let mut remap: Vec<usize> = (0..mesh.verts.len()).collect();
        let tol_sq = snap_tol * snap_tol;
        let mut merged_any = false;
        for i in 0..blist.len() {
            let vi = blist[i];
            if remap[vi] != vi {
                continue;
            }
            let pi = mesh.verts[vi];
            let max_x = pi.x + snap_tol;
            for &vj in &blist[(i + 1)..] {
                if mesh.verts[vj].x > max_x {
                    break;
                }
                if remap[vj] != vj {
                    continue;
                }
                if (mesh.verts[vj] - pi).len_sq() <= tol_sq {
                    remap[vj] = vi;
                    merged_any = true;
                }
            }
        }
        if merged_any {
            for f in &mut mesh.faces {
                for vi in &mut f.verts {
                    *vi = remap[*vi];
                }
            }
            mesh.faces.retain(|f| {
                f.verts.len() == 3
                    && f.verts[0] != f.verts[1]
                    && f.verts[1] != f.verts[2]
                    && f.verts[2] != f.verts[0]
            });
            cancel_opposing_and_dup_tris(mesh);
            unfold_coplanar_slivers(mesh);
            eliminate_t_junctions(mesh, snap_tol.clamp(1e-5, 2e-5));
            cancel_opposing_and_dup_tris(mesh);
        } else if snap_tol > 1e-5 && snap_tol <= 2e-5 {
            eliminate_t_junctions(mesh, snap_tol);
            cancel_opposing_and_dup_tris(mesh);
        }
    }
}

fn prune_folded_flaps(mesh: &mut PolyMesh) {
    for _ in 0..8 {
        if count_bad_edges(mesh) == 0 {
            return;
        }
        // Build edge -> incident faces lookup (zero HashMap via sort)
        let nf = mesh.faces.len();
        let mut edge_inc: Vec<(u64, usize)> = Vec::with_capacity(nf * 3);
        for (fi, f) in mesh.faces.iter().enumerate() {
            let n = f.verts.len();
            for i in 0..n {
                let u = f.verts[i];
                let v = f.verts[(i + 1) % n];
                if u != v {
                    let (a, b) = if u < v { (u, v) } else { (v, u) };
                    edge_inc.push((((a as u64) << 32) | (b as u64), fi));
                }
            }
        }
        edge_inc.sort_unstable();
        let mut counts: Vec<(u64, u32, usize, usize)> = Vec::with_capacity(edge_inc.len() / 2 + 1);
        let mut i = 0;
        while i < edge_inc.len() {
            let k = edge_inc[i].0;
            let mut j = i + 1;
            while j < edge_inc.len() && edge_inc[j].0 == k {
                j += 1;
            }
            counts.push((k, (j - i) as u32, i, j));
            i = j;
        }
        let edge_key_u64 = |u: usize, v: usize| -> u64 {
            let (a, b) = if u < v { (u, v) } else { (v, u) };
            ((a as u64) << 32) | (b as u64)
        };
        let lookup = |k: u64| -> (u32, usize, usize) {
            counts
                .binary_search_by_key(&k, |&(ek, _, _, _)| ek)
                .map_or((0, 0, 0), |idx| (counts[idx].1, counts[idx].2, counts[idx].3))
        };

        let is_sliver = |fi: usize| -> bool {
            let f = &mesh.faces[fi];
            if f.verts.len() != 3 {
                return false;
            }
            let pa = mesh.verts[f.verts[0]];
            let pb = mesh.verts[f.verts[1]];
            let pc = mesh.verts[f.verts[2]];
            let area2 = (pb - pa).cross(pc - pa).len();
            let max_e = (pb - pa).len().fmax((pc - pb).len()).fmax((pa - pc).len()).fmax(1e-12);
            area2 / max_e < 2e-3
        };

        let mut to_remove: HashSet<usize> = HashSet::default();
        let mut visited = vec![false; nf];
        for seed in 0..nf {
            if visited[seed] || !is_sliver(seed) {
                continue;
            }
            let f = &mesh.faces[seed];
            let es = [
                edge_key_u64(f.verts[0], f.verts[1]),
                edge_key_u64(f.verts[1], f.verts[2]),
                edge_key_u64(f.verts[2], f.verts[0]),
            ];
            let cs = [lookup(es[0]).0, lookup(es[1]).0, lookup(es[2]).0];
            // Seed must touch at least one boundary (1) edge
            if !cs.contains(&1) {
                continue;
            }
            // Fast path: classic single-triangle [1, >=3, >=3] flap
            let mut cs_sorted = cs;
            cs_sorted.sort_unstable();
            if cs_sorted[0] == 1 && cs_sorted[1] >= 3 && cs_sorted[2] >= 3 {
                visited[seed] = true;
                to_remove.insert(seed);
                continue;
            }
            // Generalized path: flood-fill small connected sliver-flap component (up to 16 tris)
            // across internal count==2 edges. Valid to remove iff EVERY outer perimeter edge of
            // the component has mesh count == 1 or >= 3 (leaves zero new host boundary edges!).
            let mut comp: SmallVec<[usize; 16]> = SmallVec::new();
            let mut queue: SmallVec<[usize; 16]> = SmallVec::new();
            visited[seed] = true;
            queue.push(seed);
            let mut valid_comp = true;
            while let Some(cur) = queue.pop() {
                comp.push(cur);
                if comp.len() > 16 {
                    valid_comp = false;
                    break;
                }
                let cf = &mesh.faces[cur];
                for e_idx in 0..3 {
                    let ek = edge_key_u64(cf.verts[e_idx], cf.verts[(e_idx + 1) % 3]);
                    let (cnt, s, e) = lookup(ek);
                    if cnt == 2 {
                        let mut found_sliver_nbr = false;
                        for &(_, nbr) in &edge_inc[s..e] {
                            if nbr == cur {
                                continue;
                            }
                            if is_sliver(nbr) {
                                found_sliver_nbr = true;
                                if !visited[nbr] {
                                    visited[nbr] = true;
                                    queue.push(nbr);
                                }
                            }
                        }
                        if !found_sliver_nbr {
                            // Would expose a non-sliver host manifold edge!
                            valid_comp = false;
                            break;
                        }
                    }
                }
                if !valid_comp {
                    break;
                }
            }
            if !valid_comp || comp.is_empty() {
                continue;
            }
            // Verify external boundary of `comp`: must touch at least one count==1 and one count>=3 edge,
            // and ZERO count==2 edges leaving `comp`.
            let mut comp_edges: SmallVec<[u64; 32]> = SmallVec::new();
            for &fi in &comp {
                let cf = &mesh.faces[fi];
                for e_idx in 0..3 {
                    comp_edges.push(edge_key_u64(cf.verts[e_idx], cf.verts[(e_idx + 1) % 3]));
                }
            }
            comp_edges.sort_unstable();
            let mut has_b = false;
            let mut has_nm = false;
            let mut touches_host_2 = false;
            let mut ei = 0;
            while ei < comp_edges.len() {
                let ek = comp_edges[ei];
                let mut ej = ei + 1;
                while ej < comp_edges.len() && comp_edges[ej] == ek {
                    ej += 1;
                }
                if ej - ei == 1 {
                    let cnt = lookup(ek).0;
                    if cnt == 1 {
                        has_b = true;
                    } else if cnt >= 3 {
                        has_nm = true;
                    } else {
                        touches_host_2 = true;
                        break;
                    }
                }
                ei = ej;
            }
            if has_b && has_nm && !touches_host_2 {
                for &fi in &comp {
                    to_remove.insert(fi);
                }
            }
        }
        if to_remove.is_empty() {
            break;
        }
        let mut idx = 0usize;
        mesh.faces.retain(|_| {
            let keep = !to_remove.contains(&idx);
            idx += 1;
            keep
        });
    }
}

/// Fast manifold + consistent-winding check (returns number of bad undirected/unoriented edges).
fn count_bad_or_unoriented_edges(mesh: &PolyMesh) -> usize {
    if mesh.faces.is_empty() {
        return 1;
    }
    // Pack (lo: 31 bits, hi: 32 bits, dir: 1 bit) into a single u64 for 2x faster cache-dense sort.
    let mut half_edges: Vec<u64> = Vec::with_capacity(mesh.faces.len() * 3);
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let u = f.verts[i];
            let v = f.verts[(i + 1) % n];
            if u == v {
                continue;
            }
            if u < v {
                half_edges.push(((u as u64) << 33) | ((v as u64) << 1));
            } else {
                half_edges.push(((v as u64) << 33) | ((u as u64) << 1) | 1);
            }
        }
    }
    half_edges.sort_unstable();
    let mut bad = 0usize;
    let mut i = 0;
    let m = half_edges.len();
    while i < m {
        let ek = half_edges[i] >> 1;
        let mut j = i + 1;
        while j < m && (half_edges[j] >> 1) == ek {
            j += 1;
        }
        if (j - i) != 2 || (half_edges[i] ^ half_edges[i + 1]) != 1 {
            bad += 1;
        }
        i = j;
    }
    bad
}

/// Execute a scale-invariant, tolerance-guided BVH-localized CSG boolean operation
/// between two closed solids, with post-assembly manifold repair and perturbation retries.
/// Largest combined-extent / thinnest-operand-dimension ratio handled by normalizing to the
/// combined extent. Past it the operands are normalized to the thin feature instead.
const BOOL_FEATURE_RATIO: f64 = 32.0;
/// Upper bound on normalized coordinates (keeps absolute tolerances far above f64 round-off).
const BOOL_MAX_NORM_EXTENT: f64 = 1.0e6;

pub fn boolean_op(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_name: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    // Every face carries its source face through the kernel, so the faces it triangulated can be
    // merged back into polygons afterwards (untouched faces come back as they were).
    let mut at = timing::stage("boolean: stamp the faces");
    let (sa, la) = crate::face_restore::stamp_sources(a, 0);
    let (sb, lb) = crate::face_restore::stamp_sources(b, 1);
    at.next("boolean: the rest");
    let res = boolean_op_unchecked(&sa, &sb, op, b_name, op_id)?;
    at.next("boolean: restore the polygons");
    if let Some(msg) = silent_noop_reason(a, b, op, &res) {
        return Err(msg);
    }
    Ok(crate::face_restore::finish_sources(res, &[(a, &la), (b, &lb)]))
}

/// Safety net against a boolean that silently returns operand A untouched (or nothing) although
/// the geometry contradicts it. Only runs when the result looks unchanged or empty, so it is
/// free otherwise.
fn silent_noop_reason(a: &PolyMesh, b: &PolyMesh, op: BoolOp, res: &PolyMesh) -> Option<String> {
    if a.faces.is_empty() || b.faces.is_empty() {
        return None;
    }
    if res.faces.is_empty() {
        return match op {
            // Everything removed: wrong if some of A lies measurably outside B.
            BoolOp::Difference => surface_sample_decisive(b, a, false).map(|_| {
                "cut: removed the whole part although it extends outside the cutter (boolean failed; rescale or split the operation)".to_string()
            }),
            BoolOp::Intersect => surface_sample_decisive(a, b, true).map(|ratio| {
                format!("intersect: returned nothing although the operands overlap (size ratio {ratio:.1e} is beyond what the boolean tolerance resolves; rescale or split the operation)")
            }),
            BoolOp::Union => None,
        };
    }
    let unchanged = !matches!(op, BoolOp::Intersect)
        && res.verts.len() == a.verts.len()
        && res.faces.len() <= a.faces.len().max(1) * 2
        && {
            let (va, vr) = (a.signed_volume(), res.signed_volume());
            (va - vr).abs() <= 1e-12 * va.abs()
        };
    if !unchanged {
        return None;
    }
    // For cut the evidence is a point of B well inside A; for union, well outside A.
    let want_inside = matches!(op, BoolOp::Difference);
    let ratio = surface_sample_decisive(a, b, want_inside)?;
    let (name, what) = if want_inside {
        ("cut", "removed no material although the cutter penetrates the part")
    } else {
        ("add", "added nothing although the tool extends outside the part")
    };
    let pair_hint = diagnose_boolean_pair(a, b, op)
        .map(|h| format!("; {h}"))
        .unwrap_or_default();
    Some(format!(
        "{name}: {what} (part/tool size ratio {ratio:.1e} is beyond what the boolean tolerance resolves; rescale or split the operation){pair_hint}"
    ))
}

/// Detect coplanar/grazing axis-aligned bounding planes between two boolean operands and return a concrete edit hint.
pub fn diagnose_boolean_pair(a: &PolyMesh, b: &PolyMesh, op: BoolOp) -> Option<String> {
    let (bb_a, bb_b) = (a.aabb(), b.aabb());
    if !bb_a.is_valid() || !bb_b.is_valid() {
        return None;
    }
    let ext = bb_a.max.max(bb_b.max) - bb_a.min.min(bb_b.min);
    let scale = ext.x.fmax(ext.y).fmax(ext.z).fmax(1e-9);
    let tol = 1e-4 * scale;
    let delta = (0.02 * scale).clamp(1e-3, 1.0);
    let axes = ['x', 'y', 'z'];
    let a_min = [bb_a.min.x, bb_a.min.y, bb_a.min.z];
    let a_max = [bb_a.max.x, bb_a.max.y, bb_a.max.z];
    let b_min = [bb_b.min.x, bb_b.min.y, bb_b.min.z];
    let b_max = [bb_b.max.x, bb_b.max.y, bb_b.max.z];
    let mut hits: Vec<String> = Vec::new();
    for k in 0..3 {
        let ax = axes[k];
        if (a_min[k] - b_min[k]).abs() <= tol {
            hits.push(format!("{ax}={:.3} (min)", a_min[k]));
        }
        if (a_max[k] - b_max[k]).abs() <= tol {
            hits.push(format!("{ax}={:.3} (max)", a_max[k]));
        }
        if (a_max[k] - b_min[k]).abs() <= tol {
            hits.push(format!("{ax}={:.3} (tangent)", a_max[k]));
        }
        if (a_min[k] - b_max[k]).abs() <= tol {
            hits.push(format!("{ax}={:.3} (tangent)", a_min[k]));
        }
    }
    if hits.is_empty() {
        return None;
    }
    let action = match op {
        BoolOp::Difference => format!("extend cutter past coplanar face by +{delta:.3}"),
        BoolOp::Union => format!("increase overlap past tangent/coplanar face by +{delta:.3}"),
        BoolOp::Intersect => format!("widen overlap past coplanar face by +{delta:.3}"),
    };
    Some(format!("coplanar/grazing face at {}; {action}", hits.join(", ")))
}

/// Pinpoint offending boundary, non-manifold, or flipped-winding edges on a failed mesh with a centroid and fix hint.
/// Only called on error paths (zero overhead on valid builds).
pub fn diagnose_bad_edges(mesh: &PolyMesh) -> Option<String> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return None;
    }
    let mut half_edges: Vec<(u32, u32, i8)> = Vec::with_capacity(mesh.faces.len() * 3);
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let u = f.verts[i];
            let v = f.verts[(i + 1) % n];
            if u == v || u >= mesh.verts.len() || v >= mesh.verts.len() {
                continue;
            }
            if u < v {
                half_edges.push((u as u32, v as u32, 1));
            } else {
                half_edges.push((v as u32, u as u32, -1));
            }
        }
    }
    if half_edges.is_empty() {
        return None;
    }
    half_edges.sort_unstable_by_key(|&(u, v, _)| (u, v));

    let mut sum = Vec3::ZERO;
    let mut bad_bb = Aabb::empty();
    let mut bad_count = 0usize;
    let mut i = 0;
    let m = half_edges.len();
    while i < m {
        let (u, v, _) = half_edges[i];
        let mut j = i + 1;
        let mut dir_sum: i32 = half_edges[i].2 as i32;
        while j < m && half_edges[j].0 == u && half_edges[j].1 == v {
            dir_sum += half_edges[j].2 as i32;
            j += 1;
        }
        let count = j - i;
        if count != 2 || dir_sum != 0 {
            let pu = mesh.verts[u as usize];
            let pv = mesh.verts[v as usize];
            if pu.is_finite() && pv.is_finite() {
                sum += (pu + pv) * 0.5;
                bad_bb.include(pu);
                bad_bb.include(pv);
                bad_count += 1;
            }
        }
        i = j;
    }
    if bad_count == 0 || !bad_bb.is_valid() {
        return None;
    }
    let centroid = sum * (1.0 / bad_count as f64);
    let span = bad_bb.size();
    let mesh_ext = mesh.aabb().size();
    let scale = mesh_ext.x.fmax(mesh_ext.y).fmax(mesh_ext.z).fmax(1e-9);
    let plane_tol = 1e-4 * scale;
    let delta = (0.02 * scale).clamp(1e-3, 1.0);
    // What comes from a file as it is was made by no boolean of the script.
    let loaded = mesh.faces.iter().all(|f| f.tags.iter().any(|t| t == "imported"));
    let advice = |how: &str| if loaded { String::new() } else { format!("; if a boolean made this, {how}") };

    let plane_hint = if span.z <= plane_tol && (span.x > plane_tol || span.y > plane_tol) {
        Some(format!(
            "coplanar at z={:.3}{}",
            centroid.z,
            advice(&format!("extend cutter/overlap past z={:.3} by +{delta:.3}", centroid.z))
        ))
    } else if span.x <= plane_tol && (span.y > plane_tol || span.z > plane_tol) {
        Some(format!(
            "coplanar at x={:.3}{}",
            centroid.x,
            advice(&format!("extend cutter/overlap past x={:.3} by +{delta:.3}", centroid.x))
        ))
    } else if span.y <= plane_tol && (span.x > plane_tol || span.z > plane_tol) {
        Some(format!(
            "coplanar at y={:.3}{}",
            centroid.y,
            advice(&format!("extend cutter/overlap past y={:.3} by +{delta:.3}", centroid.y))
        ))
    } else {
        None
    };

    match plane_hint {
        Some(ph) => Some(format!(
            "at ({:.3}, {:.3}, {:.3}) [{bad_count} bad edges, {ph}]",
            centroid.x, centroid.y, centroid.z
        )),
        None => Some(format!(
            "at ({:.3}, {:.3}, {:.3}) [{bad_count} bad edges, span=[{:.3},{:.3},{:.3}]]{}",
            centroid.x, centroid.y, centroid.z, span.x, span.y, span.z,
            advice(&format!("extend cutter/overlap by +{delta:.3} or nudge the seam slightly"))
        )),
    }
}

/// The vertices where a closed, consistently wound mesh touches itself in a point: their faces
/// form more than one fan. `focus` (one flag per face, or empty for all) limits the search to the
/// vertices of the marked faces.
fn pinched_vertices(mesh: &PolyMesh, focus: &[bool]) -> Vec<usize> {
    let nv = mesh.verts.len();
    let mut wanted = vec![focus.is_empty(); nv];
    for (f, _) in mesh.faces.iter().zip(focus).filter(|(_, &on)| on) {
        for &v in &f.verts {
            wanted[v] = true;
        }
    }
    // Every corner of a wanted vertex as (next, previous): round a closed fan, each face's
    // previous corner is the next face's next one.
    let mut start = vec![0u32; nv + 1];
    for f in &mesh.faces {
        for &v in &f.verts {
            start[v + 1] += u32::from(wanted[v]);
        }
    }
    for v in 0..nv {
        start[v + 1] += start[v];
    }
    let mut fill = start.clone();
    let mut corners = vec![(0u32, 0u32); start[nv] as usize];
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let v = f.verts[k];
            if wanted[v] {
                corners[fill[v] as usize] = (f.verts[(k + 1) % n] as u32, f.verts[(k + n - 1) % n] as u32);
                fill[v] += 1;
            }
        }
    }
    let pinched = |&v: &usize| {
        let c = &corners[start[v] as usize..start[v + 1] as usize];
        if c.len() < 2 {
            return false;
        }
        let (mut at, mut seen) = (c[0].1, 1);
        while at != c[0].0 && seen < c.len() {
            match c.iter().find(|x| x.0 == at) {
                Some(x) => at = x.1,
                None => return false, // an open edge: not this test's business
            }
            seen += 1;
        }
        seen < c.len()
    };
    (0..nv).filter(pinched).collect()
}

/// Largest distance (normalized) of a pinched point from the line between its two neighbours for
/// [`drop_pinched_slivers`] to take the point off that line.
const PINCH_LINE_TOL: f64 = 1e-5;

/// Stitching can leave a doubled-over sliver that hangs on the surface by one point: an operand's
/// corner lies a hair off a straight run of its own rim, and only one of the two faces beside the
/// run was given the corner. Every edge then has two faces, yet the solid touches itself there.
/// Round such a point the sliver is a fan of its own: two faces that share both edges of the run,
/// or three triangles, one of them the sliver between the point and the run. The point leaves the
/// fan (three triangles become the one they fill), so the run is one straight edge again. Returns
/// the vertices that are still pinched; when the clean-up would open the mesh it stays as it was.
fn drop_pinched_slivers(m: &mut PolyMesh, pinched: Vec<usize>) -> Vec<usize> {
    let mut faces = m.faces.clone();
    let mut around: BTreeMap<usize, Vec<usize>> = pinched.iter().map(|&v| (v, Vec::new())).collect();
    for (fi, f) in faces.iter().enumerate() {
        for v in &f.verts {
            if let Some(l) = around.get_mut(v) {
                l.push(fi);
            }
        }
    }
    let mut dropped = 0;
    for (&v, list) in &around {
        // The corners of `v` as (face, corner, next, previous), one fan after the other.
        let mut left: Vec<[usize; 4]> = list
            .iter()
            .filter_map(|&fi| {
                let f = &faces[fi].verts;
                let (n, k) = (f.len(), f.iter().position(|&x| x == v)?);
                (n > 2).then(|| [fi, k, f[(k + 1) % n], f[(k + n - 1) % n]])
            })
            .collect();
        while let Some(first) = left.pop() {
            let mut fan = vec![first];
            while fan[fan.len() - 1][3] != first[2] {
                let Some(i) = left.iter().position(|c| c[2] == fan[fan.len() - 1][3]) else { break };
                fan.push(left.swap_remove(i));
            }
            let closed = fan[fan.len() - 1][3] == first[2];
            let triangles = fan.iter().all(|c| faces[c[0]].verts.len() == 3);
            if !closed || !(fan.len() == 2 || (fan.len() == 3 && triangles)) {
                continue;
            }
            // Only a point on the line between two of its neighbours is a stray corner.
            let on_line = fan.iter().any(|c| {
                let line = m.verts[c[3]] - m.verts[c[2]];
                (m.verts[v] - m.verts[c[2]]).cross(line).len() <= PINCH_LINE_TOL * line.len()
            });
            if !on_line {
                continue;
            }
            dropped += 1;
            if fan.len() == 3 {
                // The widest of the three keeps its face data and becomes the whole triangle.
                let wide = |c: &[usize; 4]| (m.verts[c[2]] - m.verts[v]).cross(m.verts[c[3]] - m.verts[v]).len();
                let keep = (1..3).fold(0, |b, i| if wide(&fan[i]) > wide(&fan[b]) { i } else { b });
                let far = fan[(keep + 1) % 3][3];
                for (i, c) in fan.iter().enumerate() {
                    let f = &mut faces[c[0]];
                    if i == keep {
                        f.verts[c[1]] = far;
                        f.uvs.clear();
                    } else {
                        f.verts.clear();
                    }
                }
            } else {
                for c in &fan {
                    let f = &mut faces[c[0]];
                    if f.uvs.len() == f.verts.len() {
                        f.uvs.remove(c[1]);
                    }
                    f.verts.remove(c[1]);
                }
            }
        }
    }
    if dropped == 0 {
        return pinched;
    }
    faces.retain(|f| f.verts.len() > 2);
    let before = std::mem::replace(&mut m.faces, faces);
    if count_bad_or_unoriented_edges(m) > 0 {
        m.faces = before;
        return pinched;
    }
    if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
        eprintln!("boolean: {dropped} doubled-over slivers taken off a pinched point");
    }
    pinched_vertices(m, &[])
}

/// Names where a closed, consistently wound result touches itself: its non-manifold vertices
/// (a vertex whose faces form more than one fan, as where two cubes meet at a corner or a
/// cylinder lies on a face). Only called on error paths.
pub fn diagnose_pinched_vertices(mesh: &PolyMesh) -> Option<String> {
    let mut corners: Vec<Vec<(usize, usize)>> = vec![Vec::new(); mesh.verts.len()];
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let v = f.verts[k];
            if v < corners.len() {
                corners[v].push((f.verts[(k + n - 1) % n], f.verts[(k + 1) % n]));
            }
        }
    }
    let mut pinched: Vec<Vec3> = Vec::new();
    for (v, cs) in corners.iter().enumerate() {
        if cs.len() < 2 {
            continue;
        }
        // Corners sharing a neighbour belong to one fan.
        let mut fan: Vec<usize> = (0..cs.len()).collect();
        fn root(fan: &mut [usize], mut i: usize) -> usize {
            while fan[i] != i {
                fan[i] = fan[fan[i]];
                i = fan[i];
            }
            i
        }
        for i in 0..cs.len() {
            for j in i + 1..cs.len() {
                let (a, b) = (cs[i], cs[j]);
                if a.0 == b.0 || a.0 == b.1 || a.1 == b.0 || a.1 == b.1 {
                    let (ri, rj) = (root(&mut fan, i), root(&mut fan, j));
                    fan[ri] = rj;
                }
            }
        }
        let r0 = root(&mut fan, 0);
        if (1..cs.len()).any(|i| root(&mut fan, i) != r0) && mesh.verts[v].is_finite() {
            pinched.push(mesh.verts[v]);
        }
    }
    if pinched.is_empty() {
        return None;
    }
    let (lo, hi) = extent_ends(&pinched);
    let size = {
        let s = mesh.aabb().size();
        s.x.fmax(s.y).fmax(s.z).fmax(1e-300)
    };
    let place = if (hi - lo).len() <= 1e-9 * size {
        format!("at a point near {}", fmt_point(lo))
    } else {
        format!("along a line from {} to {}", fmt_point(lo), fmt_point(hi))
    };
    Some(format!(
        "the solid touches itself {place}: pieces that meet only at a point or along an edge are not one closed solid; overlap them, or keep them as separate parts in the scene"
    ))
}

/// Looks for a surface sample of `probe` (vertices and face centroids) that is decisively inside
/// (`want_inside`) or outside `container`: on the wanted side and at least 0.1% of the probe's
/// thinnest dimension away from the container's surface, so touching or coincident surfaces
/// never count. Returns the container/probe size ratio when such a sample exists.
fn surface_sample_decisive(container: &PolyMesh, probe: &PolyMesh, want_inside: bool) -> Option<f64> {
    let (bb_c, bb_p) = (container.aabb(), probe.aabb());
    if !bb_c.is_valid() || !bb_p.is_valid() || probe.signed_volume().abs() <= 0.0 || container.signed_volume().abs() <= 0.0 {
        return None;
    }
    let sp = bb_p.size();
    let p_max = sp.x.fmax(sp.y).fmax(sp.z);
    if !p_max.is_finite() || p_max <= 0.0 {
        return None;
    }
    let mut p_min = p_max;
    for d in [sp.x, sp.y, sp.z] {
        if d > p_max * 1e-12 && d < p_min {
            p_min = d;
        }
    }
    // Work in probe-sized coordinates so the ray tolerances are small against the probe.
    let c = bb_p.center();
    let inv = 1.0 / p_min;
    let to_local = |p: Vec3| (p - c) * inv;
    let mut tris: Vec<Tri> = Vec::with_capacity(container.faces.len() * 2);
    for fi in 0..container.faces.len() {
        for [i, j, k] in container.triangulate_face(fi) {
            if let Some(t) = Tri::from_verts(
                to_local(container.verts[i]),
                to_local(container.verts[j]),
                to_local(container.verts[k]),
                0,
                0,
                0,
            ) {
                tris.push(t);
            }
        }
    }
    let bvh = TriBvh::build(&tris);
    let delta = 1e-3;
    let mut near: Vec<u32> = Vec::new();
    let v_stride = (probe.verts.len() / 48).max(1);
    let f_stride = (probe.faces.len() / 48).max(1);
    let samples = probe
        .verts
        .iter()
        .step_by(v_stride)
        .copied()
        .chain((0..probe.faces.len()).step_by(f_stride).filter_map(|fi| {
            // The middle of a face shaped like a U or a ring lies beside it; that of its largest
            // triangle lies on it.
            let corners = |t: [usize; 3]| t.map(|v| probe.verts[v]);
            let area = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).len_sq();
            let [a, b, c] = probe.triangulate_face(fi).into_iter().map(corners).reduce(|x, y| if area(y) > area(x) { y } else { x })?;
            Some((a + b + c) * (1.0 / 3.0))
        }));
    for p in samples {
        if !p.is_finite() {
            continue;
        }
        let q = to_local(p);
        if bvh.point_inside(&tris, q) != want_inside {
            continue;
        }
        bvh.query_aabb(&Aabb { min: q, max: q }, delta, &mut near);
        let clear = near.iter().all(|&ti| {
            let t = &tris[ti as usize];
            (crate::spatial::closest_pt_on_tri(q, t.v[0], t.v[1], t.v[2]) - q).len_sq() > delta * delta
        });
        if clear {
            let sc = bb_c.size();
            return Some(sc.x.fmax(sc.y).fmax(sc.z) / p_min);
        }
    }
    None
}

/// What the kernel divides a pair of operands by, and whether their sizes are far apart.
fn norm_scale(bb_a: &Aabb, bb_b: &Aabb) -> (f64, bool) {
    let ext = bb_a.max.max(bb_b.max) - bb_a.min.min(bb_b.min);
    let scale = ext.x.fmax(ext.y).fmax(ext.z).fmax(1e-9);
    // The kernel's weld/coplanarity tolerances are absolute in normalized space, so they must
    // be small against the smallest operand feature, not against the combined extent: a 2 mm
    // cutter in a 10 m part normalized to the part would fall below them and be dropped whole.
    // When the extents are far apart, normalize to the thinnest operand dimension instead.
    let feature = {
        let floor = scale * 1e-12;
        let mut f = scale;
        for bb in [bb_a, bb_b] {
            let s = bb.size();
            for d in [s.x, s.y, s.z] {
                if d > floor && d < f {
                    f = d;
                }
            }
        }
        f
    };
    let extreme_ratio = scale > BOOL_FEATURE_RATIO * feature;
    let scale = if extreme_ratio {
        (feature * BOOL_FEATURE_RATIO).fmax(scale / BOOL_MAX_NORM_EXTENT)
    } else {
        scale
    };
    (scale, extreme_ratio)
}

fn boolean_op_unchecked(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_name: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let bb_a = a.aabb();
    let bb_b = b.aabb();
    if !bb_a.is_valid() || !bb_b.is_valid() {
        return Ok(match op {
            BoolOp::Union => {
                if bb_a.is_valid() {
                    a.clone()
                } else {
                    b.clone()
                }
            }
            BoolOp::Difference => a.clone(),
            BoolOp::Intersect => PolyMesh::new(),
        });
    }

    let cmin = bb_a.min.min(bb_b.min);
    let cmax = bb_a.max.max(bb_b.max);
    let center = (cmin + cmax) * 0.5;
    let ext = cmax - cmin;
    let scale = ext.x.fmax(ext.y).fmax(ext.z).fmax(1e-9);
    let rel_eps = 1e-5 * scale;

    if !bb_a.overlaps(&bb_b, rel_eps) {
        return Ok(match op {
            BoolOp::Union => {
                let mut out = a.clone();
                out.append_mesh(b);
                out
            }
            BoolOp::Difference => a.clone(),
            BoolOp::Intersect => PolyMesh::new(),
        });
    }

    let (scale, extreme_ratio) = norm_scale(&bb_a, &bb_b);
    // Normalize both operands around their combined AABB center whenever the geometry is far
    // from unit scale, far from the origin, or has an extreme part/tool feature ratio.
    let needs_norm = !(0.25..=8.0).contains(&scale) || center.len() > 1e3 || extreme_ratio;
    let (an_buf, bn_buf);
    let (a_ref, b_ref): (&PolyMesh, &PolyMesh) = if needs_norm {
        let inv_scale = 1.0 / scale;
        let mut an = a.clone();
        for v in &mut an.verts {
            *v = (*v - center) * inv_scale;
        }
        let mut bn = b.clone();
        for v in &mut bn.verts {
            *v = (*v - center) * inv_scale;
        }
        an_buf = an;
        bn_buf = bn;
        (&an_buf, &bn_buf)
    } else {
        (a, b)
    };

    let unnormalize = |mut m: PolyMesh| -> PolyMesh {
        if needs_norm {
            for v in &mut m.verts {
                *v = *v * scale + center;
            }
        }
        m
    };

    let tag_str = b_name.map(|n| format!("bool:{n}"));
    let _keep = KeepVerts::set(&[a_ref, b_ref]);
    let mut at = timing::stage("boolean: read the part");
    let mut prep_a = PreparedCsgA::new(a_ref, b_ref);
    at.next("boolean: split");
    let (mut res, bad0) = prep_a.run(b_ref, op, tag_str.as_deref(), op_id);
    at.next("boolean: check for folds");
    if bad0 == 0 && !res.faces.is_empty() {
        // Closed and oriented is not enough: stitching fragments by distance can fold a face over
        // its neighbour on a busy seam. When two clean operands give a folded result, rebuild it
        // with the exact kernel. If that declines too, the fast result is handed back but recorded
        // as folded (`take_folded_result`), so the op that asked for it warns and strict refuses.
        let forced = FORCE_KERNEL_FAILURE.with(|f| {
            let n = f.get();
            f.set(n.saturating_sub(1));
            n > 0
        });
        let touched = prep_a.touched(&res);
        let folded = forced
            || (check_self_intersections_near(&res, &touched, SELF_INTERSECTION_BUDGET).0 == OverlapCheck::Overlap
                && check_self_intersections(a_ref, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap
                && check_self_intersections(b_ref, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap);
        // A sliver that hangs on the surface by one point comes off (`drop_pinched_slivers`). A
        // point that stays pinched is given to the exact kernel, unless an operand brought it
        // along; where the solids really touch in one point that gives the same answer, and the
        // fast result stands.
        if !folded {
            let mut pinched = pinched_vertices(&res, &touched);
            if !pinched.is_empty() {
                pinched = drop_pinched_slivers(&mut res, pinched);
            }
            if !pinched.is_empty() && pinched_vertices(a_ref, &[]).is_empty() && pinched_vertices(b_ref, &[]).is_empty() {
                if let Some(mut m) = exact::exact_boolean(a_ref, b_ref, op, tag_str.as_deref(), op_id, &prep_a.merged_mats, &prep_a.b_mat_remap) {
                    let mut left = pinched_vertices(&m, &[]);
                    if !left.is_empty() {
                        left = drop_pinched_slivers(&mut m, left);
                    }
                    if left.is_empty() && check_self_intersections(&m, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap {
                        return Ok(unnormalize(m));
                    }
                }
            }
        }
        if folded {
            let exact = if forced {
                None
            } else {
                exact::exact_boolean(a_ref, b_ref, op, tag_str.as_deref(), op_id, &prep_a.merged_mats, &prep_a.b_mat_remap)
            };
            if let Some(m) = exact {
                if check_self_intersections(&m, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap {
                    return Ok(unnormalize(m));
                }
            }
            let at = check_self_intersections_with_witness(&res, SELF_INTERSECTION_BUDGET).1.unwrap_or_else(|| res.aabb().center());
            let at = if needs_norm { at * scale + center } else { at };
            FOLDED_RESULT.with(|f| {
                if f.get().is_none() {
                    f.set(Some(at));
                }
            });
        }
        return Ok(unnormalize(res));
    }
    // A clean empty result is a real answer for cut/intersect (the tool swallows the part, or the
    // operands only touch). Perturbing the tool here would leave a zero-thickness skin behind.
    // `silent_noop_reason` separately rejects an empty result that the geometry contradicts.
    if bad0 == 0 && res.faces.is_empty() && !matches!(op, BoolOp::Union) {
        return Ok(res);
    }

    at.next("boolean: exact kernel");
    // The fast pass left open or unoriented edges: build the result again with exact predicates
    // and shared crossing points (no welding, no tool nudge), before trying nudged tools.
    if let Some(m) = exact::exact_boolean(a_ref, b_ref, op, tag_str.as_deref(), op_id, &prep_a.merged_mats, &prep_a.b_mat_remap) {
        if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
            eprintln!("exact boolean used ({bad0} bad edges on the fast path)");
        }
        // Closed, but a seam the fast pass could not close can still leave faces passing through
        // each other: record that like a folded fast result (`take_folded_result`). The seam lies
        // in the tool's box; faces that do not reach into it are the part's own, so only pairs
        // with a face that does are checked (a whole-part check on a 100k-face part costs seconds).
        let tool = b_ref.aabb();
        let eps = {
            let s = m.aabb().size();
            1e-6 * s.x.fmax(s.y).fmax(s.z)
        };
        let near: Vec<bool> = m
            .faces
            .iter()
            .map(|f| {
                let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
                let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
                for &v in f.verts.iter() {
                    lo = lo.min(m.verts[v]);
                    hi = hi.max(m.verts[v]);
                }
                lo.x <= tool.max.x + eps
                    && hi.x >= tool.min.x - eps
                    && lo.y <= tool.max.y + eps
                    && hi.y >= tool.min.y - eps
                    && lo.z <= tool.max.z + eps
                    && hi.z >= tool.min.z - eps
            })
            .collect();
        let (fold, at) = check_self_intersections_near(&m, &near, SELF_INTERSECTION_BUDGET);
        if fold == OverlapCheck::Overlap
            && check_self_intersections(a_ref, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap
            && check_self_intersections(b_ref, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap
        {
            let at = at.unwrap_or_else(|| m.aabb().center());
            let at = if needs_norm { at * scale + center } else { at };
            FOLDED_RESULT.with(|f| {
                if f.get().is_none() {
                    f.set(Some(at));
                }
            });
        }
        return Ok(unnormalize(m));
    }

    // Deterministic perturbation retry on grazing curved seams (only reached when exact pass has bad/unoriented edges)
    let perturbations = [
        (Vec3::new(1.37e-5, -2.11e-5, 1.73e-5), 1.0 + 1.9e-5, (0.0, 0.0, 0.0)),
        (Vec3::new(-2.91e-5, 1.63e-5, -1.49e-5), 1.0 - 2.3e-5, (0.0, 0.0, 0.0)),
        (Vec3::new(3.13e-5, 2.71e-5, -2.29e-5), 1.0 + 3.7e-5, (0.013, -0.017, 0.011)),
        (Vec3::new(-4.19e-5, -3.53e-5, 2.81e-5), 1.0 - 4.1e-5, (-0.019, 0.014, -0.016)),
    ];
    let mut best = res;
    let mut best_bad = bad0;
    let c = b_ref.aabb().center();
    let mut bp = b_ref.clone();

    for (shift, sc, (rx, ry, rz)) in perturbations {
        let rot = if rx != 0.0 || ry != 0.0 || rz != 0.0 {
            Some(Vec3::euler_xyz_deg_matrix(rx, ry, rz))
        } else {
            None
        };
        for (dst, &src) in bp.verts.iter_mut().zip(&b_ref.verts) {
            let mut rel = (src - c) * sc;
            if let Some(ref m) = rot {
                rel = rel.mul_mat3(m);
            }
            *dst = c + rel + shift;
        }
        let (cand, bad) = prep_a.run(&bp, op, tag_str.as_deref(), op_id);
        if bad == 0 && !cand.faces.is_empty() {
            // The tool was nudged by up to ~1e-4 of its size. A cut/intersect result no thicker
            // than that nudge is the nudge itself (coincident or merely touching operands), not
            // geometry: the true result is empty.
            if !matches!(op, BoolOp::Union) {
                let area: f64 = (0..cand.faces.len()).map(|fi| cand.face_area(fi)).sum();
                let bs = bp.aabb().size();
                let b_ext = bs.x.fmax(bs.y).fmax(bs.z);
                let thickness = 2.0 * cand.signed_volume().abs() / area.fmax(1e-300);
                if thickness < 5e-4 * b_ext + 1e-4 {
                    return Ok(PolyMesh::new());
                }
            }
            // The candidate stands on the nudged tool. Put every point back on the operands' true
            // surfaces; a result that only closed because of the nudge (a neck where the parts
            // meet along an edge, a sliver) collapses there and is refused, so nothing accepted
            // keeps the nudged positions.
            let to_world = |p: Vec3| if needs_norm { p * scale + center } else { p };
            return match snap_back_to_operands(&cand, a_ref, b_ref, &bp) {
                SnapBack::Done(m) => Ok(unnormalize(*m)),
                SnapBack::Contact(lo, hi) => Err(edge_contact_message(op, to_world(lo), to_world(hi))),
                SnapBack::Crossing(at) => {
                    let at = to_world(at);
                    Err(format!(
                        "{}: the surfaces meet almost tangentially near ({:.4}, {:.4}, {:.4}) and the result can only be closed by moving the tool; overlap the parts by a visible amount or leave a gap",
                        op_word(op),
                        at.x,
                        at.y,
                        at.z
                    ))
                }
            };
        }
        if bad < best_bad {
            best_bad = bad;
            best = cand;
        }
    }

    Ok(unnormalize(best))
}

fn op_word(op: BoolOp) -> &'static str {
    match op {
        BoolOp::Union => "add",
        BoolOp::Difference => "cut",
        BoolOp::Intersect => "intersect",
    }
}

/// The refusal of a result that would touch itself along an edge (or at a point) from `lo` to `hi`.
/// `(x, y, z)` with 4 decimals, never "-0.0000".
fn fmt_point(p: Vec3) -> String {
    let c = |v: f64| {
        let t = format!("{v:.4}");
        if t == "-0.0000" { "0.0000".to_string() } else { t }
    };
    format!("({}, {}, {})", c(p.x), c(p.y), c(p.z))
}

fn edge_contact_message(op: BoolOp, lo: Vec3, hi: Vec3) -> String {
    let span = (hi - lo).len();
    let size = lo.len().fmax(hi.len()).fmax(1.0);
    let place = if span <= 1e-6 * size {
        format!("at a point near {}", fmt_point((lo + hi) * 0.5))
    } else {
        format!("along an edge from {} to {}", fmt_point(lo), fmt_point(hi))
    };
    match op {
        BoolOp::Union => format!(
            "add: the parts meet {place} without overlapping there, so the result cannot be one closed solid; overlap them (move one into the other) or keep them as separate parts in the scene"
        ),
        BoolOp::Difference => format!(
            "cut: what remains would touch itself {place}, which is not one closed solid; make the tools overlap each other there, or leave material between them"
        ),
        BoolOp::Intersect => format!(
            "intersect: the common part would touch itself {place}, which is not one closed solid; make the operands overlap more there, or keep the pieces as separate parts"
        ),
    }
}

/// What [`snap_back_to_operands`] made of a result built on a nudged tool.
enum SnapBack {
    /// Every point on the true surfaces, nothing collapsed, nothing crossing.
    Done(Box<PolyMesh>),
    /// Points or faces collapsed between these corners: the result touches itself there.
    Contact(Vec3, Vec3),
    /// Faces cross (or a point could not be put back) near this point.
    Crossing(Vec3),
}

/// Moves a result built on `bp` (a nudged copy of `b`: same faces, points scaled, turned and
/// moved by a few 1e-5) back onto the true surfaces of `a` and `b`. Each face of the result lies
/// on a triangle of `a` (never moved) or of `bp`; a point takes the planes of the source triangles
/// of its faces (those of `bp` by their twin in `b`) and moves to the nearest point on all of
/// them: a corner of `a` stays, a corner of the tool goes back to its true place, a point on a
/// seam goes to the seam of the true surfaces.
fn snap_back_to_operands(cand: &PolyMesh, a: &PolyMesh, b: &PolyMesh, bp: &PolyMesh) -> SnapBack {
    use crate::bvh::TriBvh;
    let fallback = cand.aabb().center();
    let (bvh_a, bvh_b, bvh_bp) = (TriBvh::build(a), TriBvh::build(b), TriBvh::build(bp));
    if bvh_b.tris().len() != bvh_bp.tris().len() {
        return SnapBack::Crossing(fallback);
    }
    // How far the nudge moved the tool: a feature far below it is the nudge's own.
    let disp = b.verts.iter().zip(&bp.verts).map(|(p, q)| (*p - *q).len()).fold(0.0f64, f64::fmax);
    if disp.is_nan() || disp <= 0.0 {
        return SnapBack::Done(Box::new(cand.clone()));
    }
    let tiny = 1e-2 * disp;
    // Source plane and side of every face: (normal, offset, from the tool).
    let mut planes: Vec<(Vec3, f64, bool)> = Vec::with_capacity(cand.faces.len());
    for fi in 0..cand.faces.len() {
        let tris = cand.triangulate_face(fi);
        let Some(&[i, j, k]) = tris.first() else {
            return SnapBack::Crossing(fallback);
        };
        let q = (cand.verts[i] + cand.verts[j] + cand.verts[k]) * (1.0 / 3.0);
        let ha = bvh_a.closest_point(q);
        let hb = bvh_bp.closest_point(q);
        let da = ha.map_or(f64::INFINITY, |h| h.dist);
        let db = hb.map_or(f64::INFINITY, |h| h.dist);
        // The fast kernel welds points of both operands on a seam, so faces of `a` may have moved
        // by about the nudge too: the nearer operand within a few nudges is the source.
        let tri = match (ha, hb) {
            (Some(h), _) if da <= db && da <= 4.0 * disp => (bvh_a.tris()[h.tri_idx], false),
            (_, Some(h)) if db <= 4.0 * disp => (bvh_b.tris()[h.tri_idx], true),
            _ => return SnapBack::Crossing(q),
        };
        let n = tri.0.normal;
        planes.push((n, n.dot(tri.0.v0), tri.1));
    }
    let mut vert_faces: Vec<SmallVec<[usize; 8]>> = vec![SmallVec::new(); cand.verts.len()];
    for (fi, f) in cand.faces.iter().enumerate() {
        for &v in f.verts.iter() {
            if !vert_faces[v].contains(&fi) {
                vert_faces[v].push(fi);
            }
        }
    }
    let mut out = cand.clone();
    for (v, faces) in vert_faces.iter().enumerate() {
        if faces.is_empty() {
            continue;
        }
        let p = cand.verts[v];
        let all_b = faces.iter().all(|&f| planes[f].2);
        // A point only on the tool starts from its twin on the true tool (same barycentric
        // place on the twin triangle), any other point from where it is.
        let p0 = if all_b {
            match bvh_bp.closest_point(p) {
                Some(h) => {
                    let (s, t) = (&bvh_bp.tris()[h.tri_idx], &bvh_b.tris()[h.tri_idx]);
                    let w = barycentric(p, s.v0, s.v1, s.v2);
                    t.v0 * w[0] + t.v1 * w[1] + t.v2 * w[2]
                }
                None => p,
            }
        } else {
            p
        };
        let pl: SmallVec<[(Vec3, f64); 8]> = faces.iter().map(|&f| (planes[f].0, planes[f].1)).collect();
        match project_onto_planes(p0, &pl, tiny) {
            Some(x) if (x - p).len() <= 4.0 * disp + tiny => out.verts[v] = x,
            _ => return SnapBack::Crossing(p),
        }
    }
    // Collapsed features: an edge, a face's height or the gap between two points that the nudge
    // had opened (above `tiny` on the candidate) and that closes on the true surfaces; the points
    // of the closed edges and gaps name the place. The result
    // touches itself there. Features that were already that small (the flat triangles that patch
    // a T-junction) say nothing.
    let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut closed: Vec<Vec3> = Vec::new();
    let mut hit = |p: Vec3| {
        lo = lo.min(p);
        hi = hi.max(p);
        closed.push(p);
    };
    // A face that flattens marks a contact too, but its far corner is not on it: its corners only
    // name the place when no edge or pair of points closed.
    let mut flat = Aabb::empty();
    let height = |m: &PolyMesh, fi: usize| {
        let f = &m.faces[fi];
        let n = f.verts.len();
        let longest = (0..n).map(|e| (m.verts[f.verts[(e + 1) % n]] - m.verts[f.verts[e]]).len()).fold(0.0f64, f64::fmax);
        if longest > 0.0 {
            2.0 * m.face_area(fi) / longest
        } else {
            0.0
        }
    };
    for fi in 0..out.faces.len() {
        let f = &out.faces[fi];
        let n = f.verts.len();
        for e in 0..n {
            let (i, j) = (f.verts[e], f.verts[(e + 1) % n]);
            if (out.verts[j] - out.verts[i]).len() <= tiny && (cand.verts[j] - cand.verts[i]).len() > tiny {
                hit(out.verts[i]);
                hit(out.verts[j]);
            }
        }
        if height(&out, fi) <= tiny && height(cand, fi) > tiny {
            for &v in f.verts.iter() {
                flat.include(out.verts[v]);
            }
        }
    }
    let mut order: Vec<usize> = (0..out.verts.len()).filter(|&v| !vert_faces[v].is_empty()).collect();
    order.sort_by(|&i, &j| out.verts[i].x.total_cmp(&out.verts[j].x));
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if out.verts[j].x - out.verts[i].x > tiny {
                break;
            }
            if (out.verts[j] - out.verts[i]).len() <= tiny && (cand.verts[j] - cand.verts[i]).len() > tiny {
                hit(out.verts[i]);
            }
        }
    }
    if lo.x.is_finite() {
        let (lo, hi) = contact_extent(a, b, &bvh_a, &bvh_b, &closed, tiny).unwrap_or_else(|| extent_ends(&closed));
        return SnapBack::Contact(lo, hi);
    }
    if flat.is_valid() {
        return SnapBack::Contact(flat.min, flat.max);
    }
    let (fold, at) = check_self_intersections_with_witness(&out, SELF_INTERSECTION_BUDGET);
    if fold == OverlapCheck::Overlap {
        return SnapBack::Crossing(at.unwrap_or(fallback));
    }
    SnapBack::Done(Box::new(out))
}

/// The whole contact the closed points `closed` belong to: the edges of either operand that lie
/// on the other's surface (a nudge often closes only one end of a touching edge), joined at their
/// ends, taking the groups that pass through a closed point. `None` when no such edge does.
fn contact_extent(a: &PolyMesh, b: &PolyMesh, bvh_a: &crate::bvh::TriBvh, bvh_b: &crate::bvh::TriBvh, closed: &[Vec3], tiny: f64) -> Option<(Vec3, Vec3)> {
    let on = |bvh: &crate::bvh::TriBvh, p: Vec3| bvh.closest_point(p).is_some_and(|h| h.dist <= tiny);
    let mut segs: Vec<(Vec3, Vec3)> = Vec::new();
    for (m, other) in [(a, bvh_b), (b, bvh_a)] {
        let mut seen: HashSet<(usize, usize)> = HashSet::default();
        for f in &m.faces {
            let n = f.verts.len();
            for e in 0..n {
                let (i, j) = (f.verts[e], f.verts[(e + 1) % n]);
                if !seen.insert((i.min(j), i.max(j))) {
                    continue;
                }
                let (p, q) = (m.verts[i], m.verts[j]);
                if on(other, p) && on(other, q) && on(other, (p + q) * 0.5) {
                    segs.push((p, q));
                }
            }
        }
        if segs.len() > 4096 {
            return None;
        }
    }
    let near_seg = |x: Vec3, (p, q): (Vec3, Vec3)| {
        let d = q - p;
        let t = if d.len_sq() > 0.0 { ((x - p).dot(d) / d.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
        (p + d * t - x).len() <= tiny
    };
    // Grow from the edges through a closed point to every edge sharing an end with the group.
    let mut take: Vec<bool> = segs.iter().map(|&s| closed.iter().any(|&x| near_seg(x, s))).collect();
    if !take.iter().any(|&t| t) {
        return None;
    }
    loop {
        let mut grew = false;
        for i in 0..segs.len() {
            if take[i] {
                continue;
            }
            let (p, q) = segs[i];
            let joins = (0..segs.len()).any(|j| take[j] && [segs[j].0, segs[j].1].iter().any(|&e| (e - p).len() <= tiny || (e - q).len() <= tiny));
            if joins {
                take[i] = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let pts: Vec<Vec3> = segs.iter().zip(&take).filter(|(_, &t)| t).flat_map(|(s, _)| [s.0, s.1]).collect();
    Some(extent_ends(&pts))
}

/// The two ends of a set of points: the point farthest from the first, and the point farthest
/// from that one (the ends of a segment, not the corners of a box around a slanted one).
fn extent_ends(pts: &[Vec3]) -> (Vec3, Vec3) {
    let Some(&first) = pts.first() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    let far = |from: Vec3| pts.iter().copied().fold(from, |best, p| if (p - from).len_sq() > (best - from).len_sq() { p } else { best });
    let e0 = far(first);
    let e1 = far(e0);
    // Lexicographic order, so the message reads from the lower end.
    if (e0.x, e0.y, e0.z) <= (e1.x, e1.y, e1.z) {
        (e0, e1)
    } else {
        (e1, e0)
    }
}

/// Barycentric weights of `p` (projected) in triangle `a b c`.
fn barycentric(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f64; 3] {
    let (e0, e1, e2) = (b - a, c - a, p - a);
    let (d00, d01, d11) = (e0.dot(e0), e0.dot(e1), e1.dot(e1));
    let (d20, d21) = (e2.dot(e0), e2.dot(e1));
    let den = d00 * d11 - d01 * d01;
    if den.abs() <= f64::MIN_POSITIVE {
        return [1.0, 0.0, 0.0];
    }
    let v = (d11 * d20 - d01 * d21) / den;
    let w = (d00 * d21 - d01 * d20) / den;
    [1.0 - v - w, v, w]
}

/// The point nearest `p0` on every plane `n . x = d` of `planes` (normals of unit length), or
/// `None` when they have no common point within `tol`.
fn project_onto_planes(p0: Vec3, planes: &[(Vec3, f64)], tol: f64) -> Option<Vec3> {
    // Independent normals (Gram-Schmidt; nearly parallel ones only have to agree at the end).
    let mut basis: SmallVec<[Vec3; 3]> = SmallVec::new();
    let mut pick: SmallVec<[usize; 3]> = SmallVec::new();
    for (i, &(n, _)) in planes.iter().enumerate() {
        let mut r = n;
        for e in &basis {
            r = r - *e * r.dot(*e);
        }
        let l = r.len();
        if l > 1e-3 {
            basis.push(r * (1.0 / l));
            pick.push(i);
            if basis.len() == 3 {
                break;
            }
        }
    }
    // x = p0 + sum(lambda_i n_i) with n_j . x = d_j: G lambda = d - N p0, G = N N^T (k <= 3).
    let k = pick.len();
    let mut g = [[0.0f64; 4]; 3];
    for r in 0..k {
        let (nr, dr) = planes[pick[r]];
        for c in 0..k {
            g[r][c] = nr.dot(planes[pick[c]].0);
        }
        g[r][3] = dr - nr.dot(p0);
    }
    for col in 0..k {
        let piv = (col..k).max_by(|&i, &j| g[i][col].abs().total_cmp(&g[j][col].abs()))?;
        g.swap(col, piv);
        if g[col][col].abs() < 1e-12 {
            return None;
        }
        for r in 0..k {
            if r != col {
                let f = g[r][col] / g[col][col];
                let piv_row = g[col];
                for (v, &pv) in g[r].iter_mut().zip(&piv_row).skip(col) {
                    *v -= f * pv;
                }
            }
        }
    }
    let mut x = p0;
    for r in 0..k {
        x += planes[pick[r]].0 * (g[r][3] / g[r][r]);
    }
    planes.iter().all(|&(n, d)| (n.dot(x) - d).abs() <= tol).then_some(x)
}

thread_local! {
    /// Where a boolean last handed back a folded result (both kernels failed), until taken.
    static FOLDED_RESULT: std::cell::Cell<Option<Vec3>> = const { std::cell::Cell::new(None) };
    /// Test switch: how many more fast results to treat as folded, with the exact kernel declining.
    static FORCE_KERNEL_FAILURE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Takes the place where a boolean on this thread handed back a result whose faces pass through
/// each other, since the last call: the fast kernel folded a face and the exact kernel could not
/// rebuild it, or the fast kernel left open edges and the exact rebuild folded. The result is
/// still returned (every edge closed), so the caller must say so; a strict caller refuses it.
pub fn take_folded_result() -> Option<Vec3> {
    FOLDED_RESULT.with(|f| f.take())
}

/// Puts back a place taken with [`take_folded_result`]: an op that runs another op inside it
/// takes its own record before the inner op and gives it back afterwards, so each op reports only
/// the booleans it ran itself.
#[doc(hidden)]
pub fn restore_folded_result(at: Vec3) {
    FOLDED_RESULT.with(|f| f.set(Some(at)));
}

/// Test switch for the path above: the next `n` booleans on this thread that reach the fold check
/// treat their fast result as folded and their exact rebuild as failed (0 turns it off). Not for
/// modelling: neither the language nor the MCP tools can reach it.
#[doc(hidden)]
pub fn force_kernel_failure_for_tests(n: u32) {
    FORCE_KERNEL_FAILURE.with(|f| f.set(n));
}

/// Apply a pairwise-disjoint group of tools in one batch, automatically falling back to
/// binary-split sub-batches (down to sequential cuts) if the combined batch yields any bad edges.
fn apply_disjoint_group(
    a: &PolyMesh,
    group: &[&PolyMesh],
    op: BoolOp,
    b_name: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if group.is_empty() {
        return Ok(a.clone());
    }
    if group.len() == 1 {
        return boolean_op(a, group[0], op, b_name, op_id);
    }
    let mut merged = group[0].clone();
    for t in &group[1..] {
        merged.append_mesh(t);
    }
    if let Ok(cand) = boolean_op(a, &merged, op, b_name, op_id) {
        if count_bad_or_unoriented_edges(&cand) == 0 && !cand.faces.is_empty() {
            return Ok(cand);
        }
    }
    // Automatic binary-split fallback so multi-hole batches never fail when sequential cuts pass!
    let mid = group.len() / 2;
    let left = apply_disjoint_group(a, &group[..mid], op, b_name, op_id)?;
    apply_disjoint_group(&left, &group[mid..], op, b_name, op_id)
}

/// `0..n` as it stands up to `keep` entries; a longer list in golden-ratio steps, so that any run of
/// neighbours in the answer lies spread over the whole list.
fn scattered_order(n: usize, keep: usize) -> Vec<usize> {
    if n <= keep {
        return (0..n).collect();
    }
    let gcd = |mut a: usize, mut b: usize| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let mut step = n * 618 / 1000;
    while gcd(step, n) != 1 {
        step += 1;
    }
    (0..n).map(|k| k * step % n).collect()
}

/// Batch boolean of `a` with multiple tool meshes.
/// Pairwise-disjoint tools are chunked (up to 4 tools / 256 faces per pass) into fast BVH boolean
/// passes with automatic binary-split fallback on any grazing seam, while overlapping tools run sequentially.
pub fn boolean_batch(
    a: &PolyMesh,
    tools: &[PolyMesh],
    op: BoolOp,
    b_name: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if tools.is_empty() {
        return Ok(a.clone());
    }
    if tools.len() == 1 {
        return boolean_op(a, &tools[0], op, b_name, op_id);
    }
    if op == BoolOp::Intersect {
        let mut acc = a.clone();
        for t in tools {
            acc = boolean_op(&acc, t, op, b_name, op_id)?;
        }
        return Ok(acc);
    }
    // Partition tools into bounded pairwise-disjoint batches (keeps 4-hole flanges in 1 pass
    // while preventing 8-20+ hole rows from shattering 2 giant plate triangles with 500+ planes).
    // Every pass walks the whole part, so a long list takes bigger passes once the first ones have
    // cut the plate small: its tools are taken in a scattered order, which makes them meet
    // different faces. Lists of up to 64 tools keep the passes of four.
    const MAX_BATCH_TOOLS: usize = 4;
    const MAX_BATCH_FACES: usize = 256;
    const SMALL_PASSES: usize = 16;
    let visit: Vec<usize> = scattered_order(tools.len(), SMALL_PASSES * MAX_BATCH_TOOLS);
    let target_scale = a.aabb().size().len().fmax(1e-6);
    let disj_eps = (1e-4_f64).fmin(1e-4 * target_scale);
    let bbs: Vec<Aabb> = tools.iter().map(|t| t.aabb()).collect();
    let mut used = vec![false; tools.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (k, &i) in visit.iter().enumerate() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let grow = if groups.len() < SMALL_PASSES { 1 } else { 4 };
        let mut group: Vec<usize> = vec![i];
        let mut group_faces = tools[i].faces.len();
        let mut batch_bbs = vec![bbs[i]];
        let mut group_bb = bbs[i];
        let mut min_tool_dim = bbs[i].size().len();
        for &j in &visit[k + 1..] {
            if used[j] || group.len() >= MAX_BATCH_TOOLS * grow {
                continue;
            }
            if group_faces + tools[j].faces.len() > MAX_BATCH_FACES * grow {
                continue;
            }
            if !batch_bbs.iter().any(|bb| bb.overlaps(&bbs[j], disj_eps)) {
                let mut next_bb = group_bb;
                next_bb.include(bbs[j].min);
                next_bb.include(bbs[j].max);
                let next_min = min_tool_dim.fmin(bbs[j].size().len());
                // Avoid merging tiny tools across a huge span that would defeat extreme_ratio normalization.
                if next_min < 0.04 * next_bb.size().len() {
                    continue;
                }
                group.push(j);
                group_faces += tools[j].faces.len();
                batch_bbs.push(bbs[j]);
                group_bb = next_bb;
                min_tool_dim = next_min;
                used[j] = true;
            }
        }
        groups.push(group);
    }
    if let [group] = groups.as_slice() {
        let group: Vec<&PolyMesh> = group.iter().map(|&i| &tools[i]).collect();
        return apply_disjoint_group(a, &group, op, b_name, op_id);
    }
    // Several passes: every pass runs on the stamped operands (each tool its own side) and the
    // polygons are restored once, after the last pass, so the faces the cuts pierce are laid out as
    // after one cut with all the tools, whatever the order of the tools and the passes.
    let (sa, la) = crate::face_restore::stamp_sources(a, 0);
    let stamped: Vec<(PolyMesh, Vec<u64>)> = tools
        .iter()
        .enumerate()
        .map(|(i, t)| crate::face_restore::stamp_sources(t, i as u32 + 1))
        .collect();
    let mut acc = sa;
    for group in &groups {
        let group: Vec<&PolyMesh> = group.iter().map(|&i| &stamped[i].0).collect();
        acc = apply_disjoint_group_stamped(&acc, &group, op, b_name, op_id)?;
    }
    let _timed = crate::timing::stage("boolean: lay out the cut faces");
    let mut sides: Vec<(&PolyMesh, &[u64])> = vec![(a, la.as_slice())];
    sides.extend(tools.iter().zip(&stamped).map(|(t, (_, l))| (t, l.as_slice())));
    Ok(crate::face_restore::finish_sources(acc, &sides))
}

/// [`apply_disjoint_group`] on operands stamped with [`crate::face_restore::stamp_sources`]: the
/// result keeps the kernel's triangles and their stamps, for [`boolean_batch`] to restore once.
fn apply_disjoint_group_stamped(
    a: &PolyMesh,
    group: &[&PolyMesh],
    op: BoolOp,
    b_name: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if group.is_empty() {
        return Ok(a.clone());
    }
    if group.len() == 1 {
        return boolean_op_stamped(a, group[0], op, b_name, op_id);
    }
    let mut merged = group[0].clone();
    for t in &group[1..] {
        merged.append_mesh(t);
    }
    if let Ok(cand) = boolean_op_stamped(a, &merged, op, b_name, op_id) {
        if count_bad_or_unoriented_edges(&cand) == 0 && !cand.faces.is_empty() {
            return Ok(cand);
        }
    }
    let mid = group.len() / 2;
    let left = apply_disjoint_group_stamped(a, &group[..mid], op, b_name, op_id)?;
    apply_disjoint_group_stamped(&left, &group[mid..], op, b_name, op_id)
}

/// One boolean of stamped operands, without the polygon restore. The kernel looks the source
/// planes up by stamp, so `a`'s faces (an earlier pass's triangles) are put in stamp order first.
fn boolean_op_stamped(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_name: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let sorted;
    let a = if a.faces.windows(2).all(|w| w[0].lineage <= w[1].lineage) {
        a
    } else {
        let mut c = a.clone();
        c.faces.sort_by_key(|f| f.lineage);
        sorted = c;
        &sorted
    };
    let res = boolean_op_unchecked(a, b, op, b_name, op_id)?;
    if let Some(msg) = silent_noop_reason(a, b, op, &res) {
        return Err(msg);
    }
    Ok(res)
}

#[inline]
fn clip_poly_2d_halfplane(
    poly: &[(f64, f64)],
    a: (f64, f64),
    b: (f64, f64),
) -> SmallVec<[(f64, f64); 8]> {
    let mut out: SmallVec<[(f64, f64); 8]> = SmallVec::new();
    let n = poly.len();
    if n == 0 {
        return out;
    }
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let side = |p: (f64, f64)| -> f64 { dx * (p.1 - a.1) - dy * (p.0 - a.0) };
    let mut prev = poly[n - 1];
    let mut prev_s = side(prev);
    for &curr in poly {
        let curr_s = side(curr);
        let prev_in = prev_s >= 0.0;
        let curr_in = curr_s >= 0.0;
        if curr_in {
            if !prev_in {
                let denom = prev_s - curr_s;
                if denom.abs() > 1e-18 {
                    let t = prev_s / denom;
                    out.push((prev.0 + (curr.0 - prev.0) * t, prev.1 + (curr.1 - prev.1) * t));
                }
            }
            out.push(curr);
        } else if prev_in {
            let denom = prev_s - curr_s;
            if denom.abs() > 1e-18 {
                let t = prev_s / denom;
                out.push((prev.0 + (curr.0 - prev.0) * t, prev.1 + (curr.1 - prev.1) * t));
            }
        }
        prev = curr;
        prev_s = curr_s;
    }
    out
}

fn coplanar_tris_overlap_area(a: &[Vec3; 3], b: &[Vec3; 3], n: Vec3) -> f64 {
    let drop_axis = if n.x.abs() >= n.y.abs() && n.x.abs() >= n.z.abs() {
        0
    } else if n.y.abs() >= n.z.abs() {
        1
    } else {
        2
    };
    let proj = |p: Vec3| -> (f64, f64) {
        match drop_axis {
            0 => (p.y, p.z),
            1 => (p.z, p.x),
            _ => (p.x, p.y),
        }
    };
    let mut pa = [proj(a[0]), proj(a[1]), proj(a[2])];
    let mut pb = [proj(b[0]), proj(b[1]), proj(b[2])];
    let cross2 = |p0: (f64, f64), p1: (f64, f64), p2: (f64, f64)| -> f64 {
        (p1.0 - p0.0) * (p2.1 - p0.1) - (p1.1 - p0.1) * (p2.0 - p0.0)
    };
    if cross2(pa[0], pa[1], pa[2]) < 0.0 {
        pa.swap(1, 2);
    }
    if cross2(pb[0], pb[1], pb[2]) < 0.0 {
        pb.swap(1, 2);
    }
    let mut poly: SmallVec<[(f64, f64); 8]> = SmallVec::from_slice(&pa);
    for i in 0..3 {
        poly = clip_poly_2d_halfplane(&poly, pb[i], pb[(i + 1) % 3]);
        if poly.len() < 3 {
            return 0.0;
        }
    }
    let mut area2 = 0.0;
    for i in 0..poly.len() {
        let p0 = poly[i];
        let p1 = poly[(i + 1) % poly.len()];
        area2 += p0.0 * p1.1 - p1.0 * p0.1;
    }
    0.5 * area2.abs()
}

fn tri_plane_overlap_interval(tri: &[Vec3; 3], dists: [f64; 3], line_dir: Vec3, eps: f64) -> Option<(f64, f64)> {
    let mut tmin = f64::INFINITY;
    let mut tmax = f64::NEG_INFINITY;
    let mut count = 0usize;
    for k in 0..3 {
        if dists[k].abs() <= eps {
            let t = tri[k].dot(line_dir);
            tmin = tmin.fmin(t);
            tmax = tmax.fmax(t);
            count += 1;
        }
        let kn = (k + 1) % 3;
        if (dists[k] > eps && dists[kn] < -eps) || (dists[k] < -eps && dists[kn] > eps) {
            let frac = dists[k] / (dists[k] - dists[kn]);
            let p = tri[k] + (tri[kn] - tri[k]) * frac;
            let t = p.dot(line_dir);
            tmin = tmin.fmin(t);
            tmax = tmax.fmax(t);
            count += 1;
        }
    }
    if count > 0 {
        Some((tmin, tmax))
    } else {
        None
    }
}

fn tris_overlap_3d(a: &Tri, b: &Tri, scale: f64) -> bool {
    let s = scale.fmax(1e-9);
    let plane_eps = 1e-7 * s;
    let da = [
        b.normal.dot(a.v[0]) - b.w,
        b.normal.dot(a.v[1]) - b.w,
        b.normal.dot(a.v[2]) - b.w,
    ];
    if (da[0] > plane_eps && da[1] > plane_eps && da[2] > plane_eps)
        || (da[0] < -plane_eps && da[1] < -plane_eps && da[2] < -plane_eps)
    {
        return false;
    }
    let db = [
        a.normal.dot(b.v[0]) - a.w,
        a.normal.dot(b.v[1]) - a.w,
        a.normal.dot(b.v[2]) - a.w,
    ];
    if (db[0] > plane_eps && db[1] > plane_eps && db[2] > plane_eps)
        || (db[0] < -plane_eps && db[1] < -plane_eps && db[2] < -plane_eps)
    {
        return false;
    }
    let line_dir = a.normal.cross(b.normal);
    if line_dir.len_sq() < 1e-6 {
        // Parallel or nearly parallel planes: only count as overlapping if genuinely coplanar
        // and their 2D projections share positive area.
        if da.iter().any(|d| d.abs() > plane_eps) || db.iter().any(|d| d.abs() > plane_eps) {
            return false;
        }
        let area = coplanar_tris_overlap_area(&a.v, &b.v, a.normal);
        let area_eps = 1e-10 * s * s;
        return area > area_eps;
    }
    // Non-parallel planes: a triangle strictly on one side of the other's plane cannot intersect it.
    if (da[0] > 0.0 && da[1] > 0.0 && da[2] > 0.0)
        || (da[0] < 0.0 && da[1] < 0.0 && da[2] < 0.0)
        || (db[0] > 0.0 && db[1] > 0.0 && db[2] > 0.0)
        || (db[0] < 0.0 && db[1] < 0.0 && db[2] < 0.0)
    {
        return false;
    }
    let d = line_dir.normalized();
    let exact_eps = 1e-12 * s;
    let Some((ta0, ta1)) = tri_plane_overlap_interval(&a.v, da, d, exact_eps) else {
        return false;
    };
    let Some((tb0, tb1)) = tri_plane_overlap_interval(&b.v, db, d, exact_eps) else {
        return false;
    };
    ta0.fmax(tb0) < ta1.fmin(tb1) - plane_eps
}

/// Fast per-component AABB + BVH inter-shell overlap check for multi-component meshes.
/// Zero cost for single-component meshes; cleanly permits valid negative-volume inner cavities
/// (e.g. closed `shell(..., open_top=false)`) whose triangles do not intersect the outer shell.
pub fn has_overlapping_components(mesh: &PolyMesh) -> bool {
    check_overlapping_components(mesh) == OverlapCheck::Overlap
}

/// Multi-shell overlap check in near-linear time: shells are labelled by union-find, then a
/// single triangle BVH finds candidate pairs across shells. A work budget bounds pathological
/// layouts; when it runs out the result is `Unverified` instead of a multi-minute stall.
pub fn check_overlapping_components(mesh: &PolyMesh) -> OverlapCheck {
    overlap_check_work(mesh).0
}

/// [`check_overlapping_components`] and the work it did: candidate triangle pairs and BVH visits
/// over all its passes, the unit of its budget. Tests bound this instead of a wall-clock time.
#[doc(hidden)]
pub fn overlap_check_work(mesh: &PolyMesh) -> (OverlapCheck, u64) {
    let mut spent = 0u64;
    let r = overlap_check_counted(mesh, &mut spent);
    (r, spent)
}

fn overlap_check_counted(mesh: &PolyMesh, spent: &mut u64) -> OverlapCheck {
    let n_faces = mesh.faces.len();
    if n_faces < 2 {
        return OverlapCheck::Clear;
    }

    // 1. Sort-based face-edge Union-Find to partition connected shell components
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(n_faces * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        let fi32 = fi as u32;
        for i in 0..n {
            let u = f.verts[i];
            let v = f.verts[(i + 1) % n];
            if u != v {
                let (a, b) = if u < v { (u as u32, v as u32) } else { (v as u32, u as u32) };
                edges.push((a, b, fi32));
            }
        }
    }
    edges.sort_unstable_by_key(|&(a, b, _)| ((a as u64) << 32) | (b as u64));

    let mut parent: Vec<u32> = (0..n_faces as u32).collect();
    let find = |parent: &mut [u32], mut x: u32| -> u32 {
        while parent[x as usize] != x {
            let gp = parent[parent[x as usize] as usize];
            parent[x as usize] = gp;
            x = gp;
        }
        x
    };
    let mut i = 0;
    let m = edges.len();
    while i < m {
        let (u, v, f0) = edges[i];
        let mut j = i + 1;
        while j < m && edges[j].0 == u && edges[j].1 == v {
            let ra = find(&mut parent, f0);
            let rb = find(&mut parent, edges[j].2);
            if ra != rb {
                parent[rb as usize] = ra;
            }
            j += 1;
        }
        i = j;
    }

    let mut root_to_cid = vec![u32::MAX; n_faces];
    let mut comp_faces: Vec<Vec<usize>> = Vec::new();
    for fi in 0..n_faces {
        let r = find(&mut parent, fi as u32) as usize;
        if root_to_cid[r] == u32::MAX {
            root_to_cid[r] = comp_faces.len() as u32;
            comp_faces.push(Vec::new());
        }
        comp_faces[root_to_cid[r] as usize].push(fi);
    }

    let nc = comp_faces.len();
    if nc <= 1 {
        return OverlapCheck::Clear;
    }

    // 2. Per-component scale-invariant signed compactness (vol / area^1.5) and global bounds.
    //    Computing per component in local normalized coordinates prevents micro-scale underflow,
    //    macro-scale overflow, and distant-origin precision loss.
    let mut comp_vols: Vec<f64> = Vec::with_capacity(nc);
    let mut global_bb = Aabb::empty();
    for c_faces in &comp_faces {
        let mut comp_bb = Aabb::empty();
        for &fi in c_faces {
            for &vi in &mesh.faces[fi].verts {
                let p = mesh.verts[vi];
                comp_bb.include(p);
                global_bb.include(p);
            }
        }
        if !comp_bb.is_valid() {
            comp_vols.push(0.0);
            continue;
        }
        let c_ext = comp_bb.size().x.fmax(comp_bb.size().y).fmax(comp_bb.size().z);
        if !c_ext.is_finite() || c_ext <= 0.0 {
            comp_vols.push(0.0);
            continue;
        }
        let c_orig = comp_bb.min;
        let c_inv = 1.0 / c_ext;
        let mut vol6 = 0.0;
        let mut area2 = 0.0;
        for &fi in c_faces {
            for [a, b, c] in mesh.triangulate_face(fi) {
                let va = (mesh.verts[a] - c_orig) * c_inv;
                let vb = (mesh.verts[b] - c_orig) * c_inv;
                let vc = (mesh.verts[c] - c_orig) * c_inv;
                vol6 += va.dot(vb.cross(vc));
                area2 += (vb - va).cross(vc - va).len();
            }
        }
        let area = 0.5 * area2;
        let compactness = if area > 0.0 && area.is_finite() && vol6.is_finite() {
            (vol6 / 6.0) / area.fpowf(1.5)
        } else {
            0.0
        };
        comp_vols.push(compactness);
    }
    if !global_bb.is_valid() {
        return OverlapCheck::Clear;
    }

    // 3. One BVH over every triangle (tagged with its shell id) instead of a shell-pair loop:
    //    O(T log T + candidate pairs). A first pass runs in world axes; if thin diagonal shells
    //    make the axis-aligned boxes useless, retry in the dominant edge frame, then deterministic
    //    45-degree / golden-angle orthonormal fallback frames (handling isotropic +/-45 deg fins).
    if let Some(r) = overlap_pass(mesh, &comp_faces, &comp_vols, &global_bb, None, OVERLAP_WORLD_BUDGET, spent) {
        return r;
    }
    let frame = dominant_edge_frame(mesh);
    if let Some(r) = overlap_pass(mesh, &comp_faces, &comp_vols, &global_bb, Some(frame), OVERLAP_WORLD_BUDGET, spent) {
        return r;
    }
    for fb in fallback_overlap_frames() {
        if let Some(r) = overlap_pass(mesh, &comp_faces, &comp_vols, &global_bb, Some(fb), OVERLAP_WORLD_BUDGET, spent) {
            return r;
        }
    }
    match overlap_pass(mesh, &comp_faces, &comp_vols, &global_bb, Some(frame), OVERLAP_FRAME_BUDGET, spent) {
        Some(r) => r,
        None => OverlapCheck::Unverified,
    }
}

/// Outcome of the multi-shell overlap check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlapCheck {
    /// No two shells cross, overlap or contain each other.
    Clear,
    /// At least two shells cross, overlap coplanar, or one solid sits inside another.
    Overlap,
    /// The work budget ran out before the mesh could be cleared (pathological shell layout).
    Unverified,
}

/// Candidate triangle-pair / BVH-node visits allowed for the world-axis pass.
const OVERLAP_WORLD_BUDGET: u64 = 6_000_000;
/// Candidate visits allowed for the retry in the dominant-direction frame.
const OVERLAP_FRAME_BUDGET: u64 = 40_000_000;

/// Orthonormal frame whose first axis is the dominant direction of the mesh's longest
/// triangle edges (power iteration on their length-weighted covariance). Deterministic.
fn dominant_edge_frame(mesh: &PolyMesh) -> [Vec3; 3] {
    let mut c = [[0.0f64; 3]; 3];
    for fi in 0..mesh.faces.len() {
        for [a, b, cc] in mesh.triangulate_face(fi) {
            let p = [mesh.verts[a], mesh.verts[b], mesh.verts[cc]];
            let mut best = Vec3::ZERO;
            for k in 0..3 {
                let e = p[(k + 1) % 3] - p[k];
                if e.len_sq() > best.len_sq() {
                    best = e;
                }
            }
            let l = best.len();
            if !l.is_finite() || l < 1e-300 {
                continue;
            }
            let d = [best.x, best.y, best.z];
            for (r, row) in c.iter_mut().enumerate() {
                let dr = d[r] / l;
                for (s, cell) in row.iter_mut().enumerate() {
                    *cell += dr * d[s];
                }
            }
        }
    }
    let mut v = Vec3::new(0.6123, 0.5231, 0.5929).normalized();
    for _ in 0..64 {
        let w = Vec3::new(
            c[0][0] * v.x + c[0][1] * v.y + c[0][2] * v.z,
            c[1][0] * v.x + c[1][1] * v.y + c[1][2] * v.z,
            c[2][0] * v.x + c[2][1] * v.y + c[2][2] * v.z,
        );
        let l = w.len();
        if !l.is_finite() || l < 1e-300 {
            break;
        }
        v = w / l;
    }
    let helper = if v.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let u = v.cross(helper).normalized();
    let w = v.cross(u).normalized();
    [v, u, w]
}

/// Deterministic fallback orthonormal frames for layouts whose edge covariance is isotropic
/// (e.g. balanced +/-45 deg fins in XY, XZ, or YZ, or skewed 3D diagonals).
fn fallback_overlap_frames() -> [[Vec3; 3]; 4] {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let phi = 0.5 * (1.0 + 5.0_f64.sqrt());
    let g0 = Vec3::new(1.0, phi, 1.0 / phi).normalized();
    let g1 = g0.cross(Vec3::new(-phi, 1.0, 0.0)).normalized();
    let g2 = g0.cross(g1).normalized();
    [
        [Vec3::new(s, s, 0.0), Vec3::new(-s, s, 0.0), Vec3::new(0.0, 0.0, 1.0)],
        [Vec3::new(s, 0.0, s), Vec3::new(0.0, 1.0, 0.0), Vec3::new(-s, 0.0, s)],
        [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, s, s), Vec3::new(0.0, -s, s)],
        [g0, g1, g2],
    ]
}

/// One pass of the multi-shell overlap check. `None` means the work budget ran out.
fn overlap_pass(
    mesh: &PolyMesh,
    comp_faces: &[Vec<usize>],
    comp_vols: &[f64],
    global_bb: &Aabb,
    frame: Option<[Vec3; 3]>,
    budget: u64,
    spent: &mut u64,
) -> Option<OverlapCheck> {
    let nc = comp_faces.len();
    let extent = global_bb.size().x.fmax(global_bb.size().y).fmax(global_bb.size().z);
    if !extent.is_finite() || extent <= 0.0 {
        return Some(OverlapCheck::Clear);
    }
    let center = (global_bb.min + global_bb.max) * 0.5;
    let shift = if center.x.abs().fmax(center.y.abs()).fmax(center.z.abs()) > 2.0 * extent {
        center
    } else {
        Vec3::ZERO
    };
    let inv_scale = 1.0 / extent;
    let aabb_eps = 1e-6;
    let xf = |p: Vec3| -> Vec3 {
        let q = (p - shift) * inv_scale;
        match &frame {
            Some(f) => Vec3::new(q.dot(f[0]), q.dot(f[1]), q.dot(f[2])),
            None => q,
        }
    };

    // Shell id rides in `tag_idx`; `first_tri[c]` is the first triangle of shell c.
    let faces: Vec<(u32, u32)> = comp_faces.iter().enumerate().flat_map(|(c, f)| f.iter().map(move |&fi| (c as u32, fi as u32))).collect();
    let read = |run: std::ops::Range<usize>| {
        let mut out: Vec<Tri> = Vec::with_capacity(run.len() * 2);
        for &(cid, fi) in &faces[run] {
            for [a, b, c] in mesh.triangulate_face(fi as usize) {
                out.extend(Tri::from_verts_rel(xf(mesh.verts[a]), xf(mesh.verts[b]), xf(mesh.verts[c]), cid, 0, 0));
            }
        }
        out
    };
    let tris: Vec<Tri> = crate::par::runs(faces.len(), 1000, read).into_iter().flatten().collect();
    let mut first_tri: Vec<u32> = vec![u32::MAX; nc];
    for (i, t) in tris.iter().enumerate().rev() {
        first_tri[t.tag_idx as usize] = i as u32;
    }
    let bvh = TriBvh::build(&tris);
    let start = *spent;

    // Triangle-triangle crossing or coplanar face overlap between different shells: whether a run
    // of triangles meets one, and the candidates looked at up to it.
    let search = crate::par::Search::new(tris.len(), 1000, budget);
    let look = |run: std::ops::Range<usize>| {
        let mut hits: Vec<u32> = Vec::with_capacity(32);
        search.run(run.start / 1000, run, |i| {
            let ta = &tris[i];
            bvh.query_aabb(&ta.aabb, aabb_eps, &mut hits);
            let meets = |j: usize| j > i && tris[j].tag_idx != ta.tag_idx && tris_overlap_3d(ta, &tris[j], 1.0);
            (hits.len() as u64 + 1, hits.iter().any(|&j| meets(j as usize)).then_some(()))
        })
    };
    for (work, met) in crate::par::runs(tris.len(), 1000, look) {
        *spent += work;
        if *spent - start > budget {
            // How far the run came past the budget depends on the other cores.
            *spent = start + budget;
            return None;
        }
        if met.is_some() {
            return Some(OverlapCheck::Overlap);
        }
    }

    // Solid-inside-solid full containment (valid negative-volume inner cavities are skipped):
    // one ray per positive shell through the shared BVH, crossing parity counted per other shell.
    const RAYS: [Vec3; 3] = [
        Vec3 { x: 0.7310552815, y: 0.5178911243, z: 0.4442371891 },
        Vec3 { x: 0.3917284512, y: 0.8129471638, z: 0.4309184726 },
        Vec3 { x: 0.5521938476, y: 0.2917463851, z: 0.7809815432 },
    ];
    let n_pos = comp_vols.iter().filter(|v| **v > 1e-12).count();
    if n_pos < 2 {
        return Some(OverlapCheck::Clear);
    }
    let mut crossings: Vec<u32> = vec![0; nc];
    let mut touched: Vec<u32> = Vec::new();
    let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
    for ci in 0..nc {
        if comp_vols[ci] <= 1e-12 || first_tri[ci] == u32::MAX {
            continue;
        }
        let p = tris[first_tri[ci] as usize].centroid;
        let mut resolved = false;
        for ray_dir in &RAYS {
            let inv_dir = Vec3::new(1.0 / ray_dir.x, 1.0 / ray_dir.y, 1.0 / ray_dir.z);
            for &t in &touched {
                crossings[t as usize] = 0;
            }
            touched.clear();
            let mut grazing = false;
            stack.clear();
            if !bvh.nodes.is_empty() {
                stack.push(0);
            }
            'walk: while let Some(ni) = stack.pop() {
                *spent += 1;
                let node = &bvh.nodes[ni as usize];
                let node_pad = 1e-4_f64.fmax(1e-5 * node.aabb.size().len());
                if !ray_hits_aabb_padded(p, inv_dir, &node.aabb, node_pad) {
                    continue;
                }
                if node.count > 0 {
                    let s = node.left as usize;
                    let e = s + node.count as usize;
                    for &ti in &bvh.indices[s..e] {
                        let t = &tris[ti as usize];
                        let cj = t.tag_idx as usize;
                        if cj == ci || comp_vols[cj] <= 1e-12 {
                            continue;
                        }
                        let tri_pad = 1e-4_f64.fmax(1e-5 * t.aabb.size().len());
                        if !ray_hits_aabb_padded(p, inv_dir, &t.aabb, tri_pad) {
                            continue;
                        }
                        match ray_tri_intersect(p, *ray_dir, t.v[0], t.v[1], t.v[2]) {
                            RayHit::Hit => {
                                if crossings[cj] == 0 {
                                    touched.push(cj as u32);
                                }
                                crossings[cj] += 1;
                            }
                            RayHit::Graze => {
                                grazing = true;
                                break 'walk;
                            }
                            RayHit::Miss => {}
                        }
                    }
                } else {
                    stack.push(node.left);
                    stack.push(node.right);
                }
            }
            if *spent - start > budget {
                return None;
            }
            if !grazing {
                resolved = true;
                break;
            }
        }
        if resolved {
            if touched.iter().any(|&t| crossings[t as usize] & 1 == 1) {
                return Some(OverlapCheck::Overlap);
            }
        } else {
            // Every ray grazed an edge or vertex: exact generalized winding number per shell.
            *spent += tris.len() as u64;
            if *spent - start > budget {
                return None;
            }
            let mut wn: Vec<f64> = vec![0.0; nc];
            for t in &tris {
                let cj = t.tag_idx as usize;
                if cj == ci || comp_vols[cj] <= 1e-12 {
                    continue;
                }
                wn[cj] += tri_half_solid_angle(t, p);
            }
            let inv_2pi = 1.0 / (2.0 * PI);
            if wn.iter().any(|w| (w * inv_2pi).abs() > 0.5) {
                return Some(OverlapCheck::Overlap);
            }
        }
    }

    Some(OverlapCheck::Clear)
}

/// Fast BVH-accelerated geometric self-intersection detector for a single mesh.
/// Checks every pair of non-adjacent triangles (sharing zero vertex indices and no coincident
/// vertex coordinates) whose AABBs overlap, returning `true` if any pair crosses or overlaps in 3D.
pub fn has_self_intersections(mesh: &PolyMesh) -> bool {
    check_self_intersections(mesh, u64::MAX) == OverlapCheck::Overlap
}

/// Candidate triangle-pair visits the strict/observe self-intersection check may spend.
pub const SELF_INTERSECTION_BUDGET: u64 = 40_000_000;

/// Pairs a dense mesh may spend per face: a sculpted field of a million faces needs more visits
/// than a small part although every face has only its usual few neighbours.
const SELF_INTERSECTION_PER_FACE: u64 = 200;

/// The budget for one mesh: [`SELF_INTERSECTION_BUDGET`], or more in step with its faces.
pub fn self_intersection_budget(mesh: &PolyMesh) -> u64 {
    SELF_INTERSECTION_BUDGET.max(mesh.faces.len() as u64 * SELF_INTERSECTION_PER_FACE)
}

/// `has_self_intersections` with a work budget (candidate triangle pairs visited). Returns
/// `Unverified` when the budget runs out before the mesh could be cleared.
pub fn check_self_intersections(mesh: &PolyMesh, budget: u64) -> OverlapCheck {
    check_self_intersections_with_witness(mesh, budget).0
}

/// Same as [`check_self_intersections`], also returning the world-space midpoint of the first
/// self-intersecting triangle pair when `OverlapCheck::Overlap` is found.
pub fn check_self_intersections_with_witness(mesh: &PolyMesh, budget: u64) -> (OverlapCheck, Option<Vec3>) {
    self_intersections_focused(mesh, None, budget)
}

/// [`check_self_intersections_with_witness`] limited to triangle pairs with at least one side on
/// a face flagged in `focus` (the caller knows the other faces do not cross each other).
pub fn check_self_intersections_near(mesh: &PolyMesh, focus: &[bool], budget: u64) -> (OverlapCheck, Option<Vec3>) {
    self_intersections_focused(mesh, Some(focus), budget)
}

fn self_intersections_focused(mesh: &PolyMesh, focus: Option<&[bool]>, budget: u64) -> (OverlapCheck, Option<Vec3>) {
    // World axes first; thin diagonal geometry that defeats axis-aligned boxes gets fast
    // probes in the dominant edge frame and deterministic fallback frames before spending the
    // full budget.
    let probe = budget.min(OVERLAP_WORLD_BUDGET);
    let first = self_intersection_pass(mesh, focus, None, probe);
    if first.0 != OverlapCheck::Unverified || budget <= OVERLAP_WORLD_BUDGET {
        return first;
    }
    let dom = dominant_edge_frame(mesh);
    let second = self_intersection_pass(mesh, focus, Some(dom), probe);
    if second.0 != OverlapCheck::Unverified {
        return second;
    }
    for fb in fallback_overlap_frames() {
        let r = self_intersection_pass(mesh, focus, Some(fb), probe);
        if r.0 != OverlapCheck::Unverified {
            return r;
        }
    }
    self_intersection_pass(mesh, focus, Some(dom), budget)
}

fn self_intersection_pass(mesh: &PolyMesh, focus: Option<&[bool]>, frame: Option<[Vec3; 3]>, budget: u64) -> (OverlapCheck, Option<Vec3>) {
    let mut work: u64 = 0;
    if mesh.faces.len() < 2 {
        return (OverlapCheck::Clear, None);
    }
    let bb = mesh.aabb();
    if !bb.is_valid() {
        return (OverlapCheck::Clear, None);
    }
    let extent = bb.size().x.fmax(bb.size().y).fmax(bb.size().z);
    if !extent.is_finite() || extent <= 0.0 {
        return (OverlapCheck::Clear, None);
    }
    let center = (bb.min + bb.max) * 0.5;
    let shift = if center.x.abs().fmax(center.y.abs()).fmax(center.z.abs()) > 2.0 * extent {
        center
    } else {
        Vec3::ZERO
    };
    let inv_scale = 1.0 / extent;
    let xf = |p: Vec3| -> Vec3 {
        let q = (p - shift) * inv_scale;
        match &frame {
            Some(f) => Vec3::new(q.dot(f[0]), q.dot(f[1]), q.dot(f[2])),
            None => q,
        }
    };
    let aabb_eps = 1e-6;
    let weld_sq = (1e-5_f64).powi(2);

    let mut tris: Vec<Tri> = Vec::with_capacity(mesh.faces.len() * 2);
    let mut tri_v: Vec<[usize; 3]> = Vec::with_capacity(mesh.faces.len() * 2);
    let mut tri_focus: Vec<bool> = Vec::with_capacity(mesh.faces.len() * 2);
    let read = |faces: std::ops::Range<usize>| {
        let mut out = Vec::with_capacity(faces.len() * 2);
        for fi in faces {
            let foc = focus.is_none_or(|f| f.get(fi).copied().unwrap_or(true));
            for [a, b, c] in mesh.triangulate_face(fi) {
                if a == b || b == c || c == a {
                    continue;
                }
                if let Some(t) = Tri::from_verts_rel(xf(mesh.verts[a]), xf(mesh.verts[b]), xf(mesh.verts[c]), 0, 0, 0) {
                    out.push((t, [a, b, c], foc));
                }
            }
        }
        out
    };
    for (t, v, f) in crate::par::runs(mesh.faces.len(), 1000, read).into_iter().flatten() {
        tris.push(t);
        tri_v.push(v);
        tri_focus.push(f);
    }
    let nt = tris.len();
    if nt < 2 {
        return (OverlapCheck::Clear, None);
    }
    // With a focus, the tree holds only the focus triangles and every triangle queries it.
    let fidx: Vec<usize> = if focus.is_some() { (0..nt).filter(|&i| tri_focus[i]).collect() } else { Vec::new() };
    if focus.is_some() && fidx.is_empty() {
        return (OverlapCheck::Clear, None);
    }
    let bvh = if focus.is_some() { TriBvh::build(&fidx.iter().map(|&i| tris[i]).collect::<Vec<Tri>>()) } else { TriBvh::build(&tris) };
    // The first pair found in a run of triangles, and the candidates looked at up to it.
    let search = crate::par::Search::new(nt, 1000, budget);
    let look = |run: std::ops::Range<usize>| -> (u64, Option<Vec3>) {
        let mut hits: Vec<u32> = Vec::with_capacity(32);
        search.run(run.start / 1000, run, |i| {
            let vi = tri_v[i];
            let ti = &tris[i];
            bvh.query_aabb(&ti.aabb, aabb_eps, &mut hits);
            let work = hits.len() as u64 + 1;
            for &j_u32 in &hits {
                let j = if focus.is_some() { fidx[j_u32 as usize] } else { j_u32 as usize };
                // Each pair once: from its lower index when both sides are visited.
                if j == i || (j < i && tri_focus[i]) {
                    continue;
                }
                let vj = tri_v[j];
                // Skip topologically adjacent triangles sharing any vertex
                if vi[0] == vj[0] || vi[0] == vj[1] || vi[0] == vj[2]
                    || vi[1] == vj[0] || vi[1] == vj[1] || vi[1] == vj[2]
                    || vi[2] == vj[0] || vi[2] == vj[1] || vi[2] == vj[2]
                {
                    continue;
                }
                let tj = &tris[j];
                // Skip triangles meeting at a coincident unwelded vertex
                let mut shares_pos = false;
                'pos_chk: for p in &ti.v {
                    for q in &tj.v {
                        if (*p - *q).len_sq() <= weld_sq {
                            shares_pos = true;
                            break 'pos_chk;
                        }
                    }
                }
                if shares_pos {
                    continue;
                }
                if tris_overlap_3d(ti, tj, 1.0) {
                    let witness = (mesh.verts[vi[0]]
                        + mesh.verts[vi[1]]
                        + mesh.verts[vi[2]]
                        + mesh.verts[vj[0]]
                        + mesh.verts[vj[1]]
                        + mesh.verts[vj[2]])
                        * (1.0 / 6.0);
                    return (work, Some(witness));
                }
            }
            (work, None)
        })
    };
    for (w, witness) in crate::par::runs(nt, 1000, look) {
        work = work.saturating_add(w);
        if work > budget {
            return (OverlapCheck::Unverified, None);
        }
        if witness.is_some() {
            return (OverlapCheck::Overlap, witness);
        }
    }
    (OverlapCheck::Clear, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fan of four triangles around point 4 (near the origin) in the plane z = 0, for the snap.
    fn snap_fan(centre: Vec3) -> PolyMesh {
        let mut m = PolyMesh::new();
        m.verts = vec![
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            centre,
        ];
        for k in 0..4 {
            m.faces.push(Face::new(SmallVec::from_slice(&[4, k, (k + 1) % 4]), 0, 0));
        }
        m
    }

    /// The snap moves a point only when it lies on two or more planes, is not an operand's own
    /// point, and the common point is near enough; on one plane it never moves.
    #[test]
    fn snap_moves_only_points_on_two_or_more_planes() {
        let z0: Plane = (Vec3::Z, 0.0);
        let x0: Plane = (Vec3::X, 0.0);
        let y0: Plane = (Vec3::Y, 0.0);
        let off = Vec3::new(3e-5, -2e-5, 4e-5);
        let none = vec![false; 5];
        let pl = |p: &[Plane]| -> Vec<SmallVec<[Plane; 4]>> {
            let mut v = vec![SmallVec::new(); 5];
            v[4] = SmallVec::from_slice(p);
            v
        };
        // One plane: stays where it is, however far off.
        let mut m = snap_fan(off);
        assert_eq!(snap_points_to_planes(&mut m, &pl(&[z0]), &none, SNAP_MAX_MOVE).0, 0);
        assert_eq!(m.verts[4], off);
        // Two planes: onto their common line (x = 0, z = 0); y is kept.
        let mut m = snap_fan(off);
        let (moved, largest, refused) = snap_points_to_planes(&mut m, &pl(&[z0, x0]), &none, SNAP_MAX_MOVE);
        assert_eq!((moved, refused), (1, 0));
        assert_eq!(m.verts[4], Vec3::new(0.0, off.y, 0.0));
        assert!((largest - (off.x.fhypot(off.z))).abs() < 1e-15);
        // Three planes: onto their common point.
        let mut m = snap_fan(off);
        assert_eq!(snap_points_to_planes(&mut m, &pl(&[z0, x0, y0]), &none, SNAP_MAX_MOVE).0, 1);
        assert_eq!(m.verts[4], Vec3::ZERO);
        // An operand's own point, or a common point too far away: not moved.
        let mut keep = none.clone();
        keep[4] = true;
        let mut m = snap_fan(off);
        assert_eq!(snap_points_to_planes(&mut m, &pl(&[z0, x0, y0]), &keep, SNAP_MAX_MOVE).0, 0);
        let far = Vec3::new(3e-4, 0.0, 0.0);
        let mut m = snap_fan(far);
        assert_eq!(snap_points_to_planes(&mut m, &pl(&[z0, x0, y0]), &none, SNAP_MAX_MOVE).0, 0);
        assert_eq!(m.verts[4], far);
    }

    /// A sliver the snap leaves flat is flipped with its neighbour: no flat triangle stays, the
    /// area does not change.
    #[test]
    fn snap_flips_away_the_slivers_it_flattens() {
        let mut m = PolyMesh::new();
        // a, c on y = 0; b a hair above the line between them; d below, e above.
        m.verts = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1e-6, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
        ];
        let (a, b, c, d, e) = (0, 1, 2, 3, 4);
        for t in [[a, c, d], [a, b, c], [a, e, b], [b, e, c]] {
            m.faces.push(Face::new(SmallVec::from_slice(&t), 0, 0));
        }
        let area = |m: &PolyMesh| (0..m.faces.len()).map(|f| m.face_area(f)).sum::<f64>();
        let mut vpl = vec![SmallVec::new(); 5];
        vpl[b] = SmallVec::from_slice(&[(Vec3::Z, 0.0), (Vec3::Y, 0.0)]);
        let (moved, _, refused) = snap_points_to_planes(&mut m, &vpl, &[false; 5], SNAP_MAX_MOVE);
        assert_eq!((moved, refused), (1, 0));
        assert_eq!(m.verts[b], Vec3::new(1.0, 0.0, 0.0));
        let tris: Vec<[usize; 3]> = m.faces.iter().map(|f| {
            let mut t = [f.verts[0], f.verts[1], f.verts[2]];
            t.sort_unstable();
            t
        }).collect();
        assert!(tris.contains(&[a, b, d]) && tris.contains(&[b, c, d]), "{tris:?}");
        let flat = m.faces.iter().filter(|f| {
            let (p, q, r) = (m.verts[f.verts[0]], m.verts[f.verts[1]], m.verts[f.verts[2]]);
            (q - p).cross(r - p).len() <= 1e-9
        });
        assert_eq!(flat.count(), 0, "a flat triangle is left");
        assert!((area(&m) - 2.0).abs() < 1e-12, "area {}", area(&m));
    }

    /// A move that would turn a triangle at the point over is refused and counted.
    #[test]
    fn snap_refuses_a_move_that_turns_a_triangle_over() {
        // Point 4 sits just inside the fan's rim next to corner 0; its common point with the
        // planes x = 1.0001 / z = 0 lies outside the rim, so the triangle (4, 3, 0) would turn over.
        let p = Vec3::new(0.9999, 0.0, 0.0);
        let mut m = snap_fan(p);
        // Make the rim edge 3 -> 0 short so the fan's triangle at it is a sliver next to point 4.
        m.verts[3] = Vec3::new(0.9999, -1e-4, 0.0);
        m.verts[0] = Vec3::new(1.0, 0.0, 0.0);
        let mut vpl = vec![SmallVec::new(); 5];
        vpl[4] = SmallVec::from_slice(&[(Vec3::Z, 0.0), (Vec3::X, 1.0001)]);
        let (moved, _, refused) = snap_points_to_planes(&mut m, &vpl, &[false; 5], SNAP_MAX_MOVE);
        assert_eq!((moved, refused), (0, 1));
        assert_eq!(m.verts[4], p);
    }

    /// Two flat strips meeting at a crease of 5e-6 rad, far inside the clean-up's one-plane test:
    /// the clean-up may not move the crease's points onto either strip (that bends the other
    /// strip's faces off their plane and changes the volume). Checked with the operands' source
    /// planes (inside a boolean, both kernels) and without them (a face's own plane).
    #[test]
    fn clean_up_keeps_a_fine_crease_where_it_is() {
        let theta = 5e-6;
        let prof = [(-1.0, -1.0), (1.0, -1.0), (1.0, theta), (0.0, 0.0), (-1.0, 0.0)];
        let solid = crate::primitives::make_extrude_2d(&prof, 0.0, 1.0, 1).expect("extrude");
        let v0 = solid.signed_volume();
        for with_sources in [true, false] {
            let src = if with_sources { crate::face_restore::stamp_sources(&solid, 0).0 } else { solid.clone() };
            let mut tris = PolyMesh::new();
            tris.verts = src.verts.clone();
            for (fi, f) in src.faces.iter().enumerate() {
                for [a, b, c] in src.triangulate_face(fi) {
                    tris.faces.push(Face::new(SmallVec::from_slice(&[a, b, c]), f.lineage, f.op_id));
                }
            }
            let src_tris = extract_tris(&src, None, &[], &mut Vec::new());
            let planes = SrcPlanes::new(&src_tris, &[]);
            simplify_coplanar_mesh(&mut tris, with_sources.then_some(&planes));
            let crease = tris.faces.iter().flat_map(|f| f.verts.iter()).filter(|&&v| tris.verts[v].x == 0.0).count();
            assert!(crease > 0, "sources {with_sources}: the crease points were moved away");
            let dv = (tris.signed_volume() - v0).abs();
            assert!(dv <= 1e-12, "sources {with_sources}: volume changed by {dv:e}");
        }
    }

    #[test]
    fn point_in_tri_tolerance_is_a_distance_even_past_a_short_edge() {
        // A long sliver whose short edge, 1e-4 long, closes it at x = 1.
        let t = Tri::from_verts(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1e-4, 0.0), 0, 0, 0).unwrap();
        assert!(point_in_tri_3d(Vec3::new(0.999, 0.5e-4, 0.0), &t));
        // 1e-4 past the short edge, within the wedge of the long ones: outside.
        assert!(!point_in_tri_3d(Vec3::new(1.0001, 0.5e-4, 0.0), &t));
        // 1e-3 past its sharp corner, within 1e-7 of both long edges' lines: outside.
        assert!(!point_in_tri_3d(Vec3::new(-1e-3, -0.5e-7, 0.0), &t));
        // Within 1e-7 of an edge: in.
        assert!(point_in_tri_3d(Vec3::new(0.5, -0.5e-7, 0.0), &t) && point_in_tri_3d(Vec3::new(-0.5e-7, 0.0, 0.0), &t));
    }

    #[test]
    fn the_budget_grows_with_a_dense_mesh() {
        let small = crate::primitives::make_box(1.0, 1.0, 1.0, 1);
        assert_eq!(self_intersection_budget(&small), SELF_INTERSECTION_BUDGET);
        let mut dense = small.clone();
        let f = dense.faces[0].clone();
        dense.faces.resize(300_000, f);
        assert_eq!(self_intersection_budget(&dense), 300_000 * SELF_INTERSECTION_PER_FACE);
        assert!(self_intersection_budget(&dense) > SELF_INTERSECTION_BUDGET);
    }

    #[test]
    fn actionable_bad_edge_pair_and_self_intersection_diagnostics() {
        // 1. Open box missing top face at z = +0.5 -> pinpoints centroid & coplanar plane
        let mut open_box = crate::primitives::make_box(2.0, 2.0, 1.0, 1);
        open_box.faces.retain(|f| !f.tags.iter().any(|t| t == "top"));
        let bad_diag = diagnose_bad_edges(&open_box).expect("open box must report bad edges");
        assert!(bad_diag.contains("at (0.000, 0.000, 0.500)"), "{bad_diag}");
        assert!(bad_diag.contains("coplanar at z=0.500"), "{bad_diag}");
        assert!(bad_diag.contains("extend cutter/overlap past z=0.500"), "{bad_diag}");

        // Scene::set_part surfaces the diagnostic in InvariantViolation
        let mut scene = crate::scene::Scene::new();
        scene.strict_manifold = true;
        let err = scene.set_part("open", open_box).unwrap_err().to_string();
        assert!(err.contains("invariant violation on 'open'"), "{err}");
        assert!(err.contains("coplanar at z=0.500"), "{err}");

        // 2. Coplanar boolean pair detection
        let plate = crate::primitives::make_box(4.0, 2.0, 0.4, 1);
        let cutter = crate::primitives::make_cylinder(0.5, 0.4, 24, 2);
        let pair_diag = diagnose_boolean_pair(&plate, &cutter, BoolOp::Difference)
            .expect("coplanar caps must be diagnosed");
        assert!(pair_diag.contains("z=-0.200 (min)") && pair_diag.contains("z=0.200 (max)"), "{pair_diag}");
        assert!(pair_diag.contains("extend cutter past coplanar face"), "{pair_diag}");

        // 3. Self-intersecting mesh witness coordinates in Scene::set_part (folded 3-ring loft passes through bottom)
        let sq = vec![(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        let mut pinched = crate::primitives::make_loft(&[(0.0, sq.clone()), (1.0, sq.clone()), (2.0, sq)], 4, 2)
            .expect("loft builds 3-ring box");
        for v in &mut pinched.verts {
            if v.z > 1.5 {
                v.z = -0.5;
            }
        }
        let (ov, witness) = check_self_intersections_with_witness(&pinched, SELF_INTERSECTION_BUDGET);
        assert_eq!(ov, OverlapCheck::Overlap);
        let pt = witness.expect("expected self-intersection witness point");
        assert!(pt.is_finite() && pt.len() < 2.0, "unexpected witness {pt:?}");
        let err2 = scene.set_part("pinched", pinched).unwrap_err().to_string();
        assert!(err2.contains("self-intersecting surface") && err2.contains("near ("), "{err2}");
    }
}
