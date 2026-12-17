//! Fill family (parity backlog E6): Grid Fill, beauty fill of a non-flat loop, and edge-selection
//! forms of fill / bridge / extrude edges.
//!
//! - [`grid_fill`] — Blender *Grid Fill*: a boundary loop with an even number of edges is split
//!   into four sides (`span` edges along the first, `offset` rotating where it starts) and filled
//!   with a grid of quads whose inner vertices blend the four sides (a Coons patch).
//! - [`fill_beauty`] — Blender *Fill* with *Beauty*: a loop is triangulated so that the largest
//!   bend between neighbouring triangles (and between the fill and the faces around the hole) is
//!   as small as possible, then the total area (minimum-dihedral triangulation, Liepa 2003).
//! - [`loops_of_edges`] — which boundary loops an edge selection touches (for `fill`, `bridge`
//!   and `extrude_edges` with `edges=`).
//! - [`extrude_edge_chains`] — extrude open chains of boundary edges (part of a loop).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::selector::EdgeSelector;
use crate::surface::{boundary_loops, mark_surface, EdgeExtrude};
use smallvec::SmallVec;
use std::collections::{HashMap, HashSet};

fn count_boundary_edges(m: &PolyMesh) -> usize {
    m.build_adjacency().edge_faces.values().filter(|f| f.len() == 1).count()
}

/// A closed part becomes a solid (wound outward), otherwise it stays a surface.
fn settle_kind(m: &mut PolyMesh) {
    if count_boundary_edges(m) == 0 {
        m.surface = false;
        m.ensure_outward_winding();
    } else {
        mark_surface(m);
    }
}

fn check(tool: &str, m: &PolyMesh) -> Result<(), String> {
    let inv = crate::invariants::MeshInvariants::compute(m);
    let ok = if m.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err(format!(
            "{tool}: the result is not a valid {} (non-manifold edges {}, consistent winding {}, degenerate faces {})",
            if m.surface { "surface" } else { "solid" },
            inv.non_manifold_edges,
            inv.consistent_winding,
            inv.degenerate_faces
        ));
    }
    Ok(())
}

/// Indices (into [`boundary_loops`]) of the loops holding at least one selected edge.
pub fn loops_of_edges(mesh: &PolyMesh, edges: &EdgeSelector, tool: &str) -> Result<Vec<usize>, String> {
    let sel: HashSet<(usize, usize)> = edges.select(mesh).into_iter().map(|(a, b)| edge_key(a, b)).collect();
    let loops = boundary_loops(mesh);
    if loops.is_empty() {
        return Err(format!("{tool}: this part has no open boundary"));
    }
    let picked: Vec<usize> = (0..loops.len())
        .filter(|&i| {
            let lp = &loops[i];
            (0..lp.len()).any(|k| sel.contains(&edge_key(lp[k], lp[(k + 1) % lp.len()])))
        })
        .collect();
    if picked.is_empty() {
        return Err(format!("{tool}: no selected edge is an open (boundary) edge; select edges on a hole's rim, e.g. edges=\"boundary\""));
    }
    Ok(picked)
}

/// Material of the face owning boundary edge `a -> b`.
fn rim_mat(mesh: &PolyMesh, a: usize, b: usize) -> u16 {
    mesh.build_adjacency().edge_faces.get(&edge_key(a, b)).and_then(|f| f.first()).map(|&f| mesh.faces[f].mat_id).unwrap_or(0)
}

/// What [`grid_fill`] did.
#[derive(Debug, Clone, Default)]
pub struct GridFillStats {
    pub loops: usize,
    pub quads: usize,
    /// Corner triangles (one per odd loop).
    pub tris: usize,
    /// Grid size of the last loop filled (columns x rows).
    pub grid: (usize, usize),
}

