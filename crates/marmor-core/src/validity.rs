//! One validity gate for operations that move vertices without changing the connectivity
//! (deformers, `cast`, `smooth_verts`, `deform`, lattices, `shrinkwrap`, ...).
//!
//! [`check_moved`] compares the moved mesh with the mesh before the move and refuses what the
//! move broke: non-finite coordinates, faces collapsed to zero area, vertices that landed on top
//! of each other, faces folded back onto their neighbours, a solid turned inside out or flattened,
//! and new self-intersections. Defects the input already had are not blamed on the move.
//! [`finish_moved`] keeps every face as it is (quads stay quads, n-gons stay n-gons, as in
//! Blender); only a face that is no longer a valid polygon (folded over or self-crossing in its
//! own plane, see [`polygon_is_valid`]) is split into triangles of its old layout. Then it runs
//! the check.

use crate::fmath::Fmath;
use crate::boolean::{check_self_intersections, check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::{HashMap, HashSet};

/// Scale of a mesh (bounding-box diagonal, never 0).
fn diag_of(m: &PolyMesh) -> f64 {
    let bb = m.aabb();
    if bb.is_valid() && bb.size().len().is_finite() {
        bb.size().len().fmax(1e-12)
    } else {
        1.0
    }
}

/// How many faces have no area, and where the first is.
fn slivers(m: &PolyMesh, tiny_area: f64) -> (usize, Option<Vec3>) {
    let mut flat = (0..m.faces.len()).filter(|&fi| m.face_area(fi) <= tiny_area);
    let first = flat.next();
    (usize::from(first.is_some()) + flat.count(), first.map(|fi| m.face_centroid(fi)))
}

/// Pairs of distinct used vertices closer than `tol` (counted once per pair), and where the first is.
fn coincident_pairs(m: &PolyMesh, tol: f64) -> (usize, Option<Vec3>) {
    let mut used = vec![false; m.verts.len()];
    for f in &m.faces {
        for &v in &f.verts {
            if v < used.len() {
                used[v] = true;
            }
        }
    }
    let cell = tol.fmax(1e-300) * 2.0;
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
    for (i, p) in m.verts.iter().enumerate() {
        if used[i] {
            grid.entry(key(*p)).or_default().push(i);
        }
    }
    let (mut n, mut first) = (0usize, None);
    for (i, p) in m.verts.iter().enumerate() {
        if !used[i] {
            continue;
        }
        let (kx, ky, kz) = key(*p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                        let near = list.iter().filter(|&&j| j > i && (m.verts[j] - *p).len_sq() <= tol * tol).count();
                        if near > 0 {
                            first.get_or_insert(*p);
                        }
                        n += near;
                    }
                }
            }
        }
    }
    (n, first)
}

/// Edges whose two faces fold back onto each other (normals within ~2.5 degrees of opposite).
pub(crate) fn folded_edges(m: &PolyMesh) -> HashSet<(usize, usize)> {
    let normals: Vec<Vec3> = (0..m.faces.len()).map(|fi| m.face_normal(fi)).collect();
    let mut first: HashMap<(usize, usize), usize> = HashMap::default();
    let mut out = HashSet::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a == b {
                continue;
            }
            let e = edge_key(a, b);
            match first.get(&e) {
                None => {
                    first.insert(e, fi);
                }
                Some(&g) => {
                    let (p, q) = (normals[g], normals[fi]);
                    if p.len_sq() > 1e-18 && q.len_sq() > 1e-18 && p.normalized().dot(q.normalized()) < -0.999 {
                        out.insert(e);
                    }
                }
            }
        }
    }
    out
}

/// " near (x, y, z)", or nothing when there is no place to name.
pub(crate) fn near(at: Option<Vec3>) -> String {
    at.filter(|p| p.is_finite()).map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default()
}

/// Check `out` (the vertices of `before` moved; faces the same or split into triangles) and
/// refuse what the move broke. `what` names the operation in the message; `hint` says what to
/// change (e.g. "use a smaller factor"). Defects already present in `before` are tolerated.
pub fn check_moved(before: &PolyMesh, out: &PolyMesh, what: &str, hint: &str) -> Result<(), String> {
    if out.verts.iter().any(|v| !v.is_finite()) {
        return Err(format!("{what}: produced non-finite coordinates"));
    }
    let diag = diag_of(out);
    let tiny = 1e-10 * diag * diag;
    // A place is named only where the move made it.
    let ((s0, _), (s1, at)) = (slivers(before, tiny), slivers(out, tiny));
    if s1 > s0 {
        let at = near(at.filter(|_| s0 == 0));
        return Err(format!(
            "{what}: {} faces collapsed to zero area{at} (vertices landed on top of each other); {hint}",
            s1 - s0
        ));
    }
    let tol = 1e-9 * diag;
    let ((c0, _), (c1, at)) = (coincident_pairs(before, tol), coincident_pairs(out, tol));
    if c1 > c0 {
        let at = near(at.filter(|_| c0 == 0));
        return Err(format!("{what}: {} vertex pair(s) landed on top of each other{at}; {hint}", c1 - c0));
    }
    let f0 = folded_edges(before);
    let folds: Vec<(usize, usize)> = folded_edges(out).into_iter().filter(|e| !f0.contains(e)).collect();
    if let Some(&(a, b)) = folds.iter().min() {
        let at = near(Some((out.verts[a] + out.verts[b]) * 0.5));
        return Err(format!(
            "{what}: the result passes through itself{at} ({} edge(s) folded flat, faces turned back onto their neighbours); {hint}",
            folds.len()
        ));
    }
    if !before.surface {
        let v0 = before.signed_volume();
        let v1 = out.signed_volume();
        if v0 > 0.0 && (v1 <= 1e-9 * v0 || !v1.is_finite()) {
            return Err(format!("{what}: the part collapsed or turned inside out (volume {v0:.4} -> {v1:.4}); {hint}"));
        }
    }
    if let (OverlapCheck::Overlap, at) = check_self_intersections_with_witness(out, SELF_INTERSECTION_BUDGET) {
        if check_self_intersections(before, SELF_INTERSECTION_BUDGET) != OverlapCheck::Overlap {
            return Err(format!("{what}: the result passes through itself{}; {hint}", near(at)));
        }
    }
    Ok(())
}

