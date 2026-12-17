//! Blender 5.1's Surface Deform modifier (`modifiers/intern/MOD_surfacedeform.cc`), ported in
//! Blender's float arithmetic: the bind (nearest target vertex, the faces around it with their
//! angular, projected-distance and distance weights, n-gon / centroid / corner-triangle binds with
//! a normal offset) and the evaluation on the moved target.
//!
//! Both objects are in world space, so the bind matrix is the identity. The target's edges are
//! numbered as Blender numbers them for a mesh built from faces (face by face, each face's closing
//! edge first, an edge where it first appears); the nearest triangle is searched over Blender's
//! corner triangles, ties going to the lower triangle (Blender's BVH order may break exact ties the
//! other way; it only changes which of two equally near faces names the nearest vertex).

use crate::fmath::Fmath;
use crate::bvh::TriBvh;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;

type F2 = [f32; 2];
type F3 = [f32; 3];
const EPS: f32 = f32::EPSILON;

fn f3(v: Vec3) -> F3 {
    [v.x as f32, v.y as f32, v.z as f32]
}
fn v3(a: F3) -> Vec3 {
    Vec3::new(f64::from(a[0]), f64::from(a[1]), f64::from(a[2]))
}
fn sub3(a: F3, b: F3) -> F3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add3(a: F3, b: F3) -> F3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn dot3(a: F3, b: F3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross3(a: F3, b: F3) -> F3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// `madd_v3_v3fl`: `r += a * f`.
fn madd3(r: &mut F3, a: F3, f: f32) {
    r[0] += a[0] * f;
    r[1] += a[1] * f;
    r[2] += a[2] * f;
}
fn len3(a: F3) -> f32 {
    dot3(a, a).sqrt()
}
/// `normalize_v3` (tiny vectors become zero).
fn norm3(a: F3) -> F3 {
    let d = dot3(a, a);
    if d > 1.0e-35 {
        let l = d.sqrt();
        [a[0] * (1.0 / l), a[1] * (1.0 / l), a[2] * (1.0 / l)]
    } else {
        [0.0; 3]
    }
}
fn sub2(a: F2, b: F2) -> F2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot2(a: F2, b: F2) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn len2(a: F2) -> f32 {
    dot2(a, a).sqrt()
}
/// `normalize_v2`, returning the length.
fn norm2(a: &mut F2) -> f32 {
    let d = dot2(*a, *a);
    if d > 1.0e-35 {
        let l = d.sqrt();
        a[0] *= 1.0 / l;
        a[1] *= 1.0 / l;
        l
    } else {
        *a = [0.0; 2];
        0.0
    }
}
fn cross2(a: F2, b: F2) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn safe_asin(x: f32) -> f32 {
    x.clamp(-1.0, 1.0).fasin()
}
/// `angle_normalized_v3v3`.
fn angle_n3(a: F3, b: F3) -> f32 {
    if dot3(a, b) >= 0.0 {
        2.0 * safe_asin(len3(sub3(a, b)) / 2.0)
    } else {
        std::f32::consts::PI - 2.0 * safe_asin(len3(add3(a, b)) / 2.0)
    }
}
/// `angle_normalized_v2v2`.
fn angle_n2(a: F2, b: F2) -> f32 {
    if dot2(a, b) >= 0.0 {
        2.0 * safe_asin(len2(sub2(a, b)) / 2.0)
    } else {
        std::f32::consts::PI - 2.0 * safe_asin(len2([a[0] + b[0], a[1] + b[1]]) / 2.0)
    }
}
/// `angle_signed_v2v2`.
fn angle_s2(a: F2, b: F2) -> f32 {
    let perp = a[1] * b[0] - a[0] * b[1];
    perp.fatan2(dot2(a, b))
}
fn signf(f: f32) -> f32 {
    if f < 0.0 { -1.0 } else { 1.0 }
}
/// `interpf(target, origin, t)`.
fn interpf(target: f32, origin: f32, t: f32) -> f32 {
    t * target + (1.0 - t) * origin
}

/// `normal_poly_v3` (Newell's method).
fn normal_poly(v: &[F3]) -> F3 {
    let mut n = [0.0f32; 3];
    let mut prev = v[v.len() - 1];
    for &cur in v {
        n[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
        n[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
        n[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
        prev = cur;
    }
    norm3(n)
}
/// `mid_v3_v3_array`.
fn mid_array(v: &[F3]) -> F3 {
    let f = 1.0 / v.len() as f32;
    let mut r = [0.0f32; 3];
    for &p in v {
        madd3(&mut r, p, f);
    }
    r
}
/// `normal_tri_v3`.
fn normal_tri(a: F3, b: F3, c: F3) -> F3 {
    norm3(cross3(sub3(a, b), sub3(b, c)))
}
/// `rotate_normalized_v3_v3v3fl`, keeping x and y (`map_to_plane_axis_angle_v2_v3v3fl`).
fn map_to_plane(co: F3, axis: F3, angle: f32) -> F2 {
    let (c, s) = (angle.fcos(), angle.fsin());
    let x = ((c + (1.0 - c) * axis[0] * axis[0]) * co[0]) + (((1.0 - c) * axis[0] * axis[1] - axis[2] * s) * co[1]) + (((1.0 - c) * axis[0] * axis[2] + axis[1] * s) * co[2]);
    let y = (((1.0 - c) * axis[0] * axis[1] + axis[2] * s) * co[0]) + ((c + (1.0 - c) * axis[1] * axis[1]) * co[1]) + (((1.0 - c) * axis[1] * axis[2] - axis[0] * s) * co[2]);
    [x, y]
}
/// `closest_to_line_v2` distance (`dist_to_line_v2`).
fn dist_to_line2(p: F2, l1: F2, l2: F2) -> f32 {
    let u = sub2(l2, l1);
    let h = sub2(p, l1);
    let den = dot2(u, u);
    let c = if den == 0.0 {
        l1
    } else {
        let l = dot2(u, h) / den;
        [l1[0] + u[0] * l, l1[1] + u[1] * l]
    };
    len2(sub2(c, p))
}
/// `dist_squared_to_line_segment_v2`.
fn dist_sq_seg2(p: F2, l1: F2, l2: F2) -> f32 {
    let u = sub2(l2, l1);
    let h = sub2(p, l1);
    let den = dot2(u, u);
    let lambda = if den == 0.0 { 0.0 } else { dot2(u, h) / den };
    let c = if lambda <= 0.0 {
        l1
    } else if lambda >= 1.0 {
        l2
    } else {
        [l1[0] + u[0] * lambda, l1[1] + u[1] * lambda]
    };
    let d = sub2(c, p);
    dot2(d, d)
}
/// `dist_squared_to_line_segment_v3`.
fn dist_sq_seg3(p: F3, l1: F3, l2: F3) -> f32 {
    let u = sub3(l2, l1);
    let h = sub3(p, l1);
    let lambda = if u == [0.0; 3] { 0.0 } else { dot3(u, h) / dot3(u, u) };
    let c = if lambda <= 0.0 {
        l1
    } else if lambda >= 1.0 {
        l2
    } else {
        [l1[0] + u[0] * lambda, l1[1] + u[1] * lambda, l1[2] + u[2] * lambda]
    };
    let d = sub3(c, p);
    dot3(d, d)
}
/// `area_tri_v2`.
fn area_tri2(a: F2, b: F2, c: F2) -> f32 {
    (0.5 * ((a[0] - b[0]) * (b[1] - c[1]) + (a[1] - b[1]) * (c[0] - b[0]))).abs()
}
/// `isect_point_poly_v2`.
fn point_in_poly2(pt: F2, v: &[F2]) -> bool {
    let n = v.len();
    let mut isect = false;
    let mut j = n - 1;
    for i in 0..n {
        if ((v[i][1] > pt[1]) != (v[j][1] > pt[1])) && (pt[0] < (v[j][0] - v[i][0]) * (pt[1] - v[i][1]) / (v[j][1] - v[i][1]) + v[i][0]) {
            isect = !isect;
        }
        j = i;
    }
    isect
}
/// `is_poly_convex_v2`.
fn poly_convex2(v: &[F2]) -> bool {
    let n = v.len();
    let mut flag = 0u8;
    let mut prev = v[n - 1];
    let mut dir_prev = sub2(v[n - 2], prev);
    for &cur in v {
        let dir_cur = sub2(prev, cur);
        let c = cross2(dir_prev, dir_cur);
        if c < 0.0 {
            flag |= 1;
        } else if c > 0.0 {
            flag |= 2;
        }
        if flag == 3 {
            return false;
        }
        dir_prev = dir_cur;
        prev = cur;
    }
    true
}

/// Why a bind fails (Blender's messages).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BindErr {
    Generic,
    Concave,
    Overlap,
}

impl BindErr {
    fn message(self) -> &'static str {
        match self {
            BindErr::Generic => "the target contains invalid polygons (Blender: \"Target contains invalid polygons\")",
            BindErr::Concave => "the target contains concave polygons (Blender: \"Target contains concave polygons\"); triangulate or split them",
            BindErr::Overlap => "the target contains overlapping vertices (Blender: \"Target contains overlapping vertices\"); merge them first",
        }
    }
}

/// `isPolyValid`.
fn poly_valid(c: &[F2]) -> Result<(), BindErr> {
    let n = c.len();
    if !poly_convex2(c) {
        return Err(BindErr::Concave);
    }
    let mut prev_prev = c[n - 2];
    let mut prev = c[n - 1];
    let mut prev_vec = sub2(prev, c[n - 2]);
    norm2(&mut prev_vec);
    for &ci in c {
        let mut cur_vec = sub2(ci, prev);
        let l = norm2(&mut cur_vec);
        if l < EPS {
            return Err(BindErr::Overlap);
        }
        let d = sub2(prev_prev, ci);
        if dot2(d, d) < EPS * EPS {
            return Err(BindErr::Overlap);
        }
        if 1.0 - dot2(prev_vec, cur_vec) < EPS {
            return Err(BindErr::Concave);
        }
        prev_prev = prev;
        prev = ci;
        prev_vec = cur_vec;
    }
    Ok(())
}

/// `mean_value_half_tan_v2_db`.
fn half_tan(d0: [f64; 2], l0: f64, d1: [f64; 2], l1: f64) -> f64 {
    let area = d0[0] * d1[1] - d0[1] * d1[0];
    if area != 0.0 {
        let dot = d0[0] * d1[0] + d0[1] * d1[1];
        let r = (l0 * l1 - dot) / area;
        if r.is_finite() {
            return r;
        }
    }
    0.0
}

/// `interp_weights_poly_v2` (mean value weights).
fn interp_weights_poly2(v: &[F2], co: F2) -> Vec<f32> {
    let n = v.len();
    let mut max_value = 0.0f32;
    for p in v {
        max_value = max_value.fmax((p[0] - co[0]).abs());
        max_value = max_value.fmax((p[1] - co[1]).abs());
    }
    let eps = 16.0 * EPS * max_value;
    let eps_sq = eps * eps;
    let dir = |a: F2| -> ([f64; 2], f64) {
        let d = [f64::from(a[0]) - f64::from(co[0]), f64::from(a[1]) - f64::from(co[1])];
        (d, (d[0] * d[0] + d[1] * d[1]).sqrt())
    };
    let mut w = vec![0.0f32; n];
    let mut total = 0.0f32;
    let (mut i_curr, mut i_next) = (n - 1, 0usize);
    let (mut dc, mut lc) = dir(v[n - 2]);
    let (mut dn, mut ln) = dir(v[n - 1]);
    let mut ht_prev = half_tan(dc, lc, dn, ln);
    let mut flag = 0u8;
    while i_next < n {
        if ln < f64::from(eps) {
            flag = 1;
            break;
        }
        if dist_sq_seg2(co, v[i_curr], v[i_next]) < eps_sq {
            flag = 2;
            break;
        }
        dc = dn;
        lc = ln;
        (dn, ln) = dir(v[i_next]);
        let ht = half_tan(dc, lc, dn, ln);
        w[i_curr] = if lc == 0.0 { 0.0 } else { ((ht_prev + ht) / lc) as f32 };
        total += w[i_curr];
        i_curr = i_next;
        i_next += 1;
        ht_prev = ht;
    }
    if flag != 0 {
        w.iter_mut().for_each(|x| *x = 0.0);
        if flag == 1 {
            w[i_curr] = 1.0;
        } else {
            let (a, b) = (v[i_curr], v[i_next]);
            let u = sub2(b, a);
            let h = sub2(co, a);
            let d = dot2(u, u);
            let fac = if d > 0.0 { dot2(u, h) / d } else { 0.0 }.clamp(0.0, 1.0);
            w[i_curr] = 1.0 - fac;
            w[i_next] = fac;
        }
    } else if total != 0.0 {
        for x in &mut w {
            *x /= total;
        }
    }
    w
}

/// `interp_weights_tri_v3` (barycentric weights on the dominant axis plane).
fn interp_weights_tri(a: F3, b: F3, c: F3, co: F3) -> [f32; 3] {
    let n = normal_tri(a, b, c);
    let (xn, yn, zn) = (n[0].abs(), n[1].abs(), n[2].abs());
    let (i, j) = if zn >= xn && zn >= yn {
        (0, 1)
    } else if yn >= xn && yn >= zn {
        (0, 2)
    } else {
        (1, 2)
    };
    let area = |v1: F3, v2: F3, v3: F3| 0.5 * ((v1[i] - v2[i]) * (v2[j] - v3[j]) + (v1[j] - v2[j]) * (v3[i] - v2[i]));
    let mut w = [area(b, c, co), area(c, a, co), area(a, b, co)];
    let tot = w[0] + w[1] + w[2];
    if tot != 0.0 {
        let f = 1.0 / tot;
        w = [w[0] * f, w[1] * f, w[2] * f];
        if w.iter().all(|x| x.is_finite()) {
            return w;
        }
    }
    [1.0 / 3.0; 3]
}
/// `isect_line_plane_v3` (the line is never parallel here; a parallel one returns `l1`).
fn isect_line_plane(l1: F3, l2: F3, plane_co: F3, plane_no: F3) -> F3 {
    let u = sub3(l2, l1);
    let h = sub3(l1, plane_co);
    let dot = dot3(plane_no, u);
    if dot.abs() > EPS {
        let lambda = -dot3(plane_no, h) / dot;
        [l1[0] + u[0] * lambda, l1[1] + u[1] * lambda, l1[2] + u[2] * lambda]
    } else {
        l1
    }
}
/// `closest_on_tri_to_point_v3`.
fn closest_on_tri(p: F3, v1: F3, v2: F3, v3: F3) -> F3 {
    let ab = sub3(v2, v1);
    let ac = sub3(v3, v1);
    let ap = sub3(p, v1);
    let d1 = dot3(ab, ap);
    let d2 = dot3(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return v1;
    }
    let bp = sub3(p, v2);
    let d3 = dot3(ab, bp);
    let d4 = dot3(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return v2;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let s = d1 - d3;
        if s == 0.0 {
            return v1;
        }
        let f = d1 / s;
        return [v1[0] + ab[0] * f, v1[1] + ab[1] * f, v1[2] + ab[2] * f];
    }
    let cp = sub3(p, v3);
    let d5 = dot3(ab, cp);
    let d6 = dot3(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return v3;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let s = d2 - d6;
        if s == 0.0 {
            return v1;
        }
        let f = d2 / s;
        return [v1[0] + ac[0] * f, v1[1] + ac[1] * f, v1[2] + ac[2] * f];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let s = (d4 - d3) + (d5 - d6);
        if s == 0.0 {
            return v2;
        }
        let f = (d4 - d3) / s;
        let r = sub3(v3, v2);
        return [v2[0] + r[0] * f, v2[1] + r[1] * f, v2[2] + r[2] * f];
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    // r = v1 + ab * v + ac * w (madd_v3_v3fl twice).
    let mut r = v1;
    madd3(&mut r, ab, v);
    madd3(&mut r, ac, w);
    r
}

/// Bind mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    CornerTris,
    Ngons,
    Centroid,
}

/// One `SDefBind`.
#[derive(Clone, Debug)]
struct Bind {
    mode: Mode,
    influence: f32,
    inds: Vec<usize>,
    weights: Vec<f32>,
    normal_dist: f32,
}

/// The target's topology as Blender's Surface Deform reads it.
struct Topo<'a> {
    mesh: &'a PolyMesh,
    /// Edges `(low, high)`.
    edges: Vec<(usize, usize)>,
    /// `corner_edges` per face, per corner.
    corner_edges: Vec<Vec<usize>>,
    /// Faces on each edge (`SDefEdgePolys`).
    edge_polys: Vec<Vec<usize>>,
    /// Edges of each vertex, in Blender's linked-list order (last edge first), and `num`.
    vert_edges: Vec<(Vec<usize>, usize)>,
    /// Rest positions in float.
    co: Vec<F3>,
    /// Corner triangles (target vertex indices) and their face.
    tris: Vec<([usize; 3], usize)>,
    bvh: TriBvh,
}

impl<'a> Topo<'a> {
    fn new(mesh: &'a PolyMesh) -> Result<Self, String> {
        if mesh.faces.is_empty() {
            return Err("the target has no faces (Blender: \"Target has no faces\")".into());
        }
        let mut index: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
        let mut edges = Vec::new();
        let mut corner_edges = Vec::with_capacity(mesh.faces.len());
        for f in &mesh.faces {
            let v = &f.verts;
            let n = v.len();
            let mut ce = vec![0usize; n];
            // Blender numbers a face's closing edge first.
            for k in 0..n {
                let i = (k + n - 1) % n;
                let (a, b) = (v[i], v[(i + 1) % n]);
                let key = (a.min(b), a.max(b));
                let e = *index.entry(key).or_insert_with(|| {
                    edges.push(key);
                    edges.len() - 1
                });
                ce[i] = e;
            }
            corner_edges.push(ce);
        }
        let mut edge_polys: Vec<Vec<usize>> = vec![Vec::new(); edges.len()];
        for (fi, ce) in corner_edges.iter().enumerate() {
            for &e in ce {
                if edge_polys[e].len() == 2 {
                    return Err("the target has edges with more than two faces (Blender: \"Target has edges with more than two polygons\")".into());
                }
                edge_polys[e].push(fi);
            }
        }
        let mut vert_edges: Vec<(Vec<usize>, usize)> = vec![(Vec::new(), 0); mesh.verts.len()];
        for (ei, &(a, b)) in edges.iter().enumerate() {
            for v in [a, b] {
                vert_edges[v].0.push(ei);
                vert_edges[v].1 += edge_polys[ei].len();
            }
        }
        for ve in &mut vert_edges {
            ve.0.reverse();
        }
        let co: Vec<F3> = mesh.verts.iter().map(|&p| f3(p)).collect();
        let mut tris = Vec::new();
        let mut soup = PolyMesh::default();
        soup.verts = mesh.verts.clone();
        for (fi, f) in mesh.faces.iter().enumerate() {
            for c in crate::shrinkwrap_blender::corner_tris(mesh, fi) {
                let t = c.map(|k| f.verts[k]);
                tris.push((t, fi));
                soup.add_face(t.to_vec(), 0, None);
            }
        }
        let bvh = TriBvh::build(&soup);
        Ok(Self { mesh, edges, corner_edges, edge_polys, vert_edges, co, tris, bvh })
    }

    /// The face of the nearest corner triangle (`BLI_bvhtree_find_nearest`), in float.
    fn nearest_face(&self, p: Vec3, pf: F3, cand: &mut Vec<usize>) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        let scan = |ti: usize, best: &mut Option<(f32, usize)>| {
            let (t, _) = self.tris[ti];
            let c = closest_on_tri(pf, self.co[t[0]], self.co[t[1]], self.co[t[2]]);
            let d = sub3(pf, c);
            let d2 = dot3(d, d);
            if best.is_none_or(|(b, _)| d2 < b) {
                *best = Some((d2, ti));
            }
        };
        match self.bvh.closest_point(p) {
            Some(hit) if self.bvh.len() == self.tris.len() => {
                // Every triangle within float noise of the nearest distance, scanned in order.
                let r = hit.dist * (1.0 + 1e-5) + 1e-6 * (1.0 + p.len());
                let q = Aabb { min: p - Vec3::splat(r), max: p + Vec3::splat(r) };
                self.bvh.query_aabb(&q, 0.0, cand);
                let mut ids: Vec<usize> = cand.iter().map(|&i| self.bvh.tris()[i].face_idx).collect();
                ids.sort_unstable();
                for ti in ids {
                    scan(ti, &mut best);
                }
            }
            _ => {
                for ti in 0..self.tris.len() {
                    scan(ti, &mut best);
                }
            }
        }
        best.map(|(_, ti)| self.tris[ti].1)
    }

    /// `nearestVert`.
    fn nearest_vert(&self, p: Vec3, pf: F3, cand: &mut Vec<usize>) -> Option<usize> {
        let fi = self.nearest_face(p, pf, cand)?;
        let mut max_dist = f32::MAX;
        let mut index = 0usize;
        for &e in &self.corner_edges[fi] {
            let (a, b) = self.edges[e];
            let d = dist_sq_seg3(pf, self.co[a], self.co[b]);
            if d < max_dist {
                max_dist = d;
                index = e;
            }
        }
        let (a, b) = self.edges[index];
        let (da, db) = (sub3(pf, self.co[a]), sub3(pf, self.co[b]));
        Some(if dot3(da, da) < dot3(db, db) { a } else { b })
    }
}

