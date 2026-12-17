//! Blender's primitive UV maps (`calc_uvs`, on by default in every `bpy.ops.mesh.primitive_*_add`),
//! written onto Marmor's primitives after they are built: the Cube cross layout, the Cylinder /
//! Cone strip and cap discs, the UV Sphere's latitude-longitude map, the Ico Sphere's flattened
//! net, the Torus grid (`add_mesh_torus.py`). Ported from `bmo_primitive.cc` (Blender 5.1); each map
//! is read from the vertex positions in the primitive's own frame (before `at=` / `rot=`), so it
//! does not depend on Marmor's vertex or face order.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::f64::consts::{PI, TAU};

fn set(m: &mut PolyMesh, fi: usize, uvs: Vec<[f64; 2]>) {
    m.faces[fi].uvs = uvs.into_iter().map(|[u, v]| [u as f32, v as f32]).collect();
}

/// Blender's Cube map (`BM_mesh_calc_uvs_cube`): the six faces in Blender's order and loop start,
/// laid out as the usual cross. Works for any box centred on the origin (a scaled cube).
pub fn box_uvs(m: &mut PolyMesh) {
    // Blender's cube: vertex i = (x, y, z) signs from its bits (x slowest), faces as created.
    const FACES: [[usize; 4]; 6] = [[0, 1, 3, 2], [2, 3, 7, 6], [6, 7, 5, 4], [4, 5, 1, 0], [2, 6, 4, 0], [7, 3, 1, 5]];
    let mut table = [[[0.0f64; 2]; 4]; 6];
    let (mut x, mut y) = (0.375f32, 0.0f32);
    let width = 0.25f32;
    for face in &mut table {
        for (li, uv) in face.iter_mut().enumerate() {
            *uv = [x as f64, y as f64];
            match li {
                0 => x += width,
                1 => y += width,
                2 => x -= width,
                _ => y -= width,
            }
        }
        if y >= 0.75 && x > 0.125 {
            x = 0.125;
            y = 0.5;
        } else if x <= 0.125 {
            x = 0.625;
            y = 0.5;
        } else {
            y += 0.25;
        }
    }
    let code = |p: Vec3| usize::from(p.x > 0.0) * 4 + usize::from(p.y > 0.0) * 2 + usize::from(p.z > 0.0);
    for fi in 0..m.faces.len() {
        let codes: Vec<usize> = m.faces[fi].verts.iter().map(|&v| code(m.verts[v])).collect();
        let Some(bf) = FACES.iter().position(|f| codes.iter().all(|c| f.contains(c)) && codes.len() == 4) else {
            continue;
        };
        let uvs = codes.iter().map(|c| table[bf][FACES[bf].iter().position(|x| x == c).unwrap_or(0)]).collect();
        set(m, fi, uvs);
    }
}

/// Blender's Cylinder / Cone map (`BM_mesh_calc_uvs_cone`): side quads of a cylinder or frustum
/// unwrap to a strip (u from 1 down to 0 round the axis, starting at +Y), every other face (caps,
/// cone sides) is projected flat: faces pointing up onto the disc at (0.25, 0.25), the rest onto
/// the disc at (0.75, 0.25) (radius 0.24; without caps the strip fills the square and both discs
/// sit at (0.5, 0.5) with radius 0.5). `r_bot` / `r_top` are the radii at -z / +z.
pub fn cone_uvs(m: &mut PolyMesh, r_bot: f64, r_top: f64, segs: usize, capped: bool) {
    let segs = segs.max(1);
    let uv_width = 1.0 / segs as f64;
    let uv_height = if capped { 0.5 } else { 1.0 };
    let y0 = 1.0 - uv_height;
    let (cy, cx_top, cx_bot, rad) = if capped { (0.25, 0.25, 0.75, 0.24) } else { (0.5, 0.5, 0.5, 0.5) };
    let (rt, rb) = (if r_top > 1e-12 { r_top } else { 0.0 }, if r_bot > 1e-12 { r_bot } else { 0.0 });
    let scale_top = if rt != 0.0 {
        rad / rt
    } else if rb != 0.0 {
        rad / rb
    } else {
        rad
    };
    let scale_bot = if rb != 0.0 { rad / rb } else { scale_top };
    // Blender's vertex k sits at angle k * 360 / segs clockwise from +Y.
    let index = |p: Vec3| -> usize {
        let a = p.x.fatan2(p.y).rem_euclid(TAU);
        ((a / TAU * segs as f64).round() as usize) % segs
    };
    for fi in 0..m.faces.len() {
        let vs: Vec<Vec3> = m.faces[fi].verts.iter().map(|&v| m.verts[v]).collect();
        let zmin = vs.iter().map(|p| p.z).fold(f64::INFINITY, f64::fmin);
        let zmax = vs.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::fmax);
        let side = vs.len() == 4 && rt != 0.0 && rb != 0.0 && zmax - zmin > 1e-12;
        let uvs = if side {
            let ks: Vec<usize> = vs.iter().map(|&p| index(p)).collect();
            let (a, b) = (ks.iter().copied().min().unwrap_or(0), ks.iter().copied().max().unwrap_or(0));
            let first = if a == 0 && b == segs - 1 { segs - 1 } else { a };
            let zmid = 0.5 * (zmin + zmax);
            vs.iter()
                .zip(&ks)
                .map(|(p, &k)| {
                    let u = if k == first { 1.0 - first as f64 * uv_width } else { 1.0 - (first + 1) as f64 * uv_width };
                    [u, if p.z > zmid { y0 + uv_height } else { y0 }]
                })
                .collect()
        } else {
            let up = m.face_normal(fi).z > 0.0;
            vs.iter()
                .map(|p| if up { [cx_top + p.x * scale_top, cy + p.y * scale_top] } else { [cx_bot + p.x * scale_bot, cy + p.y * scale_bot] })
                .collect()
        };
        set(m, fi, uvs);
    }
}

