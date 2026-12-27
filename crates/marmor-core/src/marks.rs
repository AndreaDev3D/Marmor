//! Stored per-mesh marks for the UV and normals tools (parity backlog U1, U3, E9): seam and
//! sharp edge marks, extra named UV maps, custom split normals and face strength.
//!
//! Storage is deliberately small and lives in one field, [`PolyMesh::marks`]:
//!
//! - Edge marks are undirected vertex-index pairs.
//! - Extra UV maps and custom normals are per face corner, in face order.
//! - Everything is stamped with a topology fingerprint ([`topo_hash`]: vertex count and every
//!   face's vertex list). Data whose stamp no longer matches the mesh is stale and is ignored.
//!
//! What happens when an operation changes the mesh (see [`MarksCarry`]):
//!
//! - Topology kept (moves, rotations, materials, smoothing, transforms of a selection): every mark
//!   is kept as it is. Custom normals are stored in each face's own frame, so they turn with it.
//! - Topology changed (booleans, bevel, subdivide, ...): seam and sharp marks are re-found by
//!   position: a new edge keeps the mark when both its ends lie on one old marked edge (so an
//!   edge split in two keeps its mark on both halves). Extra UV maps, custom normals and face
//!   strengths are dropped with a note; the active UV map follows the operation's own rules.
//!
//! In the script pipeline the attribute system (backlog F3) carries them further: around every
//! pipe op [`crate::marks_layers`] turns them into hidden attribute layers (seams and sharp as
//! edge bools, UV maps and custom normals as corner vectors, face strength as a face int), the
//! attribute carry interpolates them through the op, and they come back as marks, so nothing
//! above is dropped unless no new element carries it.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use serde::{Deserialize, Serialize};
use crate::hash::{HashMap, HashSet};

/// The name Blender gives the first UV map.
pub const DEFAULT_UV_MAP: &str = "UVMap";

/// One named UV map. The active map's coordinates live in `Face::uvs`; `uvs` here holds the
/// coordinates of an inactive map (per face, per corner) and is empty for the active one.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UvMap {
    pub name: String,
    #[serde(default)]
    pub uvs: Vec<Vec<[f32; 2]>>,
}

/// Face strength for the Weighted Normal tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FaceStrength {
    Weak = 1,
    Medium = 2,
    Strong = 3,
}

impl FaceStrength {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "weak" => Ok(Self::Weak),
            "medium" => Ok(Self::Medium),
            "strong" => Ok(Self::Strong),
            o => Err(format!("unknown face strength '{o}' (use \"weak\", \"medium\" or \"strong\")")),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeshMarks {
    /// Topology fingerprint the stored data belongs to.
    #[serde(default)]
    pub topo: u64,
    #[serde(default)]
    pub seams: Vec<(usize, usize)>,
    #[serde(default)]
    pub sharp: Vec<(usize, usize)>,
    /// Named UV maps in export order (`TEXCOORD_0`, `_1`, ...). Empty: one unnamed map.
    #[serde(default)]
    pub uv_maps: Vec<UvMap>,
    #[serde(default)]
    pub active_uv: usize,
    /// Custom split normals per face corner, in the face frame of [`face_frame`]. Empty: none.
    #[serde(default)]
    pub custom_normals: Vec<Vec<[f32; 3]>>,
    /// Face strength per face (1 weak, 2 medium, 3 strong). Empty: all medium.
    #[serde(default)]
    pub face_strength: Vec<u8>,
}

impl MeshMarks {
    pub fn is_empty(&self) -> bool {
        self.seams.is_empty()
            && self.sharp.is_empty()
            && self.uv_maps.is_empty()
            && self.custom_normals.is_empty()
            && self.face_strength.is_empty()
    }

