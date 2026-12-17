//! Open-surface parts (parity backlog F4): an explicit, opt-in part kind.
//!
//! A part is a surface only because it came from a surface primitive ([`make_plane`],
//! [`make_circle`], [`make_grid`]) or a surface-producing operation ([`delete_faces`]); the flag
//! lives on [`PolyMesh::surface`]. A solid that accidentally opens stays a solid and still fails
//! strict checks.
//!
//! Surfaces have their own invariants ([`crate::MeshInvariants::is_valid_surface`]): manifold
//! edges, consistent winding, no degenerate faces, finite coordinates. Open boundary edges are
//! allowed and reported; volume is not required. They render and export double-sided.
//!
//! A surface becomes a solid again explicitly: `solidify(t)` ([`crate::deform::solidify_mesh`]),
//! or by closing every boundary loop with [`fill_holes`] or [`bridge_loops`]; full solid checks
//! apply from then on.

use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::{edge_key, Material, PolyMesh};
use crate::selector::FaceSelector;
use crate::spatial::ContactKind;
use smallvec::SmallVec;
use std::collections::HashMap;

/// How an open surface is made solid again; appended to every "needs a solid" refusal.
pub const MAKE_SOLID_HINT: &str =
    "make it solid first with solidify(t) (alias thicken) or close every boundary loop with fill()";

/// Refusal text for a solid-only operation or export applied to a surface part.
pub fn needs_solid_msg(what: &str) -> String {
    format!("{what} needs a closed solid, but this part is an open surface; {MAKE_SOLID_HINT}")
}

/// Mark `mesh` as an open-surface part: sets [`PolyMesh::surface`] and makes its materials
/// double-sided (so previews and glTF viewers show both sides of the sheet).
/// A surface closed into a solid: [`mark_surface`] made its materials double-sided, and a solid
/// shows only its outside, so they go back to single-sided (set `double_sided=true` again after
/// closing to keep both sides visible).
pub fn close_materials(mesh: &mut PolyMesh) {
    for m in &mut mesh.materials {
        m.double_sided = false;
    }
}

pub fn mark_surface(mesh: &mut PolyMesh) {
    mesh.surface = true;
    if mesh.materials.is_empty() {
        mesh.materials.push(Material {
            double_sided: true,
            ..Material::default()
        });
    } else {
        for m in &mut mesh.materials {
            m.double_sided = true;
        }
    }
}

/// Weld tolerance for seams of mirrored / arrayed / bridged surfaces (scale-relative).
fn weld_tol(mesh: &PolyMesh) -> f64 {
    (mesh.aabb().size().len() * 1e-6).fmax(1e-9)
}

// ---------------------------------------------------------------------------------------------
// Boundary loops
// ---------------------------------------------------------------------------------------------

/// Closed chains of boundary edges, each directed the way its one face runs along it (so a hole
/// filled by a face must use the loop reversed). Vertices shared by two loops (a "bow-tie")
/// split into separate simple loops. Loops are ordered by centroid z, then x, then y, and each
/// starts at its smallest vertex index, so the numbering is stable for `loops=` arguments.
pub fn boundary_loops(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let adj = mesh.build_adjacency();
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    for (&(a, b), fs) in &adj.edge_faces {
        if fs.len() != 1 {
            continue;
        }
        let (u, v) = if adj.directed_counts.contains_key(&(a, b)) { (a, b) } else { (b, a) };
        next.entry(u).or_default().push(v);
    }
    let mut starts: Vec<usize> = next.keys().copied().collect();
    starts.sort_unstable();
    for l in next.values_mut() {
        // pop() takes the smallest index first
        l.sort_unstable_by(|x, y| y.cmp(x));
    }
    let limit = adj.edge_faces.len() + 2;
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for s in starts {
        while let Some(first) = next.get_mut(&s).and_then(Vec::pop) {
            let mut chain = vec![s];
            let mut cur = first;
            let mut closed = false;
            for _ in 0..limit {
                if cur == s {
                    closed = true;
                    break;
                }
                chain.push(cur);
                match next.get_mut(&cur).and_then(Vec::pop) {
                    Some(n) => cur = n,
                    None => break,
                }
            }
            if closed {
                split_simple(chain, &mut loops);
            }
        }
    }
    for lp in &mut loops {
        if let Some(k) = (0..lp.len()).min_by_key(|&k| lp[k]) {
            lp.rotate_left(k);
        }
    }
    let key = |lp: &Vec<usize>| {
        let c = loop_centroid(mesh, lp);
        (c.z, c.x, c.y)
    };
    loops.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.total_cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(ka.2.total_cmp(&kb.2))
    });
    loops
}