/// Blender's UV Sphere map (`BM_mesh_calc_uvs_sphere`): u from the longitude, v from the
/// latitude, polar triangles take the longitude of their centre, faces across the seam are kept
/// whole, then the map is shifted so its smallest u is 0.
pub fn sphere_uvs(m: &mut PolyMesh) {
    let mut all: Vec<Vec<[f64; 2]>> = Vec::with_capacity(m.faces.len());
    for f in &m.faces {
        let n = f.verts.len();
        let (mut ax, mut ay) = (0.0, 0.0);
        if n == 3 {
            for &v in &f.verts {
                ax += m.verts[v].x;
                ay += m.verts[v].y;
            }
            ax /= 3.0;
            ay /= 3.0;
        }
        let mut uvs: Vec<[f64; 2]> = f
            .verts
            .iter()
            .map(|&v| {
                let p = m.verts[v];
                let mut theta = if n == 3 && p.x.abs() < 1e-4 && p.y.abs() < 1e-4 { ay.fatan2(ax) } else { p.y.fatan2(p.x) };
                if (theta - PI).abs() < 1e-4 {
                    theta = -PI;
                }
                let len = p.len();
                let phi = if len > 0.0 { (p.z / len).clamp(-1.0, 1.0).facos() } else { 0.0 };
                [0.5 + theta / TAU, 1.0 - phi / PI]
            })
            .collect();
        let mut imax = 0;
        for i in 1..n {
            if uvs[i][0] > uvs[imax][0] {
                imax = i;
            }
        }
        let umax = uvs[imax][0];
        for (i, uv) in uvs.iter_mut().enumerate() {
            if i != imax && umax - uv[0] > 0.5 {
                uv[0] += 1.0;
            }
        }
        all.push(uvs);
    }
    let minx = all.iter().flatten().map(|uv| uv[0]).fold(1.0f64, f64::fmin);
    for (fi, mut uvs) in all.into_iter().enumerate() {
        for uv in &mut uvs {
            uv[0] -= minx;
        }
        set(m, fi, uvs);
    }
}

