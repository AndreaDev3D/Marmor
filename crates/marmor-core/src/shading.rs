//! Smooth shading normals that do not change when faces are split without changing the shape.
//!
//! Imprint, knife, inset and boolean seams split faces into pieces that lie in the original
//! face's plane, and add points on its edges and inside it. Plain per-face averaging then shades
//! the part differently: the pieces carry different areas into the average at the old corners,
//! and a new point has only the one plane around it, so it takes that plane's normal instead of
//! the blend the original face showed there (a lighter disc with wedges where a panel was cut).
//!
//! Here the faces are first grouped into flat patches (coplanar faces joined across smooth
//! edges), and each patch counts as one face:
//!
//! - At a corner of the surface (a vertex where some patch turns), the normal is the average of
//!   the patch normals, weighted by patch area and the patch's opening angle there, as plain
//!   averaging does for unsplit faces.
//! - A point on a straight stretch of patch border takes the normal interpolated along that
//!   stretch between the corners that end it.
//! - A point inside a patch takes the mean-value interpolation of the patch's border normals.
//!
//! An imprinted part therefore shades like the part before the imprint.

use crate::fmath::Fmath;
use crate::marks::{self, UnionFind};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::normals::{corner_fans, Weighting};
use crate::hash::{HashMap, HashSet};
use std::f64::consts::PI;

/// Opening angles within this of a straight angle (or a full turn) count as flat.
const FLAT_RAD: f64 = 1e-7;
/// Faces are coplanar when the smaller one's corners lie within this share of the pair's size
/// from the larger one's plane.
const COPLANAR_REL: f64 = 1e-8;

