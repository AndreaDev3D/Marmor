//! Small holes and thin bars of a far level. Collapsing edges never changes the topology, so a lattice
//! with 200 openings stops at some 4000 triangles, however few are asked for. Where three edges of the
//! simplified mesh form a ring that is no face, the surface is cut along the ring and both sides get a
//! lid: the opening is closed, or a bar is cut through. The mesh stays closed and manifold.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{Face, PolyMesh};
use std::collections::BTreeMap;

/// The half-edges of a triangle mesh: (from, to) gives the face.
type Halves = BTreeMap<(usize, usize), usize>;

fn halves(m: &PolyMesh) -> Halves {
    m.faces.iter().enumerate().flat_map(|(f, t)| (0..3).map(move |k| ((t.verts[k], t.verts[(k + 1) % 3]), f))).collect()
}

/// Rings of three edges that are no face, the shortest first, none with an edge above `longest`.
fn rings(m: &PolyMesh, h: &Halves, longest: f64) -> Vec<[usize; 3]> {
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); m.verts.len()];
    for &(a, b) in h.keys() {
        if (m.verts[a] - m.verts[b]).len() <= longest {
            near[a].push(b);
        }
    }
    let face = |a, b, c| h.get(&(a, b)).is_some_and(|&f| m.faces[f].verts.contains(&c));
    let mut out = Vec::new();
    for a in 0..near.len() {
        for &b in near[a].iter().filter(|&&b| b > a) {
            for &c in near[b].iter().filter(|&&c| c > b && near[a].binary_search(&c).is_ok()) {
                if !face(a, b, c) && !face(b, a, c) {
                    let way = (m.verts[a] - m.verts[b]).len() + (m.verts[b] - m.verts[c]).len() + (m.verts[c] - m.verts[a]).len();
                    out.push((way, [a, b, c]));
                }
            }
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    out.into_iter().map(|r| r.1).collect()
}

/// The faces round `v` on the left of the way `from` -> `v` -> `to`.
fn left_of(m: &PolyMesh, h: &Halves, from: usize, v: usize, to: usize) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut f = *h.get(&(from, v))?;
    loop {
        out.push(f);
        let t = &m.faces[f].verts;
        let next = t[(t.iter().position(|&x| x == v)? + 1) % 3];
        if next == to {
            return Some(out);
        }
        f = *h.get(&(next, v))?;
        if out.len() > m.faces.len() {
            return None;
        }
    }
}

/// Is there a way over the faces from `a` to `b`?
fn joined(m: &PolyMesh, a: usize, b: usize) -> bool {
    let h = halves(m);
    let mut seen = vec![false; m.faces.len()];
    let mut open = vec![a];
    seen[a] = true;
    while let Some(f) = open.pop() {
        if f == b {
            return true;
        }
        for k in 0..3 {
            let t = &m.faces[f].verts;
            if let Some(&n) = h.get(&(t[(k + 1) % 3], t[k])) {
                if !std::mem::replace(&mut seen[n], true) {
                    open.push(n);
                }
            }
        }
    }
    false
}

/// Cut along the ring and close both sides. `None` where that would take the part into two pieces.
fn cut(m: &PolyMesh, h: &Halves, [a, b, c]: [usize; 3]) -> Option<PolyMesh> {
    let sides = [(c, a, b), (a, b, c), (b, c, a)].map(|(from, v, to)| left_of(m, h, from, v, to));
    let mut out = m.clone();
    let n = m.verts.len();
    for (k, (v, faces)) in [a, b, c].into_iter().zip(&sides).enumerate() {
        let faces = faces.as_ref()?;
        out.verts.push(m.verts[v]);
        for &f in faces {
            out.faces[f].verts.iter_mut().filter(|x| **x == v).for_each(|x| *x = n + k);
        }
    }
    let like = |f: &Face, verts: [usize; 3]| {
        let mut g = f.clone();
        g.verts.clear();
        g.verts.extend(verts);
        g
    };
    let (left, right) = (*h.get(&(a, b))?, *h.get(&(b, a))?);
    out.faces.push(like(&m.faces[left], [n, n + 2, n + 1]));
    out.faces.push(like(&m.faces[right], [a, b, c]));
    let last = out.faces.len() - 1;
    if !joined(&out, last - 1, last) {
        return None;
    }
    // The two lids lie in one place: draw each a little back to its own side.
    let mut sum: BTreeMap<usize, (Vec3, f64)> = [a, b, c, n, n + 1, n + 2].into_iter().map(|v| (v, (Vec3::ZERO, 0.0))).collect();
    for f in &out.faces {
        for k in 0..3 {
            if let Some(s) = sum.get_mut(&f.verts[k]) {
                s.0 += out.verts[f.verts[(k + 1) % 3]];
                s.1 += 1.0;
            }
        }
    }
    for (v, (s, count)) in sum {
        out.verts[v] = out.verts[v] * 0.85 + s * (0.15 / count.fmax(1.0));
    }
    Some(out)
}

/// Close small openings of a closed triangle mesh until `target` triangles can be reached, and
/// simplify again. `reach`: the longest edge of a ring, as a share of the size of the part.
/// Only for lattices: a part with fewer openings than [`LATTICE`], or one that would lose most of its volume, stays.
pub(crate) fn close(m: &PolyMesh, target: usize, reach: f64, op: u32) -> PolyMesh {
    let before = crate::invariants::MeshInvariants::compute(m);
    if before.genus < LATTICE {
        return m.clone();
    }
    let out = closed(m, target, reach, op);
    let share = out.signed_volume() / before.signed_volume;
    if (0.25..1.5).contains(&share) { out } else { m.clone() }
}

