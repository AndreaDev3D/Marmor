//! Pure-Rust triangle AABB BVH with Möller–Trumbore raycasting,
//! Ericson closest-point surface distance, and AABB overlap queries.

use crate::bvh_wide::Wide;
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy)]
pub struct BvhTri {
    pub face_idx: usize,
    pub v0: Vec3,
    pub v1: Vec3,
    pub v2: Vec3,
    pub normal: Vec3,
    pub aabb: Aabb,
    pub centroid: Vec3,
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    aabb: Aabb,
    left: u32,
    right: u32,
    count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    pub t: f64,
    pub point: Vec3,
    pub face_idx: usize,
    pub tri_idx: usize,
    pub normal: Vec3,
    pub u: f64,
    pub v: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosestPointHit {
    pub dist_sq: f64,
    pub dist: f64,
    pub point: Vec3,
    pub face_idx: usize,
    pub tri_idx: usize,
    pub normal: Vec3,
}

pub struct TriBvh {
    tris: Vec<BvhTri>,
    nodes: Vec<BvhNode>,
    indices: Vec<u32>,
    root_aabb: Aabb,
    /// For rays and nearest points, made when the first one is asked for. Not for a tree that moves.
    wide: OnceLock<Wide>,
    moving: bool,
}

impl TriBvh {
    pub fn build(mesh: &PolyMesh) -> Self {
        Self::build_of(mesh, 0..mesh.faces.len())
    }

    /// Of some faces only.
    pub fn build_of(mesh: &PolyMesh, faces: impl Iterator<Item = usize>) -> Self {
        let mut tris = Vec::with_capacity(faces.size_hint().0 * 2);
        let mut root_aabb = Aabb::empty();

        for fi in faces {
            for [ia, ib, ic] in mesh.triangulate_face(fi) {
                if ia >= mesh.verts.len() || ib >= mesh.verts.len() || ic >= mesh.verts.len() {
                    continue;
                }
                let v0 = mesh.verts[ia];
                let v1 = mesh.verts[ib];
                let v2 = mesh.verts[ic];
                if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
                    continue;
                }
                let cross = (v1 - v0).cross(v2 - v0);
                let len = cross.len();
                if !len.is_finite() || len < 1e-12 {
                    continue;
                }
                let normal = cross / len;
                let aabb = Aabb {
                    min: v0.min(v1).min(v2),
                    max: v0.max(v1).max(v2),
                };
                let centroid = (v0 + v1 + v2) * (1.0 / 3.0);
                root_aabb.include(aabb.min);
                root_aabb.include(aabb.max);
                tris.push(BvhTri {
                    face_idx: fi,
                    v0,
                    v1,
                    v2,
                    normal,
                    aabb,
                    centroid,
                });
            }
        }

        if tris.is_empty() {
            return Self {
                tris,
                nodes: Vec::new(),
                indices: Vec::new(),
                root_aabb,
                wide: OnceLock::new(),
                moving: false,
            };
        }

        let mut indices: Vec<u32> = (0..tris.len() as u32).collect();
        let mut nodes = Vec::with_capacity(tris.len() * 2);
        build_rec(&tris, &mut indices, &mut nodes, 0, tris.len());

        Self {
            tris,
            nodes,
            indices,
            root_aabb,
            wide: OnceLock::new(),
            moving: false,
        }
    }

    #[inline]
    pub fn tris(&self) -> &[BvhTri] {
        &self.tris
    }