/// Corner normals of `mesh` (see the module docs): smooth fans across edges that are not in
/// `sharp` and (with `angle_deg`) not sharper than that.
pub fn corner_normals(mesh: &PolyMesh, angle_deg: Option<f64>, sharp: &HashSet<(usize, usize)>, w: Weighting) -> Vec<Vec<Vec3>> {
    // A polygon of more than four corners that is not flat shades as its triangles (the pieces a
    // cut through it leaves). A bent quad (bevel corner patches, deformed quads) keeps its own
    // (Newell) normal, as Blender shades it.
    let bent: Vec<usize> = (0..mesh.faces.len()).filter(|&fi| mesh.faces[fi].verts.len() > 4 && !is_flat(mesh, fi)).collect();
    if !bent.is_empty() {
        let mut proxy = mesh.clone();
        proxy.marks = Default::default();
        let mut tri_of: Vec<Option<(usize, usize)>> = vec![None; mesh.faces.len()];
        let mut extra = Vec::new();
        for &fi in &bent {
            let tris = shading_tris(mesh, fi);
            for (ti, t) in tris.iter().enumerate() {
                let mut nf = mesh.faces[fi].clone();
                nf.verts = smallvec::SmallVec::from_slice(t);
                nf.uvs.clear();
                if ti == 0 {
                    proxy.faces[fi] = nf;
                    tri_of[fi] = Some((fi, 0));
                } else {
                    extra.push(nf);
                }
            }
        }
        let first = proxy.faces.len();
        proxy.faces.extend(extra);
        let pn = corner_normals(&proxy, angle_deg, sharp, w);
        // Map each corner of a bent face to a proxy triangle holding that vertex.
        let mut at: HashMap<(usize, usize), Vec3> = HashMap::default();
        let mut k = first;
        for &fi in &bent {
            let tris = shading_tris(mesh, fi);
            for (ti, t) in tris.iter().enumerate() {
                let pf = if ti == 0 { fi } else { let x = k; k += 1; x };
                for (c, &v) in t.iter().enumerate() {
                    at.entry((fi, v)).or_insert(pn[pf][c]);
                }
            }
        }
        return (0..mesh.faces.len())
            .map(|fi| match tri_of[fi] {
                None => pn[fi].clone(),
                Some(_) => mesh.faces[fi].verts.iter().map(|&v| at.get(&(fi, v)).copied().unwrap_or(Vec3::new(0.0, 0.0, 1.0))).collect(),
            })
            .collect();
    }
    let nf = mesh.faces.len();
    let (fan, off) = corner_fans(mesh, angle_deg, sharp);
    let nfan = fan.len();
    let raw: Vec<Vec3> = (0..nf).map(|fi| mesh.face_normal(fi)).collect();
    let valid: Vec<bool> = raw.iter().map(|n| n.is_finite() && n.len_sq() > 1e-18).collect();
    let unit: Vec<Vec3> = raw.iter().zip(&valid).map(|(n, &ok)| if ok { n.normalized() } else { Vec3::ZERO }).collect();
    let area: Vec<f64> = (0..nf).map(|fi| mesh.face_area(fi)).collect();

    // 1. Flat patches.
    let mut uf = UnionFind::new(nf);
    for (e, f, g, _) in marks::edge_face_pairs(mesh) {
        if sharp.contains(&e) || !valid[f] || !valid[g] {
            continue;
        }
        let (big, small) = if area[f] >= area[g] { (f, g) } else { (g, f) };
        if unit[big].dot(unit[small]) < 0.0 {
            continue;
        }
        let p0 = mesh.verts[mesh.faces[big].verts[0]];
        let size = face_size(mesh, big).fmax(face_size(mesh, small));
        let flat = mesh.faces[small].verts.iter().all(|&v| (mesh.verts[v] - p0).dot(unit[big]).abs() <= COPLANAR_REL * size);
        if flat {
            uf.union(f, g);
        }
    }
    let patch: Vec<usize> = (0..nf).map(|fi| uf.find(fi)).collect();
    let mut p_area: HashMap<usize, f64> = HashMap::default();
    let mut p_norm: HashMap<usize, Vec3> = HashMap::default();
    for fi in 0..nf {
        if valid[fi] {
            *p_area.entry(patch[fi]).or_insert(0.0) += area[fi];
            *p_norm.entry(patch[fi]).or_insert(Vec3::ZERO) += raw[fi];
        }
    }
    for n in p_norm.values_mut() {
        *n = n.normalized();
    }

    // 2. Opening angle of each patch at each fan.
    // Ordered, so the sums below (and the exported normals) are the same on every run.
    let mut fan_patch: std::collections::BTreeMap<(usize, usize), f64> = std::collections::BTreeMap::new();
    for fi in 0..nf {
        if !valid[fi] {
            continue;
        }
        for ci in 0..mesh.faces[fi].verts.len() {
            *fan_patch.entry((fan[off[fi] + ci], patch[fi])).or_insert(0.0) += interior_angle(mesh, fi, ci, unit[fi]);
        }
    }
    let is_flat_angle = |a: f64| (a - PI).abs() <= FLAT_RAD || (a - 2.0 * PI).abs() <= FLAT_RAD;
    let mut real = vec![false; nfan];
    let mut seen = vec![false; nfan];
    for (&(k, _), &a) in &fan_patch {
        seen[k] = true;
        if !is_flat_angle(a) {
            real[k] = true;
        }
    }

    // 3. Corners of the surface: patch normals weighted by area and opening angle.
    let mut normal = vec![Vec3::ZERO; nfan];
    let mut done = vec![false; nfan];
    for (&(k, p), &a) in &fan_patch {
        if real[k] {
            let wt = match w {
                Weighting::Angle => edge_angle(a),
                Weighting::Area => p_area[&p],
                Weighting::AreaAngle => p_area[&p] * edge_angle(a),
            };
            normal[k] += p_norm[&p] * wt;
        }
    }
    for k in 0..nfan {
        if real[k] && normal[k].len_sq() > 1e-30 {
            normal[k] = normal[k].normalized();
            done[k] = true;
        }
    }

    // Patch borders: directed edges of a patch's faces whose other side is not in the patch.
    let mut owner: HashMap<(usize, usize), usize> = crate::hash::map_for(nf * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut next_b: HashMap<(usize, usize), usize> = HashMap::default();
    let mut prev_b: HashMap<(usize, usize), usize> = HashMap::default();
    let mut fan_at: HashMap<(usize, usize), usize> = HashMap::default();
    let mut loops_of: HashMap<usize, Vec<(usize, usize)>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        if !valid[fi] {
            continue;
        }
        let p = patch[fi];
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            fan_at.entry((p, a)).or_insert(fan[off[fi] + i]);
            let inside = owner.get(&(b, a)).is_some_and(|&g| patch[g] == p && valid[g]);
            if !inside {
                next_b.entry((p, a)).or_insert(b);
                prev_b.entry((p, b)).or_insert(a);
                loops_of.entry(p).or_default().push((a, b));
            }
        }
    }

    // 4. Points on a straight stretch of patch border: interpolate between its end corners.
    let mut flat_fans: Vec<(usize, usize, usize)> = Vec::new(); // (fan, patch, vertex)
    let mut first_patch: HashMap<usize, (usize, f64, usize)> = HashMap::default();
    for fi in 0..nf {
        if !valid[fi] {
            continue;
        }
        for (ci, &v) in mesh.faces[fi].verts.iter().enumerate() {
            let k = fan[off[fi] + ci];
            if real[k] || !seen[k] {
                continue;
            }
            let a = fan_patch[&(k, patch[fi])];
            let e = first_patch.entry(k).or_insert((patch[fi], a, v));
            // Prefer a patch the point is on the border of (angle pi), lowest patch id.
            let border = (a - PI).abs() <= FLAT_RAD;
            let cur_border = (e.1 - PI).abs() <= FLAT_RAD;
            if (border && !cur_border) || (border == cur_border && patch[fi] < e.0) {
                *e = (patch[fi], a, v);
            }
        }
    }
    for (&k, &(p, a, v)) in &first_patch {
        flat_fans.push((k, p, v));
        let _ = a;
    }
    flat_fans.sort_unstable();
    let walk = |p: usize, v: usize, step: &HashMap<(usize, usize), usize>| -> Option<(usize, f64)> {
        let mut cur = v;
        let mut dist = 0.0;
        for _ in 0..100_000 {
            let nx = *step.get(&(p, cur))?;
            dist += (mesh.verts[nx] - mesh.verts[cur]).len();
            cur = nx;
            if cur == v {
                return None;
            }
            let k = *fan_at.get(&(p, cur))?;
            if real[k] {
                return Some((k, dist));
            }
        }
        None
    };
    let mut interior: Vec<(usize, usize, usize)> = Vec::new();
    for &(k, p, v) in &flat_fans {
        let a = fan_patch[&(k, p)];
        if (a - PI).abs() <= FLAT_RAD {
            if let (Some((ka, da)), Some((kb, db))) = (walk(p, v, &next_b), walk(p, v, &prev_b)) {
                if done[ka] && done[kb] && da + db > 0.0 {
                    let n = normal[ka] * (db / (da + db)) + normal[kb] * (da / (da + db));
                    if n.len_sq() > 1e-30 {
                        normal[k] = n.normalized();
                        done[k] = true;
                    }
                }
            }
        } else {
            interior.push((k, p, v));
        }
    }

    // 5. Points inside a patch: mean-value interpolation of its border normals.
    for &(k, p, v) in &interior {
        let Some(edges) = loops_of.get(&p) else { continue };
        let n_p = p_norm[&p];
        let u = any_perp(n_p);
        let t = n_p.cross(u);
        let o = mesh.verts[v];
        let to2 = |x: usize| {
            let d = mesh.verts[x] - o;
            (d.dot(u), d.dot(t))
        };
        let mut acc = Vec3::ZERO;
        let mut wsum = 0.0;
        let mut ok = true;
        for &(a, b) in edges {
            let (Some(&ka), Some(&kb)) = (fan_at.get(&(p, a)), fan_at.get(&(p, b))) else {
                ok = false;
                break;
            };
            if !done[ka] || !done[kb] {
                ok = false;
                break;
            }
            let (pa, pb) = (to2(a), to2(b));
            let (ra, rb) = ((pa.0 * pa.0 + pa.1 * pa.1).sqrt(), (pb.0 * pb.0 + pb.1 * pb.1).sqrt());
            if ra <= 0.0 || rb <= 0.0 {
                ok = false;
                break;
            }
            let ang = (pa.0 * pb.1 - pa.1 * pb.0).fatan2(pa.0 * pb.0 + pa.1 * pb.1);
            let th = (ang * 0.5).ftan();
            acc += normal[ka] * (th / ra) + normal[kb] * (th / rb);
            wsum += th / ra + th / rb;
        }
        if ok && wsum.abs() > 1e-300 {
            let n = acc * (1.0 / wsum);
            if n.len_sq() > 1e-30 {
                normal[k] = n.normalized();
                done[k] = true;
            }
        }
    }

    // 6. Anything left (degenerate faces, open stretches without corners): plain averaging.
    let mut fallback = vec![Vec3::ZERO; nfan];
    for fi in 0..nf {
        if !valid[fi] {
            continue;
        }
        for ci in 0..mesh.faces[fi].verts.len() {
            let wt = match w {
                Weighting::Angle => edge_angle(interior_angle(mesh, fi, ci, unit[fi])),
                Weighting::Area => area[fi].fmax(1e-12),
                Weighting::AreaAngle => area[fi].fmax(1e-12) * edge_angle(interior_angle(mesh, fi, ci, unit[fi])),
            };
            fallback[fan[off[fi] + ci]] += unit[fi] * wt;
        }
    }
    (0..nf)
        .map(|fi| {
            let f = &mesh.faces[fi];
            (0..f.verts.len())
                .map(|ci| {
                    let k = fan[off[fi] + ci];
                    if done[k] {
                        normal[k]
                    } else if fallback[k].len_sq() > 1e-30 {
                        fallback[k].normalized()
                    } else if valid[fi] {
                        unit[fi]
                    } else {
                        incident_normal(mesh, &unit, &valid, f.verts[ci])
                    }
                })
                .collect()
        })
        .collect()
}