/// Split a closed vertex chain that revisits vertices into simple loops.
fn split_simple(chain: Vec<usize>, out: &mut Vec<Vec<usize>>) {
    let mut stack: Vec<usize> = Vec::with_capacity(chain.len());
    let mut pos: HashMap<usize, usize> = HashMap::new();
    for v in chain {
        if let Some(&i) = pos.get(&v) {
            let sub: Vec<usize> = stack.drain(i..).collect();
            for w in &sub {
                pos.remove(w);
            }
            if sub.len() >= 3 {
                out.push(sub);
            }
        }
        pos.insert(v, stack.len());
        stack.push(v);
    }
    if stack.len() >= 3 {
        out.push(stack);
    }
}

fn loop_centroid(mesh: &PolyMesh, lp: &[usize]) -> Vec3 {
    let mut c = Vec3::ZERO;
    for &v in lp {
        c += mesh.verts[v];
    }
    c / (lp.len().max(1) as f64)
}

/// Cumulative arc-length fractions of a closed loop: `t[0] = 0 .. t[n] = 1`.
fn loop_params(mesh: &PolyMesh, lp: &[usize]) -> Vec<f64> {
    let n = lp.len();
    let mut t = Vec::with_capacity(n + 1);
    t.push(0.0);
    let mut acc = 0.0;
    for i in 0..n {
        acc += (mesh.verts[lp[(i + 1) % n]] - mesh.verts[lp[i]]).len();
        t.push(acc);
    }
    let total = acc.fmax(1e-300);
    for x in &mut t {
        *x /= total;
    }
    t
}

/// Material slot of the face that owns boundary edge `a -> b`.
fn edge_face(adj: &crate::mesh::EdgeAdjacency, a: usize, b: usize) -> Option<usize> {
    adj.edge_faces.get(&edge_key(a, b)).and_then(|f| f.first().copied())
}

/// Pick loops by index (`None` = all), validating the indices.
fn pick_loops(loops: &[Vec<usize>], which: Option<&[usize]>, op: &str) -> Result<Vec<usize>, String> {
    match which {
        None => Ok((0..loops.len()).collect()),
        Some(list) => {
            let mut out = Vec::with_capacity(list.len());
            for &i in list {
                if i >= loops.len() {
                    return Err(format!(
                        "{op}: loop index {i} out of range (this part has {} boundary loop(s), numbered from 0 by centroid z, then x, y)",
                        loops.len()
                    ));
                }
                if !out.contains(&i) {
                    out.push(i);
                }
            }
            Ok(out)
        }
    }
}

/// Face components (faces joined through shared edges).
fn face_components(mesh: &PolyMesh) -> Vec<u32> {
    let n = mesh.faces.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let adj = mesh.build_adjacency();
    for fs in adj.edge_faces.values() {
        for w in fs.windows(2) {
            crate::invariants::dsu_union(&mut parent, w[0] as u32, w[1] as u32);
        }
    }
    (0..n as u32).map(|f| crate::invariants::dsu_find(&mut parent, f)).collect()
}

/// Remove consecutive duplicate vertices (after a weld) keeping per-corner UVs in step.
fn dedup_face(f: &mut crate::mesh::Face) {
    let has_uvs = f.uvs.len() == f.verts.len();
    let mut verts: SmallVec<[usize; 4]> = SmallVec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    for (k, &v) in f.verts.iter().enumerate() {
        if verts.last() != Some(&v) {
            verts.push(v);
            if has_uvs {
                uvs.push(f.uvs[k]);
            }
        }
    }
    while verts.len() > 1 && verts.first() == verts.last() {
        verts.pop();
        if has_uvs {
            uvs.pop();
        }
    }
    f.verts = verts;
    if has_uvs {
        f.uvs = uvs;
    }
}

