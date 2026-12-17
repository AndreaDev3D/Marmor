//! Slices for the deformers (Simple Deform, curve, lattice): when a part has too few vertices
//! along the deformed axis to curve, it is cut by planes across that axis. Faces are split along
//! the planes, never triangulated, so a grid stays a grid of polygons (Blender's way: the user
//! adds loop cuts). A part with no extent along the axis, or with enough distinct vertex levels
//! along it already, is left as it is.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use std::collections::BTreeMap;

fn comp(p: Vec3, axis: usize) -> f64 {
    [p.x, p.y, p.z][axis]
}

/// Distinct vertex levels along `axis` (within `tol`), sorted.
fn levels(mesh: &PolyMesh, axis: usize, tol: f64) -> Vec<f64> {
    let mut used = vec![false; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in &f.verts {
            used[v] = true;
        }
    }
    let mut xs: Vec<f64> = mesh.verts.iter().enumerate().filter(|(i, _)| used[*i]).map(|(_, &p)| comp(p, axis)).collect();
    xs.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for x in xs {
        if out.last().is_none_or(|&l| x - l > tol) {
            out.push(x);
        }
    }
    out
}

/// Cut `mesh` into `steps` slices across `axis` (0 = x, 1 = y, 2 = z) when it needs them: not when
/// it has no extent along the axis, nor when it already has `steps + 1` or more vertex levels
/// along it. Returns the mesh and the number of planes cut.
pub fn slice_for_deform(mesh: &PolyMesh, axis: usize, steps: usize, op_id: u32) -> (PolyMesh, usize) {
    let steps = steps.clamp(1, 64);
    let bb = mesh.aabb();
    let (lo, hi) = (comp(bb.min, axis), comp(bb.max, axis));
    let scale = bb.size().len().fmax(1e-300);
    let tol = 1e-9 * scale;
    if (hi - lo).partial_cmp(&(1e-6 * scale)) != Some(std::cmp::Ordering::Greater) {
        return (mesh.clone(), 0);
    }
    let have = levels(mesh, axis, (hi - lo) * 1e-6);
    if have.len() > steps {
        return (mesh.clone(), 0);
    }
    let cuts: Vec<f64> = (1..steps)
        .map(|i| lo + (hi - lo) * i as f64 / steps as f64)
        .filter(|c| have.iter().all(|l| (l - c).abs() > (hi - lo) * 1e-6))
        .collect();
    if cuts.is_empty() {
        return (mesh.clone(), 0);
    }
    let mut m = mesh.clone();
    // Data indexed by vertex, edge or face does not follow the new elements (as before slicing
    // replaced the mesh); UVs on faces are interpolated.
    m.attrs = Default::default();
    m.marks = Default::default();
    for &c in &cuts {
        slice_plane(&mut m, axis, c, tol, op_id);
    }
    (m, cuts.len())
}

/// Split every face of `m` by the plane `axis = c`.
fn slice_plane(m: &mut PolyMesh, axis: usize, c: f64, tol: f64, op_id: u32) {
    let d: Vec<f64> = m
        .verts
        .iter()
        .map(|&p| {
            let x = comp(p, axis) - c;
            if x.abs() <= tol { 0.0 } else { x }
        })
        .collect();
    // One new point per crossed edge, shared by both faces (sorted map: same ids every run).
    let mut mid: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut verts = m.verts.clone();
    let mut faces = Vec::with_capacity(m.faces.len());
    for f in &m.faces {
        let n = f.verts.len();
        let has_uv = f.uvs.len() == n;
        let mut ring: SmallVec<[usize; 8]> = SmallVec::new();
        let mut ring_uv: Vec<[f32; 2]> = Vec::new();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            ring.push(a);
            if has_uv {
                ring_uv.push(f.uvs[i]);
            }
            if (d[a] < 0.0 && d[b] > 0.0) || (d[a] > 0.0 && d[b] < 0.0) {
                let t = d[a] / (d[a] - d[b]);
                let key = (a.min(b), a.max(b));
                let v = *mid.entry(key).or_insert_with(|| {
                    let (p, q) = (verts[key.0], verts[key.1]);
                    let (dp, dq) = (d[key.0], d[key.1]);
                    let mut x = p + (q - p) * (dp / (dp - dq));
                    match axis {
                        0 => x.x = c,
                        1 => x.y = c,
                        _ => x.z = c,
                    }
                    verts.push(x);
                    verts.len() - 1
                });
                ring.push(v);
                if has_uv {
                    let (ua, ub) = (f.uvs[i], f.uvs[(i + 1) % n]);
                    let t = t as f32;
                    ring_uv.push([ua[0] + (ub[0] - ua[0]) * t, ua[1] + (ub[1] - ua[1]) * t]);
                }
            }
        }
        let dist = |v: usize| if v < d.len() { d[v] } else { 0.0 };
        // Split where exactly two corners lie on the plane, not neighbours, with corners on both
        // sides; a face the plane meets more often (concave) only takes the new points.
        let k = ring.len();
        let on: SmallVec<[usize; 4]> = (0..k).filter(|&i| dist(ring[i]) == 0.0).collect();
        let both = ring.iter().any(|&v| dist(v) < 0.0) && ring.iter().any(|&v| dist(v) > 0.0);
        if both && on.len() == 2 && on[1] - on[0] != 1 && on[0] + k - on[1] != 1 {
            let (i, j) = (on[0], on[1]);
            for (s, e) in [(i, j), (j, i + k)] {
                let idx: Vec<usize> = (s..=e).map(|x| x % k).collect();
                let mut nf = f.clone();
                nf.verts = idx.iter().map(|&x| ring[x]).collect();
                nf.uvs = if has_uv { idx.iter().map(|&x| ring_uv[x]).collect() } else { Vec::new() };
                nf.op_id = op_id;
                faces.push(nf);
            }
        } else {
            let mut nf = f.clone();
            if k != n {
                nf.verts = ring.into_iter().collect();
                nf.uvs = ring_uv;
            }
            faces.push(nf);
        }
    }
    m.verts = verts;
    m.faces = faces;
}
