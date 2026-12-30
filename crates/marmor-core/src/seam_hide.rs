//! Seams where nobody looks: `hide_seams(toward=)` stores on every vertex how well a seam is hidden
//! there, and a bake opens each tooth, horn, claw or hose with one cut along the best hidden way,
//! at every level of detail anew. Without it the bake lays a part out in flat pieces, with seams on
//! all sides.

use crate::attributes::{point_weights, vertex_groups};
use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::uv_unwrap::{unwrap_islands, UnwrapOptions};
use crate::PolyMesh;
use std::collections::BTreeSet;

/// The vertex group: 1 = nobody sees a seam here, 0 = in full view.
pub const GROUP: &str = "hidden_seam";
/// Faces that meet at a sharper angle than this are laid out apart (the foot of a tooth).
const SHARP_DEG: f64 = 75.0;
/// An opened shell whose texels differ more in size than this is laid out in flat pieces instead.
const UNEVEN: f64 = 5.0;

/// Store `weight(point, normal)` for every vertex.
pub fn mark(mesh: &mut PolyMesh, weight: &dyn Fn(Vec3, Vec3) -> f64) -> Result<(), String> {
    let normals = crate::deformers::vertex_normals(mesh);
    let at: Vec<f64> = mesh.verts.iter().zip(&normals).map(|(p, n)| weight(*p, *n)).collect();
    if at.iter().any(|w| !w.is_finite()) {
        return Err("the weight of a vertex is not a number".into());
    }
    set(mesh, &at);
    Ok(())
}

/// Store ready weights, one a vertex.
pub fn set(mesh: &mut PolyMesh, weights: &[f64]) {
    if let Ok(mut g) = crate::vgroups::Group::open(mesh, GROUP) {
        weights.iter().enumerate().for_each(|(i, w)| g.set(i, *w));
        g.write(mesh);
    }
}

/// The weights for `low`, a lighter form of `high` that may have lost them: read off the nearest
/// place of the original. `None` when the original is not marked.
pub fn carried(low: &PolyMesh, high: &PolyMesh) -> Option<Vec<f64>> {
    let weights = point_weights(high, GROUP)?;
    if let Some(own) = point_weights(low, GROUP) {
        return Some(own);
    }
    let tri = high.triangulated();
    let bvh = crate::bvh::TriBvh::build(&tri);
    let near = |p: Vec3| {
        let hit = bvh.closest_point(p)?;
        let of = tri.faces.get(hit.face_idx)?;
        of.verts.iter().copied().min_by(|&a, &b| (tri.verts[a] - p).len_sq().total_cmp(&(tri.verts[b] - p).len_sq()))
    };
    Some(low.verts.iter().map(|&p| near(p).and_then(|v| weights.get(v).copied()).unwrap_or(0.0)).collect())
}

pub fn is_marked(mesh: &PolyMesh) -> bool {
    vertex_groups(mesh).iter().any(|n| n == GROUP)
}