/// Merge candidate vertices that lie within `tol` of each other; returns how many merged.
fn weld_vertices(mesh: &mut PolyMesh, cands: &[usize], tol: f64) -> usize {
    let nv = mesh.verts.len();
    let mut order: Vec<usize> = cands.iter().copied().filter(|&v| v < nv).collect();
    order.sort_by(|&a, &b| mesh.verts[a].x.total_cmp(&mesh.verts[b].x).then(a.cmp(&b)));
    let mut remap: Vec<usize> = (0..nv).collect();
    let mut merged = 0usize;
    let tol2 = tol * tol;
    for (ii, &a) in order.iter().enumerate() {
        if remap[a] != a {
            continue;
        }
        for &b in &order[ii + 1..] {
            if mesh.verts[b].x - mesh.verts[a].x > tol {
                break;
            }
            if remap[b] == b && (mesh.verts[b] - mesh.verts[a]).len_sq() <= tol2 {
                remap[b] = a;
                merged += 1;
            }
        }
    }
    if merged == 0 {
        return 0;
    }
    for f in &mut mesh.faces {
        for v in &mut f.verts {
            *v = remap[*v];
        }
        dedup_face(f);
    }
    mesh.faces.retain(|f| f.verts.len() >= 3);
    mesh.compact_unused_verts();
    merged
}

/// Vertices on boundary edges.
fn boundary_verts(mesh: &PolyMesh) -> Vec<usize> {
    let adj = mesh.build_adjacency();
    let mut on = vec![false; mesh.verts.len()];
    for (&(a, b), fs) in &adj.edge_faces {
        if fs.len() == 1 {
            on[a] = true;
            on[b] = true;
        }
    }
    (0..mesh.verts.len()).filter(|&v| on[v]).collect()
}

pub(crate) fn count_boundary_edges(mesh: &PolyMesh) -> usize {
    mesh.build_adjacency().edge_faces.values().filter(|f| f.len() == 1).count()
}

/// After a closing operation: a part with no boundary left is a solid again (full solid checks
/// apply) and is wound outward (a sheet facing into the enclosed volume is flipped); otherwise
/// it stays a surface with its author's winding.
fn settle_kind(mesh: &mut PolyMesh) {
    if count_boundary_edges(mesh) == 0 {
        mesh.surface = false;
        close_materials(mesh);
        mesh.ensure_outward_winding();
    } else {
        mark_surface(mesh);
    }
}

// ---------------------------------------------------------------------------------------------
// Primitives
// ---------------------------------------------------------------------------------------------

fn check_size(v: f64, what: &str) -> Result<f64, String> {
    if v.is_finite() && v > 1e-9 {
        Ok(v)
    } else {
        Err(format!("{what} must be a positive size (got {v})"))
    }
}

/// `plane(sx, sy)`: one quad in the XY plane centred on the origin, facing +Z (Blender: Plane).
pub fn make_plane(sx: f64, sy: f64, op_id: u32) -> Result<PolyMesh, String> {
    make_grid(sx, sy, 1, 1, op_id).map(|mut m| {
        for f in &mut m.faces {
            f.tags.clear();
            f.add_tag("plane");
        }
        m
    })
}

/// `grid(sx, sy, nx, ny)`: an `nx` x `ny` quad grid in the XY plane centred on the origin,
/// facing +Z (Blender: Grid; `nx`, `ny` count faces, not vertices).
pub fn make_grid(sx: f64, sy: f64, nx: usize, ny: usize, op_id: u32) -> Result<PolyMesh, String> {
    let sx = check_size(sx, "grid sx")?;
    let sy = check_size(sy, "grid sy")?;
    if nx == 0 || ny == 0 || nx > 1000 || ny > 1000 {
        return Err(format!("grid: nx and ny must be 1..=1000 faces (got {nx} x {ny})"));
    }
    let mut m = PolyMesh::new();
    for j in 0..=ny {
        for i in 0..=nx {
            let x = -0.5 * sx + sx * (i as f64) / (nx as f64);
            let y = -0.5 * sy + sy * (j as f64) / (ny as f64);
            m.add_vert(Vec3::new(x, y, 0.0));
        }
    }
    let id = |i: usize, j: usize| j * (nx + 1) + i;
    for j in 0..ny {
        for i in 0..nx {
            let fi = m.add_face(
                SmallVec::from_slice(&[id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)]),
                op_id,
                Some("grid"),
            );
            let (u0, u1) = ((i as f32) / (nx as f32), ((i + 1) as f32) / (nx as f32));
            let (v0, v1) = ((j as f32) / (ny as f32), ((j + 1) as f32) / (ny as f32));
            m.faces[fi].uvs = vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        }
    }
    mark_surface(&mut m);
    Ok(m)
}

/// How a closed loop is capped: one n-gon face, or a triangle fan around the loop centroid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    Ngon,
    Fan,
}

impl FillMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ngon" | "n-gon" | "poly" | "polygon" => Ok(Self::Ngon),
            "fan" | "tris" | "triangle_fan" => Ok(Self::Fan),
            other => Err(format!("unknown fill mode '{other}' (use \"ngon\" or \"fan\")")),
        }
    }
}

