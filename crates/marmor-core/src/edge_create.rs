//! Make Edge/Face from selected vertices (Blender: F), Rip Edge / Extend Vertices (Alt D) and the
//! sculpt Trim tools (box trim, lasso trim, line project) as one call each.
//!
//! Parts hold faces only (no loose edges), so Make Edge/Face works on the open boundary of
//! surfaces; on a solid a new face from vertices would be an interior face (non-manifold) and is
//! refused with the way out. Rip Edge splits any edge, so it works on solids too, as in Blender.

use crate::fmath::Fmath;
use crate::boolean::{boolean_op, BoolOp};
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::{HashMap, HashSet};

/// Boundary half-edges in face order: `a -> b` where the edge has one face and that face runs a
/// to b. Maps `a` to the list of `(b, face)`.
fn boundary_half_edges(mesh: &PolyMesh) -> HashMap<usize, Vec<(usize, usize)>> {
    let mut count: HashMap<(usize, usize), usize> = HashMap::default();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            *count.entry(edge_key(f.verts[i], f.verts[(i + 1) % n])).or_default() += 1;
        }
    }
    let mut out: HashMap<usize, Vec<(usize, usize)>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            if count[&edge_key(a, b)] == 1 {
                out.entry(a).or_default().push((b, fi));
            }
        }
    }
    out
}

/// Boundary loops walked in face order (each `l[i] -> l[i+1]` is a face's boundary half-edge).
fn loops_in_face_order(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let he = boundary_half_edges(mesh);
    let mut used: HashSet<usize> = HashSet::default();
    let mut starts: Vec<usize> = he.keys().copied().collect();
    starts.sort_unstable();
    let mut loops = Vec::new();
    for s in starts {
        if used.contains(&s) {
            continue;
        }
        let mut lp = vec![s];
        used.insert(s);
        let mut cur = s;
        while let Some(next) = he.get(&cur).and_then(|v| v.iter().map(|x| x.0).find(|n| *n == s || !used.contains(n))) {
            if next == s {
                break;
            }
            used.insert(next);
            lp.push(next);
            cur = next;
        }
        if lp.len() >= 3 {
            loops.push(lp);
        }
    }
    loops
}

fn settle(m: &mut PolyMesh, what: &str) -> Result<(), String> {
    let inv = crate::invariants::MeshInvariants::compute(m);
    if inv.boundary_edges == 0 {
        m.surface = false;
        crate::surface::close_materials(m);
        m.ensure_outward_winding();
    } else {
        crate::surface::mark_surface(m);
    }
    let inv = crate::invariants::MeshInvariants::compute(m);
    let ok = if m.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err(format!(
            "{what}: the result is not a valid {} (non-manifold edges {}, degenerate faces {}); the new face would repeat an existing edge or fold",
            if m.surface { "surface" } else { "solid" },
            inv.non_manifold_edges,
            inv.degenerate_faces
        ));
    }
    Ok(())
}