/// One `SDefBindPoly`.
#[derive(Clone, Default)]
struct BPoly {
    coords: Vec<F3>,
    coords_v2: Vec<F2>,
    point_v2: F2,
    weight_angular: f32,
    weight_dist_proj: f32,
    weight_dist: f32,
    weight: f32,
    scales: [f32; 2],
    scale_mid: f32,
    centroid: F3,
    centroid_v2: F2,
    normal: F3,
    cent_edgemid: [F2; 2],
    edgemid_angle: f32,
    point_edgemid_angles: [f32; 2],
    corner_edgemid_angles: [f32; 2],
    dominant_angle_weight: f32,
    index: usize,
    edge_inds: [usize; 2],
    edge_vert_inds: [usize; 2],
    corner_ind: usize,
    dominant_edge: usize,
    inside: bool,
}

const INF_ANGULAR: u8 = 1;
const INF_DIST_PROJ: u8 = 2;
const INF_DIST: u8 = 4;

/// `computeBindWeights`.
fn bind_weights(t: &Topo, point: F3, nearest: usize, falloff: f32) -> Result<Vec<BPoly>, BindErr> {
    let (vedges, num) = &t.vert_edges[nearest];
    let faces_num = num / 2;
    let world: F3 = [0.0, 0.0, 1.0];
    let mut avg_point_dist = 0.0f32;
    let mut inf = 0u8;
    let mut bp: Vec<BPoly> = Vec::with_capacity(faces_num);
    let mut corner_angles_of: Vec<[f32; 2]> = Vec::with_capacity(faces_num);
    for &e in vedges {
        for &poly in &t.edge_polys[e] {
            if bp.iter().any(|b| b.index == poly) {
                continue;
            }
            if bp.len() == faces_num {
                // The faces around the vertex do not close into a fan.
                return Err(BindErr::Generic);
            }
            let f = &t.mesh.faces[poly];
            let n = f.verts.len();
            let mut b = BPoly { index: poly, ..Default::default() };
            b.coords = f.verts.iter().map(|&v| t.co[v]).collect();
            for (j, &v) in f.verts.iter().enumerate() {
                if v == nearest {
                    b.corner_ind = j;
                    b.edge_vert_inds[0] = if j == 0 { n - 1 } else { j - 1 };
                    b.edge_vert_inds[1] = if j == n - 1 { 0 } else { j + 1 };
                    b.edge_inds[0] = t.corner_edges[poly][b.edge_vert_inds[0]];
                    b.edge_inds[1] = t.corner_edges[poly][j];
                }
            }
            b.centroid = mid_array(&b.coords);
            b.normal = normal_poly(&b.coords);
            let angle = angle_n3(b.normal, world);
            let axis = norm3(cross3(b.normal, world));
            b.point_v2 = map_to_plane(point, axis, angle);
            let fac = 1.0 / n as f32;
            for j in 0..n {
                let c = map_to_plane(b.coords[j], axis, angle);
                b.coords_v2.push(c);
                b.centroid_v2[0] += c[0] * fac;
                b.centroid_v2[1] += c[1] * fac;
            }
            poly_valid(&b.coords_v2)?;
            b.inside = point_in_poly2(b.point_v2, &b.coords_v2);
            b.weight_angular = 1.0;
            b.weight_dist_proj = len2(sub2(b.centroid_v2, b.point_v2));
            b.weight_dist = len3(sub3(b.centroid, point));
            avg_point_dist += b.weight_dist;
            let vert0 = b.coords_v2[b.edge_vert_inds[0]];
            let vert1 = b.coords_v2[b.edge_vert_inds[1]];
            let corner = b.coords_v2[b.corner_ind];
            for (k, v) in [vert0, vert1].into_iter().enumerate() {
                let mut m = [0.5 * (v[0] + corner[0]), 0.5 * (v[1] + corner[1])];
                m = sub2(m, b.centroid_v2);
                norm2(&mut m);
                b.cent_edgemid[k] = m;
            }
            b.scales[0] = dist_to_line2(b.centroid_v2, vert0, corner);
            b.scales[1] = dist_to_line2(b.centroid_v2, vert1, corner);
            b.edgemid_angle = angle_n2(b.cent_edgemid[0], b.cent_edgemid[1]);
            let mut tmp = sub2(corner, b.centroid_v2);
            norm2(&mut tmp);
            let corner_angles = [angle_s2(tmp, b.cent_edgemid[0]), angle_s2(tmp, b.cent_edgemid[1])];
            b.corner_edgemid_angles = [corner_angles[0].abs(), corner_angles[1].abs()];
            if b.scales[0] < EPS || b.scales[1] < EPS || b.edgemid_angle < EPS || b.corner_edgemid_angles[0] < EPS || b.corner_edgemid_angles[1] < EPS {
                return Err(BindErr::Generic);
            }
            if b.weight_dist < EPS {
                inf |= INF_DIST_PROJ | INF_DIST;
            } else if b.weight_dist_proj < EPS {
                inf |= INF_DIST_PROJ;
            } else {
                let mut cp = sub2(b.point_v2, b.centroid_v2);
                norm2(&mut cp);
                let mut pa = [angle_s2(cp, b.cent_edgemid[0]) * signf(corner_angles[0]), angle_s2(cp, b.cent_edgemid[1]) * signf(corner_angles[1])];
                if pa[0] <= 0.0 && pa[1] <= 0.0 {
                    if pa[0] < pa[1] {
                        pa[0] = b.edgemid_angle - pa[1];
                    } else {
                        pa[1] = b.edgemid_angle - pa[0];
                    }
                }
                b.point_edgemid_angles = [pa[0].fmax(0.0), pa[1].fmax(0.0)];
                b.scale_mid = area_tri2(vert0, corner, vert1) / len2(sub2(vert0, vert1)) * 2.0f32.sqrt();
                if b.inside {
                    let min_dist = b.scales[0].fmin(b.scales[1]);
                    b.scale_mid = interpf(b.scale_mid, (b.scales[0] + b.scales[1]) / 2.0, (b.weight_dist_proj / min_dist).fmin(1.0));
                }
                if b.scale_mid < EPS || b.point_edgemid_angles[0] + b.point_edgemid_angles[1] < EPS {
                    return Err(BindErr::Generic);
                }
            }
            corner_angles_of.push(corner_angles);
            bp.push(b);
        }
    }
    if bp.len() < faces_num || bp.is_empty() {
        // Blender reads zeroed bind polys here; a fan that does not close is refused instead.
        return Err(BindErr::Generic);
    }
    avg_point_dist /= faces_num as f32;

    if inf == 0 {
        for &e in vedges {
            let ep = &t.edge_polys[e];
            let mut found: Vec<(usize, usize)> = Vec::with_capacity(2);
            for (i, b) in bp.iter().enumerate() {
                if found.len() >= ep.len() {
                    break;
                }
                if ep.contains(&b.index) {
                    found.push((i, if b.edge_inds[0] == e { 0 } else { 1 }));
                }
            }
            let aw = |(i, k): (usize, usize), bp: &[BPoly]| angular_weight(bp[i].point_edgemid_angles[k], bp[i].edgemid_angle);
            if ep.len() == 1 && found.len() == 1 {
                let a = aw(found[0], &bp);
                bp[found[0].0].weight_angular *= a * a;
            } else if ep.len() == 2 && found.len() == 2 {
                let (a0, a1) = (aw(found[0], &bp), aw(found[1], &bp));
                bp[found[0].0].weight_angular *= a0 * a1;
                bp[found[1].0].weight_angular *= a0 * a1;
            }
        }
    }

    if inf == 0 {
        for b in &mut bp {
            let cw = [b.point_edgemid_angles[0] / b.corner_edgemid_angles[0], b.point_edgemid_angles[1] / b.corner_edgemid_angles[1]];
            if cw[0].is_nan() || cw[1].is_nan() {
                return Err(BindErr::Generic);
            }
            if cw[0] < cw[1] {
                b.dominant_edge = 0;
                b.dominant_angle_weight = cw[0];
            } else {
                b.dominant_edge = 1;
                b.dominant_angle_weight = cw[1];
            }
            if !(0.0..=1.0).contains(&b.dominant_angle_weight) {
                return Err(BindErr::Generic);
            }
            b.dominant_angle_weight = ((f64::from(b.dominant_angle_weight) * std::f64::consts::FRAC_PI_2) as f32).fsin();
            let ea = b.point_edgemid_angles[b.dominant_edge];
            let eb = b.point_edgemid_angles[1 - b.dominant_edge];
            let mut sw = ea / ea.fmax(b.edgemid_angle);
            sw /= sw + (eb / eb.fmax(b.edgemid_angle));
            let sqr = sw * sw;
            let mut inv = 1.0 - sw;
            inv *= inv;
            sw = sqr / (sqr + inv);
            b.scales[0] = interpf(b.scale_mid, interpf(b.scales[1 - b.dominant_edge], b.scales[b.dominant_edge], sw), b.dominant_angle_weight);
            b.weight_dist_proj /= b.scales[0];
            b.weight_dist_proj = b.weight_dist_proj.fpowf(falloff);
            b.weight_dist /= avg_point_dist;
            b.weight_dist = b.weight_dist.fpowf(falloff);
            if b.weight_dist < EPS {
                inf |= INF_DIST_PROJ | INF_DIST;
            } else if b.weight_dist_proj < EPS {
                inf |= INF_DIST_PROJ;
            } else if b.weight_angular < EPS {
                inf |= INF_ANGULAR;
            }
        }
    } else if inf & INF_DIST == 0 {
        for b in &mut bp {
            b.weight_dist /= avg_point_dist;
            b.weight_dist = b.weight_dist.fpowf(falloff);
            if b.weight_dist < EPS {
                inf |= INF_DIST;
            }
        }
    }

    let mut tot = 0.0f32;
    for b in &mut bp {
        b.weight = if inf & INF_DIST != 0 {
            if b.weight_dist < EPS { 1.0 } else { 0.0 }
        } else if inf & INF_DIST_PROJ != 0 {
            if b.weight_dist_proj < EPS { 1.0 / b.weight_dist } else { 0.0 }
        } else if inf & INF_ANGULAR != 0 {
            if b.weight_angular < EPS { 1.0 / b.weight_dist_proj / b.weight_dist } else { 0.0 }
        } else {
            1.0 / b.weight_angular / b.weight_dist_proj / b.weight_dist
        };
        b.weight = (f64::from(b.weight) * (f64::from(b.edgemid_angle) / std::f64::consts::PI)) as f32;
        tot += b.weight;
    }
    for b in &mut bp {
        b.weight /= tot;
    }
    Ok(bp)
}

