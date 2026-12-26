//! Edit-mode loop tools (parity backlog E1): `loop_cut`, `subdivide_edge_ring`,
//! `offset_edge_loops`, `edge_slide` and `vert_slide`.
//!
//! The cutting tools share one core ([`apply_cuts`]): new points are placed on edges, quads whose
//! two opposite edges both got points are split into strips joining the points in order, and
//! every other face that owns a cut edge gets the points inserted into its outline (an n-gon cap
//! at the end of a ring, a triangle beside a strip). No existing vertex moves, so a flat cut keeps
//! the shape (and the volume) exactly.
//!
//! The slide tools move vertices along their neighbouring edges; faces that end up bent are split
//! into triangles, and the result is checked like every other edit (manifold, outward, no
//! self-intersection; or the surface checks for an open-surface part).
//!
//! Edge rings follow quads (four-sided faces): a triangulated region (a knife or imprint result;
//! booleans give the operands' quads back) has no ring, and the tools say so and point to
//! `knife` / `imprint` or `tris_to_quads`.

use crate::fmath::Fmath;
use crate::boolean::{check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
use crate::edit::Falloff;
use crate::ring_interp::RingShape;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use crate::selection::VertSelector;
use crate::selector::EdgeSelector;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};
use std::collections::BTreeMap;

/// What a loop tool did, for the observation note.
#[derive(Debug, Clone, Default)]
pub struct LoopStats {
    /// Edge rings (or loops) worked on.
    pub rings: usize,
    /// Faces split into strips.
    pub split_faces: usize,
    /// Vertices added.
    pub new_verts: usize,
    /// Vertices moved (slide tools).
    pub moved: usize,
    /// Faces that became bent and were split into triangles.
    pub triangulated: usize,
    /// Free-form remarks (sides skipped, ...).
    pub notes: Vec<String>,
}

impl LoopStats {
    pub fn summary(&self, tool: &str) -> String {
        let mut s = format!("{tool}:");
        if self.rings > 0 {
            s.push_str(&format!(" {} ring(s)", self.rings));
        }
        if self.split_faces > 0 {
            s.push_str(&format!(", {} faces split", self.split_faces));
        }
        if self.new_verts > 0 {
            s.push_str(&format!(", +{} verts", self.new_verts));
        }
        if self.moved > 0 {
            s.push_str(&format!(" {} verts moved", self.moved));
        }
        if self.triangulated > 0 {
            s.push_str(&format!(", {} bent faces triangulated", self.triangulated));
        }
        for n in &self.notes {
            s.push_str("; ");
            s.push_str(n);
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// Shared helpers (also used by the other edit-topology modules)
// ---------------------------------------------------------------------------------------------

pub(crate) fn fmt_p(p: Vec3) -> String {
    format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
}

/// Strict (x, y, z) order of two points.
pub(crate) fn lex_less(p: Vec3, q: Vec3) -> bool {
    p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z)) == std::cmp::Ordering::Less
}

/// Hint appended when a region has no quad topology.
pub(crate) const NO_QUADS_HINT: &str =
    "the faces there are not quads (a boolean or knife result is triangulated and has no edge rings); cut a line with knife(...) or imprint(...), or rebuild quads first with tris_to_quads()";

/// Directed half-edge (u, v) -> the face that runs u -> v.
pub(crate) fn half_edges(mesh: &PolyMesh) -> HashMap<(usize, usize), usize> {
    let mut m = crate::hash::map_for(mesh.faces.len() * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
            if u != v {
                m.insert((u, v), fi);
            }
        }
    }
    m
}

/// Undirected edge -> incident faces.
pub(crate) fn edge_faces(mesh: &PolyMesh) -> HashMap<(usize, usize), SmallVec<[usize; 2]>> {
    let mut m: HashMap<(usize, usize), SmallVec<[usize; 2]>> = crate::hash::map_for(mesh.faces.len() * 2);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
            if u != v {
                m.entry(edge_key(u, v)).or_default().push(fi);
            }
        }
    }
    m
}

/// Vertex -> neighbouring vertices (through edges).
pub(crate) fn vert_neighbours(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let mut nb: Vec<Vec<usize>> = vec![Vec::new(); mesh.verts.len()];
    for f in &mesh.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
            if u != v {
                if !nb[u].contains(&v) {
                    nb[u].push(v);
                }
                if !nb[v].contains(&u) {
                    nb[v].push(u);
                }
            }
        }
    }
    nb
}

/// Angle-weighted vertex normals.
pub(crate) fn vertex_normals(mesh: &PolyMesh) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; mesh.verts.len()];
    for fi in 0..mesh.faces.len() {
        let fnrm = mesh.face_normal(fi);
        let fv = &mesh.faces[fi].verts;
        let k = fv.len();
        for c in 0..k {
            let p = mesh.verts[fv[c]];
            let a = (mesh.verts[fv[(c + k - 1) % k]] - p).normalized();
            let b = (mesh.verts[fv[(c + 1) % k]] - p).normalized();
            n[fv[c]] += fnrm * a.dot(b).clamp(-1.0, 1.0).facos();
        }
    }
    n.into_iter().map(Vec3::normalized).collect()
}

fn face_is_planar(mesh: &PolyMesh, fi: usize, tol: f64) -> bool {
    let n = mesh.face_normal(fi);
    if n.len_sq() < 0.5 {
        return false;
    }
    let c = mesh.face_centroid(fi);
    mesh.faces[fi].verts.iter().all(|&v| (mesh.verts[v] - c).dot(n).abs() <= tol)
}

/// Split faces that are not flat (within a tolerance relative to the part) into triangles;
/// returns how many were split.
pub(crate) fn triangulate_bent(mesh: &mut PolyMesh) -> usize {
    let bb = mesh.aabb();
    let tol = if bb.is_valid() { bb.size().len().fmax(1e-12) * 1e-8 } else { 1e-9 };
    let mut out: Vec<Face> = Vec::with_capacity(mesh.faces.len());
    let mut n = 0;
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        if f.verts.len() <= 3 || face_is_planar(mesh, fi, tol) {
            out.push(f.clone());
            continue;
        }
        n += 1;
        for [a, b, c] in mesh.triangulate_face_corners(fi) {
            let mut t = Face::new(SmallVec::from_slice(&[f.verts[a], f.verts[b], f.verts[c]]), f.lineage, f.op_id);
            t.tags = f.tags.clone();
            t.mat_id = f.mat_id;
            if f.uvs.len() == f.verts.len() {
                t.uvs = vec![f.uvs[a], f.uvs[b], f.uvs[c]];
            }
            out.push(t);
        }
    }
    mesh.faces = out;
    n
}