/// `circle(r, segs, fill)`: a filled disc of radius `r` in the XY plane facing +Z, vertex 0 on
/// +Y and the others counter-clockwise, as Blender's Circle (fill type N-Gon or Triangle Fan).
pub fn make_circle(r: f64, segs: usize, fill: FillMode, op_id: u32) -> Result<PolyMesh, String> {
    let r = check_size(r, "circle r")?;
    if !(3..=1024).contains(&segs) {
        return Err(format!("circle: segs must be 3..=1024 (got {segs})"));
    }
    let mut m = PolyMesh::new();
    // Blender creates the fan's centre first.
    let centre = (fill == FillMode::Fan).then(|| m.add_vert(Vec3::ZERO));
    let ring: Vec<usize> = (0..segs)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / (segs as f64);
            m.add_vert(Vec3::new(-r * a.fsin(), r * a.fcos(), 0.0))
        })
        .collect();
    let uv = |p: Vec3| [(0.5 + 0.5 * p.x / r) as f32, (0.5 + 0.5 * p.y / r) as f32];
    match fill {
        FillMode::Ngon => {
            let fi = m.add_face(SmallVec::from_slice(&ring), op_id, Some("circle"));
            m.faces[fi].uvs = ring.iter().map(|&v| uv(m.verts[v])).collect();
        }
        FillMode::Fan => {
            let c = centre.unwrap_or(0);
            // Blender's corner order: centre, then the ring pair.
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let fi = m.add_face(SmallVec::from_slice(&[c, a, b]), op_id, Some("circle"));
                m.faces[fi].uvs = vec![[0.5, 0.5], uv(m.verts[a]), uv(m.verts[b])];
            }
        }
    }
    mark_surface(&mut m);
    Ok(m)
}

// ---------------------------------------------------------------------------------------------
// Delete faces
// ---------------------------------------------------------------------------------------------

/// `delete(faces)`: remove the selected faces (Blender: Delete Faces). A result with open
/// boundary edges is a surface; deleting whole closed shells of a solid leaves a solid.
/// Returns the new mesh and the number of faces removed.
pub fn delete_faces(mesh: &PolyMesh, sel: &FaceSelector) -> Result<(PolyMesh, usize), String> {
    let hit = sel.select(mesh);
    if hit.is_empty() {
        return Err("delete: the selector matched no faces".into());
    }
    if hit.len() == mesh.faces.len() {
        return Err("delete: the selector matches every face, nothing would be left (remove a whole part with del(\"name\"))".into());
    }
    let mut drop = vec![false; mesh.faces.len()];
    for &fi in &hit {
        drop[fi] = true;
    }
    let mut out = mesh.clone();
    let mut k = 0usize;
    out.faces.retain(|_| {
        let keep = !drop[k];
        k += 1;
        keep
    });
    out.compact_unused_verts();
    if mesh.surface || count_boundary_edges(&out) > 0 {
        mark_surface(&mut out);
    }
    Ok((out, hit.len()))
}

// ---------------------------------------------------------------------------------------------
// Fill holes
// ---------------------------------------------------------------------------------------------

/// What [`fill_holes`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillReport {
    /// Loops closed.
    pub filled: usize,
    /// Boundary loops still open afterwards (0 = the part is a solid again).
    pub open_loops: usize,
}

/// `fill(mode, sides, loops)`: close boundary loops (Blender: Fill / Fill Holes). `max_sides`
/// limits filling to loops with at most that many edges (0 = any size); `which` picks loops by
/// index. Each loop becomes one n-gon or a triangle fan around its centroid, tagged `fill`. When
/// no boundary is left the part is a solid again and full solid checks apply.
pub fn fill_holes(
    mesh: &PolyMesh,
    mode: FillMode,
    max_sides: usize,
    which: Option<&[usize]>,
    op_id: u32,
) -> Result<(PolyMesh, FillReport), String> {
    let loops = boundary_loops(mesh);
    if loops.is_empty() {
        return Err("fill: this part has no open boundary to close".into());
    }
    let picked: Vec<usize> = pick_loops(&loops, which, "fill")?
        .into_iter()
        .filter(|&i| max_sides == 0 || loops[i].len() <= max_sides)
        .collect();
    if picked.is_empty() {
        let smallest = loops.iter().map(Vec::len).min().unwrap_or(0);
        return Err(format!("fill: no boundary loop has at most sides={max_sides} edges (smallest has {smallest})"));
    }
    let adj = mesh.build_adjacency();
    let mut out = mesh.clone();
    for &li in &picked {
        let lp = &loops[li];
        let n = lp.len();
        let mat = edge_face(&adj, lp[0], lp[1]).map(|f| mesh.faces[f].mat_id).unwrap_or(0);
        match mode {
            FillMode::Ngon => {
                let verts: SmallVec<[usize; 4]> = lp.iter().rev().copied().collect();
                let fi = out.add_face(verts, op_id, Some("fill"));
                out.faces[fi].mat_id = mat;
            }
            FillMode::Fan => {
                let c = out.add_vert(loop_centroid(mesh, lp));
                for i in 0..n {
                    let (a, b) = (lp[i], lp[(i + 1) % n]);
                    let fi = out.add_face(SmallVec::from_slice(&[b, a, c]), op_id, Some("fill"));
                    out.faces[fi].mat_id = mat;
                }
            }
        }
    }
    settle_kind(&mut out);
    let open_loops = if out.surface { boundary_loops(&out).len() } else { 0 };
    Ok((out, FillReport { filled: picked.len(), open_loops }))
}