/// `computeAngularWeight`.
fn angular_weight(point_angle: f32, edgemid_angle: f32) -> f32 {
    ((f64::from((point_angle / edgemid_angle).fmin(1.0)) * std::f64::consts::FRAC_PI_2) as f32).fsin()
}

/// `computeNormalDisplacement`.
fn normal_displacement(p: F3, proj: F3, normal: F3) -> f32 {
    let d = sub3(p, proj);
    let l = len3(d);
    if dot3(d, normal) < 0.0 { -l } else { l }
}

/// `bindVert`: the binds of one point.
fn bind_vert(t: &Topo, p: Vec3, falloff: f32, cand: &mut Vec<usize>) -> Result<Vec<Bind>, BindErr> {
    let pf = f3(p);
    let nearest = t.nearest_vert(p, pf, cand).ok_or(BindErr::Generic)?;
    let bp = bind_weights(t, pf, nearest, falloff)?;
    let mut out = Vec::new();
    for b in &bp {
        if b.weight < EPS {
            continue;
        }
        let f = &t.mesh.faces[b.index].verts;
        let n = f.len();
        if b.inside {
            let w = interp_weights_poly2(&b.coords_v2, b.point_v2);
            let mut proj = [0.0f32; 3];
            for (&c, &wj) in b.coords.iter().zip(&w) {
                madd3(&mut proj, c, wj);
            }
            out.push(Bind { mode: Mode::Ngons, influence: b.weight, inds: f.to_vec(), weights: w, normal_dist: normal_displacement(pf, proj, b.normal) });
            continue;
        }
        if 1.0 - b.dominant_angle_weight >= EPS {
            // sortPolyVertsEdge: start at the corner whose edge is the dominant one.
            let e = b.edge_inds[b.dominant_edge];
            let s = t.corner_edges[b.index].iter().position(|&x| x == e).unwrap_or(0);
            let inds: Vec<usize> = (0..n).map(|k| f[(s + k) % n]).collect();
            let (v1, v2, v3_) = (t.co[inds[0]], t.co[inds[1]], b.centroid);
            let cent = [(v1[0] + v2[0] + v3_[0]) / 3.0, (v1[1] + v2[1] + v3_[1]) / 3.0, (v1[2] + v2[2] + v3_[2]) / 3.0];
            let norm = normal_tri(v1, v2, v3_);
            let proj = isect_line_plane(pf, add3(pf, b.normal), cent, norm);
            let w = interp_weights_tri(v1, v2, v3_, proj);
            out.push(Bind { mode: Mode::Centroid, influence: b.weight * (1.0 - b.dominant_angle_weight), inds, weights: w.to_vec(), normal_dist: normal_displacement(pf, proj, b.normal) });
        }
        if b.dominant_angle_weight >= EPS {
            // sortPolyVertsTri: start at the corner before the nearest vertex.
            let s = b.edge_vert_inds[0];
            let inds: Vec<usize> = (0..n).map(|k| f[(s + k) % n]).collect();
            let (v1, v2, v3_) = (t.co[inds[0]], t.co[inds[1]], t.co[inds[2]]);
            let cent = [(v1[0] + v2[0] + v3_[0]) / 3.0, (v1[1] + v2[1] + v3_[1]) / 3.0, (v1[2] + v2[2] + v3_[2]) / 3.0];
            let norm = normal_tri(v1, v2, v3_);
            let proj = isect_line_plane(pf, add3(pf, b.normal), cent, norm);
            let w = interp_weights_tri(v1, v2, v3_, proj);
            out.push(Bind { mode: Mode::CornerTris, influence: b.weight * b.dominant_angle_weight, inds, weights: w.to_vec(), normal_dist: normal_displacement(pf, proj, b.normal) });
        }
    }
    Ok(out)
}

