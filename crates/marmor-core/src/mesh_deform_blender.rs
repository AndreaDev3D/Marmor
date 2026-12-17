//! Blender's Mesh Deform modifier (`MOD_meshdeform.cc`, harmonic coordinates of
//! `meshlaplacian.cc`, after Joshi et al., "Harmonic Coordinates for Character Articulation",
//! SIGGRAPH 2007). Bind: the cage's bounding cube is padded and cut into a grid of
//! `2^precision + 2` cells per side; every grid edge that crosses the cage records the crossing
//! and its mean value weights on the crossed face; cells are flood-filled from outside; then for
//! every cage vertex a Laplace equation over the inner cells (the crossings as boundary values)
//! gives its harmonic weight in each cell. A vertex inside the cage takes its weights by trilinear
//! interpolation of the cells (static bind), or keeps the cells' weights (dynamic bind); it then
//! moves by the weighted mean of the cage vertices' moves. Vertices outside the cage stay.
//! Blender computes all of this in float (the solve in double); so does this port.

use crate::fmath::Fmath;
use crate::laplacian_blender::{add3, cross3, dot3, f3, mul3, norm3, sub3, v3, F3};
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// The six grid neighbours (`MESHDEFORM_OFFSET[1..=6]`).
const OFFSET: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];
const LEN_THRESHOLD: f32 = 1e-6;
const DYN_MIN_INFLUENCE: f32 = 0.0005;
const STATIC_MIN_INFLUENCE: f32 = 0.00001;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Untyped,
    Boundary,
    Interior,
    Exterior,
}

/// A grid edge's crossing of the cage (`MDefBoundIsect`).
struct Isect {
    facing: bool,
    face: usize,
    len: f32,
    weights: Vec<f32>,
}

struct Cage {
    co: Vec<F3>,
    faces: Vec<Vec<usize>>,
    tris: Vec<[F3; 3]>,
    tri_face: Vec<usize>,
    tri_box: Vec<(F3, F3)>,
    normal: Vec<F3>,
}

/// `axis_dominant_v3_single`.
fn dominant(v: F3) -> usize {
    let (x, y, z) = (v[0].abs(), v[1].abs(), v[2].abs());
    if x > y {
        if x > z { 0 } else { 2 }
    } else if y > z {
        1
    } else {
        2
    }
}

/// `isect_ray_tri_watertight_v3` with its precalc: the distance along the unit `dir`.
fn ray_tri_watertight(org: F3, dir: F3, t: &[F3; 3]) -> Option<f32> {
    let kz = dominant(dir);
    let mut kx = if kz != 2 { kz + 1 } else { 0 };
    let mut ky = if kx != 2 { kx + 1 } else { 0 };
    if dir[kz] < 0.0 {
        std::mem::swap(&mut kx, &mut ky);
    }
    let inv = 1.0 / dir[kz];
    let (sx, sy, sz) = (dir[kx] * inv, dir[ky] * inv, inv);
    let (a, b, c) = (sub3(t[0], org), sub3(t[1], org), sub3(t[2], org));
    let (ax, ay) = (a[kx] - sx * a[kz], a[ky] - sy * a[kz]);
    let (bx, by) = (b[kx] - sx * b[kz], b[ky] - sy * b[kz]);
    let (cx, cy) = (c[kx] - sx * c[kz], c[ky] - sy * c[kz]);
    let u = cx * by - cy * bx;
    let v = ax * cy - ay * cx;
    let w = bx * ay - by * ax;
    if (u < 0.0 || v < 0.0 || w < 0.0) && (u > 0.0 || v > 0.0 || w > 0.0) {
        return None;
    }
    let det = u + v + w;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let tt = (u * a[kz] + v * b[kz] + w * c[kz]) * sz;
    // xor_fl(t, sign(det)): t with its sign flipped when det is negative.
    let sign_t = if det.is_sign_negative() { -tt } else { tt };
    if sign_t < 0.0 {
        return None;
    }
    Some(tt * (1.0 / det))
}

/// `normalize_v3_v3`: the unit vector and the length.
fn normalize_len(a: F3) -> (F3, f32) {
    let d = dot3(a, a);
    if d > 1.0e-35 {
        let d = d.sqrt();
        (mul3(a, 1.0 / d), d)
    } else {
        ([0.0; 3], 0.0)
    }
}

fn len3(a: F3) -> f32 {
    dot3(a, a).sqrt()
}