// ---------------------------------------------------------------------------------------------
// Extrude boundary edges
// ---------------------------------------------------------------------------------------------

/// Where [`extrude_edges`] moves the new edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeExtrude {
    /// Translate the copied boundary by this vector (walls, skirts).
    Offset(Vec3),
    /// Grow the surface outward by this distance in its own tangent plane (brims, flanges);
    /// negative grows inward.
    Outward(f64),
}

/// `extrude_edges(d)`: copy boundary loops and join them to the originals with a quad strip
/// (Blender: Extrude Edges). The part stays a surface. Returns the mesh and loops extruded.
pub fn extrude_edges(
    mesh: &PolyMesh,
    how: EdgeExtrude,
    which: Option<&[usize]>,
    op_id: u32,
) -> Result<(PolyMesh, usize), String> {
    match how {
        EdgeExtrude::Offset(v) if !v.is_finite() || v.len_sq() < 1e-24 => {
            return Err("extrude_edges: offset must be a non-zero finite (dx,dy,dz)".into())
        }
        EdgeExtrude::Outward(d) if !d.is_finite() || d.abs() < 1e-12 => {
            return Err("extrude_edges: distance must be non-zero and finite".into())
        }
        _ => {}
    }
    let loops = boundary_loops(mesh);
    if loops.is_empty() {
        return Err(
            "extrude_edges: this part has no open boundary edges (a closed solid has none; delete faces first, or use extrude(faces, d))"
                .into(),
        );
    }
    let picked = pick_loops(&loops, which, "extrude_edges")?;
    let adj = mesh.build_adjacency();
    let mut out = mesh.clone();
    for &li in &picked {
        let lp = &loops[li];
        let n = lp.len();
        // Outward direction of each loop edge, in the plane of the face that owns it.
        let edge_out: Vec<Vec3> = (0..n)
            .map(|i| {
                let (a, b) = (lp[i], lp[(i + 1) % n]);
                let fnrm = edge_face(&adj, a, b).map(|f| mesh.face_normal(f)).unwrap_or(Vec3::ZERO);
                (mesh.verts[b] - mesh.verts[a]).cross(fnrm).normalized()
            })
            .collect();
        let new_ids: Vec<usize> = (0..n)
            .map(|i| {
                let p = mesh.verts[lp[i]];
                let off = match how {
                    EdgeExtrude::Offset(v) => v,
                    EdgeExtrude::Outward(d) => {
                        let (e0, e1) = (edge_out[(i + n - 1) % n], edge_out[i]);
                        let dir = (e0 + e1).normalized();
                        let dir = if dir.len_sq() < 1e-18 { e1 } else { dir };
                        let cos = dir.dot(e1).fmax(dir.dot(e0)).fmax(0.35);
                        dir * (d / cos)
                    }
                };
                out.add_vert(p + off)
            })
            .collect();
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (lp[i], lp[j]);
            let mat = edge_face(&adj, a, b).map(|f| mesh.faces[f].mat_id).unwrap_or(0);
            let fi = out.add_face(SmallVec::from_slice(&[b, a, new_ids[i], new_ids[j]]), op_id, Some("extrude"));
            out.faces[fi].mat_id = mat;
        }
    }
    mark_surface(&mut out);
    Ok((out, picked.len()))
}

// ---------------------------------------------------------------------------------------------
// Bridge edge loops
// ---------------------------------------------------------------------------------------------