/// `deformVert`: where the bound point goes on the moved target.
fn deform_vert(binds: &[Bind], moved: &[F3], p: F3, factor: f32) -> F3 {
    let mut offset = [0.0f32; 3];
    let mut buf: Vec<F3> = Vec::new();
    for b in binds {
        buf.clear();
        buf.extend(b.inds.iter().map(|&i| moved[i]));
        let norm = normal_poly(&buf);
        let mut temp = [0.0f32; 3];
        match b.mode {
            Mode::CornerTris => {
                for k in 0..3 {
                    madd3(&mut temp, moved[b.inds[k]], b.weights[k]);
                }
            }
            Mode::Ngons => {
                for (&c, &wk) in buf.iter().zip(&b.weights) {
                    madd3(&mut temp, c, wk);
                }
            }
            Mode::Centroid => {
                let cent = mid_array(&buf);
                madd3(&mut temp, moved[b.inds[0]], b.weights[0]);
                madd3(&mut temp, moved[b.inds[1]], b.weights[1]);
                madd3(&mut temp, cent, b.weights[2]);
            }
        }
        madd3(&mut temp, norm, b.normal_dist);
        madd3(&mut offset, temp, b.influence);
    }
    let off = sub3(offset, p);
    let mut out = p;
    madd3(&mut out, off, factor);
    out
}