/// Blender F with three or more vertices on a surface's open boundary. Selected vertices are
/// grouped into runs along the boundary loops (Blender selects the boundary edges between them):
/// a whole loop is filled; one run gets a face closed by one new edge from its last vertex to its
/// first; two runs get one face joining them (two new edges). Returns the part and a note.
pub fn face_from_verts(mesh: &PolyMesh, verts: &[usize], op_id: u32) -> Result<(PolyMesh, String), String> {
    let sel: HashSet<usize> = verts.iter().copied().collect();
    if sel.len() < 3 {
        return Err("face_from: needs three or more vertices for a face (two vertices make an edge: use connect, which splits the face they share)".into());
    }
    if !mesh.surface {
        return Err("face_from: a solid has no open edges, so a face from its vertices would sit inside it (an interior face, non-manifold). To split a face between two vertices use connect(verts=...); to cap a hole, open it first (delete) and fill()".into());
    }
    let loops = loops_in_face_order(mesh);
    let on_loop: HashSet<usize> = loops.iter().flatten().copied().collect();
    if let Some(v) = sel.iter().find(|v| !on_loop.contains(v)) {
        let p = mesh.verts[*v];
        return Err(format!(
            "face_from: vertex at ({:.3}, {:.3}, {:.3}) is not on the open boundary; a new face may only use open edges (else an edge gets three faces)",
            p.x, p.y, p.z
        ));
    }
    // Runs: maximal stretches of consecutive selected vertices along each loop.
    let mut runs: Vec<(Vec<usize>, bool)> = Vec::new();
    for lp in &loops {
        let n = lp.len();
        let s: Vec<bool> = lp.iter().map(|v| sel.contains(v)).collect();
        if s.iter().all(|&b| b) {
            runs.push((lp.clone(), true));
            continue;
        }
        let Some(gap) = (0..n).find(|&i| !s[i]) else { continue };
        let mut cur: Vec<usize> = Vec::new();
        for k in 1..=n {
            let i = (gap + k) % n;
            if s[i] {
                cur.push(lp[i]);
            } else if !cur.is_empty() {
                runs.push((std::mem::take(&mut cur), false));
            }
        }
        if !cur.is_empty() {
            runs.push((cur, false));
        }
    }
    let face: Vec<usize> = match runs.as_slice() {
        [(lp, true)] => lp.iter().rev().copied().collect(),
        [(r, false)] if r.len() >= 3 => r.iter().rev().copied().collect(),
        [(_, false)] => return Err("face_from: two neighbouring boundary vertices already share an edge; select three or more".into()),
        [(a, false), (b, false)] => a.iter().rev().chain(b.iter().rev()).copied().collect(),
        _ if runs.iter().any(|r| r.1) => {
            return Err("face_from: select one whole boundary loop (to fill it), or stretches of boundary vertices, not a whole loop and more".into())
        }
        _ => {
            return Err(format!(
                "face_from: the vertices form {} separate stretches along the boundary; Blender's F joins one or two (select the vertices in between, or make the face in steps)",
                runs.len()
            ))
        }
    };
    let mut out = mesh.clone();
    let mat = mesh.faces.first().map_or(0, |f| f.mat_id);
    let fi = out.add_face(face.clone(), op_id, Some("face_from"));
    out.faces[fi].mat_id = mat;
    if !crate::validity::polygon_is_valid(&out, fi) {
        // A bent or concave new face: keep it as triangles of a fan from its first corner when that
        // is valid (Blender keeps an n-gon; Marmor faces must be simple and flat enough to render).
        out.faces.pop();
        for k in 1..face.len() - 1 {
            let t = out.add_face(vec![face[0], face[k], face[k + 1]], op_id, Some("face_from"));
            out.faces[t].mat_id = mat;
        }
    }
    settle(&mut out, "face_from")?;
    let note = format!(
        "face_from: one face with {} corner(s){}; {}",
        face.len(),
        if out.faces.len() > mesh.faces.len() + 1 { " (as triangles: the outline is bent)" } else { "" },
        if out.surface { "the part stays a surface" } else { "the part is a closed solid now" }
    );
    Ok((out, note))
}