fn face_size(mesh: &PolyMesh, fi: usize) -> f64 {
    let f = &mesh.faces[fi];
    let k = f.verts.len();
    (0..k).map(|i| (mesh.verts[f.verts[(i + 1) % k]] - mesh.verts[f.verts[i]]).len()).fold(0.0, f64::fmax)
}

fn any_perp(n: Vec3) -> Vec3 {
    let a = if n.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    n.cross(a).normalized()
}

fn incident_normal(mesh: &PolyMesh, unit: &[Vec3], valid: &[bool], v: usize) -> Vec3 {
    let mut acc = Vec3::ZERO;
    for (fi, f) in mesh.faces.iter().enumerate() {
        if valid[fi] && f.verts.contains(&v) {
            acc += unit[fi] * mesh.face_area(fi);
        }
    }
    if acc.len_sq() > 1e-30 { acc.normalized() } else { Vec3::new(0.0, 0.0, 1.0) }
}

/// Triangles a bent face shades as: the fan from the corner that leaves the best-shaped
/// triangles, none turned against the face (a fan of a face whose side is a run of nearly
/// collinear points, as a cut along a curve leaves, would otherwise hold triangles of three of
/// those points, whose normals point anywhere). The plain triangulation when no fan fits.
fn shading_tris(mesh: &PolyMesh, fi: usize) -> Vec<[usize; 3]> {
    let f = &mesh.faces[fi].verts;
    let k = f.len();
    let n = mesh.face_normal(fi);
    if n.len_sq() <= 1e-30 {
        return mesh.triangulate_face(fi).to_vec();
    }
    let n = n.normalized();
    let mut best: Option<(f64, usize)> = None;
    for c in 0..k {
        let mut q = f64::INFINITY;
        for i in 1..k - 1 {
            let (a, b, d) = (mesh.verts[f[c]], mesh.verts[f[(c + i) % k]], mesh.verts[f[(c + i + 1) % k]]);
            let cr = (b - a).cross(d - a);
            let longest = (b - a).len_sq().fmax((d - b).len_sq()).fmax((a - d).len_sq());
            if cr.dot(n) <= 0.0 || longest <= 0.0 {
                q = -1.0;
                break;
            }
            // Twice the area over the longest side squared, and how well the triangle faces
            // the way the face does.
            q = q.fmin(cr.len() / longest * cr.normalized().dot(n));
        }
        if q > 0.0 && best.is_none_or(|b| q > b.0) {
            best = Some((q, c));
        }
    }
    match best {
        Some((_, c)) => (1..k - 1).map(|i| [f[c], f[(c + i) % k], f[(c + i + 1) % k]]).collect(),
        None => mesh.triangulate_face(fi).to_vec(),
    }
}

