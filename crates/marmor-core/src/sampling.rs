//! Surface and volume sampling queries on a part (parity backlog N1 / N2, Blender's Raycast,
//! Sample Nearest Surface, Geometry Proximity, Bounding Box and the mesh measures).
//!
//! [`MeshSampler`] wraps one part: a triangle BVH (closest point and raycast), per-triangle areas
//! with a cumulative table for area-weighted sampling, area-weighted vertex normals for smooth
//! normals, and an exact inside test (crossing parity along a line in `+x`, the same scheme the
//! voxel remesher uses). [`Rng`] is the deterministic generator every seeded operation in the
//! procedural modules uses: integer-only state, so results are bit-identical on every platform.

use crate::fmath::Fmath;
use crate::bvh::TriBvh;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use std::sync::Arc;

/// Deterministic SplitMix64 generator. The same seed gives the same sequence on every platform.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator from a script seed (any finite number) and a stream id, so two operations that
    /// share a seed but sample different things do not correlate.
    pub fn new(seed: f64, stream: u64) -> Self {
        let bits = crate::noise::seed_bits(seed);
        let mut r = Self(bits ^ stream.wrapping_mul(0xD1B5_4A32_D192_ED03));
        r.next_u64();
        r
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)` with 53 random bits.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Uniform in `[lo, hi)`.
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }

    /// Uniform integer in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        (((self.next_u64() >> 11) as u128 * n as u128) >> 53) as usize
    }
}

/// One triangle of the sampled mesh.
#[derive(Debug, Clone, Copy)]
pub struct SampleTri {
    pub face: usize,
    pub v: [usize; 3],
    pub area: f64,
    pub normal: Vec3,
}

/// A hit or closest point on a part's surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfacePoint {
    pub point: Vec3,
    /// Face normal at the point.
    pub normal: Vec3,
    /// Normal interpolated from the area-weighted vertex normals (smooth shading normal).
    pub smooth_normal: Vec3,
    pub face: usize,
    /// Ray parameter (raycast) or distance (closest point).
    pub dist: f64,
}

/// Sampling index over one part.
pub struct MeshSampler {
    pub mesh: Arc<PolyMesh>,
    pub bvh: TriBvh,
    pub tris: Vec<SampleTri>,
    /// Cumulative triangle areas (same order as `tris`).
    cdf: Vec<f64>,
    vnormals: Vec<Vec3>,
    bb: Aabb,
}

impl MeshSampler {
    pub fn new(mesh: &PolyMesh) -> Self {
        Self::from_arc(Arc::new(mesh.clone()), None)
    }

    /// Restrict area sampling to `faces` (closest point, raycast and inside tests still use the
    /// whole part).
    pub fn with_faces(mesh: &PolyMesh, faces: Option<&[bool]>) -> Self {
        Self::from_arc(Arc::new(mesh.clone()), faces)
    }

    /// From a shared part (no copy).
    pub fn from_arc(mesh: Arc<PolyMesh>, faces: Option<&[bool]>) -> Self {
        let mut tris = Vec::with_capacity(mesh.faces.len() * 2);
        let mut vnormals = vec![Vec3::ZERO; mesh.verts.len()];
        for fi in 0..mesh.faces.len() {
            for [a, b, c] in mesh.triangulate_face(fi) {
                if a >= mesh.verts.len() || b >= mesh.verts.len() || c >= mesh.verts.len() {
                    continue;
                }
                let n = (mesh.verts[b] - mesh.verts[a]).cross(mesh.verts[c] - mesh.verts[a]);
                let area = 0.5 * n.len();
                if !area.is_finite() || area <= 1e-300 {
                    continue;
                }
                for v in [a, b, c] {
                    vnormals[v] += n; // area weighted (|n| = 2 * area)
                }
                if faces.is_some_and(|m| !m.get(fi).copied().unwrap_or(false)) {
                    continue;
                }
                tris.push(SampleTri { face: fi, v: [a, b, c], area, normal: n.normalized() });
            }
        }
        for n in vnormals.iter_mut() {
            *n = n.normalized();
        }
        let mut cdf = Vec::with_capacity(tris.len());
        let mut acc = 0.0;
        for t in &tris {
            acc += t.area;
            cdf.push(acc);
        }
        let (bvh, bb) = (TriBvh::build(&mesh), mesh.aabb());
        Self { mesh, bvh, tris, cdf, vnormals, bb }
    }

    /// Total area of the sampled triangles.
    pub fn area(&self) -> f64 {
        self.cdf.last().copied().unwrap_or(0.0)
    }

    pub fn vertex_normal(&self, v: usize) -> Vec3 {
        self.vnormals.get(v).copied().unwrap_or(Vec3::ZERO)
    }

    /// Index of the triangle that cumulative area `a` falls in.
    fn tri_at(&self, a: f64) -> usize {
        let i = self.cdf.partition_point(|&c| c <= a);
        i.min(self.tris.len().saturating_sub(1))
    }

    /// A uniformly distributed point on the sampled surface (two random numbers).
    pub fn sample(&self, rng: &mut Rng) -> Option<SurfacePoint> {
        if self.tris.is_empty() {
            return None;
        }
        let ti = self.tri_at(rng.next_f64() * self.area());
        let (r1, r2) = (rng.next_f64(), rng.next_f64());
        Some(self.point_in_tri(ti, r1, r2))
    }

    /// The point of triangle `ti` for two uniform numbers (square-root warp: uniform by area).
    pub fn point_in_tri(&self, ti: usize, r1: f64, r2: f64) -> SurfacePoint {
        let t = &self.tris[ti];
        let s = r1.sqrt();
        let (wa, wb, wc) = (1.0 - s, s * (1.0 - r2), s * r2);
        let m = &self.mesh;
        let p = m.verts[t.v[0]] * wa + m.verts[t.v[1]] * wb + m.verts[t.v[2]] * wc;
        let sn = (self.vnormals[t.v[0]] * wa + self.vnormals[t.v[1]] * wb + self.vnormals[t.v[2]] * wc).normalized();
        SurfacePoint { point: p, normal: t.normal, smooth_normal: if sn.len_sq() > 0.0 { sn } else { t.normal }, face: t.face, dist: 0.0 }
    }

    fn smooth_at(&self, face: usize, tri_normal: Vec3, p: Vec3, tri: Option<[Vec3; 3]>) -> Vec3 {
        // Barycentric weights of `p` in the BVH triangle, mapped to the face's corner vertices.
        let Some([a, b, c]) = tri else { return tri_normal };
        let m = &self.mesh;
        let find = |q: Vec3| m.faces[face].verts.iter().copied().find(|&v| (m.verts[v] - q).len_sq() == 0.0);
        let (Some(ia), Some(ib), Some(ic)) = (find(a), find(b), find(c)) else { return tri_normal };
        let w = barycentric(p, a, b, c);
        let n = self.vnormals[ia] * w[0] + self.vnormals[ib] * w[1] + self.vnormals[ic] * w[2];
        let n = n.normalized();
        if n.len_sq() > 0.0 {
            n
        } else {
            tri_normal
        }
    }

    /// Closest surface point to `p`.
    pub fn closest(&self, p: Vec3) -> Option<SurfacePoint> {
        let h = self.bvh.closest_point(p)?;
        let t = self.bvh.tris()[h.tri_idx];
        let smooth = self.smooth_at(h.face_idx, h.normal, h.point, Some([t.v0, t.v1, t.v2]));
        Some(SurfacePoint { point: h.point, normal: h.normal, smooth_normal: smooth, face: h.face_idx, dist: h.dist })
    }

    /// First hit of the ray `origin + t * dir`, `t > 0` (`dir` need not be unit; `dist` is the
    /// distance along the unit direction).
    pub fn raycast(&self, origin: Vec3, dir: Vec3) -> Option<SurfacePoint> {
        let d = dir.normalized();
        if d.len_sq() == 0.0 || !origin.is_finite() {
            return None;
        }
        let h = self.bvh.raycast_min_t(origin, d, 0.0, None)?;
        let t = self.bvh.tris()[h.tri_idx];
        let smooth = self.smooth_at(h.face_idx, h.normal, h.point, Some([t.v0, t.v1, t.v2]));
        Some(SurfacePoint { point: h.point, normal: h.normal, smooth_normal: smooth, face: h.face_idx, dist: h.t })
    }

    /// Whether `p` is inside the closed part (crossing parity along `+x`; for an open surface
    /// the answer is the parity of the crossings, which is meaningless, so callers check).
    pub fn inside(&self, p: Vec3) -> bool {
        self.crossings_x(p.y, p.z).iter().filter(|&&x| x > p.x).count() % 2 == 1
    }

    /// Sorted `x` values where the line `(*, y, z)` crosses the surface. `(y, z)` is nudged by a
    /// tiny irrational fraction of the part size so lines never graze edges or vertices.
    pub fn crossings_x(&self, y: f64, z: f64) -> Vec<f64> {
        let diag = self.bb.size().len().fmax(1e-9);
        let (y, z) = (y + 1.137e-9 * diag, z + 2.713e-9 * diag);
        let q = Aabb { min: Vec3::new(self.bb.min.x - 1.0, y, z), max: Vec3::new(self.bb.max.x + 1.0, y, z) };
        let mut cand = Vec::new();
        self.bvh.query_aabb(&q, 0.0, &mut cand);
        let mut xs = Vec::new();
        for ti in cand {
            let t = &self.bvh.tris()[ti];
            let (a, b, c) = (t.v0, t.v1, t.v2);
            let det = (b.y - a.y) * (c.z - a.z) - (c.y - a.y) * (b.z - a.z);
            if det.abs() < 1e-300 {
                continue;
            }
            let u = ((y - a.y) * (c.z - a.z) - (c.y - a.y) * (z - a.z)) / det;
            let v = ((b.y - a.y) * (z - a.z) - (y - a.y) * (b.z - a.z)) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                xs.push(a.x + u * (b.x - a.x) + v * (c.x - a.x));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        xs
    }
}

/// Barycentric weights of `p` (projected) in triangle `abc`.
pub fn barycentric(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f64; 3] {
    let (v0, v1, v2) = (b - a, c - a, p - a);
    let (d00, d01, d11) = (v0.dot(v0), v0.dot(v1), v1.dot(v1));
    let (d20, d21) = (v2.dot(v0), v2.dot(v1));
    let den = d00 * d11 - d01 * d01;
    if den.abs() < 1e-300 {
        return [1.0 / 3.0; 3];
    }
    let v = (d11 * d20 - d01 * d21) / den;
    let w = (d00 * d21 - d01 * d20) / den;
    [1.0 - v - w, v, w]
}

/// Surface area of a part.
pub fn area(mesh: &PolyMesh) -> f64 {
    (0..mesh.faces.len()).map(|f| mesh.face_area(f)).sum()
}

/// Enclosed volume of a closed part (0 for an open surface).
pub fn volume(mesh: &PolyMesh) -> f64 {
    if mesh.surface {
        0.0
    } else {
        mesh.signed_volume()
    }
}

/// Centre of mass: of the enclosed volume for a solid, of the area for an open surface (or a
/// solid with no volume).
pub fn centroid(mesh: &PolyMesh) -> Vec3 {
    let mut acc = Vec3::ZERO;
    let mut vol = 0.0;
    if !mesh.surface {
        for fi in 0..mesh.faces.len() {
            for [a, b, c] in mesh.triangulate_face(fi) {
                let (pa, pb, pc) = (mesh.verts[a], mesh.verts[b], mesh.verts[c]);
                let v = pa.dot(pb.cross(pc)) / 6.0;
                vol += v;
                acc += (pa + pb + pc) * (v / 4.0);
            }
        }
    }
    if vol.abs() > 1e-12 * mesh.aabb().size().len().powi(3).fmax(1e-300) {
        return acc / vol;
    }
    let mut a_sum = 0.0;
    let mut acc = Vec3::ZERO;
    for fi in 0..mesh.faces.len() {
        for [a, b, c] in mesh.triangulate_face(fi) {
            let (pa, pb, pc) = (mesh.verts[a], mesh.verts[b], mesh.verts[c]);
            let ar = 0.5 * (pb - pa).cross(pc - pa).len();
            a_sum += ar;
            acc += (pa + pb + pc) * (ar / 3.0);
        }
    }
    if a_sum > 0.0 {
        acc / a_sum
    } else {
        mesh.aabb().center()
    }
}

/// An orthonormal frame `[x, y, z]` whose `z` is `n` (unit). `x` is the projection of world `+X`
/// (or `+Y` when `n` is close to `X`) onto the plane, so frames vary smoothly over a surface.
pub fn frame_from_normal(n: Vec3) -> [Vec3; 3] {
    let z = n.normalized();
    let z = if z.len_sq() == 0.0 { Vec3::Z } else { z };
    let r = if z.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let x = (r - z * r.dot(z)).normalized();
    let y = z.cross(x);
    [x, y, z]
}

/// Rotation matrix (rows) that maps `+Z` onto `n`, with the smallest rotation (`n = -Z` turns
/// about `+X`).
pub fn align_z_to(n: Vec3) -> [[f64; 3]; 3] {
    let n = n.normalized();
    if n.len_sq() == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let c = n.z; // cos of the angle between +Z and n
    if c < -1.0 + 1e-12 {
        return [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
    }
    // Rodrigues with axis k = Z x n (unnormalised, |k| = sin).
    let k = Vec3::Z.cross(n);
    let f = 1.0 / (1.0 + c);
    [
        [c + k.x * k.x * f, k.x * k.y * f - k.z, k.x * k.z * f + k.y],
        [k.y * k.x * f + k.z, c + k.y * k.y * f, k.y * k.z * f - k.x],
        [k.z * k.x * f - k.y, k.z * k.y * f + k.x, c + k.z * k.z * f],
    ]
}

/// `a * b` for row-major 3x3 matrices.
pub fn mat_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

/// Rotation about the unit axis `k` by `deg` degrees (rows).
pub fn axis_angle(k: Vec3, deg: f64) -> [[f64; 3]; 3] {
    let k = k.normalized();
    let (s, c) = deg.to_radians().fsin_cos();
    let t = 1.0 - c;
    [
        [t * k.x * k.x + c, t * k.x * k.y - s * k.z, t * k.x * k.z + s * k.y],
        [t * k.x * k.y + s * k.z, t * k.y * k.y + c, t * k.y * k.z - s * k.x],
        [t * k.x * k.z - s * k.y, t * k.y * k.z + s * k.x, t * k.z * k.z + c],
    ]
}