/// Check an edited part against the invariants of its kind (solid or open surface); with
/// `moved`, also that the moved surface does not pass through itself.
pub(crate) fn finalize(tool: &str, before: &PolyMesh, out: &PolyMesh, moved: bool) -> Result<(), String> {
    if out.verts.iter().any(|p| !p.is_finite()) {
        return Err(format!("{tool}: the result has non-finite vertex positions"));
    }
    let inv = MeshInvariants::compute(out);
    if out.surface {
        if !inv.is_valid_surface() {
            return Err(format!(
                "{tool}: the result is not a valid surface (non-manifold edges {}, degenerate faces {}, consistent winding {})",
                inv.non_manifold_edges, inv.degenerate_faces, inv.consistent_winding
            ));
        }
    } else {
        if !inv.watertight || inv.boundary_edges > 0 || inv.non_manifold_edges > 0 || !inv.consistent_winding {
            return Err(format!(
                "{tool}: the result would tear the solid (open edges {}, non-manifold edges {})",
                inv.boundary_edges, inv.non_manifold_edges
            ));
        }
        if inv.degenerate_faces > 0 {
            return Err(format!("{tool}: the result has {} zero-area faces; use a smaller factor", inv.degenerate_faces));
        }
        if out.signed_volume() <= 0.0 || inv.has_negligible_volume() {
            return Err(format!("{tool}: the result is turned inside out or flat"));
        }
    }
    if moved {
        if let (OverlapCheck::Overlap, witness) = check_self_intersections_with_witness(out, SELF_INTERSECTION_BUDGET) {
            if check_self_intersections_with_witness(before, SELF_INTERSECTION_BUDGET).0 != OverlapCheck::Overlap {
                let at = witness.filter(|p| p.is_finite()).map(|p| format!(" near {}", fmt_p(p))).unwrap_or_default();
                return Err(format!("{tool}: the moved surface passes through another part of the mesh{at}; use a smaller factor"));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Cutting core
// ---------------------------------------------------------------------------------------------

/// Points to add on edges: canonical edge key -> (parameter from `key.0`, position), any order.
pub(crate) type EdgeCuts = HashMap<(usize, usize), Vec<(f64, Vec3)>>;

/// Insert the cut points and split the listed quads into strips. Returns the new mesh and the
/// number of vertices added. Faces keep their tags, material and lineage; per-corner UVs are
/// interpolated along the cut edges.
pub(crate) fn apply_cuts(mesh: &PolyMesh, cuts: &EdgeCuts, split: &[usize], op_id: u32) -> Result<(PolyMesh, usize), String> {
    let mut out = mesh.clone();
    out.faces.clear();
    // Deterministic vertex numbering: edges in key order, points by parameter.
    let mut keys: Vec<(usize, usize)> = cuts.keys().copied().filter(|k| !cuts[k].is_empty()).collect();
    keys.sort_unstable();
    let mut ids: HashMap<(usize, usize), Vec<(usize, f64)>> = crate::hash::map_for(keys.len());
    let mut added = 0usize;
    for k in keys {
        let mut pts = cuts[&k].clone();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let list = pts
            .into_iter()
            .map(|(t, p)| {
                added += 1;
                (out.add_vert(p), t)
            })
            .collect();
        ids.insert(k, list);
    }
    // Points on edge u -> v, ordered from u, with their parameter from u.
    let along = |u: usize, v: usize| -> Vec<(usize, f64)> {
        match ids.get(&edge_key(u, v)) {
            None => Vec::new(),
            Some(l) if u < v => l.clone(),
            Some(l) => l.iter().rev().map(|&(id, t)| (id, 1.0 - t)).collect(),
        }
    };
    let lerp_uv = |a: [f32; 2], b: [f32; 2], t: f64| -> [f32; 2] {
        let t = t as f32;
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    };
    let split_set: HashSet<usize> = split.iter().copied().collect();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        let has_uv = f.uvs.len() == n;
        if split_set.contains(&fi) && n == 3 {
            // A triangle cut on two edges (a bridge of unequal loops): stacked quads and a corner
            // triangle at the vertex the two cut edges share (Blender's `bm_face_slice`).
            let cut: SmallVec<[bool; 3]> = (0..3).map(|i| !along(f.verts[i], f.verts[(i + 1) % 3]).is_empty()).collect();
            let apex = match (cut[0], cut[1], cut[2]) {
                (true, false, true) => 0,
                (true, true, false) => 1,
                (false, true, true) => 2,
                _ => return Err(format!("the triangle near {} is not cut on exactly two edges", fmt_p(mesh.face_centroid(fi)))),
            };
            let r = |i: usize| f.verts[(apex + i) % 3];
            let uv = |i: usize| if has_uv { f.uvs[(apex + i) % 3] } else { [0.0, 0.0] };
            let (n1, n2) = (along(r(0), r(1)), along(r(0), r(2)));
            if n1.len() != n2.len() {
                return Err(format!(
                    "the triangle near {} has {} cut(s) on one side and {} on the other",
                    fmt_p(mesh.face_centroid(fi)),
                    n1.len(),
                    n2.len()
                ));
            }
            let c = n1.len();
            let side = |s: &[(usize, f64)], end: usize, j: usize| -> (usize, [f32; 2]) {
                if j == 0 {
                    (r(0), uv(0))
                } else if j == c + 1 {
                    (r(end), uv(end))
                } else {
                    (s[j - 1].0, lerp_uv(uv(0), uv(end), s[j - 1].1))
                }
            };
            for j in 0..=c {
                let corners: SmallVec<[(usize, [f32; 2]); 4]> = if j == 0 {
                    SmallVec::from_slice(&[side(&n1, 1, 0), side(&n1, 1, 1), side(&n2, 2, 1)])
                } else {
                    SmallVec::from_slice(&[side(&n1, 1, j), side(&n1, 1, j + 1), side(&n2, 2, j + 1), side(&n2, 2, j)])
                };
                let mut nf = Face::new(corners.iter().map(|x| x.0).collect::<SmallVec<[usize; 4]>>(), f.lineage, op_id);
                nf.tags = f.tags.clone();
                nf.mat_id = f.mat_id;
                if has_uv {
                    nf.uvs = corners.iter().map(|x| x.1).collect();
                }
                out.faces.push(nf);
            }
            continue;
        }
        if split_set.contains(&fi) {
            if n != 4 {
                return Err(format!("face near {} is not a quad", fmt_p(mesh.face_centroid(fi))));
            }
            let cut: SmallVec<[bool; 4]> = (0..4).map(|i| !along(f.verts[i], f.verts[(i + 1) % 4]).is_empty()).collect();
            let k = match (cut[0], cut[1], cut[2], cut[3]) {
                (true, false, true, false) => 0,
                (false, true, false, true) => 1,
                _ => {
                    return Err(format!(
                        "the quad near {} would be cut across both ways (two rings cross there); cut the rings one at a time",
                        fmt_p(mesh.face_centroid(fi))
                    ))
                }
            };
            let q = |i: usize| f.verts[(k + i) % 4];
            let uv = |i: usize| if has_uv { f.uvs[(k + i) % 4] } else { [0.0, 0.0] };
            let n1 = along(q(0), q(1));
            let n2 = along(q(3), q(2));
            if n1.len() != n2.len() {
                return Err(format!(
                    "the quad near {} has {} cut(s) on one side and {} on the other",
                    fmt_p(mesh.face_centroid(fi)),
                    n1.len(),
                    n2.len()
                ));
            }
            let c = n1.len();
            // Corner j of the strip on the q0-q1 side and on the q3-q2 side, with UVs.
            let side1 = |j: usize| -> (usize, [f32; 2]) {
                if j == 0 {
                    (q(0), uv(0))
                } else if j == c + 1 {
                    (q(1), uv(1))
                } else {
                    (n1[j - 1].0, lerp_uv(uv(0), uv(1), n1[j - 1].1))
                }
            };
            let side2 = |j: usize| -> (usize, [f32; 2]) {
                if j == 0 {
                    (q(3), uv(3))
                } else if j == c + 1 {
                    (q(2), uv(2))
                } else {
                    (n2[j - 1].0, lerp_uv(uv(3), uv(2), n2[j - 1].1))
                }
            };
            for j in 0..=c {
                let corners = [side1(j), side1(j + 1), side2(j + 1), side2(j)];
                let mut nf = Face::new(corners.iter().map(|x| x.0).collect::<SmallVec<[usize; 4]>>(), f.lineage, op_id);
                nf.tags = f.tags.clone();
                nf.mat_id = f.mat_id;
                if has_uv {
                    nf.uvs = corners.iter().map(|x| x.1).collect();
                }
                out.faces.push(nf);
            }
            continue;
        }
        let mut verts: SmallVec<[usize; 4]> = SmallVec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        let mut changed = false;
        for i in 0..n {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % n]);
            verts.push(u);
            if has_uv {
                uvs.push(f.uvs[i]);
            }
            for (id, t) in along(u, v) {
                changed = true;
                verts.push(id);
                if has_uv {
                    uvs.push(lerp_uv(f.uvs[i], f.uvs[(i + 1) % n], t));
                }
            }
        }
        let mut nf = f.clone();
        if changed {
            nf.verts = verts;
            nf.uvs = uvs;
            nf.op_id = op_id;
        }
        out.faces.push(nf);
    }
    Ok((out, added))
}

// ---------------------------------------------------------------------------------------------
// Edge rings
// ---------------------------------------------------------------------------------------------

/// An edge ring: its edges, each oriented so that `.0` lies on the same side of the ring as the
/// seed's `.0`, and the quads between consecutive edges.
#[derive(Debug, Clone)]
pub(crate) struct Ring {
    pub edges: Vec<(usize, usize)>,
    pub quads: Vec<usize>,
}

fn is_quad(mesh: &PolyMesh, fi: usize) -> bool {
    let v = &mesh.faces[fi].verts;
    v.len() == 4 && v[0] != v[1] && v[1] != v[2] && v[2] != v[3] && v[3] != v[0] && v[0] != v[2] && v[1] != v[3]
}

/// Across quad `f` from edge (a, b) to its opposite edge, oriented the same way.
fn across(mesh: &PolyMesh, f: usize, a: usize, b: usize) -> Option<(usize, usize)> {
    let q = &mesh.faces[f].verts;
    for k in 0..4 {
        let (p0, p1, p2, p3) = (q[k], q[(k + 1) % 4], q[(k + 2) % 4], q[(k + 3) % 4]);
        if p0 == a && p1 == b {
            return Some((p3, p2));
        }
        if p0 == b && p1 == a {
            return Some((p2, p3));
        }
    }
    None
}

/// Walk the edge ring through `seed` (oriented a -> b) across quads in both directions.
pub(crate) fn walk_ring(mesh: &PolyMesh, ef: &HashMap<(usize, usize), SmallVec<[usize; 2]>>, seed: (usize, usize)) -> Ring {
    let seed_key = edge_key(seed.0, seed.1);
    let faces0: SmallVec<[usize; 2]> = ef.get(&seed_key).cloned().unwrap_or_default();
    let mut fwd: Vec<((usize, usize), usize)> = Vec::new(); // (edge reached, quad crossed to reach it)
    let mut bwd: Vec<((usize, usize), usize)> = Vec::new();
    let mut visited: HashSet<usize> = HashSet::default();
    let mut closed = false;
    for (dir, &start) in faces0.iter().enumerate().take(2) {
        if closed {
            break;
        }
        let list = if dir == 0 { &mut fwd } else { &mut bwd };
        let (mut a, mut b) = seed;
        let mut f = start;
        loop {
            if !is_quad(mesh, f) || !visited.insert(f) {
                break;
            }
            let Some((na, nb)) = across(mesh, f, a, b) else { break };
            let key = edge_key(na, nb);
            if key == seed_key {
                closed = true;
                list.push(((na, nb), f));
                break;
            }
            list.push(((na, nb), f));
            let Some(fs) = ef.get(&key) else { break };
            let Some(&next) = fs.iter().find(|&&g| g != f) else { break };
            if fs.len() != 2 {
                break;
            }
            a = na;
            b = nb;
            f = next;
        }
    }
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut quads: Vec<usize> = Vec::new();
    for &(e, f) in bwd.iter().rev() {
        edges.push(e);
        quads.push(f);
    }
    edges.push(seed);
    for &(e, f) in &fwd {
        if closed && edge_key(e.0, e.1) == seed_key {
            quads.push(f);
            continue;
        }
        quads.push(f);
        edges.push(e);
    }
    // In the backward walk the orientation is carried from the seed, so it is already consistent.
    Ring { edges, quads }
}

/// Seed edges of a selection, each oriented from its lower to its higher end in (x, y, z) order.
fn oriented(mesh: &PolyMesh, (u, v): (usize, usize)) -> (usize, usize) {
    if lex_less(mesh.verts[v], mesh.verts[u]) {
        (v, u)
    } else {
        (u, v)
    }
}

/// Options of [`loop_cut`].
#[derive(Debug, Clone, Copy)]
pub struct LoopCutOpts {
    pub cuts: usize,
    /// Slide in -1..1: 0 = evenly spaced, > 0 toward the higher end of the seed edge.
    pub factor: f64,
    /// Place the cuts at the same distance along every ring edge (the seed edge's), not the same fraction.
    pub even: bool,
    /// With `even`, measure that distance from the other side.
    pub flipped: bool,
}

impl Default for LoopCutOpts {
    fn default() -> Self {
        Self { cuts: 1, factor: 0.0, even: false, flipped: false }
    }
}

fn check_factor(tool: &str, f: f64) -> Result<(), String> {
    if !f.is_finite() || f <= -1.0 || f >= 1.0 {
        return Err(format!("{tool}: factor must be between -1 and 1 (exclusive), got {f}"));
    }
    Ok(())
}

/// Loop Cut and Slide: new edge loops across the edge ring through each seed edge. The ring
/// runs across quads and stops at a face with more or fewer sides (an n-gon cap gets the new
/// points in its outline) or at an open edge; it closes when it comes back to the seed.
pub fn loop_cut(mesh: &PolyMesh, seeds: &EdgeSelector, opts: LoopCutOpts, op_id: u32) -> Result<(PolyMesh, LoopStats), String> {
    const TOOL: &str = "loop_cut";
    if opts.cuts == 0 || opts.cuts > 64 {
        return Err(format!("{TOOL}: cuts must be 1..=64 (got {})", opts.cuts));
    }
    check_factor(TOOL, opts.factor)?;
    let seed_edges = seeds.select(mesh);
    if seed_edges.is_empty() {
        return Err(format!("{TOOL}: the seed selector matched no edge"));
    }
    let ef = edge_faces(mesh);
    let mut rings: Vec<Ring> = Vec::new();
    let mut in_ring: HashSet<(usize, usize)> = HashSet::default();
    for &(u, v) in &seed_edges {
        if in_ring.contains(&edge_key(u, v)) {
            continue;
        }
        let seed = oriented(mesh, (u, v));
        let ring = walk_ring(mesh, &ef, seed);
        if ring.quads.is_empty() {
            let mid = (mesh.verts[u] + mesh.verts[v]) * 0.5;
            return Err(format!("{TOOL}: the edge at {} has no quad on either side, so there is no edge ring to cut; {NO_QUADS_HINT}", fmt_p(mid)));
        }
        for e in &ring.edges {
            in_ring.insert(edge_key(e.0, e.1));
        }
        rings.push(ring);
    }
    let mut used_quads: HashSet<usize> = HashSet::default();
    for r in &rings {
        for &q in &r.quads {
            if !used_quads.insert(q) {
                return Err(format!(
                    "{TOOL}: two seed rings cross at the quad near {}; cut them one at a time",
                    fmt_p(mesh.face_centroid(q))
                ));
            }
        }
    }
    let c = opts.cuts;
    let base: Vec<f64> = (1..=c).map(|k| k as f64 / (c + 1) as f64).collect();
    let shift = if opts.factor >= 0.0 { opts.factor * (1.0 - base[c - 1]) } else { opts.factor * base[0] };
    let mut cuts: EdgeCuts = HashMap::default();
    for r in &rings {
        let s = r.edges[0];
        // Reference length for `even`: the seed edge of this ring (the first selected edge on it).
        let seed_len = seed_edges
            .iter()
            .find(|&&(u, v)| r.edges.iter().any(|e| edge_key(e.0, e.1) == edge_key(u, v)))
            .map(|&(u, v)| (mesh.verts[u] - mesh.verts[v]).len())
            .unwrap_or_else(|| (mesh.verts[s.0] - mesh.verts[s.1]).len());
        for &(a, b) in &r.edges {
            let (pa, pb) = (mesh.verts[a], mesh.verts[b]);
            let len = (pb - pa).len();
            if len <= 0.0 {
                continue;
            }
            let list = cuts.entry(edge_key(a, b)).or_default();
            for &t0 in &base {
                let mut t = t0 + shift;
                if opts.even {
                    let d = t * seed_len;
                    t = if opts.flipped { 1.0 - ((1.0 - t) * seed_len) / len } else { d / len };
                }
                let t = t.clamp(1e-3, 1.0 - 1e-3);
                let from_key0 = if a < b { t } else { 1.0 - t };
                list.push((from_key0, pa.lerp(pb, t)));
            }
        }
    }
    let split: Vec<usize> = rings.iter().flat_map(|r| r.quads.iter().copied()).collect();
    let (out, added) = apply_cuts(mesh, &cuts, &split, op_id).map_err(|e| format!("{TOOL}: {e}"))?;
    finalize(TOOL, mesh, &out, false)?;
    let stats = LoopStats { rings: rings.len(), split_faces: split.len(), new_verts: added, ..Default::default() };
    Ok((out, stats))
}

/// Profile shape of [`subdivide_edge_ring`] (Blender's falloff types).
pub fn parse_profile(s: &str) -> Result<Falloff, String> {
    Falloff::parse(s).map_err(|_| {
        format!("unknown profile '{s}' (use smooth, sphere, root, inverse_square, sharp or linear)")
    })
}

/// Subdivide Edge Ring (Blender's `subdivide_edgering`): `cuts` new loops across the quads
/// between the selected ring edges (only quads whose two opposite edges are both selected are
/// cut), placed as `shape` says ([`crate::ring_interp`]: linear, path or surface, smoothness,
/// profile shape and factor).
pub fn subdivide_edge_ring(
    mesh: &PolyMesh,
    edges: &EdgeSelector,
    cuts: usize,
    shape: RingShape,
    op_id: u32,
) -> Result<(PolyMesh, LoopStats), String> {
    let sel: HashSet<(usize, usize)> = edges.select(mesh).into_iter().map(|(u, v)| edge_key(u, v)).collect();
    if sel.is_empty() {
        return Err("subdivide_edge_ring: the edge selector matched no edge".into());
    }
    subdivide_ring_edges(mesh, &sel, cuts, shape, op_id)
}

/// A triangle with two selected edges in a ring cut: its two ring edges, the rim edge between
/// them and the corner they share.
struct RingTri {
    face: usize,
    ring: [(usize, usize); 2],
    rim: (usize, usize),
    apex: usize,
}

/// [`subdivide_edge_ring`] on explicit edges (canonical keys).
pub fn subdivide_ring_edges(
    mesh: &PolyMesh,
    sel: &HashSet<(usize, usize)>,
    cuts: usize,
    shape: RingShape,
    op_id: u32,
) -> Result<(PolyMesh, LoopStats), String> {
    const TOOL: &str = "subdivide_edge_ring";
    if cuts == 0 || cuts > 64 {
        return Err(format!("{TOOL}: cuts must be 1..=64 (got {cuts})"));
    }
    if !shape.smoothness.is_finite() || shape.smoothness.abs() > 4.0 {
        return Err(format!("{TOOL}: smoothness must be between -4 and 4 (got {})", shape.smoothness));
    }
    if !shape.factor.is_finite() || shape.factor.abs() > 4.0 {
        return Err(format!("{TOOL}: factor must be between -4 and 4 (got {})", shape.factor));
    }
    let mut split: Vec<usize> = Vec::new();
    // Side (loop) edges of the split quads, and their ring edges.
    let mut loop_edges: Vec<(usize, usize)> = Vec::new();
    let mut ring_edges: HashSet<(usize, usize)> = HashSet::default();
    // Triangles with two selected edges (fans of a bridge between unequal loops).
    let mut tris: Vec<RingTri> = Vec::new();
    for fi in 0..mesh.faces.len() {
        let t = &mesh.faces[fi].verts;
        if t.len() == 3 && t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
            let on: SmallVec<[bool; 3]> = (0..3).map(|i| sel.contains(&edge_key(t[i], t[(i + 1) % 3]))).collect();
            match on.iter().filter(|&&x| x).count() {
                3 => {
                    return Err(format!(
                        "{TOOL}: every edge of the triangle near {} is selected, so the ring direction is ambiguous; select one ring",
                        fmt_p(mesh.face_centroid(fi))
                    ))
                }
                2 => {
                    let u = (0..3).find(|&i| !on[i]).expect("one edge is not selected");
                    let rim = (t[u], t[(u + 1) % 3]);
                    let apex = t[(u + 2) % 3];
                    tris.push(RingTri { face: fi, ring: [edge_key(rim.1, apex), edge_key(apex, rim.0)], rim, apex });
                }
                _ => {}
            }
            continue;
        }
        if !is_quad(mesh, fi) {
            continue;
        }
        let q = &mesh.faces[fi].verts;
        let on: SmallVec<[bool; 4]> = (0..4).map(|i| sel.contains(&edge_key(q[i], q[(i + 1) % 4]))).collect();
        let pair = if on[0] && on[2] && !on[1] && !on[3] {
            Some(0)
        } else if on[1] && on[3] && !on[0] && !on[2] {
            Some(1)
        } else if on.iter().filter(|&&x| x).count() == 4 {
            return Err(format!(
                "{TOOL}: every edge of the quad near {} is selected, so the ring direction is ambiguous; select one ring",
                fmt_p(mesh.face_centroid(fi))
            ));
        } else {
            None
        };
        if let Some(k) = pair {
            split.push(fi);
            ring_edges.insert(edge_key(q[k], q[k + 1]));
            ring_edges.insert(edge_key(q[k + 2], q[(k + 3) % 4]));
            loop_edges.push((q[k + 1], q[k + 2]));
            loop_edges.push((q[(k + 3) % 4], q[k]));
        }
    }
    if !tris.is_empty() {
        // Blender cuts a triangle only when its apex lies on one of the ring's two loops (a fan
        // round a lone vertex, like a cone's sides, has no second loop and is left alone).
        let mut rim_verts: HashSet<usize> = loop_edges.iter().flat_map(|&(a, b)| [a, b]).collect();
        rim_verts.extend(tris.iter().flat_map(|t| [t.rim.0, t.rim.1]));
        for t in tris {
            if rim_verts.contains(&t.apex) {
                split.push(t.face);
                ring_edges.extend(t.ring);
                loop_edges.push(t.rim);
            }
        }
    }
    if split.is_empty() {
        return Err(format!(
            "{TOOL}: no quad has two opposite selected edges; select an edge ring, e.g. edges=\"ring((x,y,z))\" ({NO_QUADS_HINT})"
        ));
    }
    let mut cuts_map: EdgeCuts = HashMap::default();
    let tt = |i: usize| i as f64 / (cuts + 1) as f64;
    if shape.is_linear() {
        let mut keys: Vec<(usize, usize)> = ring_edges.iter().copied().collect();
        keys.sort_unstable();
        for (a, b) in keys {
            let list = cuts_map.entry((a, b)).or_default();
            for k in 1..=cuts {
                list.push((tt(k), mesh.verts[a].lerp(mesh.verts[b], tt(k))));
            }
        }
    } else {
        for (ring, faces) in ring_pairs(mesh, &ring_edges, &loop_edges, &split) {
            let pts = crate::ring_interp::ring_points(mesh, &ring, &faces, cuts, &shape);
            for (e, &(a, b)) in ring.pairs.iter().enumerate() {
                let key = edge_key(a, b);
                let list = cuts_map.entry(key).or_default();
                for k in 1..=cuts {
                    let t = if key.0 == a { tt(k) } else { 1.0 - tt(k) };
                    list.push((t, pts[e][k - 1]));
                }
            }
        }
    }
    let (mut out, added) = apply_cuts(mesh, &cuts_map, &split, op_id).map_err(|e| format!("{TOOL}: {e}"))?;
    let moved = !shape.is_linear();
    // Bent quads stay quads (as in Blender); only folded ones are split.
    let tri = if moved { split_folded(&mut out) } else { 0 };
    finalize(TOOL, mesh, &out, moved)?;
    Ok((out, LoopStats { rings: 1, split_faces: split.len(), new_verts: added, triangulated: tri, ..Default::default() }))
}