/// Lay out the chosen faces with one hidden cut a shell. The answer: faces of shells that do not
/// open well that way (a body with limbs, a ring) and still need another layout.
pub fn open_shells(mesh: &mut PolyMesh, faces: &[usize]) -> Result<Vec<usize>, String> {
    let hidden = point_weights(mesh, GROUP).ok_or("no hidden_seam group")?;
    let (of, n) = crate::shell_contact::shells(mesh);
    let mut shells: Vec<Vec<usize>> = vec![Vec::new(); n];
    faces.iter().for_each(|&f| shells[of[f] as usize].push(f));
    let mut sharp: Vec<(usize, usize)> = Vec::new();
    let limit = SHARP_DEG.to_radians().fcos();
    let mut links: Vec<Vec<usize>> = vec![Vec::new(); mesh.verts.len()];
    for (e, f, g, _) in crate::marks::edge_face_pairs(mesh) {
        links[e.0].push(e.1);
        links[e.1].push(e.0);
        if mesh.face_normal(f).dot(mesh.face_normal(g)) < limit {
            sharp.push(e);
        }
    }
    let mut cuts = Vec::new();
    let mut along = vec![f64::INFINITY; mesh.verts.len()];
    for s in shells.iter().filter(|s| !s.is_empty()) {
        let (cut, tip) = way(mesh, s, &links, &hidden);
        cuts.extend(cut);
        lengths(mesh, tip, &links, &mut along);
        cuts.extend(rims(mesh, s, &along));
    }
    // A lid is cut off where the sharp edge runs around the part. A light level has few sides, and
    // its sharp edges from end to end only bend the picture.
    let around = |&(a, b): &(usize, usize)| (along[a] - along[b]).abs() < 0.6 * (mesh.verts[a] - mesh.verts[b]).len();
    cuts.extend(sharp.into_iter().filter(around));
    let o = UnwrapOptions { extra_seams: cuts, faces: Some(faces.to_vec()), ..Default::default() };
    unwrap_islands(mesh, &o)?;
    Ok(shells.into_iter().filter(|s| !s.is_empty() && !even(mesh, s)).flatten().collect())
}

/// The rims of the closed ends: a horn's foot, both ends of a hose. An end left on would pull the
/// side out of shape. A small end, like the round tip of a tooth, stays on.
fn rims(m: &PolyMesh, faces: &[usize], along: &[f64]) -> Vec<(usize, usize)> {
    let mid = |f: usize| m.faces[f].verts.iter().fold(Vec3::ZERO, |s, &v| s + m.verts[v]) / m.faces[f].verts.len() as f64;
    let at = |f: usize| m.faces[f].verts.iter().map(|&v| along[v]).sum::<f64>() / m.faces[f].verts.len() as f64;
    let longest = faces.iter().flat_map(|&f| m.faces[f].verts.iter()).map(|&v| along[v]).fold(0.0f64, f64::fmax);
    let all: f64 = faces.iter().map(|&f| m.face_area(f)).sum();
    let mean = |keep: &dyn Fn(f64) -> bool| {
        let (mut sum, mut w) = (Vec3::ZERO, 0.0);
        for &f in faces.iter().filter(|&&f| keep(at(f) / longest)) {
            let a = m.face_area(f);
            sum += mid(f) * a;
            w += a;
        }
        (w > 0.0).then(|| sum / w)
    };
    let mut out = Vec::new();
    for foot in [true, false] {
        let from_end = |t: f64| if foot { 1.0 - t } else { t };
        let (Some(end), Some(rest)) = (mean(&|t| from_end(t) < 0.25), mean(&|t| from_end(t) >= 0.25 && from_end(t) < 0.7)) else { continue };
        let axis = (end - rest).normalized();
        let cap: BTreeSet<usize> = faces.iter().copied().filter(|&f| from_end(at(f) / longest) < 0.35 && m.face_normal(f).dot(axis) > 0.6).collect();
        if cap.iter().map(|&f| m.face_area(f)).sum::<f64>() < 0.03 * all {
            continue;
        }
        let mut edges: crate::hash::HashMap<(usize, usize), usize> = Default::default();
        for &f in &cap {
            let v = &m.faces[f].verts;
            (0..v.len()).for_each(|i| *edges.entry((v[i].min(v[(i + 1) % v.len()]), v[i].max(v[(i + 1) % v.len()]))).or_default() += 1);
        }
        let mut rim: Vec<(usize, usize)> = edges.into_iter().filter(|e| e.1 == 1).map(|e| e.0).collect();
        rim.sort_unstable();
        out.extend(rim);
    }
    out
}