/// Best cyclic start in `c` for pairing with `a` (arc-length matched); returns (start, cost).
fn best_shift(mesh: &PolyMesh, a: &[usize], ta: &[f64], c: &[usize]) -> (usize, f64) {
    let (na, nc) = (a.len(), c.len());
    let mut best = (0usize, f64::INFINITY);
    for s in 0..nc {
        let mut cost = 0.0;
        for i in 0..na {
            let k = if na == nc { i } else { (ta[i] * nc as f64).round() as usize };
            cost += (mesh.verts[a[i]] - mesh.verts[c[(s + k) % nc]]).len_sq();
            if cost >= best.1 {
                break;
            }
        }
        if cost < best.1 {
            best = (s, cost);
        }
    }
    best
}

/// Mean dot product of the unit edge directions of `a` and of `c` (from `shift`) at paired
/// vertices: near +1 when the strip runs straight, near -1 when it would twist.
fn align_score(mesh: &PolyMesh, a: &[usize], ta: &[f64], c: &[usize], shift: usize) -> f64 {
    let (na, nc) = (a.len(), c.len());
    let mut sum = 0.0;
    for i in 0..na {
        let k = if na == nc { i } else { (ta[i] * nc as f64).round() as usize };
        let da = (mesh.verts[a[(i + 1) % na]] - mesh.verts[a[i]]).normalized();
        let dc = (mesh.verts[c[(shift + k + 1) % nc]] - mesh.verts[c[(shift + k) % nc]]).normalized();
        sum += da.dot(dc);
    }
    sum / na.max(1) as f64
}

/// `bridge(other, loops=(i, j), cuts=0)`: join two boundary loops with a strip of faces
/// (Blender: Bridge Edge Loops). With `other`, that part is merged in first and its loop is
/// bridged to this part's. Loops of equal size get quads (`cuts` adds intermediate rings);
/// unequal loops are zipped with triangles by arc length. When no boundary is left the result is
/// a closed solid (two discs bridged make a cylinder).
pub fn bridge_loops(
    mesh: &PolyMesh,
    other: Option<&PolyMesh>,
    pick: Option<(usize, usize)>,
    cuts: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    bridge_loops_twist(mesh, other, pick, cuts, 0, op_id)
}

