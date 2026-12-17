//! Spin (parity edit-mode row "Spin"): Blender's Spin tool on the faces or edges of an existing
//! part, and its duplicate (copies) mode. Profiles given as points go through [`crate::screw`].
//!
//! - Faces: the selected region is swept round the axis in `steps` steps. Its boundary edges get
//!   walls; where the region meets the rest of the part its old faces go and the region ends up
//!   at the final angle (Blender's extrude-and-rotate per step). A region that is a whole piece
//!   with only open edges (a disc on a surface) keeps its faces as the start cap, flipped, so a
//!   spun profile face becomes a closed solid. A full turn closes on itself (no caps).
//! - Edges (surfaces): open boundary edges sweep into a sheet joined to the surface.
//! - Copies: rotated copies of the selection instead of a sweep (Blender's "Dupli").
//!
//! The turn is right-handed about the axis (as `screw`, `revolve` and `bmesh.ops.spin`); Blender's
//! Spin operator negates its angle, so its +90 is -90 here. Points on the axis are shared by
//! every step instead of being copied (Blender leaves those duplicates for Merge by Distance).
//! An edge that leaves the axis at right angles sweeps a flat sector, which becomes one polygon
//! (the axis point and the arc). Blender keeps one quad per step there, two of whose corners
//! coincide on the axis: spinning a cube's face 4 steps about one of its edges gives 16 vertices
//! and 12 faces here (two 6-sided sectors), 24 vertices and 22 quads in Blender; the same solid.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use std::collections::{HashMap, HashSet};

/// Options of [`spin_faces`], [`spin_edges`] and [`spin_copies`].
#[derive(Clone, Copy, Debug)]
pub struct SpinOpts {
    /// Axis direction (any length > 0); the turn is right-handed about it.
    pub axis: Vec3,
    /// A point on the axis.
    pub center: Vec3,
    /// Total angle in degrees, at most one turn either way.
    pub angle_deg: f64,
    /// Steps over the angle (Blender's default is 12).
    pub steps: usize,
}

impl Default for SpinOpts {
    fn default() -> Self {
        Self { axis: Vec3::Z, center: Vec3::ZERO, angle_deg: 90.0, steps: 12 }
    }
}

/// What a spin did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpinStats {
    pub steps: usize,
    /// Wall faces added.
    pub walls: usize,
    /// Copies added (copies mode).
    pub copies: usize,
    /// Points on the axis, shared by every step.
    pub on_axis: usize,
    /// The result closes on itself (a full turn).
    pub full_turn: bool,
}

impl SpinStats {
    pub fn summary(&self, m: &PolyMesh) -> String {
        let kind = if m.surface { "open surface" } else { "solid" };
        if self.copies > 0 {
            return format!("spin: {} rotated copies; the part is a {kind}", self.copies);
        }
        let axis = if self.on_axis > 0 { format!(", {} point(s) on the axis shared", self.on_axis) } else { String::new() };
        let turn = if self.full_turn { ", full turn (closed on itself)" } else { "" };
        format!("spin: {} steps, {} wall faces{axis}{turn}; the part is a {kind}", self.steps, self.walls)
    }
}

fn rotate(p: Vec3, c: Vec3, k: Vec3, theta: f64) -> Vec3 {
    let v = p - c;
    let (s, co) = theta.fsin_cos();
    c + v * co + k.cross(v) * s + k * (k.dot(v) * (1.0 - co))
}

fn scale_of(m: &PolyMesh, c: Vec3) -> f64 {
    let mut bb = m.aabb();
    bb.include(c);
    bb.size().len().fmax(1e-9)
}

/// Checked options: (unit axis, full turn).
fn check_opts(o: &SpinOpts) -> Result<(Vec3, bool), String> {
    if !o.axis.is_finite() || o.axis.len() < 1e-12 {
        return Err("spin: axis must be a non-zero direction".into());
    }
    if !o.center.is_finite() {
        return Err("spin: center must be a finite point".into());
    }
    if !o.angle_deg.is_finite() || o.angle_deg.abs() < 1e-9 {
        return Err(format!("spin: angle must be a non-zero number of degrees (got {})", o.angle_deg));
    }
    if o.angle_deg.abs() > 360.0 + 1e-9 {
        return Err(format!("spin: {} degrees would pass through itself; use at most 360 (screw() adds an offset per turn)", o.angle_deg));
    }
    if o.steps == 0 || o.steps > 1024 {
        return Err(format!("spin: steps must be 1..=1024 (got {})", o.steps));
    }
    Ok((o.axis.normalized(), (o.angle_deg.abs() - 360.0).abs() < 1e-9))
}

