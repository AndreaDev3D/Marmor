//! Blender 5.1's vertex normals as the Displace and Wave modifiers read them
//! (`Mesh::vert_normals_true` and `Mesh::vert_normals`, `mesh_normals.cc`) and the Displace
//! offset (`MOD_displace.cc`), in Blender's float arithmetic.
//!
//! Blender weights each face normal by the corner angle from its approximate `acos` (max error
//! 4.5e-5), so on irregular meshes its vertex normals differ from exact angle-weighted ones by a
//! few 1e-6; the port keeps that.

use crate::laplacian_blender::{add3, dot3, f3, mul3, sub3, v3, F3};
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// `math::safe_acos_approx`.
fn acos_approx(x: f32) -> f32 {
    let f = x.abs();
    let m = if f < 1.0 { 1.0 - (1.0 - f) } else { 1.0 };
    let a = (1.0 - m).sqrt() * (1.570_796_4 + m * (-0.213_300_99 + m * (0.077_980_48 + m * -0.021_640_95)));
    if x < 0.0 { std::f32::consts::PI - a } else { a }
}

/// `math::normalize` (divides by the length; tiny vectors become zero).
fn normalize(a: F3) -> F3 {
    let d = dot3(a, a);
    if d > 1.0e-35 {
        let l = d.sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        [0.0; 3]
    }
}

/// `normal_calc_ngon` (Newell's method for every face, as `face_normals_true`).
fn face_normal(p: &[F3], f: &[usize]) -> F3 {
    let mut n = [0.0f32; 3];
    let mut prev = p[f[f.len() - 1]];
    for &v in f {
        let cur = p[v];
        n[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
        n[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
        n[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
        prev = cur;
    }
    // `normalize_v3`: multiplies by the reciprocal length.
    let d = dot3(n, n);
    if d > 1.0e-35 {
        mul3(n, 1.0 / d.sqrt())
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Sum of `corner_normal(face, corner) * corner angle` over the faces around each vertex
/// (ascending face index, as Blender's vertex-to-face map), normalised; a vertex without faces
/// takes its normalised position (`normals_calc_verts` / `mix_normals_corner_to_vert`).
fn mix<F: Fn(usize, usize) -> F3>(mesh: &PolyMesh, p: &[F3], corner_normal: F) -> Vec<F3> {
    let mut acc = vec![[0.0f32; 3]; p.len()];
    let mut used = vec![false; p.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        if k < 3 {
            continue;
        }
        for (ci, &v) in f.verts.iter().enumerate() {
            if v >= p.len() || f.verts[..ci].contains(&v) {
                continue;
            }
            let prev = p[f.verts[(ci + k - 1) % k]];
            let next = p[f.verts[(ci + 1) % k]];
            let a = normalize(sub3(prev, p[v]));
            let b = normalize(sub3(next, p[v]));
            let factor = acos_approx(dot3(a, b));
            acc[v] = add3(acc[v], mul3(corner_normal(fi, ci), factor));
            used[v] = true;
        }
    }
    acc.iter().zip(p).zip(&used).map(|((&a, &q), &u)| if u { normalize(a) } else { normalize(q) }).collect()
}

/// Blender's `Mesh::face_normals_true` in float: Newell's method for every face.
pub(crate) fn face_normals_true(mesh: &PolyMesh) -> Vec<F3> {
    let p: Vec<F3> = mesh.verts.iter().map(|&v| f3(v)).collect();
    mesh.faces.iter().map(|f| if f.verts.len() >= 3 { face_normal(&p, &f.verts) } else { [0.0, 0.0, 1.0] }).collect()
}

/// Blender's `Mesh::vert_normals_true`: face normals weighted by corner angle.
pub fn vert_normals_true(mesh: &PolyMesh) -> Vec<Vec3> {
    let p: Vec<F3> = mesh.verts.iter().map(|&v| f3(v)).collect();
    let fnor = face_normals_true(mesh);
    mix(mesh, &p, |fi, _| fnor[fi]).into_iter().map(v3).collect()
}

/// Blender's `Mesh::vert_normals`: with custom normals, the corner normals mixed onto vertices by
/// corner angle; otherwise [`vert_normals_true`].
pub fn vert_normals(mesh: &PolyMesh) -> Vec<Vec3> {
    let Some(custom) = crate::marks::custom_normals_world(mesh) else {
        return vert_normals_true(mesh);
    };
    let p: Vec<F3> = mesh.verts.iter().map(|&v| f3(v)).collect();
    mix(mesh, &p, |fi, ci| f3(custom[fi][ci])).into_iter().map(v3).collect()
}

/// The Displace offset of one vertex along a unit direction: `(value - midlevel) * strength *
/// weight`, clamped to +-10000, in float as Blender.
pub fn displace_delta(value: f64, midlevel: f64, strength: f64, weight: f64) -> f64 {
    let delta = value as f32 - midlevel as f32;
    let s = strength as f32 * weight as f32;
    f64::from((delta * s).clamp(-10000.0, 10000.0))
}

/// The RGB to XYZ offset of one vertex: `(rgb - midlevel) * strength * weight` per axis (not
/// clamped, as Blender).
pub fn displace_rgb(rgb: [f64; 3], midlevel: f64, strength: f64, weight: f64) -> Vec3 {
    let s = strength as f32 * weight as f32;
    let m = midlevel as f32;
    v3([(rgb[0] as f32 - m) * s, (rgb[1] as f32 - m) * s, (rgb[2] as f32 - m) * s])
}