/// [`bridge_loops`] with the pairing turned `twist` vertices (positive: right-handed about the
/// direction from the first loop to the second; see `bridge_tools`).
pub fn bridge_loops_twist(
    mesh: &PolyMesh,
    other: Option<&PolyMesh>,
    pick: Option<(usize, usize)>,
    cuts: usize,
    twist: i64,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let mut m = mesh.clone();
    if let Some(o) = other {
        m.append_mesh(o);
    }
    let loops = boundary_loops(&m);
    let (ia, ib) = match pick {
        Some((i, j)) => {
            if i == j || i >= loops.len() || j >= loops.len() {
                return Err(format!(
                    "bridge: loops=({i}, {j}) must name two different loops; this part has {} boundary loop(s), numbered from 0 by centroid z, then x, y",
                    loops.len()
                ));
            }
            (i, j)
        }
        None if loops.len() == 2 => (0, 1),
        None => {
            return Err(format!(
                "bridge: needs exactly two boundary loops or loops=(i, j); this part has {}",
                loops.len()
            ))
        }
    };
    if cuts > 64 {
        return Err(format!("bridge: cuts must be 0..=64 (got {cuts})"));
    }
    let a = loops[ia].clone();
    let b = loops[ib].clone();
    if a.iter().any(|v| b.contains(v)) {
        return Err("bridge: the two loops share a vertex; pick loops that are apart".into());
    }
    let ta = loop_params(&m, &a);
    // For consistent winding the strip must walk B against its boundary direction (`b_rev`).
    // When the loops wind the same way round (two discs both facing +Z), that pairing twists the
    // strip; if B is a separate piece, flip that piece instead and walk B forward.
    let b_rev: Vec<usize> = b.iter().rev().copied().collect();
    let (s_rev, _) = best_shift(&m, &a, &ta, &b_rev);
    let score_rev = align_score(&m, &a, &ta, &b_rev, s_rev);
    let comp = face_components(&m);
    let adj0 = m.build_adjacency();
    let comp_of = |lp: &[usize]| edge_face(&adj0, lp[0], lp[1]).map(|f| comp[f]);
    let (ca, cb) = (comp_of(&a), comp_of(&b));
    let separable = ca.is_some() && cb.is_some() && ca != cb;
    let (s_fwd, _) = best_shift(&m, &a, &ta, &b);
    let score_fwd = align_score(&m, &a, &ta, &b, s_fwd);
    let c: Vec<usize>;
    let shift: usize;
    if separable && score_fwd > score_rev + 0.25 {
        let cb = cb.expect("separable implies an owning face");
        for (fi, f) in m.faces.iter_mut().enumerate() {
            if comp[fi] == cb {
                f.verts.reverse();
                if f.uvs.len() == f.verts.len() {
                    f.uvs.reverse();
                }
            }
        }
        // B's boundary now runs reversed, so walking it forward is walking against it.
        c = b;
        shift = s_fwd;
    } else if score_rev < -0.5 {
        return Err("bridge: the two loops wind the same way round one connected piece, so a strip between them would twist through itself; bridge loops that face each other, or pick other loops".into());
    } else {
        c = b_rev;
        shift = s_rev;
    }
    let adj = m.build_adjacency();
    let mat = edge_face(&adj, a[0], a[1]).map(|f| m.faces[f].mat_id).unwrap_or(0);
    let (na, nc) = (a.len(), c.len());
    let shift = if twist == 0 {
        shift
    } else {
        // Turn the pairing right-handed about the axis from loop A's centre to loop C's.
        let centre = |lp: &[usize]| lp.iter().fold(Vec3::ZERO, |s, &v| s + m.verts[v]) * (1.0 / lp.len() as f64);
        let (ca, cc) = (centre(&a), centre(&c));
        let mut n = Vec3::ZERO;
        for i in 0..na {
            n += (m.verts[a[i]] - ca).cross(m.verts[a[(i + 1) % na]] - ca);
        }
        let sign = if n.dot(cc - ca) >= 0.0 { 1 } else { -1 };
        (shift as i64 + sign * twist).rem_euclid(nc as i64) as usize
    };
    let cs: Vec<usize> = (0..nc).map(|k| c[(shift + k) % nc]).collect();
    let add = |m: &mut PolyMesh, vs: &[usize]| {
        let fi = m.add_face(SmallVec::from_slice(vs), op_id, Some("bridge"));
        m.faces[fi].mat_id = mat;
    };
    if na == nc {
        let mut rings: Vec<Vec<usize>> = vec![a.clone()];
        for r in 1..=cuts {
            let t = r as f64 / (cuts + 1) as f64;
            let ring: Vec<usize> = (0..na).map(|i| {
                let p = m.verts[a[i]].lerp(m.verts[cs[i]], t);
                m.add_vert(p)
            }).collect();
            rings.push(ring);
        }
        rings.push(cs);
        for w in rings.windows(2) {
            let (p, q) = (&w[0], &w[1]);
            for i in 0..na {
                let j = (i + 1) % na;
                add(&mut m, &[p[j], p[i], q[i], q[j]]);
            }
        }
    } else {
        if cuts > 0 {
            return Err(format!("bridge: cuts= needs loops with the same number of edges (got {na} and {nc})"));
        }
        let tc = loop_params(&m, &cs);
        let (mut i, mut k) = (0usize, 0usize);
        while i < na || k < nc {
            let advance_a = if i == na {
                false
            } else if k == nc {
                true
            } else {
                ta[i + 1] <= tc[k + 1]
            };
            if advance_a {
                add(&mut m, &[a[(i + 1) % na], a[i], cs[k % nc]]);
                i += 1;
            } else {
                add(&mut m, &[a[i % na], cs[k], cs[(k + 1) % nc]]);
                k += 1;
            }
        }
    }
    settle_kind(&mut m);
    Ok(m)
}

// ---------------------------------------------------------------------------------------------
// Mirror and array for surfaces (append + seam weld instead of a boolean union)
// ---------------------------------------------------------------------------------------------

/// `mirror(axis)` on a surface: reflect across the axis plane through the origin; with `merge`
/// the copy is appended and vertices on the mirror plane are welded (Blender: Mirror modifier
/// with Merge).
pub fn mirror_surface(mesh: &PolyMesh, axis: char, merge: bool) -> Result<PolyMesh, String> {
    let k = match axis.to_ascii_lowercase() {
        'x' => 0,
        'y' => 1,
        'z' => 2,
        _ => return Err(format!("invalid mirror axis '{axis}' (use x, y, z)")),
    };
    let mut s = [1.0, 1.0, 1.0];
    s[k] = -1.0;
    let mut copy = mesh.clone();
    copy.scale(Vec3::new(s[0], s[1], s[2]));
    if !merge {
        mark_surface(&mut copy);
        return Ok(copy);
    }
    let mut out = mesh.clone();
    out.append_mesh(&copy);
    let tol = weld_tol(&out);
    let mut cands = Vec::new();
    for (vi, p) in out.verts.iter_mut().enumerate() {
        let c = match k {
            0 => &mut p.x,
            1 => &mut p.y,
            _ => &mut p.z,
        };
        if c.abs() <= tol {
            *c = 0.0;
            cands.push(vi);
        }
    }
    weld_vertices(&mut out, &cands, tol);
    mark_surface(&mut out);
    Ok(out)
}