    fn clear(&mut self) {
        *self = MeshMarks::default();
    }
}

/// Topology fingerprint: vertex count, face count and every face's vertex list.
pub fn topo_hash(mesh: &PolyMesh) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |x: u64| {
        h ^= x;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    mix(mesh.verts.len() as u64);
    mix(mesh.faces.len() as u64);
    for f in &mesh.faces {
        mix(0xFFFF_FFFF_0000_0000 | f.verts.len() as u64);
        for &v in &f.verts {
            mix(v as u64);
        }
    }
    h
}

/// True when the stored marks belong to the mesh's current topology.
pub fn marks_valid(mesh: &PolyMesh) -> bool {
    !mesh.marks.is_empty() && mesh.marks.topo == topo_hash(mesh)
}

/// Drop stale marks, then stamp the (possibly empty) marks with the current topology. Every
/// operation that edits marks calls this first.
pub fn refresh(mesh: &mut PolyMesh) {
    let h = topo_hash(mesh);
    if !mesh.marks.is_empty() && mesh.marks.topo != h {
        mesh.marks.clear();
    }
    mesh.marks.topo = h;
}

/// Which edge mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMark {
    Seam,
    Sharp,
}

impl EdgeMark {
    pub fn name(self) -> &'static str {
        match self {
            Self::Seam => "seam",
            Self::Sharp => "sharp",
        }
    }
}

fn list(mesh: &PolyMesh, kind: EdgeMark) -> &Vec<(usize, usize)> {
    match kind {
        EdgeMark::Seam => &mesh.marks.seams,
        EdgeMark::Sharp => &mesh.marks.sharp,
    }
}

fn list_mut(mesh: &mut PolyMesh, kind: EdgeMark) -> &mut Vec<(usize, usize)> {
    match kind {
        EdgeMark::Seam => &mut mesh.marks.seams,
        EdgeMark::Sharp => &mut mesh.marks.sharp,
    }
}

/// The marked edges of `kind` (empty when none or stale), as canonical `edge_key` pairs.
pub fn edge_marks(mesh: &PolyMesh, kind: EdgeMark) -> HashSet<(usize, usize)> {
    if !marks_valid(mesh) {
        return HashSet::default();
    }
    list(mesh, kind).iter().copied().collect()
}

/// Every undirected edge of the mesh.
pub fn mesh_edges(mesh: &PolyMesh) -> HashSet<(usize, usize)> {
    let mut out = HashSet::default();
    for f in &mesh.faces {
        let k = f.verts.len();
        for i in 0..k {
            out.insert(edge_key(f.verts[i], f.verts[(i + 1) % k]));
        }
    }
    out
}

/// Mark (`on = true`) or clear edges. `edges = None` clears every mark of that kind. Edges that
/// are not mesh edges are ignored. Returns `(changed, total marked after)`.
pub fn set_edge_marks(mesh: &mut PolyMesh, kind: EdgeMark, edges: Option<&[(usize, usize)]>, on: bool) -> (usize, usize) {
    refresh(mesh);
    let existing = mesh_edges(mesh);
    let cur: HashSet<(usize, usize)> = list(mesh, kind).iter().copied().collect();
    let mut next = cur.clone();
    match edges {
        None => {
            if !on {
                next.clear();
            }
        }
        Some(es) => {
            for &(a, b) in es {
                let k = edge_key(a, b);
                if !existing.contains(&k) {
                    continue;
                }
                if on {
                    next.insert(k);
                } else {
                    next.remove(&k);
                }
            }
        }
    }
    let changed = cur.symmetric_difference(&next).count();
    let mut v: Vec<(usize, usize)> = next.into_iter().collect();
    v.sort_unstable();
    let total = v.len();
    *list_mut(mesh, kind) = v;
    (changed, total)
}

// ---------------------------------------------------------------------------------------------
// UV islands from the stored coordinates
// ---------------------------------------------------------------------------------------------

#[inline]
fn uv_close(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() <= 1e-5 && (a[1] - b[1]).abs() <= 1e-5
}

/// One interior edge `(a, b)` with its two faces `f`, `g` and the corners `[ca_f, cb_f, ca_g, cb_g]`.
pub(crate) type EdgeFacePair = ((usize, usize), usize, usize, [usize; 4]);