/// How far every vertex of a shell is from its tip, along the edges.
fn lengths(m: &PolyMesh, tip: usize, links: &[Vec<usize>], out: &mut [f64]) {
    if tip >= out.len() {
        return;
    }
    out[tip] = 0.0;
    let mut open = BTreeSet::from([(0u64, tip)]);
    while let Some((c, v)) = open.pop_first() {
        for &w in &links[v] {
            let d = f64::from_bits(c) + (m.verts[v] - m.verts[w]).len();
            if d < out[w] {
                open.remove(&(out[w].to_bits(), w));
                out[w] = d;
                open.insert((d.to_bits(), w));
            }
        }
    }
}

/// The best hidden way along the edges from one end of a shell to the other, and the end it starts from.
fn way(m: &PolyMesh, faces: &[usize], links: &[Vec<usize>], hidden: &[f64]) -> (Vec<(usize, usize)>, usize) {
    let verts: BTreeSet<usize> = faces.iter().flat_map(|&f| m.faces[f].verts.iter().copied()).collect();
    let mid = verts.iter().fold(Vec3::ZERO, |s, &v| s + m.verts[v]) / verts.len() as f64;
    let far = |from: Vec3| verts.iter().copied().max_by(|&a, &b| (m.verts[a] - from).len().total_cmp(&(m.verts[b] - from).len()).then(b.cmp(&a)));
    let Some(tip) = far(mid) else { return (Vec::new(), usize::MAX) };
    let reach = |v: usize| (m.verts[v] - m.verts[tip]).len();
    let longest = verts.iter().map(|&v| reach(v)).fold(0.0f64, f64::fmax);
    // The other end is a rim or a cap: take its best hidden place.
    let Some(end) = verts.iter().copied().filter(|&v| reach(v) >= 0.93 * longest).max_by(|&a, &b| hidden[a].total_cmp(&hidden[b]).then(b.cmp(&a))) else {
        return (Vec::new(), tip);
    };
    let mut cost = crate::hash::HashMap::default();
    let mut from: crate::hash::HashMap<usize, usize> = Default::default();
    // Positive doubles sort like their bits.
    let mut open = BTreeSet::from([(0u64, tip)]);
    cost.insert(tip, 0.0f64);
    while let Some((c, v)) = open.pop_first() {
        if v == end {
            break;
        }
        let c = f64::from_bits(c);
        for &w in &links[v] {
            let seen = 1.0 - 0.5 * (hidden[v] + hidden[w]);
            let d = c + (m.verts[v] - m.verts[w]).len() * (0.02 + seen * seen);
            if cost.get(&w).is_none_or(|old| d < *old) {
                if let Some(old) = cost.insert(w, d) {
                    open.remove(&(old.to_bits(), w));
                }
                from.insert(w, v);
                open.insert((d.to_bits(), w));
            }
        }
    }
    let mut out = Vec::new();
    let mut v = end;
    while let Some(&p) = from.get(&v).filter(|_| v != tip) {
        out.push((v.min(p), v.max(p)));
        v = p;
    }
    (out, tip)
}

/// Are the texels of a laid out shell of about one size, a few small faces aside?
fn even(m: &PolyMesh, faces: &[usize]) -> bool {
    let mut size: Vec<(f64, f64)> = faces
        .iter()
        .map(|&f| {
            let (a3, uv) = (m.face_area(f), &m.faces[f].uvs);
            let a2 = (0..uv.len()).fold(0.0, |s, i| {
                let (p, q) = (uv[i], uv[(i + 1) % uv.len()]);
                s + 0.5 * (f64::from(p[0]) * f64::from(q[1]) - f64::from(q[0]) * f64::from(p[1]))
            });
            (a2.abs() / a3.fmax(1e-300), a3)
        })
        .collect();
    size.sort_by(|a, b| a.0.total_cmp(&b.0));
    let all: f64 = size.iter().map(|s| s.1).sum();
    let at = |share: f64| {
        let mut sum = 0.0;
        size.iter().find(|s| { sum += s.1; sum >= share * all }).map_or(0.0, |s| s.0)
    };
    let (small, large) = (at(0.05), at(0.95));
    small > 0.0 && (large / small).sqrt() <= UNEVEN
}