/// Append copies and, with `merge`, weld coincident boundary vertices (Blender: Array modifier
/// with Merge).
fn merge_copies(copies: Vec<PolyMesh>, merge: bool, max_faces: usize) -> Result<PolyMesh, String> {
    let mut it = copies.into_iter();
    let mut acc = it.next().ok_or("array: nothing to repeat")?;
    for c in it {
        acc.append_mesh(&c);
        if max_faces > 0 && acc.faces.len() > max_faces {
            return Err(format!("array exceeded face limit ({} > {max_faces}); reduce count", acc.faces.len()));
        }
    }
    if merge {
        let tol = weld_tol(&acc);
        let cands = boundary_verts(&acc);
        weld_vertices(&mut acc, &cands, tol);
    }
    mark_surface(&mut acc);
    Ok(acc)
}

/// `array(n, step)` on a surface.
pub fn array_linear_surface(mesh: &PolyMesh, count: usize, step: Vec3, merge: bool, max_faces: usize) -> Result<PolyMesh, String> {
    if count == 0 || count > 256 {
        return Err(format!("array count must be 1..=256 (got {count})"));
    }
    let copies = (0..count)
        .map(|i| {
            let mut c = mesh.clone();
            c.translate(step * (i as f64));
            c
        })
        .collect();
    merge_copies(copies, merge, max_faces)
}

/// `radial(n, r=, axis=)` on a surface.
pub fn array_radial_surface(
    mesh: &PolyMesh,
    count: usize,
    radius: f64,
    axis: char,
    merge: bool,
    max_faces: usize,
) -> Result<PolyMesh, String> {
    if count == 0 || count > 256 {
        return Err(format!("radial array count must be 1..=256 (got {count})"));
    }
    if !radius.is_finite() {
        return Err("radial array radius must be finite".into());
    }
    let ax = axis.to_ascii_lowercase();
    if !matches!(ax, 'x' | 'y' | 'z') {
        return Err(format!("invalid radial array axis '{axis}' (use x, y, or z)"));
    }
    let mut base = mesh.clone();
    if radius.abs() > 1e-12 {
        base.translate(match ax {
            'x' => Vec3::new(0.0, radius, 0.0),
            _ => Vec3::new(radius, 0.0, 0.0),
        });
    }
    let copies = (0..count)
        .map(|i| {
            let mut c = base.clone();
            let ang = 360.0 * (i as f64) / (count as f64);
            if i > 0 {
                match ax {
                    'x' => c.rotate_deg(ang, 0.0, 0.0),
                    'y' => c.rotate_deg(0.0, ang, 0.0),
                    _ => c.rotate_deg(0.0, 0.0, ang),
                }
            }
            c
        })
        .collect();
    merge_copies(copies, merge, max_faces)
}

// ---------------------------------------------------------------------------------------------
// Lint contact for surfaces
// ---------------------------------------------------------------------------------------------

/// Assembly contact when either part is an open surface: distance-only (a surface has no
/// inside, so there is no interpenetration verdict).
pub fn classify_contact_open(a: &PolyMesh, b: &PolyMesh, grazing_ratio: f64) -> (ContactKind, f64) {
    let (bba, bbb): (Aabb, Aabb) = (a.aabb(), b.aabb());
    if !bba.is_valid() || !bbb.is_valid() {
        return (ContactKind::Disjoint, f64::INFINITY);
    }
    let mut u = bba;
    u.include(bbb.min);
    u.include(bbb.max);
    let scale = u.size().len().fmax(1e-9);
    let grazing_max = grazing_ratio * scale;
    if !bba.overlaps(&bbb, grazing_max) {
        return (ContactKind::Disjoint, f64::INFINITY);
    }
    let d = crate::spatial::face_distance(a, b);
    let contact_eps = (1e-5 * scale).fmin(1e-5);
    if d < contact_eps {
        (ContactKind::FlushContact, 0.0)
    } else if d < grazing_max {
        (ContactKind::NearGap, d)
    } else {
        (ContactKind::Disjoint, d)
    }
}