/// Blender's Ico Sphere net (`icovert` / `icoface` / `icouvs` in `bmo_primitive.cc`): each of the
/// 20 base triangles keeps its place in the net and the subdivided faces inside it interpolate
/// it (the base triangle is found along the ray from the centre).
pub fn ico_uvs(m: &mut PolyMesh) {
    const V: [[f64; 3]; 12] = [
        [0.0, 0.0, -200.0],
        [144.72, -105.144, -89.443],
        [-55.277, -170.128, -89.443],
        [-178.885, 0.0, -89.443],
        [-55.277, 170.128, -89.443],
        [144.72, 105.144, -89.443],
        [55.277, -170.128, 89.443],
        [-144.72, -105.144, 89.443],
        [-144.72, 105.144, 89.443],
        [55.277, 170.128, 89.443],
        [178.885, 0.0, 89.443],
        [0.0, 0.0, 200.0],
    ];
    const F: [[usize; 3]; 20] = [
        [0, 1, 2],
        [1, 0, 5],
        [0, 2, 3],
        [0, 3, 4],
        [0, 4, 5],
        [1, 5, 10],
        [2, 1, 6],
        [3, 2, 7],
        [4, 3, 8],
        [5, 4, 9],
        [1, 10, 6],
        [2, 6, 7],
        [3, 7, 8],
        [4, 8, 9],
        [5, 9, 10],
        [6, 10, 11],
        [7, 6, 11],
        [8, 7, 11],
        [9, 8, 11],
        [10, 9, 11],
    ];
    const UV: [[f64; 2]; 60] = [
        [0.181819, 0.0],
        [0.272728, 0.157461],
        [0.090910, 0.157461],
        [0.272728, 0.157461],
        [0.363637, 0.0],
        [0.454546, 0.157461],
        [0.909091, 0.0],
        [1.0, 0.157461],
        [0.818182, 0.157461],
        [0.727273, 0.0],
        [0.818182, 0.157461],
        [0.636364, 0.157461],
        [0.545455, 0.0],
        [0.636364, 0.157461],
        [0.454546, 0.157461],
        [0.272728, 0.157461],
        [0.454546, 0.157461],
        [0.363637, 0.314921],
        [0.090910, 0.157461],
        [0.272728, 0.157461],
        [0.181819, 0.314921],
        [0.818182, 0.157461],
        [1.0, 0.157461],
        [0.909091, 0.314921],
        [0.636364, 0.157461],
        [0.818182, 0.157461],
        [0.727273, 0.314921],
        [0.454546, 0.157461],
        [0.636364, 0.157461],
        [0.545455, 0.314921],
        [0.272728, 0.157461],
        [0.363637, 0.314921],
        [0.181819, 0.314921],
        [0.090910, 0.157461],
        [0.181819, 0.314921],
        [0.0, 0.314921],
        [0.818182, 0.157461],
        [0.909091, 0.314921],
        [0.727273, 0.314921],
        [0.636364, 0.157461],
        [0.727273, 0.314921],
        [0.545455, 0.314921],
        [0.454546, 0.157461],
        [0.545455, 0.314921],
        [0.363637, 0.314921],
        [0.181819, 0.314921],
        [0.363637, 0.314921],
        [0.272728, 0.472382],
        [0.0, 0.314921],
        [0.181819, 0.314921],
        [0.090910, 0.472382],
        [0.727273, 0.314921],
        [0.909091, 0.314921],
        [0.818182, 0.472382],
        [0.545455, 0.314921],
        [0.727273, 0.314921],
        [0.636364, 0.472382],
        [0.363637, 0.314921],
        [0.545455, 0.314921],
        [0.454546, 0.472382],
    ];
    let base: Vec<[Vec3; 3]> = F.iter().map(|f| f.map(|i| Vec3::new(V[i][0], V[i][1], V[i][2]).normalized())).collect();
    // Barycentric coordinates of the ray through `d` on the plane of base triangle `t`.
    let bary = |t: &[Vec3; 3], d: Vec3| -> Option<[f64; 3]> {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let dn = d.dot(n);
        if dn <= 1e-12 {
            return None;
        }
        let p = d * (t[0].dot(n) / dn);
        let area = n.dot(n);
        let l0 = (t[1] - p).cross(t[2] - p).dot(n) / area;
        let l1 = (t[2] - p).cross(t[0] - p).dot(n) / area;
        Some([l0, l1, 1.0 - l0 - l1])
    };
    for fi in 0..m.faces.len() {
        let vs: Vec<Vec3> = m.faces[fi].verts.iter().map(|&v| m.verts[v]).collect();
        let c = vs.iter().fold(Vec3::ZERO, |s, &p| s + p);
        let Some(bf) = (0..20).max_by(|&a, &b| {
            let score = |i: usize| bary(&base[i], c).map_or(f64::NEG_INFINITY, |l| l[0].fmin(l[1]).fmin(l[2]));
            score(a).total_cmp(&score(b))
        }) else {
            continue;
        };
        let uvs = vs
            .iter()
            .map(|&p| {
                let l = bary(&base[bf], p).unwrap_or([1.0 / 3.0; 3]);
                let (a, b, cc) = (UV[3 * bf], UV[3 * bf + 1], UV[3 * bf + 2]);
                [l[0] * a[0] + l[1] * b[0] + l[2] * cc[0], l[0] * a[1] + l[1] * b[1] + l[2] * cc[1]]
            })
            .collect();
        set(m, fi, uvs);
    }
}