/// Rip Edge / Extend Vertices (Blender: Alt D), as Blender's `edbm_rip_edge_exec`: each selected
/// vertex splits one of its edges at itself, and the new vertex (on that edge, joined to the old one
/// by a new edge) moves by `offset` together with the rest of the selection. Which edge:
/// - exactly one selected edge at the vertex (both ends selected): that edge, so a selected chain
///   is extended at its ends;
/// - two or more: none (the vertex is not split, it only moves);
/// - none: the edge pointing most along `offset` (Blender: the edge whose direction is nearest the
///   one towards the mouse ray; ties go to the lower vertex id).
///
/// Every face on the split edge gains the new corner, so this works on solids and surfaces alike.
/// Returns the part and the number of vertices extended.
pub fn rip_edge(mesh: &PolyMesh, verts: &[usize], offset: Vec3, op_id: u32) -> Result<(PolyMesh, usize), String> {
    let _ = op_id;
    if !(offset.len() > 1e-12 && offset.x.is_finite() && offset.y.is_finite() && offset.z.is_finite()) {
        return Err("rip_edge: the offset must be a non-zero (dx, dy, dz)".into());
    }
    let mut sorted: Vec<usize> = verts.iter().copied().filter(|&v| v < mesh.verts.len()).collect();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        return Err("rip_edge: the selector matched no vertex".into());
    }
    let chosen: HashSet<usize> = sorted.iter().copied().collect();
    let mut out = mesh.clone();
    let mut vf: Vec<Vec<usize>> = vec![Vec::new(); out.verts.len()];
    let mut sel_edges: HashSet<(usize, usize)> = HashSet::default();
    for (fi, f) in out.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            vf[f.verts[i]].push(fi);
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            if chosen.contains(&a) && chosen.contains(&b) {
                sel_edges.insert(edge_key(a, b));
            }
        }
    }
    for l in &mut vf {
        l.dedup();
    }
    let mut moved: Vec<usize> = Vec::new();
    let mut n = 0;
    for &v in &sorted {
        let mut nbrs: Vec<usize> = Vec::new();
        for &fi in &vf[v] {
            let f = &out.faces[fi].verts;
            let m = f.len();
            for k in 0..m {
                if f[k] == v {
                    nbrs.push(f[(k + 1) % m]);
                    nbrs.push(f[(k + m - 1) % m]);
                }
            }
        }
        nbrs.sort_unstable();
        nbrs.dedup();
        let selected: Vec<usize> = nbrs.iter().copied().filter(|&o| sel_edges.contains(&edge_key(v, o))).collect();
        let p = out.verts[v];
        let other = match selected.len() {
            1 => Some(selected[0]),
            0 => {
                let dir = offset.normalized();
                let mut best: Option<(f64, usize)> = None;
                for &o in &nbrs {
                    let e = out.verts[o] - p;
                    if e.len() <= 1e-12 {
                        continue;
                    }
                    let c = e.normalized().dot(dir);
                    if best.is_none_or(|(bc, _)| c > bc) {
                        best = Some((c, o));
                    }
                }
                best.map(|(_, o)| o)
            }
            _ => None,
        };
        let Some(o) = other else {
            moved.push(v);
            continue;
        };
        let nv = out.add_vert(p);
        vf.push(Vec::new());
        for fi in vf[v].clone() {
            let face = &mut out.faces[fi];
            let m = face.verts.len();
            let Some(k) = (0..m).find(|&k| face.verts[k] == v && (face.verts[(k + 1) % m] == o || face.verts[(k + m - 1) % m] == o)) else {
                continue;
            };
            let pos = if face.verts[(k + 1) % m] == o { k + 1 } else { k };
            face.verts.insert(pos, nv);
            if face.uvs.len() + 1 == face.verts.len() {
                let uv = face.uvs[k];
                face.uvs.insert(pos, uv);
            }
            vf[nv].push(fi);
        }
        if sel_edges.remove(&edge_key(v, o)) {
            sel_edges.insert(edge_key(nv, o));
        }
        moved.push(nv);
        n += 1;
    }
    for &m in &moved {
        out.verts[m] += offset;
    }
    settle(&mut out, "rip_edge")?;
    Ok((out, n))
}

/// How a trim shape changes the part (Blender: Trim Mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimMode {
    Difference,
    Union,
    /// Added as a separate shell, no boolean (refused when it would overlap or share a wall).
    Join,
}

impl TrimMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "difference" | "cut" | "subtract" => Ok(Self::Difference),
            "union" | "add" => Ok(Self::Union),
            "join" => Ok(Self::Join),
            o => Err(format!("trim: mode is \"difference\", \"union\" or \"join\" (got \"{o}\")")),
        }
    }
}