    #[inline]
    pub fn root_aabb(&self) -> Aabb {
        self.root_aabb
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.tris.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    #[inline]
    pub fn raycast(&self, origin: Vec3, dir: Vec3, skip_face: Option<usize>) -> Option<RayHit> {
        self.raycast_min_t(origin, dir, 1e-7, skip_face)
    }

    pub fn raycast_min_t(
        &self,
        origin: Vec3,
        dir: Vec3,
        min_t: f64,
        skip_face: Option<usize>,
    ) -> Option<RayHit> {
        self.raycast_range(origin, dir, min_t, f64::INFINITY, skip_face)
    }

    /// Nearest hit closer than `max_t`; what lies farther away is not even looked at.
    pub fn raycast_range(&self, origin: Vec3, dir: Vec3, min_t: f64, max_t: f64, skip_face: Option<usize>) -> Option<RayHit> {
        if self.nodes.is_empty() || !origin.is_finite() || !dir.is_finite() {
            return None;
        }
        let len_sq = dir.len_sq();
        if !len_sq.is_finite() || len_sq < 1e-24 {
            return None;
        }
        let d = dir / len_sq.sqrt();
        let min_t = if min_t.is_finite() && min_t > 0.0 {
            min_t
        } else {
            1e-7
        };

        if !self.moving {
            let skip = |t: u32| skip_face.is_some_and(|f| self.tris[t as usize].face_idx == f);
            let h = self.wide.get_or_init(|| Wide::build(&self.tris)).ray(origin, d, min_t, max_t, skip)?;
            let tri = &self.tris[h.tri as usize];
            return Some(RayHit { t: h.t, point: origin + d * h.t, face_idx: tri.face_idx, tri_idx: h.tri as usize, normal: tri.normal, u: h.u, v: h.v });
        }

        let mut best_t = max_t;
        let mut best_hit: Option<RayHit> = None;

        ray_aabb_tmin(origin, d, &self.nodes[0].aabb, best_t, 1e-7)?;

        let mut stack = [0u32; 128];
        let mut sp = 1usize;
        stack[0] = 0;
        let mut overflow: Vec<u32> = Vec::new();

        while sp > 0 || !overflow.is_empty() {
            let ni = if let Some(v) = overflow.pop() {
                v as usize
            } else {
                sp -= 1;
                stack[sp] as usize
            };
            let node = &self.nodes[ni];
            if ray_aabb_tmin(origin, d, &node.aabb, best_t, 1e-7).is_none() {
                continue;
            }
            if node.count > 0 {
                let start = node.left as usize;
                let end = start + node.count as usize;
                for &ti_u32 in &self.indices[start..end] {
                    let ti = ti_u32 as usize;
                    let tri = &self.tris[ti];
                    if Some(tri.face_idx) == skip_face {
                        continue;
                    }
                    if let Some((t, u, v)) = ray_tri_mt(origin, d, tri, min_t, best_t) {
                        best_t = t;
                        best_hit = Some(RayHit {
                            t,
                            point: origin + d * t,
                            face_idx: tri.face_idx,
                            tri_idx: ti,
                            normal: tri.normal,
                            u,
                            v,
                        });
                    }
                }
            } else {
                let l = node.left;
                let r = node.right;
                let tl = ray_aabb_tmin(origin, d, &self.nodes[l as usize].aabb, best_t, 1e-7);
                let tr = ray_aabb_tmin(origin, d, &self.nodes[r as usize].aabb, best_t, 1e-7);
                match (tl, tr) {
                    (Some(dl), Some(dr)) => {
                        let (far, near) = if dl < dr { (r, l) } else { (l, r) };
                        push_node(&mut stack, &mut sp, &mut overflow, far);
                        push_node(&mut stack, &mut sp, &mut overflow, near);
                    }
                    (Some(_), None) => push_node(&mut stack, &mut sp, &mut overflow, l),
                    (None, Some(_)) => push_node(&mut stack, &mut sp, &mut overflow, r),
                    (None, None) => {}
                }
            }
        }

        best_hit
    }

    pub fn closest_point(&self, p: Vec3) -> Option<ClosestPointHit> {
        if self.nodes.is_empty() || !p.is_finite() {
            return None;
        }
        if !self.moving {
            let wide = self.wide.get_or_init(|| Wide::build(&self.tris));
            if wide.covers(p) {
                let (d2, point, tri) = wide.nearest(&self.tris, p)?;
                let t = &self.tris[tri as usize];
                return Some(ClosestPointHit { dist_sq: d2, dist: d2.sqrt(), point, face_idx: t.face_idx, tri_idx: tri as usize, normal: t.normal });
            }
        }
        let mut best_d2 = f64::INFINITY;
        let mut best_hit: Option<ClosestPointHit> = None;

        let mut stack = [0u32; 128];
        let mut sp = 1usize;
        stack[0] = 0;
        let mut overflow: Vec<u32> = Vec::new();

        while sp > 0 || !overflow.is_empty() {
            let ni = if let Some(v) = overflow.pop() {
                v as usize
            } else {
                sp -= 1;
                stack[sp] as usize
            };
            let node = &self.nodes[ni];
            if point_aabb_dist_sq(p, &node.aabb) >= best_d2 {
                continue;
            }
            if node.count > 0 {
                let start = node.left as usize;
                let end = start + node.count as usize;
                for &ti_u32 in &self.indices[start..end] {
                    let ti = ti_u32 as usize;
                    let tri = &self.tris[ti];
                    let cp = closest_pt_on_tri(p, tri.v0, tri.v1, tri.v2);
                    let d2 = (cp - p).len_sq();
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best_hit = Some(ClosestPointHit {
                            dist_sq: d2,
                            dist: d2.sqrt(),
                            point: cp,
                            face_idx: tri.face_idx,
                            tri_idx: ti,
                            normal: tri.normal,
                        });
                    }
                }
            } else {
                let l = node.left;
                let r = node.right;
                let dl = point_aabb_dist_sq(p, &self.nodes[l as usize].aabb);
                let dr = point_aabb_dist_sq(p, &self.nodes[r as usize].aabb);
                if dl < best_d2 && dr < best_d2 {
                    let (far, near) = if dl < dr { (r, l) } else { (l, r) };
                    push_node(&mut stack, &mut sp, &mut overflow, far);
                    push_node(&mut stack, &mut sp, &mut overflow, near);
                } else if dl < best_d2 {
                    push_node(&mut stack, &mut sp, &mut overflow, l);
                } else if dr < best_d2 {
                    push_node(&mut stack, &mut sp, &mut overflow, r);
                }
            }
        }

        best_hit
    }