/// Grid Fill each picked loop (`None` = every loop). `span` = edges along the first side (default:
/// the squarest grid), `offset` = which loop vertex starts the first side.
pub fn grid_fill(
    mesh: &PolyMesh,
    which: Option<&[usize]>,
    span: Option<usize>,
    offset: usize,
    op_id: u32,
) -> Result<(PolyMesh, GridFillStats), String> {
    let loops = boundary_loops(mesh);
    if loops.is_empty() {
        return Err("grid_fill: this part has no open boundary to fill".into());
    }
    let picked: Vec<usize> = match which {
        None => (0..loops.len()).collect(),
        Some(l) => {
            for &i in l {
                if i >= loops.len() {
                    return Err(format!("grid_fill: loop index {i} out of range (this part has {} boundary loop(s))", loops.len()));
                }
            }
            l.to_vec()
        }
    };
    let mut out = mesh.clone();
    let mut st = GridFillStats::default();
    for &li in &picked {
        let n0 = loops[li].len();
        if n0 < 3 {
            return Err(format!("grid_fill: loop {li} has {n0} edges; a grid needs at least 3"));
        }
        // An odd loop gets one corner counted twice: the grid's corner quad there becomes a
        // triangle (as Blender fills an odd loop), every other face is a quad.
        let odd = n0 % 2 == 1;
        let lp: Vec<usize> = if odd {
            let mut v = Vec::with_capacity(n0 + 1);
            v.push(loops[li][offset % n0]);
            v.extend((0..n0).map(|k| loops[li][(k + offset) % n0]));
            v
        } else {
            loops[li].clone()
        };
        let lp = &lp;
        let offset = if odd { 0 } else { offset };
        let n = lp.len();
        let half = n / 2;
        let a = match span {
            Some(s) if s >= 1 && s < half => s,
            Some(s) => return Err(format!("grid_fill: span must be 1..{} for a loop of {n} edges (got {s})", half - 1)),
            None => (half / 2).max(1),
        };
        let b = half - a;
        let at = |k: usize| lp[(k + offset) % n];
        let mat = rim_mat(mesh, lp[0], lp[1]);
        // Grid g[i][j], i in 0..=a, j in 0..=b; the rim walks bottom (j=0, i up), right (i=a,
        // j up), top (j=b, i down), left (i=0, j down).
        let mut g = vec![vec![usize::MAX; b + 1]; a + 1];
        for i in 0..=a {
            g[i][0] = at(i);
            g[a - i][b] = at(a + b + i);
        }
        for j in 0..=b {
            g[a][j] = at(a + j);
            g[0][b - j] = at(2 * a + b + j) ;
        }
        let p = |v: usize, o: &PolyMesh| o.verts[v];
        for i in 1..a {
            for j in 1..b {
                let (u, v) = (i as f64 / a as f64, j as f64 / b as f64);
                let c0 = p(g[i][0], &out);
                let c1 = p(g[i][b], &out);
                let d0 = p(g[0][j], &out);
                let d1 = p(g[a][j], &out);
                let (p00, p10, p01, p11) = (p(g[0][0], &out), p(g[a][0], &out), p(g[0][b], &out), p(g[a][b], &out));
                let q = c0 * (1.0 - v) + c1 * v + d0 * (1.0 - u) + d1 * u
                    - (p00 * ((1.0 - u) * (1.0 - v)) + p10 * (u * (1.0 - v)) + p01 * ((1.0 - u) * v) + p11 * (u * v));
                g[i][j] = out.add_vert(q);
            }
        }
        for i in 0..a {
            for j in 0..b {
                // Against the rim's direction (the rim's own faces run along it).
                let mut vs: SmallVec<[usize; 4]> = SmallVec::new();
                for v in [g[i][j], g[i][j + 1], g[i + 1][j + 1], g[i + 1][j]] {
                    if vs.last() != Some(&v) && vs.first() != Some(&v) {
                        vs.push(v);
                    }
                }
                if vs.len() < 3 {
                    continue;
                }
                let tri = vs.len() == 3;
                let f = out.add_face(vs, op_id, Some("fill"));
                out.faces[f].mat_id = mat;
                if tri {
                    st.tris += 1;
                } else {
                    st.quads += 1;
                }
            }
        }
        st.loops += 1;
        st.grid = (a, b);
    }
    settle_kind(&mut out);
    check("grid_fill", &out)?;
    Ok((out, st))
}

