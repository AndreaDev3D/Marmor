//! Geometry Nodes mesh operations still missing elsewhere (parity backlog N4): Dual Mesh, Scale
//! Elements and Flip Faces. Split Edges is `facetools::edge_split` with only the given edges.

use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::HashMap;

/// Dual Mesh: one vertex per face (the mean of its corners) and one face per vertex, joining the
/// faces around it in order. On an open surface boundary vertices get no face (Blender's default,
/// without Keep Boundaries), so the result is a surface again. The dual of a closed 2-manifold is
/// a closed 2-manifold with the same genus; dual faces are generally not planar.
pub fn dual_mesh(mesh: &PolyMesh, op_id: u32) -> Result<PolyMesh, String> {
    // Directed edge (a, b) -> face holding it.
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            if owner.insert((f.verts[i], f.verts[(i + 1) % n]), fi).is_some() {
                return Err("dual_mesh needs a manifold part with consistent winding".into());
            }
        }
    }
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.surface = mesh.surface;
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        let c = f.verts.iter().fold(Vec3::ZERO, |a, &v| a + mesh.verts[v]) / f.verts.len() as f64;
        out.add_vert(c);
    }
    // For every vertex, an outgoing directed edge from each face corner.
    let mut corner_of: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            // (face, previous vertex, next vertex) around corner verts[i].
            corner_of[f.verts[i]].push((fi, f.verts[(i + n - 1) % n], f.verts[(i + 1) % n]));
        }
    }
    let mut skipped = 0usize;
    for (v, corners) in corner_of.iter().enumerate() {
        if corners.is_empty() {
            continue;
        }
        // Walk: from face f with corner (prev a, v, next b), the next face around v is the one
        // holding the directed edge v -> a.
        let start = corners[0];
        let mut ring = vec![start.0];
        let mut cur = start;
        let mut closed = false;
        for _ in 0..corners.len() + 1 {
            let Some(&g) = owner.get(&(v, cur.1)) else { break };
            if g == start.0 {
                closed = true;
                break;
            }
            let Some(&next) = corners.iter().find(|c| c.0 == g) else { break };
            ring.push(g);
            cur = next;
        }
        if !closed || ring.len() != corners.len() {
            if mesh.surface {
                skipped += 1;
                continue;
            }
            return Err("dual_mesh needs a manifold part (a vertex is shared by separate fans of faces)".into());
        }
        if ring.len() < 3 {
            return Err("dual_mesh: a vertex has fewer than 3 faces around it".into());
        }
        let fid = out.add_face(ring, op_id, Some("dual"));
        let mat = mesh.faces[start.0].mat_id;
        out.faces[fid].mat_id = mat;
    }
    out.compact_unused_verts();
    if out.faces.is_empty() {
        return Err("dual_mesh: no interior vertex to make a face from".into());
    }
    let _ = skipped;
    check_valid("dual_mesh", &out)?;
    Ok(out)
}

/// Checks an edited part: a valid solid (or surface) without self-intersections.
pub fn check_valid(op: &str, mesh: &PolyMesh) -> Result<(), String> {
    let inv = MeshInvariants::compute(mesh);
    let ok = if mesh.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err(format!(
            "{op}: the result is not a valid {} (NM={}, B={})",
            if mesh.surface { "surface" } else { "solid" },
            inv.non_manifold_edges,
            inv.boundary_edges
        ));
    }
    use crate::boolean::{check_self_intersections, OverlapCheck, SELF_INTERSECTION_BUDGET};
    if matches!(check_self_intersections(mesh, SELF_INTERSECTION_BUDGET), OverlapCheck::Overlap) {
        return Err(format!("{op}: the result intersects itself; use a smaller change"));
    }
    Ok(())
}

/// Scale Elements domain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScaleMode {
    Uniform,
    /// Only along one direction.
    Axis(Vec3),
}

/// Scale Elements: every group of selected faces (or edges) that share vertices is scaled by
/// `factor` about the mean of its vertices. `verts_of_elements` lists each selected element's
/// vertices. Returns the number of groups.
pub fn scale_elements(mesh: &mut PolyMesh, elements: &[Vec<usize>], factor: f64, mode: ScaleMode) -> Result<usize, String> {
    if !factor.is_finite() {
        return Err(format!("factor must be finite (got {factor})"));
    }
    // Union-find over vertices of the selected elements.
    let mut parent: HashMap<usize, usize> = HashMap::default();
    fn find(p: &mut HashMap<usize, usize>, x: usize) -> usize {
        let mut r = x;
        while p[&r] != r {
            r = p[&r];
        }
        let mut c = x;
        while p[&c] != r {
            let n = p[&c];
            p.insert(c, r);
            c = n;
        }
        r
    }
    for el in elements {
        for &v in el {
            parent.entry(v).or_insert(v);
        }
        for w in el.windows(2) {
            let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            if a != b {
                parent.insert(a, b);
            }
        }
    }
    let verts: Vec<usize> = {
        let mut v: Vec<usize> = parent.keys().copied().collect();
        v.sort_unstable();
        v
    };
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::default();
    for &v in &verts {
        let r = find(&mut parent, v);
        groups.entry(r).or_default().push(v);
    }
    for g in groups.values() {
        let c = g.iter().fold(Vec3::ZERO, |a, &v| a + mesh.verts[v]) / g.len() as f64;
        for &v in g {
            let d = mesh.verts[v] - c;
            mesh.verts[v] = match mode {
                ScaleMode::Uniform => c + d * factor,
                ScaleMode::Axis(ax) => {
                    let a = ax.normalized();
                    mesh.verts[v] + a * (d.dot(a) * (factor - 1.0))
                }
            };
        }
    }
    Ok(groups.len())
}

/// Flip Faces on an open surface: reverses the winding of each connected piece that holds a
/// selected face (a piece must flip as a whole to keep its winding consistent). `None` flips all.
/// Solids are refused: their faces always point outward.
pub fn flip_faces(mesh: &PolyMesh, selected: Option<&[usize]>) -> Result<(PolyMesh, usize), String> {
    if !mesh.surface {
        return Err("flip_faces works on open surfaces; a solid's faces always point outward (flipping would turn it inside out)".into());
    }
    let n = mesh.faces.len();
    // Connected pieces over shared edges.
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            edge_faces.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default().push(fi);
        }
    }
    let mut comp = vec![usize::MAX; n];
    let mut ncomp = 0;
    for s in 0..n {
        if comp[s] != usize::MAX {
            continue;
        }
        let mut stack = vec![s];
        comp[s] = ncomp;
        while let Some(f) = stack.pop() {
            let fv = &mesh.faces[f].verts;
            let k = fv.len();
            for i in 0..k {
                for &g in &edge_faces[&edge_key(fv[i], fv[(i + 1) % k])] {
                    if comp[g] == usize::MAX {
                        comp[g] = ncomp;
                        stack.push(g);
                    }
                }
            }
        }
        ncomp += 1;
    }
    let mut flip = vec![selected.is_none(); ncomp];
    if let Some(sel) = selected {
        for &f in sel {
            if f < n {
                flip[comp[f]] = true;
            }
        }
    }
    let mut out = mesh.clone();
    let mut count = 0;
    for (fi, f) in out.faces.iter_mut().enumerate() {
        if flip[comp[fi]] {
            f.verts.reverse();
            if !f.uvs.is_empty() {
                f.uvs.reverse();
            }
            count += 1;
        }
    }
    Ok((out, count))
}
