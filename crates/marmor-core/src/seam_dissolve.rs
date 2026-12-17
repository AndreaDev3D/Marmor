//! Dissolving the seams a boolean union leaves where two flush faces meet (parity rows Mirror,
//! Array, Union).
//!
//! When two solids that overlap are joined and a face of one lies in the plane of a face of the
//! other (a box mirrored across a plane it crosses, array copies that overlap), the union keeps
//! both pieces of the common plane as separate faces and keeps each operand's corners on the
//! outline, so the result has T-vertices in the middle of straight edges. [`dissolve_flush_seams`]
//! merges adjacent faces that lie in one plane and share material, tags (other than the boolean's
//! `bool:<op>` provenance tags) and (absent) UVs into one polygon, which keeps the tags its pieces
//! share, then removes the vertices left straight in the middle of an edge of such a polygon.
//! `mirror` (crossing the plane) and `array` (overlapping copies) run it; copies that only touch,
//! and `add`, keep each operand's faces, as Blender's Array with Merge and exact boolean do.
//! The surface is the same: the result is accepted only when it is a valid solid with the same
//! volume, otherwise the input comes back unchanged.
//!
//! Meshes with attribute layers or stored edge marks are returned unchanged (their data is
//! indexed by vertex and face).

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

fn find(p: &mut [usize], mut x: usize) -> usize {
    while p[x] != x {
        p[x] = p[p[x]];
        x = p[x];
    }
    x
}