    pub fn surface_distance(&self, p: Vec3) -> Option<f64> {
        self.closest_point(p).map(|h| h.dist)
    }

    pub fn query_aabb(&self, query: &Aabb, eps: f64, out: &mut Vec<usize>) {
        out.clear();
        if self.nodes.is_empty() || !query.is_valid() || eps.is_nan() {
            return;
        }
        if eps < 0.0
            && !((query.min.x - eps) <= (query.max.x + eps)
                && (query.min.y - eps) <= (query.max.y + eps)
                && (query.min.z - eps) <= (query.max.z + eps))
        {
            return;
        }
        let mut stack = [0u32; 128];
        let mut sp = 1usize;
        stack[0] = 0;
        let mut overflow: Vec<u32> = Vec::new();

        while sp > 0 || !overflow.is_empty() {
            let ni = if let Some(v) = overflow.pop() {
                v as usize
            } else {
                sp -= 1;
                stack[sp] as usize
            };
            let node = &self.nodes[ni];
            if !node.aabb.overlaps(query, eps) {
                continue;
            }
            if node.count > 0 {
                let start = node.left as usize;
                let end = start + node.count as usize;
                for &ti_u32 in &self.indices[start..end] {
                    let ti = ti_u32 as usize;
                    if self.tris[ti].aabb.overlaps(query, eps) {
                        out.push(ti);
                    }
                }
            } else {
                push_node(&mut stack, &mut sp, &mut overflow, node.left);
                push_node(&mut stack, &mut sp, &mut overflow, node.right);
            }
        }
    }
}

/// A tree whose triangles can move: each one's box, and the boxes above it, follow.
pub(crate) struct MovingBvh {
    bvh: TriBvh,
    /// The node above each node (the root's is itself) and the leaf holding each triangle.
    parent: Vec<u32>,
    leaf: Vec<u32>,
}

impl std::ops::Deref for MovingBvh {
    type Target = TriBvh;
    fn deref(&self) -> &TriBvh {
        &self.bvh
    }
}

impl MovingBvh {
    pub(crate) fn new(mut bvh: TriBvh) -> MovingBvh {
        bvh.moving = true;
        let mut parent = vec![0u32; bvh.nodes.len()];
        let mut leaf = vec![0u32; bvh.tris.len()];
        for (i, n) in bvh.nodes.iter().enumerate() {
            if n.count > 0 {
                for &t in &bvh.indices[n.left as usize..(n.left + n.count) as usize] {
                    leaf[t as usize] = i as u32;
                }
            } else {
                parent[n.left as usize] = i as u32;
                parent[n.right as usize] = i as u32;
            }
        }
        MovingBvh { bvh, parent, leaf }
    }