/// Blender's Torus map (`add_uvs` in `add_mesh_torus.py`): a `major_segs` x `minor_segs` grid,
/// started half a step in when the counts are not multiples of 4, as Blender rounds it.
pub fn torus_uvs(m: &mut PolyMesh, major_r: f64, major_segs: usize, minor_segs: usize) {
    let (maj, min) = (major_segs.max(1), minor_segs.max(1));
    let steps = |n: usize| -> Vec<(f64, f64)> {
        let step = 1.0 / n as f64;
        let init = 0.5 + 0.5f64 % step;
        let wrap = 1.0 - step / 2.0;
        let (mut prev, mut next) = (init, init + step);
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push((prev, next));
            prev = if next > wrap { next - 1.0 } else { next };
            next = prev + step;
        }
        out
    };
    let (us, vs) = (steps(maj), steps(min));
    let idx = |a: f64, n: usize| -> usize { ((a.rem_euclid(TAU) / TAU * n as f64).round() as usize) % n };
    for fi in 0..m.faces.len() {
        let ps: Vec<Vec3> = m.faces[fi].verts.iter().map(|&v| m.verts[v]).collect();
        let ij: Vec<(usize, usize)> = ps
            .iter()
            .map(|p| {
                let rho = (p.x * p.x + p.y * p.y).sqrt();
                (idx(p.y.fatan2(p.x), maj), idx(p.z.fatan2(rho - major_r), min))
            })
            .collect();
        let first = |vals: Vec<usize>, n: usize| -> usize {
            let (a, b) = (vals.iter().copied().min().unwrap_or(0), vals.iter().copied().max().unwrap_or(0));
            if a == 0 && b == n - 1 && n > 1 {
                n - 1
            } else {
                a
            }
        };
        let i0 = first(ij.iter().map(|x| x.0).collect(), maj);
        let j0 = first(ij.iter().map(|x| x.1).collect(), min);
        let uvs = ij
            .iter()
            .map(|&(i, j)| [if i == i0 { us[i0].0 } else { us[i0].1 }, if j == j0 { vs[j0].0 } else { vs[j0].1 }])
            .collect();
        set(m, fi, uvs);
    }
}

/// Renumber the vertices of `m` in the order of `reference` (Blender's vertex order for the same
/// primitive), matching positions. Leaves `m` unchanged unless every vertex has its match.
pub fn reorder_like(m: &mut PolyMesh, reference: &[Vec3]) {
    if reference.len() != m.verts.len() {
        return;
    }
    let scale = m.verts.iter().map(|p| p.x.abs().fmax(p.y.abs()).fmax(p.z.abs())).fold(1e-9f64, f64::fmax);
    let tol = 1e-9 * scale;
    let mut new_of = vec![usize::MAX; m.verts.len()];
    for (ni, r) in reference.iter().enumerate() {
        let Some(old) = (0..m.verts.len()).find(|&o| new_of[o] == usize::MAX && (m.verts[o] - *r).len() <= tol) else {
            return;
        };
        new_of[old] = ni;
    }
    let mut verts = vec![Vec3::ZERO; m.verts.len()];
    for (old, &ni) in new_of.iter().enumerate() {
        verts[ni] = m.verts[old];
    }
    m.verts = verts;
    for f in &mut m.faces {
        for v in f.verts.iter_mut() {
            *v = new_of[*v];
        }
    }
}

/// Put the faces of `m` in the order of `reference` (Blender's face list for the same primitive,
/// in Blender's vertex numbering after [`reorder_like`]), each starting at the same corner as
/// Blender's (corner UVs move with their corners). Leaves `m` unchanged unless every reference
/// face matches a face of `m` with the same corners in the same cyclic order.
pub fn faces_like(m: &mut PolyMesh, reference: &[Vec<usize>]) {
    if reference.len() != m.faces.len() {
        return;
    }
    let mut by_set: std::collections::HashMap<Vec<usize>, Vec<usize>> = std::collections::HashMap::new();
    for (fi, f) in m.faces.iter().enumerate() {
        let mut key: Vec<usize> = f.verts.to_vec();
        key.sort_unstable();
        by_set.entry(key).or_default().push(fi);
    }
    let mut used = vec![false; m.faces.len()];
    let mut out = Vec::with_capacity(m.faces.len());
    for r in reference {
        let mut key = r.clone();
        key.sort_unstable();
        let Some(fi) = by_set.get(&key).and_then(|c| c.iter().copied().find(|&i| !used[i])) else {
            return;
        };
        let f = &m.faces[fi];
        let n = r.len();
        let Some(s) = f.verts.iter().position(|&v| v == r[0]) else {
            return;
        };
        if f.verts.len() != n || r.iter().enumerate().any(|(j, &v)| f.verts[(s + j) % n] != v) {
            return;
        }
        used[fi] = true;
        let mut nf = f.clone();
        nf.verts = (0..n).map(|j| f.verts[(s + j) % n]).collect();
        if f.uvs.len() == n {
            nf.uvs = (0..n).map(|j| f.uvs[(s + j) % n]).collect();
        }
        out.push(nf);
    }
    m.faces = out;
}