/// Faces that are no longer valid polygons become triangles of their old layout (`before`);
/// every other face is kept, bent or not ([`split_invalid_polygons`]). Then [`check_moved`].
/// Keeps the surface flag of `before`.
pub fn finish_moved(before: &PolyMesh, mut out: PolyMesh, what: &str, hint: &str) -> Result<PolyMesh, String> {
    if out.verts.iter().any(|v| !v.is_finite()) {
        return Err(format!("{what}: produced non-finite coordinates"));
    }
    split_invalid_polygons(before, &mut out);
    check_moved(before, &out, what, hint)?;
    out.surface = before.surface;
    Ok(out)
}

/// Unnormalised Newell normal of face `fi` (length = twice the projected area).
fn newell(m: &PolyMesh, fi: usize) -> Vec3 {
    let fv = &m.faces[fi].verts;
    let n = fv.len();
    let origin = m.verts[fv[0]];
    let mut s = Vec3::ZERO;
    for i in 0..n {
        let a = m.verts[fv[i]] - origin;
        let b = m.verts[fv[(i + 1) % n]] - origin;
        s.x += (a.y - b.y) * (a.z + b.z);
        s.y += (a.z - b.z) * (a.x + b.x);
        s.z += (a.x - b.x) * (a.y + b.y);
    }
    s
}

/// True when face `fi` is still a valid polygon: projected onto its own (Newell) plane no two
/// edges cross, and every triangle of its triangulation faces the same way as the polygon (it is
/// not folded). A bent (non-planar) polygon that passes is a valid polygon: renders, exports,
/// the volume and the checks all split it the same way, with [`PolyMesh::triangulate_face`]
/// (a quad along its shorter diagonal, or at the reflex corner when concave).
pub fn polygon_is_valid(m: &PolyMesh, fi: usize) -> bool {
    let fv = &m.faces[fi].verts;
    let n = fv.len();
    if n <= 3 {
        return true;
    }
    let nrm = newell(m, fi);
    let scale = fv.iter().map(|&v| (m.verts[v] - m.verts[fv[0]]).len_sq()).fold(0.0, f64::fmax);
    if nrm.len_sq() <= 1e-24 * scale * scale {
        // No net area: either collapsed (left to the collapsed-face check) or a polygon whose
        // halves cancel, such as a symmetric bow-tie (invalid).
        let o = m.verts[fv[0]];
        let spread = (1..n - 1)
            .map(|i| (m.verts[fv[i]] - o).cross(m.verts[fv[i + 1]] - o).len_sq())
            .fold(0.0, f64::fmax);
        return spread <= 1e-24 * scale * scale;
    }
    for [a, b, c] in m.triangulate_face(fi) {
        let t = (m.verts[b] - m.verts[a]).cross(m.verts[c] - m.verts[a]);
        if t.dot(nrm) < -1e-9 * t.len() * nrm.len() {
            return false;
        }
    }
    if n == 4 {
        // A quad whose triangles agree cannot have crossing edges.
        return true;
    }
    let nn = nrm.normalized();
    let u = if nn.x.abs() < 0.9 { nn.cross(Vec3::X).normalized() } else { nn.cross(Vec3::Y).normalized() };
    let v = nn.cross(u);
    let o = m.verts[fv[0]];
    let pts: Vec<(f64, f64)> = fv.iter().map(|&i| ((m.verts[i] - o).dot(u), (m.verts[i] - o).dot(v))).collect();
    let orient = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (a, b, c, d) = (pts[i], pts[(i + 1) % n], pts[j], pts[(j + 1) % n]);
            let (d1, d2) = (orient(a, b, c), orient(a, b, d));
            let (d3, d4) = (orient(c, d, a), orient(c, d, b));
            if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
                return false;
            }
        }
    }
    true
}

/// Split the faces of `after` (the vertices of `before` moved) that are no longer valid polygons
/// ([`polygon_is_valid`]) into triangles of their layout in `before`, keeping tags, material,
/// lineage and corner UVs. Every other face, bent or not, is kept as it is. Returns the number
/// of faces split.
pub fn split_invalid_polygons(before: &PolyMesh, after: &mut PolyMesh) -> usize {
    let bad: Vec<usize> = (0..after.faces.len()).filter(|&fi| !polygon_is_valid(after, fi)).collect();
    if bad.is_empty() {
        return 0;
    }
    let mut faces = Vec::with_capacity(after.faces.len() + bad.len());
    let mut k = 0;
    for (fi, f) in after.faces.iter().enumerate() {
        if k < bad.len() && bad[k] == fi {
            k += 1;
            for tri in before.triangulate_face(fi) {
                let mut nf = f.clone();
                nf.verts = smallvec::SmallVec::from_slice(&tri);
                nf.uvs = if f.uvs.len() == f.verts.len() {
                    tri.iter().filter_map(|v| f.verts.iter().position(|x| x == v).map(|c| f.uvs[c])).collect()
                } else {
                    Vec::new()
                };
                if nf.uvs.len() != 3 {
                    nf.uvs.clear();
                }
                faces.push(nf);
            }
        } else {
            faces.push(f.clone());
        }
    }
    after.faces = faces;
    bad.len()
}