/// Face pairs across each interior edge, with the corner indices of the edge's ends in both
/// faces: `(f, g, ca_f, cb_f, ca_g, cb_g)` for edge vertices `a`, `b`.
pub(crate) fn edge_face_pairs(mesh: &PolyMesh) -> Vec<EdgeFacePair> {
    let mut occ: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for ci in 0..k {
            occ.entry(edge_key(f.verts[ci], f.verts[(ci + 1) % k])).or_default().push((fi, ci));
        }
    }
    let mut out = Vec::new();
    for (e, uses) in occ {
        if uses.len() != 2 {
            continue;
        }
        let (f, cf) = uses[0];
        let (g, cg) = uses[1];
        if f == g {
            continue;
        }
        let kf = mesh.faces[f].verts.len();
        let kg = mesh.faces[g].verts.len();
        let corner = |fi: usize, k: usize, c: usize, v: usize| -> usize {
            if mesh.faces[fi].verts[c] == v { c } else { (c + 1) % k }
        };
        let (a, b) = e;
        out.push((e, f, g, [corner(f, kf, cf, a), corner(f, kf, cf, b), corner(g, kg, cg, a), corner(g, kg, cg, b)]));
    }
    out.sort_unstable_by_key(|x| x.0);
    out
}

/// Faces grouped into UV islands: faces joined across an edge whose UVs agree at both ends.
/// Faces without UVs are left out. Islands are sorted by their smallest face index.
pub fn uv_islands(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let nf = mesh.faces.len();
    let has = |fi: usize| mesh.faces[fi].uvs.len() == mesh.faces[fi].verts.len() && !mesh.faces[fi].uvs.is_empty();
    let mut uf = UnionFind::new(nf);
    for (_, f, g, c) in edge_face_pairs(mesh) {
        if !has(f) || !has(g) {
            continue;
        }
        let (uf_, ug) = (&mesh.faces[f].uvs, &mesh.faces[g].uvs);
        if uv_close(uf_[c[0]], ug[c[2]]) && uv_close(uf_[c[1]], ug[c[3]]) {
            uf.union(f, g);
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::default();
    for fi in 0..nf {
        if has(fi) {
            groups.entry(uf.find(fi)).or_default().push(fi);
        }
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().collect();
    out.sort_unstable_by_key(|g| g[0]);
    out
}

/// Interior edges on a UV island border (the UVs of the two faces differ at an end).
pub fn island_border_edges(mesh: &PolyMesh) -> Vec<(usize, usize)> {
    let has = |fi: usize| mesh.faces[fi].uvs.len() == mesh.faces[fi].verts.len() && !mesh.faces[fi].uvs.is_empty();
    let mut out = Vec::new();
    for (e, f, g, c) in edge_face_pairs(mesh) {
        if !has(f) && !has(g) {
            continue;
        }
        let split = if has(f) && has(g) {
            let (uf_, ug) = (&mesh.faces[f].uvs, &mesh.faces[g].uvs);
            !(uv_close(uf_[c[0]], ug[c[2]]) && uv_close(uf_[c[1]], ug[c[3]]))
        } else {
            true
        };
        if split {
            out.push(e);
        }
    }
    out
}

/// `seams_from_islands()`: mark every UV island border as a seam (and as sharp with `sharp`).
/// Returns the number of border edges.
pub fn seams_from_islands(mesh: &mut PolyMesh, seams: bool, sharp: bool) -> Result<usize, String> {
    if !mesh.faces.iter().any(|f| !f.uvs.is_empty() && f.uvs.len() == f.verts.len()) {
        return Err("seams_from_islands: the part has no UVs (unwrap or project first)".into());
    }
    let border = island_border_edges(mesh);
    if seams {
        set_edge_marks(mesh, EdgeMark::Seam, Some(&border), true);
    }
    if sharp {
        set_edge_marks(mesh, EdgeMark::Sharp, Some(&border), true);
    }
    Ok(border.len())
}

pub(crate) struct UnionFind {
    p: Vec<usize>,
}

impl UnionFind {
    pub(crate) fn new(n: usize) -> Self {
        Self { p: (0..n).collect() }
    }
    pub(crate) fn find(&mut self, mut x: usize) -> usize {
        while self.p[x] != x {
            self.p[x] = self.p[self.p[x]];
            x = self.p[x];
        }
        x
    }
    pub(crate) fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.p[ra.max(rb)] = ra.min(rb);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// UV maps
// ---------------------------------------------------------------------------------------------

fn current_face_uvs(mesh: &PolyMesh) -> Vec<Vec<[f32; 2]>> {
    mesh.faces.iter().map(|f| f.uvs.clone()).collect()
}

/// Names of the UV maps in order, and the active index. A mesh that never used `uv_map` has
/// one map called [`DEFAULT_UV_MAP`].
pub fn uv_map_names(mesh: &PolyMesh) -> (Vec<String>, usize) {
    if !marks_valid(mesh) || mesh.marks.uv_maps.is_empty() {
        return (vec![DEFAULT_UV_MAP.to_string()], 0);
    }
    (mesh.marks.uv_maps.iter().map(|m| m.name.clone()).collect(), mesh.marks.active_uv.min(mesh.marks.uv_maps.len() - 1))
}

/// `uv_map(name)`: make the named map active, adding it (as a copy of the active map, like
/// Blender's "Add UV Map") when it does not exist. Returns `(created, map count, active index)`.
pub fn select_uv_map(mesh: &mut PolyMesh, name: &str) -> Result<(bool, usize, usize), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("uv_map: the map name is empty".into());
    }
    refresh(mesh);
    if mesh.marks.uv_maps.is_empty() {
        mesh.marks.uv_maps.push(UvMap { name: DEFAULT_UV_MAP.into(), uvs: Vec::new() });
        mesh.marks.active_uv = 0;
    }
    let active = mesh.marks.active_uv.min(mesh.marks.uv_maps.len() - 1);
    if let Some(idx) = mesh.marks.uv_maps.iter().position(|m| m.name == name) {
        if idx != active {
            // Park the active coordinates, load the selected map.
            mesh.marks.uv_maps[active].uvs = current_face_uvs(mesh);
            let load = std::mem::take(&mut mesh.marks.uv_maps[idx].uvs);
            for (f, uv) in mesh.faces.iter_mut().zip(load.into_iter().chain(std::iter::repeat(Vec::new()))) {
                f.uvs = uv;
            }
            mesh.marks.active_uv = idx;
        }
        return Ok((false, mesh.marks.uv_maps.len(), mesh.marks.active_uv));
    }
    if mesh.marks.uv_maps.len() >= 8 {
        return Err("uv_map: at most 8 UV maps per part".into());
    }
    // New map: a copy of the active one (the face UVs stay as they are).
    mesh.marks.uv_maps[active].uvs = current_face_uvs(mesh);
    mesh.marks.uv_maps.push(UvMap { name: name.to_string(), uvs: Vec::new() });
    mesh.marks.active_uv = mesh.marks.uv_maps.len() - 1;
    Ok((true, mesh.marks.uv_maps.len(), mesh.marks.active_uv))
}

/// Every UV map's per-face coordinates in export order (`TEXCOORD_0`, `_1`, ...). One entry
/// (the face UVs) unless the part has several valid named maps.
pub fn uv_layers_for_export(mesh: &PolyMesh) -> Vec<Vec<Vec<[f32; 2]>>> {
    if !marks_valid(mesh) || mesh.marks.uv_maps.len() <= 1 {
        return vec![current_face_uvs(mesh)];
    }
    let active = mesh.marks.active_uv.min(mesh.marks.uv_maps.len() - 1);
    mesh.marks
        .uv_maps
        .iter()
        .enumerate()
        .map(|(i, m)| if i == active { current_face_uvs(mesh) } else { m.uvs.clone() })
        .collect()
}

/// The second UV map (`TEXCOORD_1`), when the first is the active one.
pub fn second_uvs(mesh: &PolyMesh) -> Option<&[Vec<[f32; 2]>]> {
    let second = mesh.marks.uv_maps.get(1).filter(|m| mesh.marks.active_uv == 0 && m.uvs.len() == mesh.faces.len())?;
    marks_valid(mesh).then_some(&second.uvs[..])
}

/// Store `uvs` (per face, per corner) as the second UV map; the active map stays the first.
pub fn set_second_uvs(mesh: &mut PolyMesh, name: &str, uvs: Vec<Vec<[f32; 2]>>) {
    refresh(mesh);
    let maps = &mut mesh.marks.uv_maps;
    if maps.is_empty() {
        maps.push(UvMap { name: DEFAULT_UV_MAP.into(), uvs: Vec::new() });
        mesh.marks.active_uv = 0;
    }
    maps.truncate(1);
    maps.push(UvMap { name: name.into(), uvs });
}

// ---------------------------------------------------------------------------------------------
// Face frames for custom normals
// ---------------------------------------------------------------------------------------------

/// Orthonormal frame of face `fi` at corner `ci`: face normal `n`, the direction to the next
/// corner projected into the face plane `t`, and `b = n x t`. Custom normals are stored in it,
/// so they follow rigid moves and uniform scales of the face.
pub fn face_frame(mesh: &PolyMesh, fi: usize, ci: usize) -> (Vec3, Vec3, Vec3) {
    let f = &mesh.faces[fi];
    let k = f.verts.len();
    let mut n = mesh.face_normal(fi);
    if n.len_sq() <= 1e-18 {
        n = Vec3::Z;
    } else {
        n = n.normalized();
    }
    let p = mesh.verts[f.verts[ci]];
    let q = mesh.verts[f.verts[(ci + 1) % k]];
    let mut t = q - p;
    t = t - n * t.dot(n);
    if t.len_sq() <= 1e-24 {
        let up = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        t = up.cross(n);
    }
    let t = t.normalized();
    let b = n.cross(t);
    (n, t, b)
}

/// Store world-space per-corner normals as custom normals.
pub fn set_custom_normals(mesh: &mut PolyMesh, world: &[Vec<Vec3>]) {
    refresh(mesh);
    let mut out = Vec::with_capacity(mesh.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        let mut cs = Vec::with_capacity(f.verts.len());
        for ci in 0..f.verts.len() {
            let w = world.get(fi).and_then(|c| c.get(ci)).copied().unwrap_or(Vec3::ZERO);
            let w = if w.len_sq() > 1e-18 { w.normalized() } else { mesh.face_normal(fi).normalized() };
            let (n, t, b) = face_frame(mesh, fi, ci);
            cs.push([w.dot(t) as f32, w.dot(b) as f32, w.dot(n) as f32]);
        }
        out.push(cs);
    }
    mesh.marks.custom_normals = out;
}

/// World-space custom normals, or `None` when the part has none.
pub fn custom_normals_world(mesh: &PolyMesh) -> Option<Vec<Vec<Vec3>>> {
    if !marks_valid(mesh) || mesh.marks.custom_normals.len() != mesh.faces.len() {
        return None;
    }
    let mut out = Vec::with_capacity(mesh.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        let stored = &mesh.marks.custom_normals[fi];
        if stored.len() != f.verts.len() {
            return None;
        }
        let mut cs = Vec::with_capacity(stored.len());
        for (ci, s) in stored.iter().enumerate() {
            let (n, t, b) = face_frame(mesh, fi, ci);
            let w = t * s[0] as f64 + b * s[1] as f64 + n * s[2] as f64;
            cs.push(if w.len_sq() > 1e-18 { w.normalized() } else { n });
        }
        out.push(cs);
    }
    Some(out)
}

/// The marks of `mesh` for its faces turned the other way round, read before the turn: the UV maps
/// with their corners reversed, and the custom normals in world space, in the new corner order.
/// `mirrored`: the points were mirrored before, so a normal keeps its part along the face and
/// changes the side; else the surface is turned over and the whole normal is reversed. `None` when
/// there are no valid marks.
#[expect(clippy::type_complexity, reason = "the marks and the normals per face corner")]
pub(crate) fn reversed(mesh: &PolyMesh, mirrored: bool) -> Option<(MeshMarks, Option<Vec<Vec<Vec3>>>)> {
    if !marks_valid(mesh) {
        return None;
    }
    let normals = custom_normals_world(mesh).map(|mut world| {
        for (fi, corners) in world.iter_mut().enumerate() {
            let n = mesh.face_normal(fi).normalized();
            for w in corners.iter_mut() {
                *w = if mirrored { *w - n * (2.0 * w.dot(n)) } else { *w * -1.0 };
            }
            corners.reverse();
        }
        world
    });
    let mut marks = mesh.marks.clone();
    marks.custom_normals.clear();
    marks.uv_maps.iter_mut().flat_map(|m| m.uvs.iter_mut()).for_each(|c| c.reverse());
    Some((marks, normals))
}

/// Face strengths (1 weak, 2 medium, 3 strong), all medium when unset.
pub fn face_strengths(mesh: &PolyMesh) -> Vec<u8> {
    if marks_valid(mesh) && mesh.marks.face_strength.len() == mesh.faces.len() {
        mesh.marks.face_strength.clone()
    } else {
        vec![FaceStrength::Medium as u8; mesh.faces.len()]
    }
}

/// Set the strength of the given faces.
pub fn set_face_strength(mesh: &mut PolyMesh, faces: &[usize], s: FaceStrength) {
    refresh(mesh);
    if mesh.marks.face_strength.len() != mesh.faces.len() {
        mesh.marks.face_strength = vec![FaceStrength::Medium as u8; mesh.faces.len()];
    }
    for &fi in faces {
        if fi < mesh.marks.face_strength.len() {
            mesh.marks.face_strength[fi] = s as u8;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Carrying marks through other operations
// ---------------------------------------------------------------------------------------------

/// Marks of a mesh captured before an operation, to be carried onto its result.
pub struct MarksCarry {
    topo: u64,
    marks: MeshMarks,
    seam_segs: Vec<(Vec3, Vec3)>,
    sharp_segs: Vec<(Vec3, Vec3)>,
}

impl MarksCarry {
    /// `None` when the mesh has no (valid) marks: nothing to carry.
    pub fn take(mesh: &PolyMesh) -> Option<Self> {
        if !marks_valid(mesh) {
            return None;
        }
        let segs = |l: &[(usize, usize)]| -> Vec<(Vec3, Vec3)> {
            l.iter().filter(|&&(a, b)| a < mesh.verts.len() && b < mesh.verts.len()).map(|&(a, b)| (mesh.verts[a], mesh.verts[b])).collect()
        };
        Some(Self {
            topo: mesh.marks.topo,
            marks: mesh.marks.clone(),
            seam_segs: segs(&mesh.marks.seams),
            sharp_segs: segs(&mesh.marks.sharp),
        })
    }

    /// Put the captured marks on `out` (the operation's result). Returns a note when something
    /// had to be dropped.
    pub fn apply(&self, out: &mut PolyMesh) -> Option<String> {
        let h = topo_hash(out);
        if out.marks.topo == h {
            return None; // marks kept in place, or set (or cleared) by the operation itself
        }
        if h == self.topo {
            out.marks = self.marks.clone();
            return None;
        }
        out.marks = MeshMarks { topo: h, ..Default::default() };
        let edges = mesh_edges(out);
        out.marks.seams = remap_segments(out, &edges, &self.seam_segs);
        out.marks.sharp = remap_segments(out, &edges, &self.sharp_segs);
        let mut dropped = Vec::new();
        if self.marks.uv_maps.len() > 1 {
            dropped.push(format!("{} inactive UV map(s)", self.marks.uv_maps.len() - 1));
            let active = self.marks.active_uv.min(self.marks.uv_maps.len() - 1);
            out.marks.uv_maps = vec![UvMap { name: self.marks.uv_maps[active].name.clone(), uvs: Vec::new() }];
        } else if self.marks.uv_maps.len() == 1 {
            out.marks.uv_maps = vec![UvMap { name: self.marks.uv_maps[0].name.clone(), uvs: Vec::new() }];
        }
        if !self.marks.custom_normals.is_empty() {
            dropped.push("custom normals".into());
        }
        if !self.marks.face_strength.is_empty() {
            dropped.push("face strengths".into());
        }
        let lost_seams = !self.seam_segs.is_empty() && out.marks.seams.is_empty();
        let lost_sharp = !self.sharp_segs.is_empty() && out.marks.sharp.is_empty();
        if lost_seams {
            dropped.push("seams".into());
        }
        if lost_sharp {
            dropped.push("sharp marks".into());
        }
        if out.marks.is_empty() {
            out.marks = MeshMarks::default();
        }
        if dropped.is_empty() {
            None
        } else {
            Some(format!("marks: topology changed; dropped {}", dropped.join(", ")))
        }
    }
}

/// Mark every edge of `mesh` that lies on one of `segs` sharp (beside the marks it has).
pub fn mark_sharp_segments(mesh: &mut PolyMesh, segs: &[(Vec3, Vec3)]) {
    let on = remap_segments(mesh, &mesh_edges(mesh), segs);
    if !on.is_empty() {
        set_edge_marks(mesh, EdgeMark::Sharp, Some(&on), true);
    }
}

/// New mesh edges lying on one of the old marked segments (both ends within tolerance).
fn remap_segments(mesh: &PolyMesh, edges: &HashSet<(usize, usize)>, segs: &[(Vec3, Vec3)]) -> Vec<(usize, usize)> {
    if segs.is_empty() || mesh.verts.is_empty() {
        return Vec::new();
    }
    let bb = mesh.aabb();
    let diag = if bb.is_valid() { bb.size().len() } else { 1.0 };
    let eps = (diag * 1e-6).fmax(1e-9);
    // Uniform grid over segment boxes.
    let avg_len = segs.iter().map(|(a, b)| (*b - *a).len()).sum::<f64>() / segs.len() as f64;
    let cell = avg_len.fmax(diag / 64.0).fmax(1e-9);
    let key = |p: Vec3| -> (i64, i64, i64) { ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64) };
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
    let mut big = Vec::new();
    for (si, (a, b)) in segs.iter().enumerate() {
        let lo = key(a.min(*b) - Vec3::splat(eps));
        let hi = key(a.max(*b) + Vec3::splat(eps));
        let cells = ((hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) * (hi.2 - lo.2 + 1)) as usize;
        if cells > 512 {
            big.push(si);
            continue;
        }
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                for z in lo.2..=hi.2 {
                    grid.entry((x, y, z)).or_default().push(si);
                }
            }
        }
    }
    let on_seg = |p: Vec3, si: usize| -> bool {
        let (a, b) = segs[si];
        let d = b - a;
        let l2 = d.len_sq();
        let t = if l2 > 1e-30 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
        (a + d * t - p).len() <= eps
    };
    let mut vert_segs: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut used: HashSet<usize> = HashSet::default();
    for &(a, b) in edges {
        used.insert(a);
        used.insert(b);
    }
    for &vi in &used {
        let p = mesh.verts[vi];
        let mut hits: Vec<usize> = grid.get(&key(p)).map(|c| c.iter().copied().filter(|&si| on_seg(p, si)).collect()).unwrap_or_default();
        hits.extend(big.iter().copied().filter(|&si| on_seg(p, si)));
        if !hits.is_empty() {
            vert_segs.insert(vi, hits);
        }
    }
    let mut out: Vec<(usize, usize)> = edges
        .iter()
        .copied()
        .filter(|(a, b)| match (vert_segs.get(a), vert_segs.get(b)) {
            (Some(sa), Some(sb)) => sa.iter().any(|s| sb.contains(s)),
            _ => false,
        })
        .collect();
    out.sort_unstable();
    out
}