/// `dist_squared_to_line_segment_v3`.
fn dist_sq_segment(p: F3, l1: F3, l2: F3) -> f32 {
    let u = sub3(l2, l1);
    let close = if u == [0.0; 3] {
        l1
    } else {
        let lambda = dot3(u, sub3(p, l1)) / dot3(u, u);
        if lambda <= 0.0 {
            l1
        } else if lambda >= 1.0 {
            l2
        } else {
            add3(l1, mul3(u, lambda))
        }
    };
    let d = sub3(close, p);
    dot3(d, d)
}

/// `interp_weights_poly_v3`: mean value weights of `co` on the polygon `v`.
fn interp_weights_poly(v: &[F3], co: F3) -> Vec<f32> {
    let n = v.len();
    let mut w = vec![0.0f32; n];
    let mut max_value = 0.0f32;
    for p in v {
        for k in 0..3 {
            max_value = max_value.fmax((p[k] - co[k]).abs());
        }
    }
    let eps = 16.0 * f32::EPSILON * max_value;
    let eps_sq = eps * eps;
    let half_tan = |dc: (F3, f32), dn: (F3, f32)| -> f32 {
        let area = len3(cross3(dc.0, dn.0));
        if area != 0.0 {
            let r = (dc.1 * dn.1 - dot3(dc.0, dn.0)) / area;
            if r.is_finite() {
                return r;
            }
        }
        0.0
    };
    let dir = |p: F3| {
        let d = sub3(p, co);
        (d, len3(d))
    };
    let mut i_curr = n - 1;
    let mut i_next = 0usize;
    let mut d_curr;
    let mut d_next = dir(v[n - 1]);
    let mut ht_prev = half_tan(dir(v[n - 2]), d_next);
    let mut total = 0.0f32;
    let mut ix = 0u8;
    while i_next < n {
        if d_next.1 < eps {
            ix = 1;
            break;
        }
        if dist_sq_segment(co, v[i_curr], v[i_next]) < eps_sq {
            ix = 2;
            break;
        }
        d_curr = d_next;
        d_next = dir(v[i_next]);
        let ht = half_tan(d_curr, d_next);
        w[i_curr] = (ht_prev + ht) / d_curr.1;
        total += w[i_curr];
        i_curr = i_next;
        i_next += 1;
        ht_prev = ht;
    }
    if ix != 0 {
        w.iter_mut().for_each(|x| *x = 0.0);
        if ix == 1 {
            w[i_curr] = 1.0;
        } else {
            let (l1, l2) = (v[i_curr], v[i_next % n]);
            let u = sub3(l2, l1);
            let dd = dot3(u, u);
            let fac = if dd > 0.0 { dot3(u, sub3(co, l1)) / dd } else { 0.0 };
            let fac = fac.clamp(0.0, 1.0);
            w[i_curr] = 1.0 - fac;
            w[i_next % n] = fac;
        }
    } else if total != 0.0 {
        w.iter_mut().for_each(|x| *x /= total);
    }
    w
}

impl Cage {
    fn new(cage: &PolyMesh) -> Cage {
        let co: Vec<F3> = cage.verts.iter().map(|&p| f3(p)).collect();
        let faces: Vec<Vec<usize>> = cage.faces.iter().map(|f| f.verts.to_vec()).collect();
        let mut tris = Vec::new();
        let mut tri_face = Vec::new();
        for (fi, f) in cage.faces.iter().enumerate() {
            for t in crate::shrinkwrap_blender::corner_tris(cage, fi) {
                tris.push(t.map(|c| co[f.verts[c]]));
                tri_face.push(fi);
            }
        }
        let tri_box = tris
            .iter()
            .map(|t| {
                let mut lo = t[0];
                let mut hi = t[0];
                for p in &t[1..] {
                    for k in 0..3 {
                        lo[k] = lo[k].fmin(p[k]);
                        hi[k] = hi[k].fmax(p[k]);
                    }
                }
                (lo, hi)
            })
            .collect();
        // The face normals (Newell's sum; only their side of the ray is used).
        let normal = faces
            .iter()
            .map(|f| {
                let mut n = [0.0f32; 3];
                let mut prev = co[f[f.len() - 1]];
                for &v in f {
                    let cur = co[v];
                    n = add3(n, [(prev[1] - cur[1]) * (prev[2] + cur[2]), (prev[2] - cur[2]) * (prev[0] + cur[0]), (prev[0] - cur[0]) * (prev[1] + cur[1])]);
                    prev = cur;
                }
                norm3(n)
            })
            .collect();
        Cage { co, faces, tris, tri_face, tri_box, normal }
    }