/// The trim shape: the outline (view-plane coordinates of `dir`, as knife project) extruded along
/// `dir`. Difference: through the whole part, or with `depth` from the part's front (the side
/// `dir` points to) `depth` in (a pocket). Union and join: from the part's back to its front, or
/// with `depth` that far past the front (a boss standing `depth` proud).
pub fn trim_shape(mesh: &PolyMesh, outline: &[(f64, f64)], dir: Vec3, mode: TrimMode, depth: Option<f64>) -> Result<PolyMesh, String> {
    let (right, up, d) = crate::knife::projection_frame(dir)?;
    let bb = mesh.aabb();
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for i in 0..8 {
        let c = Vec3::new(
            if i & 1 == 0 { bb.min.x } else { bb.max.x },
            if i & 2 == 0 { bb.min.y } else { bb.max.y },
            if i & 4 == 0 { bb.min.z } else { bb.max.z },
        );
        lo = lo.fmin(c.dot(d));
        hi = hi.fmax(c.dot(d));
    }
    let margin = 0.25 * (hi - lo).fmax(1e-9) + 1e-3 * (bb.max - bb.min).len();
    let (z0, z1) = match depth {
        Some(t) if !(t.is_finite() && t > 0.0) => return Err(format!("trim: depth must be > 0 (got {t})")),
        Some(t) if mode == TrimMode::Difference => (hi - t, hi + margin),
        Some(t) => (lo, hi + t),
        None if mode == TrimMode::Difference => (lo - margin, hi + margin),
        None => (lo, hi),
    };
    let mut prism = crate::primitives::make_extrude_2d(outline, z0, z1, 0)?;
    for v in &mut prism.verts {
        *v = right * v.x + up * v.y + d * v.z;
    }
    prism.ensure_outward_winding();
    Ok(prism)
}

/// Box / lasso trim: one boolean (or a join) with [`trim_shape`].
pub fn trim(mesh: &PolyMesh, outline: &[(f64, f64)], dir: Vec3, mode: TrimMode, depth: Option<f64>, op_id: u32) -> Result<PolyMesh, String> {
    if mesh.surface {
        return Err("trim: needs a closed solid (the trim shape is a boolean); make the surface solid first (solidify)".into());
    }
    let shape = trim_shape(mesh, outline, dir, mode, depth)?;
    match mode {
        TrimMode::Difference => boolean_op(mesh, &shape, BoolOp::Difference, Some("trim"), op_id),
        TrimMode::Union => boolean_op(mesh, &shape, BoolOp::Union, Some("trim"), op_id),
        TrimMode::Join => {
            let mut out = mesh.clone();
            out.append_mesh(&shape);
            if let Some(e) = crate::shell_contact::refusal(&out, "trim", "with mode=\"join\" the trim shape and the part", "mode=\"union\" (a boolean), or draw the shape where it stands apart from the part") {
                return Err(e);
            }
            Ok(out)
        }
    }
}

/// Line Project (Blender sculpt Line Project): cut along the plane through the view line from
/// `a` to `b` (view-plane coordinates of `dir`) and `dir`, keep the side to the left of the
/// line as seen from `dir` (`flip`: the right side), and cap the cut.
pub fn line_project(mesh: &PolyMesh, a: (f64, f64), b: (f64, f64), dir: Vec3, flip: bool, op_id: u32) -> Result<PolyMesh, String> {
    let (right, up, d) = crate::knife::projection_frame(dir)?;
    let pa = right * a.0 + up * a.1;
    let pb = right * b.0 + up * b.1;
    let l = pb - pa;
    if l.len() < 1e-12 {
        return Err("line_project: the two line points must differ".into());
    }
    // Points right of the line (seen from dir): l x d.
    let mut n = l.cross(d).normalized();
    if flip {
        n = -n;
    }
    crate::remesh::bisect_mesh(mesh, n, n.dot(pa), false, op_id).map_err(|e| format!("line_project: {e}"))
}