/// Beauty fill: minimum-dihedral triangulation of each picked loop.
pub fn fill_beauty(mesh: &PolyMesh, which: Option<&[usize]>, op_id: u32) -> Result<(PolyMesh, usize), String> {
    let loops = boundary_loops(mesh);
    if loops.is_empty() {
        return Err("fill: this part has no open boundary to close".into());
    }
    let picked: Vec<usize> = match which {
        None => (0..loops.len()).collect(),
        Some(l) => {
            for &i in l {
                if i >= loops.len() {
                    return Err(format!("fill: loop index {i} out of range (this part has {} boundary loop(s))", loops.len()));
                }
            }
            l.to_vec()
        }
    };
    let adj = mesh.build_adjacency();
    let mut out = mesh.clone();
    let mut tris = 0;
    for &li in &picked {
        // The fill runs against the rim: walk the loop reversed.
        let q: Vec<usize> = loops[li].iter().rev().copied().collect();
        let n = q.len();
        if n > 400 {
            return Err(format!("fill: loop {li} has {n} edges; beauty fill handles up to 400 (use mode=\"ngon\" or \"fan\")"));
        }
        let mat = rim_mat(mesh, loops[li][0], loops[li][1]);
        // Normal of the face across each rim edge (q[k] -> q[k+1]).
        let rim_n: HashMap<(usize, usize), Vec3> = (0..n)
            .map(|k| {
                let (u, v) = (q[k], q[(k + 1) % n]);
                let nrm = adj.edge_faces.get(&edge_key(u, v)).and_then(|f| f.first()).map(|&f| mesh.face_normal(f)).unwrap_or(Vec3::ZERO);
                ((k, (k + 1) % n), nrm)
            })
            .collect();
        let pos = |k: usize| mesh.verts[q[k]];
        let tri_n = |i: usize, k: usize, j: usize| (pos(k) - pos(i)).cross(pos(j) - pos(i));
        let bend = |a: Vec3, b: Vec3| -> f64 {
            let (la, lb) = (a.len(), b.len());
            if la < 1e-300 || lb < 1e-300 {
                return 0.0;
            }
            (1.0 - a.dot(b) / (la * lb)).fmax(0.0)
        };
        // W[i][j] = (worst bend, area), K[i][j] = apex, for the polygon q[i..=j].
        let mut w = vec![vec![(0.0f64, 0.0f64); n]; n];
        let mut kk = vec![vec![usize::MAX; n]; n];
        // Neighbour normal across edge (i, j) inside the sub-polygon, or the rim face.
        let edge_nb = |i: usize, j: usize, kk: &Vec<Vec<usize>>| -> Vec3 {
            if j == i + 1 {
                rim_n.get(&(i, j)).copied().unwrap_or(Vec3::ZERO)
            } else {
                let m = kk[i][j];
                if m == usize::MAX { Vec3::ZERO } else { tri_n(i, m, j) }
            }
        };
        for len in 2..n {
            for i in 0..n - len {
                let j = i + len;
                let mut best = (f64::INFINITY, f64::INFINITY);
                let mut bk = usize::MAX;
                for (m, w_m) in w.iter().enumerate().take(j).skip(i + 1) {
                    let t = tri_n(i, m, j);
                    let area = 0.5 * t.len();
                    let mut worst = w[i][m].0.fmax(w_m[j].0);
                    worst = worst.fmax(bend(t, edge_nb(i, m, &kk))).fmax(bend(t, edge_nb(m, j, &kk)));
                    if j - i == n - 1 {
                        // The closing edge (q[n-1] -> q[0]) borders the rim face too.
                        let nb = rim_n.get(&(n - 1, 0)).copied().unwrap_or(Vec3::ZERO);
                        worst = worst.fmax(bend(t, nb));
                    }
                    let cand = (worst, w[i][m].1 + w_m[j].1 + area);
                    if cand.0 < best.0 - 1e-12 || ((cand.0 - best.0).abs() <= 1e-12 && cand.1 < best.1) {
                        best = cand;
                        bk = m;
                    }
                }
                w[i][j] = best;
                kk[i][j] = bk;
            }
        }
        let mut stack = vec![(0usize, n - 1)];
        while let Some((i, j)) = stack.pop() {
            if j < i + 2 {
                continue;
            }
            let m = kk[i][j];
            let f = out.add_face(SmallVec::from_slice(&[q[i], q[m], q[j]]), op_id, Some("fill"));
            out.faces[f].mat_id = mat;
            tris += 1;
            stack.push((i, m));
            stack.push((m, j));
        }
    }
    settle_kind(&mut out);
    check("fill", &out)?;
    Ok((out, tris))
}