fn newell(m: &PolyMesh, fi: usize) -> Vec3 {
    let f = &m.faces[fi].verts;
    let mut n = Vec3::ZERO;
    for i in 0..f.len() {
        let (a, b) = (m.verts[f[i]], m.verts[f[(i + 1) % f.len()]]);
        n += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    n
}

/// Merge adjacent coplanar faces of a solid into polygons and remove the straight T-vertices this
/// leaves (see the module notes). Returns the input when there is nothing to do or the result
/// would not be the same solid.
pub fn dissolve_flush_seams(m: &PolyMesh) -> PolyMesh {
    if m.surface || m.faces.len() < 2 || !m.attrs.is_empty() || !m.marks.is_empty() {
        return m.clone();
    }
    let scale = m.aabb().size().len().fmax(1e-300);
    let tol = 1e-9 * scale;
    let nf = m.faces.len();
    let normals: Vec<Option<Vec3>> = (0..nf)
        .map(|fi| {
            let n = newell(m, fi);
            (n.len() > 1e-300).then(|| n.normalized())
        })
        .collect();
    // Undirected edges with their faces, sorted (no hashing: same result every run).
    let mut edges: Vec<((usize, usize), usize)> = Vec::new();
    for (fi, f) in m.faces.iter().enumerate() {
        for i in 0..f.verts.len() {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % f.verts.len()]);
            edges.push(((a.min(b), a.max(b)), fi));
        }
    }
    edges.sort_unstable();
    let same_kind = |f: usize, g: usize| {
        let (a, b) = (&m.faces[f], &m.faces[g]);
        if a.mat_id != b.mat_id || !a.uvs.is_empty() || !b.uvs.is_empty() {
            return false;
        }
        // Provenance tags of the boolean (`bool:<op>`) mark which operand a piece came from;
        // they do not keep pieces of one plane apart.
        let mut ta: Vec<&String> = a.tags.iter().filter(|t| !t.starts_with("bool:")).collect();
        let mut tb: Vec<&String> = b.tags.iter().filter(|t| !t.starts_with("bool:")).collect();
        ta.sort();
        tb.sort();
        ta == tb
    };
    let coplanar = |f: usize, g: usize| {
        let (Some(nf), Some(ng)) = (normals[f], normals[g]) else { return false };
        if nf.dot(ng) < 1.0 - 1e-12 {
            return false;
        }
        let o = m.verts[m.faces[f].verts[0]];
        m.faces[g].verts.iter().all(|&v| (m.verts[v] - o).dot(nf).abs() <= tol)
            && m.faces[f].verts.iter().all(|&v| (m.verts[v] - o).dot(ng).abs() <= tol)
    };
    let mut parent: Vec<usize> = (0..nf).collect();
    let mut any = false;
    let mut i = 0;
    while i < edges.len() {
        let mut j = i;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i == 2 {
            let (f, g) = (edges[i].1, edges[i + 1].1);
            if f != g && same_kind(f, g) && coplanar(f, g) {
                let (rf, rg) = (find(&mut parent, f), find(&mut parent, g));
                if rf != rg {
                    parent[rf.max(rg)] = rf.min(rg);
                    any = true;
                }
            }
        }
        i = j;
    }
    if !any {
        return m.clone();
    }
    // Group members in face order; the group's root is its lowest face.
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); nf];
    for fi in 0..nf {
        let r = find(&mut parent, fi);
        members[r].push(fi);
    }
    let mut out = m.clone();
    let mut keep = vec![true; nf];
    let mut merged_verts = vec![false; m.verts.len()];
    for (root, group) in members.iter().enumerate() {
        if group.len() < 2 {
            continue;
        }
        // Boundary: directed edges of the group whose reverse is not in the group.
        let mut dir: Vec<(usize, usize)> = Vec::new();
        for &fi in group {
            let f = &m.faces[fi].verts;
            for k in 0..f.len() {
                dir.push((f[k], f[(k + 1) % f.len()]));
            }
        }
        let mut sorted = dir.clone();
        sorted.sort_unstable();
        let has = |e: (usize, usize)| sorted.binary_search(&e).is_ok();
        let boundary: Vec<(usize, usize)> = dir.iter().copied().filter(|&(a, b)| !has((b, a))).collect();
        // One simple loop only: every vertex starts exactly one boundary edge.
        let mut next: Vec<(usize, usize)> = boundary.clone();
        next.sort_unstable();
        if next.windows(2).any(|w| w[0].0 == w[1].0) || next.len() < 3 {
            continue;
        }
        let succ = |a: usize| next.binary_search_by_key(&a, |e| e.0).ok().map(|k| next[k].1);
        let start = boundary[0].0;
        let mut lp = vec![start];
        let mut cur = start;
        let mut ok = true;
        loop {
            let Some(nx) = succ(cur) else {
                ok = false;
                break;
            };
            if nx == start {
                break;
            }
            if lp.len() > next.len() {
                ok = false;
                break;
            }
            lp.push(nx);
            cur = nx;
        }
        if !ok || lp.len() != next.len() {
            continue;
        }
        for &v in &lp {
            merged_verts[v] = true;
        }
        out.faces[root].verts = lp.into_iter().collect();
        // The merged face keeps the tags all its pieces share.
        let common: Vec<String> =
            m.faces[root].tags.iter().filter(|t| group.iter().all(|&g| m.faces[g].has_tag(t))).cloned().collect();
        out.faces[root].tags = common.into_iter().collect();
        for &fi in &group[1..] {
            keep[fi] = false;
        }
    }
    let mut k = 0;
    out.faces.retain(|_| {
        k += 1;
        keep[k - 1]
    });
    // Straight T-vertices on the merged polygons: exactly two neighbours, in line, and straight in
    // every face that uses them.
    let mut nbrs: Vec<Vec<usize>> = vec![Vec::new(); out.verts.len()];
    for f in &out.faces {
        for i in 0..f.verts.len() {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % f.verts.len()]);
            nbrs[a].push(b);
            nbrs[b].push(a);
        }
    }
    let mut drop = vec![false; out.verts.len()];
    for v in 0..out.verts.len() {
        if !merged_verts[v] {
            continue;
        }
        let mut n = nbrs[v].clone();
        n.sort_unstable();
        n.dedup();
        if n.len() != 2 {
            continue;
        }
        let p = out.verts[v];
        let (u, w) = (out.verts[n[0]] - p, out.verts[n[1]] - p);
        if u.dot(w) < 0.0 && u.cross(w).len() <= 1e-9 * u.len() * w.len() {
            drop[v] = true;
        }
    }
    // A vertex goes from every face or from none (a face must keep three corners).
    loop {
        let mut changed = false;
        for f in &out.faces {
            if f.verts.iter().filter(|&&v| !drop[v]).count() < 3 {
                for &v in &f.verts {
                    changed |= std::mem::replace(&mut drop[v], false);
                }
            }
        }
        if !changed {
            break;
        }
    }
    for f in &mut out.faces {
        f.verts.retain(|v| !drop[*v]);
    }
    out.compact_unused_verts();
    let (before, after) = (MeshInvariants::compute(m), MeshInvariants::compute(&out));
    if after.is_valid() && (after.volume - before.volume).abs() <= 1e-9 * before.volume.abs().fmax(1e-300) {
        out
    } else {
        m.clone()
    }
}