/// Blender's face list for a Cube (`bmo_create_cube_exec`), vertices in [`cube_order`].
pub fn cube_faces() -> Vec<Vec<usize>> {
    vec![vec![0, 1, 3, 2], vec![2, 3, 7, 6], vec![6, 7, 5, 4], vec![4, 5, 1, 0], vec![2, 6, 4, 0], vec![7, 3, 1, 5]]
}

/// Blender's face list for a Cylinder / Cone (`bmo_create_cone_exec`), vertices in
/// [`cone_order`]: `pointed` = a top radius of 0; `fan` = triangle-fan caps; `capped` = n-gon caps
/// (ignored with `fan`). The n-gon top cap sits before the last two sides, as Blender lists it.
pub fn cone_faces(segs: usize, pointed: bool, fan: bool, capped: bool) -> Vec<Vec<usize>> {
    let n = segs.max(3);
    let mut out: Vec<Vec<usize>> = Vec::new();
    if pointed {
        if fan {
            let (c, a, r) = (0, n + 1, |k: usize| 1 + k % n);
            for k in 0..n {
                out.push(vec![c, r(k), r(k + 1)]);
                out.push(vec![r(k), a, r(k + 1)]);
            }
        } else {
            out = (0..n).map(|k| vec![k, n, (k + 1) % n]).collect();
            if capped {
                out.insert(n - 2, (0..n).collect());
            }
        }
    } else if fan {
        let (b, t) = (|k: usize| 2 + 2 * (k % n), |k: usize| 3 + 2 * (k % n));
        for k in 0..n {
            out.push(vec![0, b(k), b(k + 1)]);
            out.push(vec![1, t(k + 1), t(k)]);
            out.push(vec![b(k), t(k), t(k + 1), b(k + 1)]);
        }
    } else {
        let (b, t) = (|k: usize| 2 * (k % n), |k: usize| 2 * (k % n) + 1);
        out = (0..n).map(|k| vec![b(k), t(k), t(k + 1), b(k + 1)]).collect();
        if capped {
            let mut top = vec![t(1)];
            top.extend((0..n - 1).map(|j| t(n - j)));
            out.insert(n - 2, top);
            out.push((0..n).map(b).collect());
        }
    }
    out
}

/// Blender's vertex order for a Cube of size (sx, sy, sz): x slowest, then y, then z.
pub fn cube_order(sx: f64, sy: f64, sz: f64) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(8);
    for x in [-0.5, 0.5] {
        for y in [-0.5, 0.5] {
            for z in [-0.5, 0.5] {
                out.push(Vec3::new(x * sx, y * sy, z * sz));
            }
        }
    }
    out
}

/// Blender's vertex order for a Cylinder / Cone (`bmo_create_cone_exec`): the cap centres when
/// the ends are fans, then bottom and top vertex in turn round the axis (clockwise from +Y); a
/// pointed top keeps the bottom ring then the tip. `None` when Blender's order is not modelled.
pub fn cone_order(r_bot: f64, r_top: f64, h: f64, segs: usize, fan: bool) -> Option<Vec<Vec3>> {
    let hz = 0.5 * h;
    let ring = |r: f64, k: usize, z: f64| {
        let a = TAU * k as f64 / segs as f64;
        Vec3::new(r * a.fsin(), r * a.fcos(), z)
    };
    let mut out = Vec::new();
    if r_bot <= 1e-9 {
        return None;
    }
    if r_top <= 1e-9 {
        if fan {
            out.push(Vec3::new(0.0, 0.0, -hz));
        }
        out.extend((0..segs).map(|k| ring(r_bot, k, -hz)));
        out.push(Vec3::new(0.0, 0.0, hz));
        return Some(out);
    }
    if fan {
        out.push(Vec3::new(0.0, 0.0, -hz));
        out.push(Vec3::new(0.0, 0.0, hz));
    }
    for k in 0..segs {
        out.push(ring(r_bot, k, -hz));
        out.push(ring(r_top, k, hz));
    }
    Some(out)
}
