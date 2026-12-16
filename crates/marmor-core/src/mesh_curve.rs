//! Mesh to curve (parity backlog C7): boundary loops, plane sections and selected edge chains
//! of a part returned as paths (closed paths repeat their first point), ready for `tube`,
//! `sweep`, `extrude2d` and `loft`.

use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::selector::EdgeSelector;
use std::collections::HashMap;

fn close(mut pts: Vec<Vec3>) -> Vec<Vec3> {
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

/// The open boundary loops of a part (an open surface), in the numbering of
/// [`crate::surface::boundary_loops`], each run the way its face runs along it.
pub fn boundary_paths(mesh: &PolyMesh) -> Vec<Vec<Vec3>> {
    crate::surface::boundary_loops(mesh)
        .into_iter()
        .map(|lp| close(lp.iter().map(|&v| mesh.verts[v]).collect()))
        .collect()
}

/// The outline(s) where the plane `normal . x = offset` cuts the part. Loops run
/// counter-clockwise seen from the +normal side around material (clockwise around holes), so a
/// section of a solid at height z goes straight into `extrude2d`. Closed loops repeat their first
/// point; an open surface can also give open chains. Loops are ordered by size, largest first.
pub fn section_paths(mesh: &PolyMesh, normal: Vec3, offset: f64) -> Result<Vec<Vec<Vec3>>, String> {
    let nl = normal.len();
    if !nl.is_finite() || nl < 1e-12 || !offset.is_finite() {
        return Err("section_path: the plane needs a non-zero normal and a finite offset".into());
    }
    let n = normal / nl;
    let dist: Vec<f64> = mesh.verts.iter().map(|p| p.dot(n) - offset).collect();
    // Crossing point on mesh edge (a, b), computed from the lower index so both triangles that
    // share the edge get the identical point.
    let cross = |a: usize, b: usize| -> Vec3 {
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        let t = dist[a] / (dist[a] - dist[b]);
        mesh.verts[a].lerp(mesh.verts[b], t)
    };
    // Directed segments keyed by the mesh edge each end lies on.
    let mut next: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    let mut pos: HashMap<(usize, usize), Vec3> = HashMap::new();
    let key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };
    for fi in 0..mesh.faces.len() {
        for [ia, ib, ic] in mesh.triangulate_face(fi) {
            let tri = [ia, ib, ic];
            let above: Vec<bool> = tri.iter().map(|&v| dist[v] >= 0.0).collect();
            let cnt = above.iter().filter(|&&b| b).count();
            if cnt == 0 || cnt == 3 {
                continue;
            }
            // Walking the triangle in its winding order, the crossing on the edge that goes from
            // above to below starts the segment and the one going back up ends it: seen from +n
            // the material is then on the left. Being combinatorial, this stays consistent when
            // vertices lie on the plane (zero-length segments).
            let (mut down, mut up) = (None, None);
            for i in 0..3 {
                let j = (i + 1) % 3;
                if above[i] && !above[j] {
                    down = Some(key(tri[i], tri[j]));
                } else if !above[i] && above[j] {
                    up = Some(key(tri[i], tri[j]));
                }
            }
            let (Some(s), Some(e)) = (down, up) else { continue };
            pos.insert(s, cross(s.0, s.1));
            pos.insert(e, cross(e.0, e.1));
            next.insert(s, e);
        }
    }
    let mut real: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            real.insert(key(f.verts[i], f.verts[(i + 1) % n]));
        }
    }
    let mut incoming: HashMap<(usize, usize), usize> = HashMap::new();
    for e in next.values() {
        *incoming.entry(*e).or_default() += 1;
    }
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    let mut seen: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    // Open chains first (start keys nobody points to), then the loops.
    let mut starts: Vec<(usize, usize)> = next.keys().copied().filter(|k| !incoming.contains_key(k)).collect();
    starts.sort_unstable();
    let mut rest: Vec<(usize, usize)> = next.keys().copied().collect();
    rest.sort_unstable();
    for (open, list) in [(true, starts), (false, rest)] {
        for s in list {
            if seen.contains(&s) {
                continue;
            }
            let mut chain = vec![s];
            seen.insert(s);
            let mut cur = s;
            let mut closed = false;
            while let Some(&nx) = next.get(&cur) {
                if nx == s {
                    closed = true;
                    break;
                }
                if !seen.insert(nx) {
                    break;
                }
                chain.push(nx);
                cur = nx;
            }
            let mut pts: Vec<Vec3> = Vec::with_capacity(chain.len() + 1);
            // Crossings on the diagonals of triangulated polygons lie on the straight cut through
            // that polygon: keep only the points on real edges (and the ends of open chains).
            let last = chain.len() - 1;
            for (i, k) in chain.iter().enumerate() {
                let keep = real.contains(k) || (!closed && (i == 0 || i == last));
                if !keep {
                    continue;
                }
                let p = pos[k];
                if pts.last().is_none_or(|q: &Vec3| (p - *q).len() > 1e-12) {
                    pts.push(p);
                }
            }
            if closed && !open {
                while pts.len() > 1 && (pts[0] - pts[pts.len() - 1]).len() <= 1e-12 {
                    pts.pop();
                }
                if pts.len() >= 3 {
                    out.push(close(pts));
                }
            } else if pts.len() >= 2 {
                out.push(pts);
            }
        }
    }
    let size = |p: &Vec<Vec3>| -> f64 { crate::path::path_length(p) };
    out.sort_by(|a, b| size(b).total_cmp(&size(a)));
    Ok(out)
}