    /// `meshdeform_ray_tree_intersect`: the nearest crossing of the segment `a`-`b`.
    fn intersect(&self, a: F3, b: F3) -> Option<Isect> {
        let vec = sub3(b, a);
        let (dir, vec_len) = normalize_len(vec);
        let (mut lo, mut hi) = (a, a);
        for k in 0..3 {
            lo[k] = lo[k].fmin(b[k]);
            hi[k] = hi[k].fmax(b[k]);
        }
        let mut best: Option<(f32, usize)> = None;
        for (ti, t) in self.tris.iter().enumerate() {
            let (tl, th) = self.tri_box[ti];
            if (0..3).any(|k| th[k] < lo[k] || tl[k] > hi[k]) {
                continue;
            }
            let Some(dist) = ray_tri_watertight(a, dir, t) else { continue };
            if dist > vec_len {
                continue;
            }
            let frac = dist / vec_len;
            if best.is_none_or(|(d, _)| frac < d) {
                best = Some((frac, ti));
            }
        }
        let (lambda, ti) = best?;
        let face = self.tri_face[ti];
        let facing = dot3(self.normal[face], dir) <= 0.0;
        let co = add3(a, mul3(vec, lambda));
        let len = len3(sub3(a, co)).fmax(LEN_THRESHOLD);
        let poly: Vec<F3> = self.faces[face].iter().map(|&v| self.co[v]).collect();
        Some(Isect { facing, face, len, weights: interp_weights_poly(&poly, co) })
    }

    /// `meshdeform_boundary_phi`: the crossing's weight of cage vertex `cv`.
    fn phi(&self, is: &Isect, cv: usize) -> f32 {
        self.faces[is.face].iter().position(|&v| v == cv).map_or(0.0, |i| is.weights[i])
    }
}

/// Compressed sparse rows.
struct Csr {
    start: Vec<usize>,
    col: Vec<usize>,
    val: Vec<f64>,
}