/// Split faces that are not valid polygons (folded over themselves) into triangles.
fn split_folded(mesh: &mut PolyMesh) -> usize {
    let bad: Vec<usize> = (0..mesh.faces.len()).filter(|&f| !crate::validity::polygon_is_valid(mesh, f)).collect();
    if bad.is_empty() {
        return 0;
    }
    let mut out: Vec<Face> = Vec::with_capacity(mesh.faces.len() + bad.len());
    let badset: HashSet<usize> = bad.iter().copied().collect();
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        if !badset.contains(&fi) {
            out.push(f.clone());
            continue;
        }
        for [a, b, c] in mesh.triangulate_face_corners(fi) {
            let mut t = Face::new(SmallVec::from_slice(&[f.verts[a], f.verts[b], f.verts[c]]), f.lineage, f.op_id);
            t.tags = f.tags.clone();
            t.mat_id = f.mat_id;
            if f.uvs.len() == f.verts.len() {
                t.uvs = vec![f.uvs[a], f.uvs[b], f.uvs[c]];
            }
            out.push(t);
        }
    }
    mesh.faces = out;
    bad.len()
}

/// A ring between loops of different sizes (a vertex of one loop has several ring edges, as in a
/// bridge of unequal loops): its edges in strip order, found by walking the split faces (each
/// holds two of them), oriented as `list`, with the faces walked.
fn fan_ring(mesh: &PolyMesh, list: &[(usize, usize)], split: &[usize]) -> (crate::ring_interp::RingPair, HashSet<usize>) {
    let side: HashMap<(usize, usize), (usize, usize)> = list.iter().map(|&(x, y)| (edge_key(x, y), (x, y))).collect();
    let mut faces_of: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    let mut face_edges: HashMap<usize, Vec<(usize, usize)>> = HashMap::default();
    for &f in split {
        let v = &mesh.faces[f].verts;
        let n = v.len();
        let es: Vec<(usize, usize)> = (0..n).map(|i| edge_key(v[i], v[(i + 1) % n])).filter(|e| side.contains_key(e)).collect();
        if es.len() == 2 {
            for &e in &es {
                faces_of.entry(e).or_default().push(f);
            }
            face_edges.insert(f, es);
        }
    }
    let mut keys: Vec<(usize, usize)> = side.keys().copied().collect();
    keys.sort_unstable();
    let deg = |e: &(usize, usize)| faces_of.get(e).map_or(0, |v| v.len());
    let start = keys.iter().copied().find(|e| deg(e) == 1).unwrap_or(keys[0]);
    let closed = keys.iter().all(|e| deg(e) == 2);
    let mut order = vec![start];
    let mut walked: HashSet<usize> = HashSet::default();
    let mut cur = start;
    while let Some(f) = faces_of.get(&cur).into_iter().flatten().copied().filter(|f| !walked.contains(f)).min() {
        walked.insert(f);
        let Some(e) = face_edges[&f].iter().copied().find(|&e| e != cur) else { break };
        if e == start {
            break;
        }
        order.push(e);
        cur = e;
    }
    (crate::ring_interp::RingPair { pairs: order.iter().map(|e| side[e]).collect(), closed }, walked)
}