/// Blender's Surface Deform: binds `points` to `target_rest` (Bind with the given `falloff`,
/// Blender 2..16) and evaluates them on `target_moved` (the target's vertices moved, same faces),
/// scaled by `strength` and the per-point `weights` (Blender's vertex group; `None` = 1).
/// With `sparse`, points of weight 0 are not bound (Sparse Bind), so they cannot make the bind
/// fail. Returns the new positions, or Blender's bind error.
pub fn surface_deform_blender(
    points: &[Vec3],
    weights: Option<&[f64]>,
    sparse: bool,
    target_rest: &PolyMesh,
    target_moved: &[Vec3],
    falloff: f64,
    strength: f64,
) -> Result<Vec<Vec3>, String> {
    if target_moved.len() != target_rest.verts.len() {
        return Err(format!("the deformed target must have the same vertices as the target ({} vs {})", target_moved.len(), target_rest.verts.len()));
    }
    if !falloff.is_finite() || !(2.0..=16.0).contains(&falloff) {
        return Err(format!("falloff must be 2..=16 as in Blender (got {falloff})"));
    }
    if !strength.is_finite() {
        return Err(format!("strength must be finite (got {strength})"));
    }
    if target_moved.iter().any(|v| !v.is_finite()) || target_rest.verts.iter().any(|v| !v.is_finite()) {
        return Err("the target has non-finite vertices".into());
    }
    let topo = Topo::new(target_rest)?;
    let weight = |i: usize| -> f32 { weights.map_or(1.0, |w| w[i] as f32) };
    let mut cand = Vec::new();
    let mut binds: Vec<Option<Vec<Bind>>> = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        if sparse && weight(i) <= 0.0 {
            binds.push(None);
            continue;
        }
        if !p.is_finite() {
            return Err(format!("vertex {i} is not finite"));
        }
        let b = bind_vert(&topo, p, falloff as f32, &mut cand).map_err(|e| e.message().to_string())?;
        binds.push(Some(b));
    }
    if sparse && binds.iter().all(Option::is_none) {
        return Err("no vertices were bound (Blender: \"No vertices were bound\")".into());
    }
    let strength = strength as f32;
    let moved: Vec<F3> = target_moved.iter().map(|&p| f3(p)).collect();
    let mut out = points.to_vec();
    if strength == 0.0 {
        return Ok(out);
    }
    for (i, b) in binds.iter().enumerate() {
        let Some(b) = b else { continue };
        let w = weight(i);
        if w == 0.0 {
            continue;
        }
        out[i] = v3(deform_vert(b, &moved, f3(points[i]), strength * w));
    }
    Ok(out)
}