fn on_axis(p: Vec3, c: Vec3, k: Vec3, tol: f64) -> bool {
    let d = p - c;
    (d - k * d.dot(k)).len() <= tol
}

/// Remove repeated corners (points on the axis), cyclically.
fn dedup_loop(mut v: SmallVec<[usize; 4]>) -> SmallVec<[usize; 4]> {
    v.dedup();
    while v.len() > 1 && v.first() == v.last() {
        v.pop();
    }
    v
}

fn validate(out: &mut PolyMesh, was_surface: bool, what: &str) -> Result<(), String> {
    let boundary = out.build_adjacency().edge_faces.values().filter(|f| f.len() == 1).count();
    if boundary == 0 {
        out.surface = false;
        if was_surface {
            // A sheet's facing is arbitrary; the closed result faces outward.
            crate::surface::close_materials(out);
            out.ensure_outward_winding();
        }
    } else {
        crate::surface::mark_surface(out);
    }
    let inv = MeshInvariants::compute(out);
    let ok = if out.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        let turn = if out.surface { "" } else { "; on a solid the faces must turn away from the part (try a negative angle)" };
        return Err(format!(
            "spin: the {what} is not a valid {} (non-manifold edges {}, consistent winding {}, volume {:.4}){turn}",
            if out.surface { "surface" } else { "solid" },
            inv.non_manifold_edges,
            inv.consistent_winding,
            inv.signed_volume
        ));
    }
    if let (crate::boolean::OverlapCheck::Overlap, w) =
        crate::boolean::check_self_intersections_with_witness(out, crate::boolean::SELF_INTERSECTION_BUDGET)
    {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        return Err(format!(
            "spin: the swept {what} passes through itself or the part{at}; turn the other way (negative angle), move the axis, or use a smaller angle"
        ));
    }
    Ok(())
}