impl Csr {
    fn mul(&self, x: &[f64], out: &mut [f64]) {
        for (i, o) in out.iter_mut().enumerate() {
            *o = (self.start[i]..self.start[i + 1]).map(|k| self.val[k] * x[self.col[k]]).sum();
        }
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// BiCGSTAB to a relative residual of 1e-14 (Blender factors the matrix with a sparse LU; both
/// give the double solution well inside float precision).
fn bicgstab(m: &Csr, b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    let bn = dot(b, b).sqrt();
    let mut x = vec![0.0; n];
    if bn == 0.0 {
        return Some(x);
    }
    let mut r = b.to_vec();
    let r0 = r.clone();
    let (mut rho, mut alpha, mut omega) = (1.0f64, 1.0f64, 1.0f64);
    let mut v = vec![0.0; n];
    let mut p = vec![0.0; n];
    let mut s = vec![0.0; n];
    let mut t = vec![0.0; n];
    for _ in 0..20_000 {
        let rho1 = dot(&r0, &r);
        if rho1 == 0.0 || !rho1.is_finite() {
            return None;
        }
        let beta = (rho1 / rho) * (alpha / omega);
        for ((pi, ri), vi) in p.iter_mut().zip(&r).zip(&v) {
            *pi = ri + beta * (*pi - omega * vi);
        }
        m.mul(&p, &mut v);
        alpha = rho1 / dot(&r0, &v);
        for ((si, ri), vi) in s.iter_mut().zip(&r).zip(&v) {
            *si = ri - alpha * vi;
        }
        if dot(&s, &s).sqrt() <= 1e-14 * bn {
            for (xi, pi) in x.iter_mut().zip(&p) {
                *xi += alpha * pi;
            }
            return Some(x);
        }
        m.mul(&s, &mut t);
        let tt = dot(&t, &t);
        omega = if tt > 0.0 { dot(&t, &s) / tt } else { 0.0 };
        for ((xi, pi), si) in x.iter_mut().zip(&p).zip(&s) {
            *xi += alpha * pi + omega * si;
        }
        for ((ri, si), ti) in r.iter_mut().zip(&s).zip(&t) {
            *ri = si - omega * ti;
        }
        if dot(&r, &r).sqrt() <= 1e-14 * bn {
            return Some(x);
        }
        if omega == 0.0 {
            return None;
        }
        rho = rho1;
    }
    None
}

/// The Mesh Deform bind of `mesh` to `cage` and the evaluation with the cage moved to
/// `moved`: returns each vertex's displacement (zero outside the cage). `precision` is Blender's
/// Precision (grid of `2^precision + 2` cells), `dynamic` Blender's Dynamic.
pub fn mesh_deform_blender(mesh: &PolyMesh, cage: &PolyMesh, moved: &PolyMesh, precision: u32, dynamic: bool) -> Result<Vec<Vec3>, String> {
    if !(2..=10).contains(&precision) {
        return Err(format!("precision must be 2..=10 (got {precision})"));
    }
    if moved.verts.len() != cage.verts.len() {
        return Err(format!("the deformed cage must have the same vertices as the cage ({} vs {})", moved.verts.len(), cage.verts.len()));
    }
    if cage.faces.is_empty() {
        return Ok(vec![Vec3::ZERO; mesh.verts.len()]);
    }
    let c = Cage::new(cage);
    let nc = c.co.len();
    let verts: Vec<F3> = mesh.verts.iter().map(|&p| f3(p)).collect();
    // Grid: the cage's bounding cube, padded by 2.1 cells each side.
    let size = (2usize << (precision - 1)) + 2;
    let mut min = [f32::MAX; 3];
    let mut max = [-f32::MAX; 3];
    for p in &c.co {
        for k in 0..3 {
            min[k] = min[k].fmin(p[k]);
            max[k] = max[k].fmax(p[k]);
        }
    }
    let mut maxwidth = -1.0f32;
    for k in 0..3 {
        maxwidth = maxwidth.fmax(max[k] - min[k]);
    }
    let mut width = [0.0f32; 3];
    let mut half = [0.0f32; 3];
    for k in 0..3 {
        let center = (min[k] + max[k]) * 0.5;
        min[k] = center - maxwidth * 0.5;
        max[k] = center + maxwidth * 0.5;
        width[k] = (max[k] - min[k]) / (size - 4) as f32;
        min[k] -= 2.1 * width[k];
        max[k] += 2.1 * width[k];
        width[k] = (max[k] - min[k]) / size as f32;
        half[k] = width[k] * 0.5;
    }
    let size3 = size * size * size;
    let cells_work = (size3 * 6).saturating_mul(c.tris.len().max(1));
    if cells_work > 4_000_000_000 || size3.saturating_mul(nc) > 60_000_000 {
        return Err(format!("precision {precision} with {nc} cage vertices and {} cage triangles is too much work; lower precision or use a coarser cage", c.tris.len()));
    }
    // Which vertices are inside the cage (a ray to the outside leaves through a back face).
    let inside: Vec<bool> = verts
        .iter()
        .map(|&p| {
            OFFSET.iter().any(|o| {
                let out = [0, 1, 2].map(|k| p[k] + (max[k] - min[k] + 1.0) * o[k] as f32);
                c.intersect(p, out).is_some_and(|is| !is.facing)
            })
        })
        .collect();
    let index = |x: i32, y: i32, z: i32| -> Option<usize> {
        let s = size as i32;
        ((0..s).contains(&x) && (0..s).contains(&y) && (0..s).contains(&z)).then(|| (x + y * s + z * s * s) as usize)
    };
    let center = |x: i32, y: i32, z: i32| -> F3 { [min[0] + x as f32 * width[0] + half[0], min[1] + y as f32 * width[1] + half[1], min[2] + z as f32 * width[2] + half[2]] };
    let coords = |a: usize| -> (i32, i32, i32) {
        let z = a / (size * size);
        let y = (a - z * size * size) / size;
        let x = a - y * size - z * size * size;
        (x as i32, y as i32, z as i32)
    };
    // Crossings of the grid edges and boundary tags.
    let mut tag = vec![Tag::Untyped; size3];
    let mut isect: Vec<[Option<Isect>; 6]> = (0..size3).map(|_| [None, None, None, None, None, None]).collect();
    for a in 0..size3 {
        let (x, y, z) = coords(a);
        let p = center(x, y, z);
        for (i, o) in OFFSET.iter().enumerate() {
            if index(x + o[0], y + o[1], z + o[2]).is_none() {
                continue;
            }
            if let Some(is) = c.intersect(p, center(x + o[0], y + o[1], z + o[2])) {
                isect[a][i] = Some(is);
                tag[a] = Tag::Boundary;
            }
        }
    }
    // Flood fill the exterior from the padded corner.
    tag[0] = Tag::Exterior;
    let mut stack = vec![0usize];
    while let Some(a) = stack.pop() {
        let (x, y, z) = coords(a);
        for (i, o) in OFFSET.iter().enumerate() {
            if let Some(b) = index(x + o[0], y + o[1], z + o[2]) {
                if tag[b] == Tag::Untyped || (tag[b] == Tag::Boundary && isect[a][i].is_none()) {
                    tag[b] = Tag::Exterior;
                    stack.push(b);
                }
            }
        }
    }
    for t in &mut tag {
        if *t == Tag::Untyped {
            *t = Tag::Interior;
        }
    }
    let semibound: Vec<bool> = (0..size3).map(|a| tag[a] == Tag::Exterior && isect[a].iter().any(Option::is_some)).collect();
    let total_weight = |a: usize| -> f32 {
        let (x, y, z) = coords(a);
        let mut tot = 0.0f32;
        for (i, o) in OFFSET.iter().enumerate() {
            if index(x + o[0], y + o[1], z + o[2]).is_none() {
                continue;
            }
            tot += match &isect[a][i] {
                Some(is) => 1.0 / is.len,
                None if !semibound[a] => 1.0 / width[0],
                None => 0.0,
            };
        }
        tot
    };
    // The system over the non-exterior cells.
    let mut varidx = vec![usize::MAX; size3];
    let mut nvar = 0usize;
    for a in 0..size3 {
        if tag[a] != Tag::Exterior {
            varidx[a] = nvar;
            nvar += 1;
        }
    }
    let totw: Vec<f32> = (0..size3).map(|a| if tag[a] != Tag::Exterior || semibound[a] { total_weight(a) } else { 0.0 }).collect();
    let mut m = Csr { start: vec![0], col: Vec::new(), val: Vec::new() };
    for a in 0..size3 {
        if tag[a] == Tag::Exterior {
            continue;
        }
        let (x, y, z) = coords(a);
        let mut row: Vec<(usize, f64)> = vec![(varidx[a], 1.0)];
        for (i, o) in OFFSET.iter().enumerate() {
            let Some(b) = index(x + o[0], y + o[1], z + o[2]) else { continue };
            if tag[b] == Tag::Exterior || isect[a][i].is_some() {
                continue;
            }
            let w = (1.0 / width[0]) / totw[a];
            row.push((varidx[b], f64::from(-w)));
        }
        row.sort_by_key(|e| e.0);
        let mut merged: Vec<(usize, f64)> = Vec::with_capacity(row.len());
        for (j, v) in row {
            match merged.last_mut() {
                Some(l) if l.0 == j => l.1 += v,
                _ => merged.push((j, v)),
            }
        }
        for (j, v) in merged {
            m.col.push(j);
            m.val.push(v);
        }
        m.start.push(m.col.len());
    }
    // Per cage vertex: solve, fill the exterior cells, record the weights.
    let mut weights = vec![0.0f32; if dynamic { 0 } else { verts.len() * nc }];
    let mut dyngrid: Vec<Vec<(usize, f32)>> = vec![Vec::new(); if dynamic { size3 } else { 0 }];
    let mut phi = vec![0.0f32; size3];
    let gridvecs: Vec<F3> = verts.iter().map(|p| [0, 1, 2].map(|k| (p[k] - min[k] - half[k]) / width[k])).collect();
    for cv in 0..nc {
        let mut b = vec![0.0f64; nvar];
        for a in 0..size3 {
            if tag[a] == Tag::Exterior {
                continue;
            }
            for is in isect[a].iter().flatten() {
                let w = (1.0 / is.len) / totw[a];
                b[varidx[a]] += f64::from(w * c.phi(is, cv));
            }
        }
        let x = bicgstab(&m, &b).ok_or_else(|| "failed to find bind solution (increase precision?)".to_string())?;
        for a in 0..size3 {
            if !semibound[a] {
                continue;
            }
            phi[a] = 0.0;
            for is in isect[a].iter().flatten() {
                let w = (1.0 / is.len) / totw[a];
                phi[a] += w * c.phi(is, cv);
            }
        }
        for a in 0..size3 {
            if tag[a] != Tag::Exterior || semibound[a] {
                continue;
            }
            let (x0, y0, z0) = coords(a);
            let (mut s, mut n) = (0.0f32, 0.0f32);
            for o in &OFFSET {
                if let Some(nb) = index(x0 + o[0], y0 + o[1], z0 + o[2]) {
                    if semibound[nb] {
                        s += phi[nb];
                        n += 1.0;
                    }
                }
            }
            if n != 0.0 {
                phi[a] = s / n;
            }
        }
        for a in 0..size3 {
            if tag[a] != Tag::Exterior {
                phi[a] = x[varidx[a]] as f32;
            }
        }
        if dynamic {
            for (a, cell) in dyngrid.iter_mut().enumerate() {
                if phi[a] >= DYN_MIN_INFLUENCE {
                    cell.push((cv, phi[a]));
                }
            }
        } else {
            for (vi, g) in gridvecs.iter().enumerate() {
                if inside[vi] {
                    weights[vi * nc + cv] = interp(size, &phi, *g);
                }
            }
        }
    }
    // Evaluation: the cage vertices' moves, mixed by each vertex's weights.
    let dco: Vec<F3> = moved.verts.iter().zip(&c.co).map(|(&q, &p)| sub3(f3(q), p)).collect();
    let mut out = vec![Vec3::ZERO; verts.len()];
    if dynamic {
        // Cells keep their influences newest first (Blender prepends), normalized per cell.
        for cell in &mut dyngrid {
            cell.reverse();
            let mut tot = 0.0f32;
            for &(_, w) in cell.iter() {
                tot += w;
            }
            if tot > 0.0 {
                for e in cell.iter_mut() {
                    e.1 /= tot;
                }
            }
        }
        // The dynamic grid uses the first axis's cell width throughout (`dyncellwidth`).
        let dgrid: Vec<F3> = verts.iter().map(|p| [0, 1, 2].map(|k| (p[k] - min[k] - width[0] * 0.5) / width[0])).collect();
        for (vi, g) in dgrid.iter().enumerate() {
            if !inside[vi] {
                continue;
            }
            let mut co = [0.0f32; 3];
            let mut tot = 0.0f32;
            for (a, w) in corners(size, *g) {
                for &(cv, iw) in &dyngrid[a] {
                    let cw = w * iw;
                    co = add3(co, mul3(dco[cv], cw));
                    tot += cw;
                }
            }
            if tot > 0.0 {
                out[vi] = v3(mul3(co, 1.0 / tot));
            }
        }
    } else {
        for (vi, o) in out.iter_mut().enumerate() {
            let w = &weights[vi * nc..(vi + 1) * nc];
            let mut tot = 0.0f32;
            for &x in w {
                if x > STATIC_MIN_INFLUENCE {
                    tot += x;
                }
            }
            let mut co = [0.0f32; 3];
            let mut tw = 0.0f32;
            for (cv, &x) in w.iter().enumerate() {
                if x > STATIC_MIN_INFLUENCE {
                    let nw = x / tot;
                    co = add3(co, mul3(dco[cv], nw));
                    tw += nw;
                }
            }
            if tw > 0.0 {
                *o = v3(mul3(co, 1.0 / tw));
            }
        }
    }
    Ok(out)
}

/// The eight cells around grid position `g` with their trilinear weights (clamped to the grid).
fn corners(size: usize, g: F3) -> [(usize, f32); 8] {
    let iv = g.map(|x| x as i32 as f32);
    let dv = [g[0] - iv[0], g[1] - iv[1], g[2] - iv[2]];
    let s = size as i32;
    std::array::from_fn(|i| {
        let pick = |bit: usize, k: usize| if i & bit != 0 { (iv[k] as i32 + 1, dv[k]) } else { (iv[k] as i32, 1.0 - dv[k]) };
        let (x, wx) = pick(1, 0);
        let (y, wy) = pick(2, 1);
        let (z, wz) = pick(4, 2);
        let (x, y, z) = (x.clamp(0, s - 1), y.clamp(0, s - 1), z.clamp(0, s - 1));
        ((x + y * s + z * s * s) as usize, wx * wy * wz)
    })
}

/// `meshdeform_interp_w`: the trilinear mean of the cells' weights.
fn interp(size: usize, phi: &[f32], g: F3) -> f32 {
    let mut r = 0.0f32;
    let mut tot = 0.0f32;
    for (a, w) in corners(size, g) {
        r += w * phi[a];
        tot += w;
    }
    if tot > 0.0 { r / tot } else { r }
}