/// Interior angle of face `fi` at corner `ci` (reflex corners above pi), about its normal `n`.
fn interior_angle(mesh: &PolyMesh, fi: usize, ci: usize, n: Vec3) -> f64 {
    let f = &mesh.faces[fi];
    let k = f.verts.len();
    let p = mesh.verts[f.verts[ci]];
    let a = mesh.verts[f.verts[(ci + k - 1) % k]] - p;
    let b = mesh.verts[f.verts[(ci + 1) % k]] - p;
    if a.len_sq() <= 1e-30 || b.len_sq() <= 1e-30 {
        return 0.0;
    }
    // The angle between the two edges in space (Blender's corner weight; on a bent face it is not
    // the angle seen along the normal), reflex when the corner turns against the normal.
    let c = b.cross(a);
    let ang = c.len().fatan2(b.dot(a));
    if c.dot(n) < 0.0 { 2.0 * PI - ang } else { ang }
}
/// Blender's corner weight for an opening angle: the angle between the two edges, at most pi (a
/// reflex corner of an L-shaped face weighs its 90 degrees, not 270, as in Blender's vertex
/// normals; measured on a smooth L prism against Blender 5.1).
fn edge_angle(a: f64) -> f64 {
    if a > PI { 2.0 * PI - a } else { a }
}

/// True when every corner of face `fi` lies in its plane (to rounding).
fn is_flat(mesh: &PolyMesh, fi: usize) -> bool {
    let n = mesh.face_normal(fi);
    if !n.is_finite() || n.len_sq() <= 1e-18 {
        return true;
    }
    let n = n.normalized();
    let f = &mesh.faces[fi];
    let p0 = mesh.verts[f.verts[0]];
    let tol = COPLANAR_REL * face_size(mesh, fi);
    f.verts.iter().all(|&v| (mesh.verts[v] - p0).dot(n).abs() <= tol)
}