/// The selected edges of a part chained into paths: each run of edges ends where the selection
/// ends or branches (a vertex touching more than two selected edges); a closed run is a loop
/// (repeating its first point). Paths are ordered longest first.
pub fn edge_paths(mesh: &PolyMesh, sel: &EdgeSelector) -> Result<Vec<Vec<Vec3>>, String> {
    let edges = sel.select(mesh);
    if edges.is_empty() {
        return Err("edge_path: the selector picks no edges on this part".into());
    }
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    for (e, &(u, v)) in edges.iter().enumerate() {
        adj.entry(u).or_default().push(e);
        adj.entry(v).or_default().push(e);
    }
    let other = |e: usize, v: usize| if edges[e].0 == v { edges[e].1 } else { edges[e].0 };
    let degree = |v: usize| adj.get(&v).map_or(0, Vec::len);
    let mut used = vec![false; edges.len()];
    let walk = |start_v: usize, first_e: usize, used: &mut [bool]| -> Vec<usize> {
        let mut verts = vec![start_v];
        let (mut v, mut e) = (start_v, first_e);
        loop {
            used[e] = true;
            v = other(e, v);
            verts.push(v);
            if v == start_v || degree(v) != 2 {
                break;
            }
            match adj.get(&v).and_then(|es| es.iter().copied().find(|&x| !used[x])) {
                Some(x) => e = x,
                None => break,
            }
        }
        verts
    };
    let mut chains: Vec<Vec<usize>> = Vec::new();
    // Chains from ends and branch points first, then the remaining closed loops.
    let mut ends: Vec<usize> = adj.iter().filter(|(_, es)| es.len() != 2).map(|(&v, _)| v).collect();
    ends.sort_unstable();
    for v in ends {
        let incident = adj.get(&v).cloned().unwrap_or_default();
        for e in incident {
            if !used[e] {
                chains.push(walk(v, e, &mut used));
            }
        }
    }
    for e in 0..edges.len() {
        if !used[e] {
            chains.push(walk(edges[e].0, e, &mut used));
        }
    }
    let mut out: Vec<Vec<Vec3>> = chains.into_iter().map(|c| c.iter().map(|&v| mesh.verts[v]).collect()).collect();
    out.sort_by(|a, b| crate::path::path_length(b).total_cmp(&crate::path::path_length(a)));
    Ok(out)
}
