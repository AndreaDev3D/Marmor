//! Delete family remainder and symmetry snapping (parity backlog E5, E8).
//!
//! - [`delete_verts`], [`delete_edges`] — Blender *Delete Vertices / Edges*: every face using a
//!   selected vertex (edge) goes, with the vertices left loose; the part becomes an open surface.
//! - [`delete_edge_loops`] — Blender *Delete Edge Loops*: the selected loops dissolve (the faces
//!   on their two sides merge) and their vertices go where only two faces meet. The shape keeps
//!   its outline; on a curved part the merged faces are bent (split them with `split_nonplanar`).
//! - [`snap_to_symmetry`] — Blender *Snap to Symmetry*: vertices with a mirror partner within
//!   `threshold` move to exact mirror positions, vertices that close to the mirror plane move onto
//!   it.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::selection::VertSelector;
use crate::selector::EdgeSelector;
use std::collections::HashSet;

fn finish_delete(tool: &str, mesh: &PolyMesh, drop: &[bool]) -> Result<(PolyMesh, usize), String> {
    let n = drop.iter().filter(|&&d| d).count();
    if n == 0 {
        return Err(format!("{tool}: no face uses the selection"));
    }
    if n == mesh.faces.len() {
        return Err(format!("{tool}: every face would go, nothing would be left (remove a whole part with del(\"name\"))"));
    }
    let mut out = mesh.clone();
    let mut k = 0;
    out.faces.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
    out.compact_unused_verts();
    let open = out.build_adjacency().edge_faces.values().any(|f| f.len() == 1);
    if open || mesh.surface {
        crate::surface::mark_surface(&mut out);
    }
    Ok((out, n))
}

/// Delete Vertices: remove the faces that use any selected vertex. Returns the faces removed.
pub fn delete_verts(mesh: &PolyMesh, sel: &VertSelector) -> Result<(PolyMesh, usize), String> {
    let vs: HashSet<usize> = sel.select(mesh).into_iter().collect();
    if vs.is_empty() {
        return Err("delete: the vertex selection is empty".into());
    }
    let drop: Vec<bool> = mesh.faces.iter().map(|f| f.verts.iter().any(|v| vs.contains(v))).collect();
    finish_delete("delete", mesh, &drop)
}

/// Delete Edges: remove the faces that use any selected edge. Returns the faces removed.
pub fn delete_edges(mesh: &PolyMesh, sel: &EdgeSelector) -> Result<(PolyMesh, usize), String> {
    let es: HashSet<(usize, usize)> = sel.select(mesh).into_iter().map(|(a, b)| edge_key(a, b)).collect();
    if es.is_empty() {
        return Err("delete: the edge selection is empty".into());
    }
    let drop: Vec<bool> = mesh
        .faces
        .iter()
        .map(|f| {
            let n = f.verts.len();
            (0..n).any(|i| es.contains(&edge_key(f.verts[i], f.verts[(i + 1) % n])))
        })
        .collect();
    finish_delete("delete", mesh, &drop)
}

/// Delete Edge Loops: dissolve the selected loops or paths (each must be a chain of edges).
pub fn delete_edge_loops(mesh: &PolyMesh, sel: &EdgeSelector, op_id: u32) -> Result<(PolyMesh, crate::dissolve::DissolveStats), String> {
    let edges = sel.select(mesh);
    if edges.is_empty() {
        return Err("delete_edge_loop: the edge selection is empty".into());
    }
    // Refuses branching selections with the vertex where they branch.
    let chains = crate::loop_tools::chains_of(mesh, &edges, "delete_edge_loop")?;
    let adj = mesh.build_adjacency();
    if edges.iter().any(|&(a, b)| adj.edge_faces.get(&edge_key(a, b)).is_none_or(|f| f.len() != 2)) {
        return Err("delete_edge_loop: an open (boundary) edge is selected; only edges between two faces dissolve".into());
    }
    let (out, st) = crate::dissolve::dissolve_edges(mesh, &edges, op_id).map_err(|e| e.replacen("dissolve", "delete_edge_loop", 1))?;
    let _ = chains;
    Ok((out, st))
}

/// What [`snap_to_symmetry`] did.
#[derive(Debug, Clone, Default)]
pub struct SymmetryStats {
    pub pairs: usize,
    pub centered: usize,
    pub unmatched: usize,
    pub max_move: f64,
}

/// Snap to Symmetry across the plane `axis = 0`. `from_positive` = the +side is the source
/// (Blender "+X to -X"). With `factor` 1 the target side copies the source exactly, 0.5 meets
/// halfway, 0 copies the other way.
pub fn snap_to_symmetry(
    mesh: &PolyMesh,
    axis: usize,
    from_positive: bool,
    threshold: f64,
    factor: f64,
) -> Result<(PolyMesh, SymmetryStats), String> {
    if !(threshold.is_finite() && threshold >= 0.0) {
        return Err("snap_to_symmetry: threshold must be >= 0".into());
    }
    if !(0.0..=1.0).contains(&factor) {
        return Err("snap_to_symmetry: factor must be 0..1".into());
    }
    let mirror = |p: Vec3| -> Vec3 {
        let mut q = p;
        match axis {
            0 => q.x = -q.x,
            1 => q.y = -q.y,
            _ => q.z = -q.z,
        }
        q
    };
    let coord = |p: Vec3| -> f64 {
        match axis {
            0 => p.x,
            1 => p.y,
            _ => p.z,
        }
    };
    let n = mesh.verts.len();
    let mut out = mesh.clone();
    let mut st = SymmetryStats::default();
    // Grid of the target side for nearest-mirror lookups.
    let cell = threshold.fmax(1e-12) * 2.0;
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64, i64), Vec<usize>> = std::collections::HashMap::new();
    let src_side = |c: f64| if from_positive { c > threshold } else { c < -threshold };
    let dst_side = |c: f64| if from_positive { c < -threshold } else { c > threshold };
    for (v, &p) in mesh.verts.iter().enumerate().take(n) {
        if dst_side(coord(p)) {
            grid.entry(key(p)).or_default().push(v);
        }
    }
    let mut taken = vec![false; n];
    let mut moves: Vec<(usize, Vec3)> = Vec::new();
    for v in 0..n {
        let p = mesh.verts[v];
        let c = coord(p);
        if c.abs() <= threshold {
            if c != 0.0 {
                let mut q = p;
                match axis {
                    0 => q.x = 0.0,
                    1 => q.y = 0.0,
                    _ => q.z = 0.0,
                }
                moves.push((v, q));
                st.centered += 1;
            }
            continue;
        }
        if !src_side(c) {
            continue;
        }
        let m = mirror(p);
        let k = key(m);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&(k.0 + dx, k.1 + dy, k.2 + dz)) {
                        for &w in list {
                            let d = (mesh.verts[w] - m).len();
                            if !taken[w] && d <= threshold && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, w));
                            }
                        }
                    }
                }
            }
        }
        match best {
            Some((_, w)) => {
                taken[w] = true;
                // Meet at a symmetric pair: target = lerp(target, mirror(source), factor).
                let t_new = mesh.verts[w] + (m - mesh.verts[w]) * factor;
                moves.push((w, t_new));
                moves.push((v, mirror(t_new)));
                st.pairs += 1;
            }
            None => st.unmatched += 1,
        }
    }
    for (v, q) in moves {
        st.max_move = st.max_move.fmax((q - out.verts[v]).len());
        out.verts[v] = q;
    }
    crate::loop_tools::finalize("snap_to_symmetry", mesh, &out, st.max_move > 0.0)?;
    Ok((out, st))
}