    /// Puts triangle `t` at `p`; false if it has no area there (such a triangle is never in a tree).
    pub(crate) fn set_tri(&mut self, t: usize, p: [Vec3; 3]) -> bool {
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        let len = cross.len();
        if !p.iter().all(|q| q.is_finite()) || !len.is_finite() || len < 1e-12 {
            return false;
        }
        let aabb = Aabb { min: p[0].min(p[1]).min(p[2]), max: p[0].max(p[1]).max(p[2]) };
        let b = &mut self.bvh;
        let tri = &mut b.tris[t];
        (tri.v0, tri.v1, tri.v2) = (p[0], p[1], p[2]);
        tri.normal = cross / len;
        tri.aabb = aabb;
        tri.centroid = (p[0] + p[1] + p[2]) * (1.0 / 3.0);
        b.root_aabb.include(aabb.min);
        b.root_aabb.include(aabb.max);
        let mut n = self.leaf[t] as usize;
        loop {
            let node = &b.nodes[n];
            let mut bx = Aabb::empty();
            if node.count > 0 {
                for &i in &b.indices[node.left as usize..(node.left + node.count) as usize] {
                    bx.include(b.tris[i as usize].aabb.min);
                    bx.include(b.tris[i as usize].aabb.max);
                }
            } else {
                for c in [node.left, node.right] {
                    bx.include(b.nodes[c as usize].aabb.min);
                    bx.include(b.nodes[c as usize].aabb.max);
                }
            }
            if bx.min == node.aabb.min && bx.max == node.aabb.max {
                break;
            }
            b.nodes[n].aabb = bx;
            if n == 0 {
                break;
            }
            n = self.parent[n] as usize;
        }
        true
    }
}

#[inline]
fn push_node(stack: &mut [u32; 128], sp: &mut usize, overflow: &mut Vec<u32>, node: u32) {
    if *sp < stack.len() {
        stack[*sp] = node;
        *sp += 1;
    } else {
        overflow.push(node);
    }
}

fn build_rec(
    tris: &[BvhTri],
    indices: &mut [u32],
    nodes: &mut Vec<BvhNode>,
    start: usize,
    end: usize,
) -> u32 {
    let mut aabb = Aabb::empty();
    let mut cmin = Vec3::splat(f64::INFINITY);
    let mut cmax = Vec3::splat(f64::NEG_INFINITY);
    for &idx in &indices[start..end] {
        let t = &tris[idx as usize];
        aabb.include(t.aabb.min);
        aabb.include(t.aabb.max);
        cmin = cmin.min(t.centroid);
        cmax = cmax.max(t.centroid);
    }

    let count = end - start;
    let node_idx = nodes.len() as u32;
    if count <= 4 {
        nodes.push(BvhNode {
            aabb,
            left: start as u32,
            right: 0,
            count: count as u32,
        });
        return node_idx;
    }

    let ext = cmax - cmin;
    let axis = if ext.x >= ext.y && ext.x >= ext.z {
        0
    } else if ext.y >= ext.z {
        1
    } else {
        2
    };
    let split = 0.5
        * (match axis {
            0 => cmin.x + cmax.x,
            1 => cmin.y + cmax.y,
            _ => cmin.z + cmax.z,
        });

    let mut i = start;
    let mut j = end;
    while i < j {
        let c = tris[indices[i] as usize].centroid;
        let val = match axis {
            0 => c.x,
            1 => c.y,
            _ => c.z,
        };
        if val < split {
            i += 1;
        } else {
            j -= 1;
            indices.swap(i, j);
        }
    }
    let mid = if i == start || i == end {
        start + count / 2
    } else {
        i
    };

    nodes.push(BvhNode {
        aabb,
        left: 0,
        right: 0,
        count: 0,
    });
    let left_idx = build_rec(tris, indices, nodes, start, mid);
    let right_idx = build_rec(tris, indices, nodes, mid, end);
    nodes[node_idx as usize].left = left_idx;
    nodes[node_idx as usize].right = right_idx;
    node_idx
}

#[inline]
fn ray_aabb_tmin(origin: Vec3, dir: Vec3, bb: &Aabb, best_t: f64, pad: f64) -> Option<f64> {
    let mut tmin = 0.0f64;
    let mut tmax = best_t;

    let pairs = [
        (origin.x, dir.x, bb.min.x, bb.max.x),
        (origin.y, dir.y, bb.min.y, bb.max.y),
        (origin.z, dir.z, bb.min.z, bb.max.z),
    ];
    for (o, d, bmin, bmax) in pairs {
        if d.abs() < 1e-15 {
            if o < bmin - pad || o > bmax + pad {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t0 = (bmin - pad - o) * inv;
            let mut t1 = (bmax + pad - o) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            tmin = tmin.fmax(t0);
            tmax = tmax.fmin(t1);
            if tmin > tmax {
                return None;
            }
        }
    }
    if tmin <= best_t {
        Some(tmin)
    } else {
        None
    }
}

#[inline]
fn ray_tri_mt(
    origin: Vec3,
    dir: Vec3,
    tri: &BvhTri,
    min_t: f64,
    best_t: f64,
) -> Option<(f64, f64, f64)> {
    let e1 = tri.v1 - tri.v0;
    let e2 = tri.v2 - tri.v0;
    let h = dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-12 {
        return None;
    }
    let f = 1.0 / a;
    let s = origin - tri.v0;
    let u = f * s.dot(h);
    if !(-1e-7..=1.0 + 1e-7).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * dir.dot(q);
    if v < -1e-7 || u + v > 1.0 + 1e-7 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > min_t && t < best_t {
        Some((t, u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)))
    } else {
        None
    }
}