/// Extrude the selected boundary edges: whole loops as `extrude_edges` does, open chains of a
/// loop as a strip along the chain. Returns the mesh and the number of chains.
pub fn extrude_edge_chains(mesh: &PolyMesh, edges: &EdgeSelector, how: EdgeExtrude, op_id: u32) -> Result<(PolyMesh, usize), String> {
    let sel: HashSet<(usize, usize)> = edges.select(mesh).into_iter().map(|(a, b)| edge_key(a, b)).collect();
    let loops = boundary_loops(mesh);
    let adj = mesh.build_adjacency();
    let mut out = mesh.clone();
    let mut chains = 0;
    for lp in &loops {
        let n = lp.len();
        let on: Vec<bool> = (0..n).map(|k| sel.contains(&edge_key(lp[k], lp[(k + 1) % n]))).collect();
        if !on.iter().any(|&b| b) {
            continue;
        }
        // Runs of selected edges (a whole loop is one closed run).
        let closed = on.iter().all(|&b| b);
        let mut runs: Vec<Vec<usize>> = Vec::new();
        if closed {
            runs.push(lp.clone());
        } else {
            for k in 0..n {
                if on[k] && !on[(k + n - 1) % n] {
                    let mut run = vec![lp[k]];
                    let mut e = k;
                    while on[e % n] {
                        run.push(lp[(e + 1) % n]);
                        e += 1;
                    }
                    runs.push(run);
                }
            }
        }
        for run in runs {
            let m = run.len();
            let seg_count = if closed { m } else { m - 1 };
            let edge_out: Vec<Vec3> = (0..seg_count)
                .map(|s| {
                    let (a, b) = (run[s], run[(s + 1) % m]);
                    let fnrm = adj.edge_faces.get(&edge_key(a, b)).and_then(|f| f.first()).map(|&f| mesh.face_normal(f)).unwrap_or(Vec3::ZERO);
                    (mesh.verts[b] - mesh.verts[a]).cross(fnrm).normalized()
                })
                .collect();
            let new_ids: Vec<usize> = (0..m)
                .map(|i| {
                    let off = match how {
                        EdgeExtrude::Offset(v) => v,
                        EdgeExtrude::Outward(d) => {
                            let e0 = if closed { edge_out[(i + seg_count - 1) % seg_count] } else { edge_out[i.saturating_sub(1).min(seg_count - 1)] };
                            let e1 = if closed { edge_out[i % seg_count] } else { edge_out[i.min(seg_count - 1)] };
                            let dir = (e0 + e1).normalized();
                            let dir = if dir.len_sq() < 1e-18 { e1 } else { dir };
                            let cos = dir.dot(e1).fmax(dir.dot(e0)).fmax(0.35);
                            dir * (d / cos)
                        }
                    };
                    out.add_vert(mesh.verts[run[i]] + off)
                })
                .collect();
            for s in 0..seg_count {
                let (i, j) = (s, (s + 1) % m);
                let mat = rim_mat(mesh, run[i], run[j]);
                let f = out.add_face(SmallVec::from_slice(&[run[j], run[i], new_ids[i], new_ids[j]]), op_id, Some("extrude"));
                out.faces[f].mat_id = mat;
            }
            chains += 1;
        }
    }
    if chains == 0 {
        return Err("extrude_edges: no selected edge is an open (boundary) edge; an edge between two faces would get a third face (a fin, non-manifold), so only open edges extrude. Select edges on the rim (edges=\"boundary and ...\"), or extrude a path for loose edges".into());
    }
    mark_surface(&mut out);
    check("extrude_edges", &out)?;
    Ok((out, chains))
}