/// A frame, a wall with doors or a handle is no lattice: closing its openings would spoil it.
const LATTICE: i64 = 8;

fn closed(m: &PolyMesh, target: usize, reach: f64, op: u32) -> PolyMesh {
    let sound = |p: &PolyMesh| {
        let i = crate::invariants::MeshInvariants::compute(p);
        i.nan_verts == 0 && i.non_manifold_edges == 0 && i.watertight && i.signed_volume > 0.0
    };
    let mut best = m.triangulated();
    best.attrs = Default::default();
    best.marks = Default::default();
    let size = best.aabb().size().len();
    let simpler = |p: &PolyMesh| {
        let how = crate::decimate_collapse::CollapseOpts {
            ratio: (target.max(4) as f64 / p.faces.len() as f64).clamp(0.05, 1.0),
            target_faces: Some(target.max(4)),
            weights: None,
            symmetry: None,
            triangulate: true,
            edges: None,
            poses: &[],
            keep_uvs: false,
            detail: None,
        };
        crate::decimate_qem::decimate_blender(p, &how, op).ok().filter(|p| sound(p) && p.faces.len() >= 4)
    };
    // Rings of three edges only show once the surface between the openings is as coarse as it can be.
    if let Some(p) = simpler(&best) {
        best = p;
    }
    for _ in 0..24 {
        if best.faces.len() <= target * 5 / 4 {
            break;
        }
        let mut next = best.clone();
        let mut h = halves(&next);
        let mut touched = vec![false; next.verts.len()];
        let mut done = 0;
        let most = (best.faces.len() - target) / 24 + 1;
        for r in rings(&next, &h, size * reach) {
            if done >= most {
                break;
            }
            if r.iter().any(|&v| touched[v]) {
                continue;
            }
            if let Some(p) = cut(&next, &h, r) {
                next = p;
                h = halves(&next);
                touched.resize(next.verts.len(), true);
                r.iter().for_each(|&v| touched[v] = true);
                done += 1;
            }
        }
        if done == 0 || !sound(&next) {
            break;
        }
        match simpler(&next) {
            Some(p) if p.faces.len() < best.faces.len() => best = p,
            _ => break,
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plate with `n` x `n` square holes: closed, one handle for each hole.
    fn grid(n: usize) -> PolyMesh {
        let cell = |i: i64, j: i64| {
            let k = 2 * n as i64 + 1;
            (0..k).contains(&i) && (0..k).contains(&j) && !(i % 2 == 1 && j % 2 == 1)
        };
        let k = 2 * n + 2;
        let at = |i: usize, j: usize, z: usize| (i * k + j) * 2 + z;
        let mut verts = Vec::new();
        for i in 0..k {
            for j in 0..k {
                for z in 0..2 {
                    verts.push(Vec3::new(i as f64, j as f64, z as f64 * 0.6));
                }
            }
        }
        let mut faces = Vec::new();
        let mut quad = |q: [usize; 4]| {
            faces.push(vec![q[0], q[1], q[2]]);
            faces.push(vec![q[0], q[2], q[3]]);
        };
        for i in 0..k - 1 {
            for j in 0..k - 1 {
                let (a, b) = (i as i64, j as i64);
                if !cell(a, b) {
                    continue;
                }
                quad([at(i, j, 1), at(i + 1, j, 1), at(i + 1, j + 1, 1), at(i, j + 1, 1)]);
                quad([at(i, j, 0), at(i, j + 1, 0), at(i + 1, j + 1, 0), at(i + 1, j, 0)]);
                if !cell(a, b - 1) {
                    quad([at(i, j, 0), at(i + 1, j, 0), at(i + 1, j, 1), at(i, j, 1)]);
                }
                if !cell(a, b + 1) {
                    quad([at(i + 1, j + 1, 0), at(i, j + 1, 0), at(i, j + 1, 1), at(i + 1, j + 1, 1)]);
                }
                if !cell(a - 1, b) {
                    quad([at(i, j + 1, 0), at(i, j, 0), at(i, j, 1), at(i, j + 1, 1)]);
                }
                if !cell(a + 1, b) {
                    quad([at(i + 1, j, 0), at(i + 1, j + 1, 0), at(i + 1, j + 1, 1), at(i + 1, j, 1)]);
                }
            }
        }
        let mut m = PolyMesh::new();
        m.verts = verts;
        m.faces = faces.into_iter().map(|f| Face::new(f, 0, 0)).collect();
        m
    }

    #[test]
    fn a_frame_with_few_openings_stays() {
        let m = grid(2);
        let out = close(&m, 12, 0.5, 0);
        assert_eq!(out.faces.len(), m.faces.len());
        assert!((out.signed_volume() - m.signed_volume()).abs() < 1e-9);
    }

    #[test]
    fn a_lattice_gets_below_what_its_holes_allow() {
        let m = grid(6);
        let i = crate::invariants::MeshInvariants::compute(&m);
        assert!(i.watertight && i.non_manifold_edges == 0 && i.signed_volume > 0.0);
        let out = close(&m, 60, 0.5, 0);
        let i = crate::invariants::MeshInvariants::compute(&out);
        assert!(i.watertight && i.non_manifold_edges == 0 && i.signed_volume > 0.0);
        assert!(out.faces.len() <= 200, "{} of {}", out.faces.len(), m.faces.len());
        let (a, b) = (m.aabb().size(), out.aabb().size());
        assert!((a - b).len() < 2.0, "{a:?} {b:?}");
    }
}