/// Spin the faces `faces` (indices) round the axis. See the module notes.
pub fn spin_faces(mesh: &PolyMesh, faces: &[usize], o: &SpinOpts, op_id: u32) -> Result<(PolyMesh, SpinStats), String> {
    let (k, full) = check_opts(o)?;
    let in_r: HashSet<usize> = faces.iter().copied().filter(|&f| f < mesh.faces.len()).collect();
    if in_r.is_empty() {
        return Err("spin: the face selection matched no face".into());
    }
    // Directed edges -> face.
    let mut half: HashMap<(usize, usize), usize> = HashMap::with_capacity(mesh.faces.len() * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            half.insert((f.verts[i], f.verts[(i + 1) % n]), fi);
        }
    }
    // Region boundary: (a, b, face, shared with a face outside the region).
    let mut bnd: Vec<(usize, usize, usize, bool)> = Vec::new();
    let mut order: Vec<usize> = in_r.iter().copied().collect();
    order.sort_unstable();
    for &fi in &order {
        let f = &mesh.faces[fi].verts;
        let n = f.len();
        for i in 0..n {
            let (a, b) = (f[i], f[(i + 1) % n]);
            match half.get(&(b, a)) {
                Some(g) if in_r.contains(g) => {}
                Some(_) => bnd.push((a, b, fi, true)),
                None => bnd.push((a, b, fi, false)),
            }
        }
    }
    if bnd.is_empty() {
        return Err("spin: the selected faces form closed shells, so a sweep has no edge to grow from; use copies=true, or select a region of the part".into());
    }
    let all_open = bnd.iter().all(|e| !e.3);
    if full && !all_open {
        return Err("spin: a full turn of faces joined to the rest of the part would close onto the part itself; use an angle below 360, or spin a separate profile".into());
    }
    let tol = 1e-9 * scale_of(mesh, o.center);
    let theta = o.angle_deg.to_radians();
    let steps = o.steps;
    let mut out = mesh.clone();
    let bverts: Vec<usize> = {
        let mut v: Vec<usize> = bnd.iter().flat_map(|e| [e.0, e.1]).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let rverts: Vec<usize> = {
        let mut v: Vec<usize> = order.iter().flat_map(|&f| mesh.faces[f].verts.iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let axis_pts: HashSet<usize> = rverts.iter().copied().filter(|&v| on_axis(mesh.verts[v], o.center, k, tol)).collect();
    // ring[s][v]: the vertex standing for v after s steps (s = 0 is v itself).
    let mut ring: Vec<HashMap<usize, usize>> = vec![HashMap::new(); steps + 1];
    for (s, r) in ring.iter_mut().enumerate().skip(1) {
        let last = s == steps;
        let verts: &[usize] = if last { &rverts } else { &bverts };
        for &v in verts {
            let id = if axis_pts.contains(&v) || (last && full) {
                v
            } else {
                out.add_vert(rotate(mesh.verts[v], o.center, k, theta * s as f64 / steps as f64))
            };
            r.insert(v, id);
        }
    }
    let at = |s: usize, v: usize| -> usize { if s == 0 { v } else { ring[s][&v] } };
    let mut new_faces = Vec::new();
    let mut walls = 0;
    for &(a, b, fi, _) in &bnd {
        let src = &mesh.faces[fi];
        // An edge from the axis at right angles to it sweeps a flat sector: one polygon (the
        // axis point and the arc), not a fan of triangles.
        let (on_a, on_b) = (axis_pts.contains(&a), axis_pts.contains(&b));
        if !full && on_a != on_b && (mesh.verts[b] - mesh.verts[a]).dot(k).abs() <= tol {
            let q: SmallVec<[usize; 4]> = if on_a {
                std::iter::once(a).chain((0..=steps).map(|s| at(s, b))).collect()
            } else {
                std::iter::once(b).chain((0..=steps).rev().map(|s| at(s, a))).collect()
            };
            let mut f = crate::mesh::Face::new(q, 0, op_id);
            f.mat_id = src.mat_id;
            f.add_tag("spin");
            new_faces.push(f);
            walls += 1;
            continue;
        }
        for s in 0..steps {
            let q = dedup_loop(SmallVec::from_slice(&[at(s, a), at(s, b), at(s + 1, b), at(s + 1, a)]));
            if q.len() < 3 {
                continue;
            }
            let mut f = crate::mesh::Face::new(q, 0, op_id);
            f.mat_id = src.mat_id;
            f.add_tag("spin");
            new_faces.push(f);
            walls += 1;
        }
    }
    if !full {
        for &fi in &order {
            let src = &mesh.faces[fi];
            let mut f = src.clone();
            f.verts = src.verts.iter().map(|&v| at(steps, v)).collect();
            f.uvs.clear();
            new_faces.push(f);
            if all_open {
                // The start cap: the region itself, turned to face away from the sweep.
                let mut c = src.clone();
                c.verts.reverse();
                c.uvs.clear();
                new_faces.push(c);
            }
        }
    }
    out.faces = out.faces.iter().enumerate().filter(|(i, _)| !in_r.contains(i)).map(|(_, f)| f.clone()).collect();
    for mut f in new_faces {
        f.lineage = out.alloc_lineage();
        out.faces.push(f);
    }
    out.compact_unused_verts();
    validate(&mut out, mesh.surface, "faces")?;
    Ok((out, SpinStats { steps, walls, copies: 0, on_axis: axis_pts.len(), full_turn: full }))
}

/// Spin open boundary edges of a surface into a sheet joined to it.
pub fn spin_edges(mesh: &PolyMesh, edges: &[(usize, usize)], o: &SpinOpts, op_id: u32) -> Result<(PolyMesh, SpinStats), String> {
    let (k, full) = check_opts(o)?;
    if !mesh.surface {
        return Err("spin: edges of a solid would sweep into fins (edges with three faces), which a part cannot hold; spin faces, or delete faces first to open the part".into());
    }
    if full {
        return Err("spin: a full turn of boundary edges closes onto the part itself; use an angle below 360".into());
    }
    let mut half: HashMap<(usize, usize), usize> = HashMap::with_capacity(mesh.faces.len() * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            half.insert((f.verts[i], f.verts[(i + 1) % n]), fi);
        }
    }
    let mut sel: Vec<(usize, usize, usize)> = Vec::new(); // (a, b, face) with a -> b in the face
    let mut interior = 0;
    for &(u, v) in edges {
        match (half.get(&(u, v)), half.get(&(v, u))) {
            (Some(&f), None) => sel.push((u, v, f)),
            (None, Some(&f)) => sel.push((v, u, f)),
            _ => interior += 1,
        }
    }
    sel.sort_unstable();
    sel.dedup();
    if sel.is_empty() {
        return Err(format!(
            "spin: none of the {} selected edge(s) is an open (boundary) edge; inner edges would sweep into fins (rip them first), or spin faces",
            edges.len()
        ));
    }
    let tol = 1e-9 * scale_of(mesh, o.center);
    let theta = o.angle_deg.to_radians();
    let steps = o.steps;
    let mut verts: Vec<usize> = sel.iter().flat_map(|e| [e.0, e.1]).collect();
    verts.sort_unstable();
    verts.dedup();
    let axis_pts: HashSet<usize> = verts.iter().copied().filter(|&v| on_axis(mesh.verts[v], o.center, k, tol)).collect();
    let mut out = mesh.clone();
    let mut ring: Vec<HashMap<usize, usize>> = vec![HashMap::new(); steps + 1];
    for (s, r) in ring.iter_mut().enumerate() {
        for &v in &verts {
            let id = if s == 0 || axis_pts.contains(&v) { v } else { out.add_vert(rotate(mesh.verts[v], o.center, k, theta * s as f64 / steps as f64)) };
            r.insert(v, id);
        }
    }
    let mut walls = 0;
    for &(a, b, fi) in &sel {
        let mat = mesh.faces[fi].mat_id;
        // A flat sector (edge from the axis at right angles to it): one polygon, as in spin_faces.
        let (on_a, on_b) = (axis_pts.contains(&a), axis_pts.contains(&b));
        if on_a != on_b && (mesh.verts[b] - mesh.verts[a]).dot(k).abs() <= tol {
            let q: SmallVec<[usize; 4]> = if on_a {
                std::iter::once(a).chain((0..=steps).rev().map(|s| ring[s][&b])).collect()
            } else {
                std::iter::once(b).chain((0..=steps).map(|s| ring[s][&a])).collect()
            };
            let f = out.add_face(q, op_id, Some("spin"));
            out.faces[f].mat_id = mat;
            walls += 1;
            continue;
        }
        for s in 0..steps {
            let q = dedup_loop(SmallVec::from_slice(&[ring[s][&b], ring[s][&a], ring[s + 1][&a], ring[s + 1][&b]]));
            if q.len() < 3 {
                continue;
            }
            let f = out.add_face(q, op_id, Some("spin"));
            out.faces[f].mat_id = mat;
            walls += 1;
        }
    }
    let _ = interior;
    validate(&mut out, true, "edges")?;
    Ok((out, SpinStats { steps, walls, copies: 0, on_axis: axis_pts.len(), full_turn: false }))
}

/// Rotated copies of the faces `faces` (Blender's Spin with Dupli): `steps` copies spread over the
/// angle; with a full turn the last copy would sit on the original and is left out. On a solid
/// the selection must be whole shells, so each copy is a closed shell.
pub fn spin_copies(mesh: &PolyMesh, faces: &[usize], o: &SpinOpts, _op_id: u32) -> Result<(PolyMesh, SpinStats), String> {
    let (k, full) = check_opts(o)?;
    let in_r: HashSet<usize> = faces.iter().copied().filter(|&f| f < mesh.faces.len()).collect();
    if in_r.is_empty() {
        return Err("spin: the face selection matched no face".into());
    }
    let mut piece = mesh.clone();
    piece.faces = mesh.faces.iter().enumerate().filter(|(i, _)| in_r.contains(i)).map(|(_, f)| f.clone()).collect();
    piece.compact_unused_verts();
    if !mesh.surface {
        let open = piece.build_adjacency().edge_faces.values().any(|f| f.len() == 1);
        if open {
            return Err("spin: copies of part of a solid would be open patches; select whole shells (\"all\") or use it on a surface".into());
        }
    }
    let n = if full { o.steps - 1 } else { o.steps };
    if n == 0 {
        return Err("spin: a full turn in one step leaves no copy; use steps >= 2".into());
    }
    let theta = o.angle_deg.to_radians();
    let mut out = mesh.clone();
    for s in 1..=n {
        let mut c = piece.clone();
        let a = theta * s as f64 / o.steps as f64;
        for p in &mut c.verts {
            *p = rotate(*p, o.center, k, a);
        }
        out.append_mesh(&c);
    }
    let inv = MeshInvariants::compute(&out);
    let ok = if out.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err("spin: the copies do not form a valid part".into());
    }
    if let Some(msg) = crate::shell_contact::refusal(&out, "spin", "the copies", "fewer steps or a smaller angle so the copies stand apart, or keep them as separate instances (inst)") {
        return Err(msg);
    }
    Ok((out, SpinStats { steps: o.steps, walls: 0, copies: n, on_axis: 0, full_turn: full }))
}

/// Spin a profile given as points (a path) into a sheet, or a solid when it is closed and the
/// turn is full or capped: [`crate::screw::screw_along_path`] with no offset. A sheet faces
/// (path direction) x (sweep direction), as Blender's Spin.
pub fn spin_points(pts: &[Vec3], o: &SpinOpts, op_id: u32) -> Result<PolyMesh, String> {
    check_opts(o)?;
    let so = crate::screw::ScrewOpts {
        axis: o.axis,
        origin: o.center,
        angle_deg: o.angle_deg,
        screw: 0.0,
        steps: o.steps,
        iterations: 1,
        flip: false,
        merge: 0.0,
        ..Default::default()
    };
    crate::screw::screw_along_path(pts, &so, op_id).map_err(|e| e.replacen("screw", "spin", 1))
}