#[inline]
fn point_aabb_dist_sq(p: Vec3, bb: &Aabb) -> f64 {
    let dx = (bb.min.x - p.x).fmax(0.0).fmax(p.x - bb.max.x);
    let dy = (bb.min.y - p.y).fmax(0.0).fmax(p.y - bb.max.y);
    let dz = (bb.min.z - p.z).fmax(0.0).fmax(p.z - bb.max.z);
    dx * dx + dy * dy + dz * dz
}

#[inline]
/// Closest point to `p` on triangle `abc` (Ericson, Real-Time Collision Detection 5.1.5).
pub fn closest_pt_on_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }

    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::{make_box, make_extrude_2d};

    #[test]
    fn test_bvh_raycast_axes_and_skip_face() {
        let m = make_box(20.0, 10.0, 6.0, 1);
        let bvh = TriBvh::build(&m);
        assert_eq!(bvh.len(), 12);
        assert!(!bvh.is_empty());

        // Top face is face 0 at z = +3.0; shooting -Z from z=2.999 skipping face 0 hits bottom at z = -3.0
        let top_fi = (0..m.faces.len())
            .find(|&fi| m.face_normal(fi).z > 0.9)
            .unwrap();
        let hit = bvh
            .raycast(Vec3::new(0.0, 0.0, 2.999), Vec3::new(0.0, 0.0, -1.0), Some(top_fi))
            .unwrap();
        assert!((hit.t - 5.999).abs() < 1e-6);
        assert!(hit.normal.z < -0.9);

        // Positive X and negative Y axis-aligned rays (testing zero-component slab safety)
        let hx = bvh
            .raycast(Vec3::new(-9.99, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), None)
            .unwrap();
        assert!((hx.t - 19.99).abs() < 1e-6);

        let hy = bvh
            .raycast(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -1.0, 0.0), None)
            .unwrap();
        assert!((hy.t - 5.0).abs() < 1e-6);

        // Oblique ray from outside
        let h_obl = bvh
            .raycast(Vec3::new(-20.0, -20.0, -20.0), Vec3::new(1.0, 1.0, 1.0), None)
            .unwrap();
        assert!(h_obl.t > 0.0);
    }

    #[test]
    fn test_bvh_concave_ngon_and_closest_point() {
        // Concave L-shape extruded 10 mm in Z
        let outer = vec![
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 6.0),
            (6.0, 6.0),
            (6.0, 20.0),
            (0.0, 20.0),
        ];
        let l_mesh = make_extrude_2d(&outer, 0.0, 10.0, 1).unwrap();
        let bvh = TriBvh::build(&l_mesh);
        assert!(bvh.len() >= 16);

        // Inside the concave notch (15, 15, 5): ray in +Z should miss!
        assert!(bvh
            .raycast(Vec3::new(15.0, 15.0, 5.0), Vec3::new(0.0, 0.0, 1.0), None)
            .is_none());

        // Inside the L arm (3, 15, 10.1): ray in -Z should hit top face at t = 0.1
        let hit = bvh
            .raycast(Vec3::new(3.0, 15.0, 10.1), Vec3::new(0.0, 0.0, -1.0), None)
            .unwrap();
        assert!((hit.t - 0.1).abs() < 1e-6);

        // Closest point from (10, 10, 5) to the L-notch walls (x=6 or y=6) is distance 4.0
        let dist = bvh.surface_distance(Vec3::new(10.0, 10.0, 5.0)).unwrap();
        assert!((dist - 4.0).abs() < 1e-6);

        let mut hits = Vec::new();
        bvh.query_aabb(
            &Aabb {
                min: Vec3::new(0.0, 0.0, 0.0),
                max: Vec3::new(7.0, 7.0, 10.0),
            },
            1e-4,
            &mut hits,
        );
        assert!(!hits.is_empty());
    }

    #[test]
    fn test_bvh_query_aabb_negative_eps_and_deep_overflow() {
        let m = make_box(10.0, 10.0, 10.0, 1);
        let bvh = TriBvh::build(&m);
        let q = Aabb {
            min: Vec3::new(-6.0, -6.0, -6.0),
            max: Vec3::new(6.0, 6.0, 6.0),
        };
        let mut hits = Vec::new();
        bvh.query_aabb(&q, -0.5, &mut hits);
        assert_eq!(hits.len(), 12, "shrunk [-5.5..5.5]^3 should hit all 12 box tris");

        // Inverted shrunk box [1..-1]^3 must return 0 hits
        bvh.query_aabb(&q, -7.0, &mut hits);
        assert!(hits.is_empty(), "over-shrunk empty box must return no hits");

        // NaN eps must return 0 hits
        bvh.query_aabb(&q, f64::NAN, &mut hits);
        assert!(hits.is_empty(), "NaN eps must return no hits");

        // Skewed binary tree forcing >128 stack depth into overflow Vec
        let mut deep = PolyMesh::new();
        for i in 0..200 {
            let x = -2.0_f64.powi(200 - i);
            let v0 = deep.add_vert(Vec3::new(x, 0.0, 0.0));
            let v1 = deep.add_vert(Vec3::new(x, 1.0, 0.0));
            let v2 = deep.add_vert(Vec3::new(x, 0.0, 1.0));
            deep.add_face(vec![v0, v1, v2], 1, None);
        }
        let deep_bvh = TriBvh::build(&deep);
        assert_eq!(deep_bvh.len(), 200);
        let full_bb = deep_bvh.root_aabb();
        deep_bvh.query_aabb(&full_bb, 1.0, &mut hits);
        assert_eq!(hits.len(), 200);
    }

    /// Rays and nearest points agree with trying every triangle, near the model and far from it.
    #[test]
    fn the_wide_tree_finds_what_a_full_search_finds() {
        let mut m = make_box(2.0, 1.0, 0.5, 1);
        for i in 0..60 {
            let k = |q: u64| crate::noise::random((i * 7 + q) as f64);
            let mut b = make_box(0.02 + k(1) * 0.4, 0.02 + k(2) * 0.1, 0.02 + k(3), 1);
            b.verts.iter_mut().for_each(|v| *v += Vec3::new(k(4) * 3.0 - 1.5, k(5) * 2.0 - 1.0, k(6) - 0.5));
            m.append_mesh(&b);
        }
        for shift in [0.0, 4000.0] {
            let mut m = m.clone();
            m.verts.iter_mut().for_each(|v| *v += Vec3::new(shift, -shift, 0.0));
            let bvh = TriBvh::build(&m);
            let (mut hits, mut misses) = (0, 0);
            for i in 0..3000u64 {
                let r = |q: u64| crate::noise::random((i * 11 + q) as f64 + 0.5);
                let far = if i % 5 == 0 { 50.0 } else { 3.0 };
                let o = Vec3::new(r(1) * 2.0 - 1.0, r(2) * 2.0 - 1.0, r(3) * 2.0 - 1.0) * far + Vec3::new(shift, -shift, 0.0);
                let aim = Vec3::new(r(4) * 3.0 - 1.5 + shift, r(5) * 2.0 - 1.0 - shift, r(6) - 0.5);
                let d = (if i % 7 == 0 { Vec3::X } else { aim - o }).normalized();
                let best = bvh.tris().iter().filter_map(|t| ray_tri_mt(o, d, t, 1e-7, f64::INFINITY)).map(|h| h.0).fold(f64::INFINITY, f64::fmin);
                let hit = bvh.raycast(o, d, None).map_or(f64::INFINITY, |h| h.t);
                // `raycast` makes its direction unit length again, which can move the last digits.
                assert!(hit == best || (hit - best).abs() < 1e-13 * best * (1.0 + shift), "ray {i} at {shift}: {hit} {best}");
                let short = bvh.raycast_range(o, d, 1e-7, best * 0.999, None);
                assert!(short.is_none(), "ray {i}: nothing is closer than the nearest hit");
                if hit.is_finite() { hits += 1 } else { misses += 1 }
                let near = bvh.tris().iter().map(|t| (closest_pt_on_tri(o, t.v0, t.v1, t.v2) - o).len_sq()).fold(f64::INFINITY, f64::fmin);
                assert_eq!(bvh.closest_point(o).unwrap().dist_sq, near, "point {i} at {shift}");
            }
            assert!(hits > 500 && misses > 100, "{hits} hits, {misses} misses");
        }
    }
}