/// The rings of a ring cut: the two loops on either side of the ring edges (vertices joined by
/// the quads' side edges), each ring edge running from loop A to loop B in loop order, with the
/// quads between.
fn ring_pairs(
    mesh: &PolyMesh,
    ring_edges: &HashSet<(usize, usize)>,
    loop_edges: &[(usize, usize)],
    split: &[usize],
) -> Vec<(crate::ring_interp::RingPair, HashSet<usize>)> {
    // Loop components by the side edges.
    let mut parent: HashMap<usize, usize> = HashMap::default();
    fn find(p: &mut HashMap<usize, usize>, x: usize) -> usize {
        let mut r = x;
        while let Some(&q) = p.get(&r) {
            if q == r {
                break;
            }
            r = q;
        }
        p.insert(x, r);
        r
    }
    for &(a, b) in ring_edges {
        parent.entry(a).or_insert(a);
        parent.entry(b).or_insert(b);
    }
    for &(a, b) in loop_edges {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent.insert(ra.max(rb), ra.min(rb));
        }
    }
    let mut nbr: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut seen: HashSet<(usize, usize)> = HashSet::default();
    for &(a, b) in loop_edges {
        if seen.insert(edge_key(a, b)) {
            nbr.entry(a).or_default().push(b);
            nbr.entry(b).or_default().push(a);
        }
    }
    let partner: HashMap<usize, usize> = ring_edges.iter().flat_map(|&(a, b)| [(a, b), (b, a)]).collect();
    // One ring per pair of loop components.
    let mut by_pair: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::default();
    let mut keys: Vec<(usize, usize)> = ring_edges.iter().copied().collect();
    keys.sort_unstable();
    for (a, b) in keys {
        let (ca, cb) = (find(&mut parent, a), find(&mut parent, b));
        let (x, y) = if ca <= cb { (a, b) } else { (b, a) };
        by_pair.entry((ca.min(cb), ca.max(cb))).or_default().push((x, y));
    }
    type PairHits = ((usize, usize), Vec<(usize, usize)>);
    let mut pairs: Vec<PairHits> = by_pair.into_iter().collect();
    pairs.sort_unstable();
    let mut out = Vec::new();
    for (_, list) in pairs {
        let (mut xs, mut ys) = (HashSet::default(), HashSet::default());
        if !list.iter().all(|&(x, y)| xs.insert(x) && ys.insert(y)) {
            out.push(fan_ring(mesh, &list, split));
            continue;
        }
        let on_a: HashSet<usize> = list.iter().map(|e| e.0).collect();
        // Walk loop A from an end (or anywhere when closed).
        let deg = |v: usize| nbr.get(&v).map_or(0, |n| n.iter().filter(|w| on_a.contains(w)).count());
        let mut starts: Vec<usize> = on_a.iter().copied().collect();
        starts.sort_unstable();
        let start = starts.iter().copied().find(|&v| deg(v) <= 1).unwrap_or(starts[0]);
        let closed = starts.iter().all(|&v| deg(v) == 2);
        let mut order = vec![start];
        let mut prev = usize::MAX;
        let mut cur = start;
        loop {
            let next = nbr.get(&cur).and_then(|n| n.iter().copied().filter(|w| on_a.contains(w) && *w != prev && !order.contains(w)).min());
            match next {
                Some(w) => {
                    prev = cur;
                    cur = w;
                    order.push(w);
                }
                None => break,
            }
        }
        let ring = crate::ring_interp::RingPair { pairs: order.iter().map(|&a| (a, partner[&a])).collect(), closed };
        let faces: HashSet<usize> = split
            .iter()
            .copied()
            .filter(|&f| mesh.faces[f].verts.iter().any(|v| on_a.contains(v)))
            .collect();
        out.push((ring, faces));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Edge chains (for slide and offset)
// ---------------------------------------------------------------------------------------------

/// A chain of selected edges: vertices in order; `closed` when it is a loop.
#[derive(Debug, Clone)]
pub(crate) struct Chain {
    pub(crate) verts: Vec<usize>,
    pub(crate) closed: bool,
}

pub(crate) fn chains_of(mesh: &PolyMesh, edges: &[(usize, usize)], tool: &str) -> Result<Vec<Chain>, String> {
    let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(u, v) in edges {
        adj.entry(u).or_default().push(v);
        adj.entry(v).or_default().push(u);
    }
    for (&v, nb) in &adj {
        if nb.len() > 2 {
            return Err(format!(
                "{tool}: the edge selection branches at {} ({} selected edges meet there); select edge loops or paths",
                fmt_p(mesh.verts[v]),
                nb.len()
            ));
        }
    }
    let mut seen: HashSet<usize> = HashSet::default();
    let mut out = Vec::new();
    // Open chains first (start at an end), then loops.
    let starts: Vec<usize> = adj.iter().filter(|(_, nb)| nb.len() == 1).map(|(&v, _)| v).chain(adj.keys().copied()).collect();
    for s in starts {
        if seen.contains(&s) {
            continue;
        }
        let mut verts = vec![s];
        seen.insert(s);
        let mut prev = usize::MAX;
        let mut cur = s;
        let mut closed = false;
        loop {
            let nb = &adj[&cur];
            let next = nb.iter().copied().find(|&x| x != prev && !seen.contains(&x));
            match next {
                Some(n) => {
                    seen.insert(n);
                    verts.push(n);
                    prev = cur;
                    cur = n;
                }
                None => {
                    if verts.len() > 2 && nb.contains(&s) {
                        closed = true;
                    }
                    break;
                }
            }
        }
        out.push(Chain { verts, closed });
    }
    Ok(out)
}

/// For each vertex of a chain: the far ends of its side edges on the left and on the right of
/// the chain (left = the side of the faces that run along the chain's direction).
fn chain_sides(mesh: &PolyMesh, he: &HashMap<(usize, usize), usize>, ch: &Chain) -> Vec<[Option<usize>; 2]> {
    let n = ch.verts.len();
    let seg = |i: usize| -> Option<(usize, usize)> {
        if ch.closed {
            Some((ch.verts[i % n], ch.verts[(i + 1) % n]))
        } else if i + 1 < n {
            Some((ch.verts[i], ch.verts[i + 1]))
        } else {
            None
        }
    };
    // In face f, the neighbour of v that is not w.
    let other = |f: usize, v: usize, w: usize| -> Option<usize> {
        let fv = &mesh.faces[f].verts;
        let k = fv.len();
        let c = fv.iter().position(|&x| x == v)?;
        let (p, q) = (fv[(c + k - 1) % k], fv[(c + 1) % k]);
        if p == w {
            Some(q)
        } else if q == w {
            Some(p)
        } else {
            None
        }
    };
    (0..n)
        .map(|i| {
            let v = ch.verts[i];
            let out_seg = seg(i);
            let in_seg = if ch.closed { seg((i + n - 1) % n) } else if i > 0 { seg(i - 1) } else { None };
            let mut res = [None, None];
            for (side, slot) in res.iter_mut().enumerate() {
                // Left faces run along the chain direction; right faces against it.
                let from_out = out_seg.and_then(|(a, b)| {
                    let f = if side == 0 { he.get(&(a, b)) } else { he.get(&(b, a)) }?;
                    other(*f, v, b)
                });
                let from_in = in_seg.and_then(|(a, b)| {
                    let f = if side == 0 { he.get(&(a, b)) } else { he.get(&(b, a)) }?;
                    other(*f, v, a)
                });
                *slot = from_out.or(from_in);
            }
            res
        })
        .collect()
}

/// Which side (0 = left, 1 = right) a positive factor slides toward: the side whose far ends lie
/// further along the world axis that separates the two sides most.
fn positive_side(mesh: &PolyMesh, sides: &[[Option<usize>; 2]], verts: &[usize]) -> usize {
    let mut d = Vec3::ZERO;
    for (i, s) in sides.iter().enumerate() {
        if let (Some(l), Some(r)) = (s[0], s[1]) {
            d += mesh.verts[l] - mesh.verts[r];
        } else if let Some(l) = s[0] {
            d += mesh.verts[l] - mesh.verts[verts[i]];
        } else if let Some(r) = s[1] {
            d += mesh.verts[verts[i]] - mesh.verts[r];
        }
    }
    let ax = if d.x.abs() >= d.y.abs() && d.x.abs() >= d.z.abs() {
        d.x
    } else if d.y.abs() >= d.z.abs() {
        d.y
    } else {
        d.z
    };
    usize::from(ax < 0.0)
}

/// Edge Slide: move the vertices of the selected edge loops (or paths) along the edges beside
/// them. `factor` in -1..1 is the fraction of each side edge; positive slides toward the side
/// that lies further along +X, +Y or +Z (whichever axis separates the two sides most). `even`:
/// every vertex moves the same distance (`|factor|` times the mean side-edge length), so the
/// loop keeps the shape of the edge loop it started from; with `flipped` it takes the shape of
/// the loop it slides toward.
pub fn edge_slide(
    mesh: &PolyMesh,
    edges: &EdgeSelector,
    factor: f64,
    even: bool,
    flipped: bool,
) -> Result<(PolyMesh, LoopStats), String> {
    const TOOL: &str = "edge_slide";
    check_factor(TOOL, factor)?;
    let sel = edges.select(mesh);
    if sel.is_empty() {
        return Err(format!("{TOOL}: the edge selector matched no edge"));
    }
    let chains = chains_of(mesh, &sel, TOOL)?;
    let he = half_edges(mesh);
    let mut new_pos = mesh.verts.clone();
    let mut moved = 0usize;
    let mut stats = LoopStats { rings: chains.len(), ..Default::default() };
    for ch in &chains {
        let sides = chain_sides(mesh, &he, ch);
        let pos_side = positive_side(mesh, &sides, &ch.verts);
        let side = if factor >= 0.0 { pos_side } else { 1 - pos_side };
        let f = factor.abs();
        if f == 0.0 {
            continue;
        }
        let lens: Vec<f64> = sides
            .iter()
            .zip(&ch.verts)
            .filter_map(|(s, &v)| s[side].map(|w| (mesh.verts[w] - mesh.verts[v]).len()))
            .collect();
        if lens.is_empty() {
            stats.notes.push("a selected chain has no edges on that side (open border)".into());
            continue;
        }
        let mean = lens.iter().sum::<f64>() / lens.len() as f64;
        for (s, &v) in sides.iter().zip(&ch.verts) {
            let Some(w) = s[side] else { continue };
            let (p, q) = (mesh.verts[v], mesh.verts[w]);
            let len = (q - p).len();
            if len <= 0.0 {
                continue;
            }
            let t = if even {
                let d = if flipped { len - (1.0 - f) * mean } else { f * mean };
                (d / len).clamp(0.0, 0.999)
            } else {
                f
            };
            if t > 0.0 {
                new_pos[v] = p.lerp(q, t);
                moved += 1;
            }
        }
    }
    if moved == 0 {
        return Err(format!("{TOOL}: nothing moved (factor 0, or no edges beside the selection on that side)"));
    }
    let mut out = mesh.clone();
    out.verts = new_pos;
    stats.triangulated = triangulate_bent(&mut out);
    stats.moved = moved;
    finalize(TOOL, mesh, &out, true)?;
    Ok((out, stats))
}

/// Vertex Slide: move each selected vertex along one of its edges, the one pointing most along
/// `dir` (or against it for a negative factor), by `|factor|` of that edge. `even`: every vertex
/// moves the same distance (`|factor|` times the shortest chosen edge).
pub fn vert_slide(mesh: &PolyMesh, verts: &VertSelector, factor: f64, dir: Vec3, even: bool) -> Result<(PolyMesh, LoopStats), String> {
    const TOOL: &str = "vert_slide";
    check_factor(TOOL, factor)?;
    let d = dir.normalized();
    if d.len_sq() < 0.5 || !dir.is_finite() {
        return Err(format!("{TOOL}: dir must be a non-zero direction (x,y,z)"));
    }
    let d = if factor < 0.0 { -d } else { d };
    let f = factor.abs();
    let sel = verts.select(mesh);
    if sel.is_empty() {
        return Err(format!("{TOOL}: the vertex selector matched no vertex"));
    }
    let nb = vert_neighbours(mesh);
    let mut picks: Vec<(usize, usize)> = Vec::new();
    for &v in &sel {
        let p = mesh.verts[v];
        let best = nb[v]
            .iter()
            .copied()
            .map(|w| ((mesh.verts[w] - p).normalized().dot(d), w))
            .filter(|(c, _)| *c > 1e-9)
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        if let Some((_, w)) = best {
            picks.push((v, w));
        }
    }
    if picks.is_empty() {
        return Err(format!("{TOOL}: no selected vertex has an edge pointing along dir"));
    }
    let min_len = picks.iter().map(|&(v, w)| (mesh.verts[w] - mesh.verts[v]).len()).fold(f64::INFINITY, f64::fmin);
    let mut out = mesh.clone();
    for &(v, w) in &picks {
        let (p, q) = (mesh.verts[v], mesh.verts[w]);
        let len = (q - p).len();
        let t = if even { (f * min_len / len).fmin(0.999) } else { f };
        out.verts[v] = p.lerp(q, t);
    }
    let tri = triangulate_bent(&mut out);
    finalize(TOOL, mesh, &out, true)?;
    Ok((out, LoopStats { moved: picks.len(), triangulated: tri, ..Default::default() }))
}

/// Offset Edge Loops: two new loops beside each selected edge loop (or path), one on each side,
/// at `offset` along the side edges (a fraction 0..1 of each side edge, or a distance with
/// `even`). A side whose faces are not quads (an n-gon cap, triangles) is skipped and reported.
pub fn offset_edge_loops(
    mesh: &PolyMesh,
    edges: &EdgeSelector,
    offset: f64,
    even: bool,
    op_id: u32,
) -> Result<(PolyMesh, LoopStats), String> {
    const TOOL: &str = "offset_edge_loops";
    if !offset.is_finite() || offset <= 0.0 || (!even && offset >= 1.0) {
        return Err(format!(
            "{TOOL}: offset must be a fraction between 0 and 1 of the side edges (or a positive distance with even=true), got {offset}"
        ));
    }
    let sel = edges.select(mesh);
    if sel.is_empty() {
        return Err(format!("{TOOL}: the edge selector matched no edge"));
    }
    let chains = chains_of(mesh, &sel, TOOL)?;
    let he = half_edges(mesh);
    let mut cuts: EdgeCuts = HashMap::default();
    let mut split: Vec<usize> = Vec::new();
    let mut stats = LoopStats::default();
    for ch in &chains {
        let sides = chain_sides(mesh, &he, ch);
        let n = ch.verts.len();
        let nseg = if ch.closed { n } else { n - 1 };
        for side in [0usize, 1] {
            // Every chain segment needs a quad on this side whose far edge is not the chain.
            let mut quads = Vec::with_capacity(nseg);
            let mut ok = true;
            for i in 0..nseg {
                let (a, b) = (ch.verts[i], ch.verts[(i + 1) % n]);
                let f = if side == 0 { he.get(&(a, b)) } else { he.get(&(b, a)) };
                let has_edge = |f: usize, u: usize, w: Option<usize>| {
                    let Some(w) = w else { return false };
                    let q = &mesh.faces[f].verts;
                    (0..q.len()).any(|k| edge_key(q[k], q[(k + 1) % q.len()]) == edge_key(u, w))
                };
                match f {
                    Some(&f)
                        if is_quad(mesh, f)
                            && has_edge(f, a, sides[i][side])
                            && has_edge(f, b, sides[(i + 1) % n][side]) =>
                    {
                        quads.push(f)
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                stats.notes.push(format!("{} side skipped (not quads)", if side == 0 { "left" } else { "right" }));
                continue;
            }
            for (i, &v) in ch.verts.iter().enumerate() {
                let Some(w) = sides[i][side] else { continue };
                let (p, q) = (mesh.verts[v], mesh.verts[w]);
                let len = (q - p).len();
                if len <= 0.0 {
                    continue;
                }
                let t = if even { offset / len } else { offset };
                if t >= 1.0 {
                    return Err(format!(
                        "{TOOL}: offset {offset} is longer than the side edge at {} (length {len:.4})",
                        fmt_p(p)
                    ));
                }
                let key = edge_key(v, w);
                let from0 = if v < w { t } else { 1.0 - t };
                let list = cuts.entry(key).or_default();
                if list.is_empty() {
                    list.push((from0, p.lerp(q, t)));
                } else {
                    return Err(format!(
                        "{TOOL}: the side edge at {} is shared by two offsets (loops too close); offset one loop at a time",
                        fmt_p(p)
                    ));
                }
            }
            split.extend(quads);
            stats.rings += 1;
        }
    }
    if split.is_empty() {
        return Err(format!("{TOOL}: no side of the selection has quads to offset into; {NO_QUADS_HINT}"));
    }
    let mut seen = HashSet::default();
    for &q in &split {
        if !seen.insert(q) {
            return Err(format!(
                "{TOOL}: the quad near {} lies between two selected loops; leave a row of quads between loops",
                fmt_p(mesh.face_centroid(q))
            ));
        }
    }
    let (out, added) = apply_cuts(mesh, &cuts, &split, op_id).map_err(|e| format!("{TOOL}: {e}"))?;
    finalize(TOOL, mesh, &out, false)?;
    stats.split_faces = split.len();
    stats.new_verts = added;
    Ok((out, stats))
}
