//! Extended selection language shared by faces, edges and vertices.
//!
//! `selector.rs` holds the per-element predicates (`top`, `sharp`, `z>0.4`, ...) and the
//! `and` / `or` / `not` combinators. This module adds:
//! - [`VertSelector`]: vertex selections (`verts=` in the vertex tools).
//! - [`ExtSel`]: atoms that work on all three element kinds, many of them set-level (they need
//!   the whole selection or the mesh topology, not one element at a time): regions (`in_box`,
//!   `in_sphere`, `in_cyl`), `nearest`, `grow` / `shrink`, `linked`, edge `loop` / `ring`,
//!   region `boundary(...)` and `region(...)`, `nth` / `checker`, seeded `random`, `similar`,
//!   `mirrored`, shortest `path`, comparisons (`nsides=4`, `area>0.5`, `perim<2`,
//!   `length>0.3`, `valence=3`), `mat:name`, element-kind conversions `faces(...)`,
//!   `edges(...)`, `verts(...)`, and `normal:` / `dir:` for edges and vertices.
//!
//! Selections containing an [`ExtSel`] are evaluated as masks over all elements (see
//! [`face_mask`], [`edge_mask`], [`vert_mask`]); plain selectors keep their old per-element path.

use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::{edge_key, PolyMesh};
use crate::selector::{parse_combined, Combinable, EdgeSelector, FaceSelector};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use crate::hash::HashMap;
use std::collections::{BinaryHeap, VecDeque};

/// Element kind a selection is evaluated for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Face,
    Edge,
    Vert,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::Edge => "edge",
            Self::Vert => "vertex",
        }
    }
}

/// A selection of the context kind, used as the argument of set-level atoms.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SelArg {
    Face(FaceSelector),
    Edge(EdgeSelector),
    Vert(VertSelector),
}

impl SelArg {
    fn parse(s: &str, kind: Kind) -> Result<Self, String> {
        Ok(match kind {
            Kind::Face => Self::Face(FaceSelector::parse_simple(s)?),
            Kind::Edge => Self::Edge(EdgeSelector::parse_simple(s)?),
            Kind::Vert => Self::Vert(VertSelector::parse_simple(s)?),
        })
    }
    fn kind(&self) -> Kind {
        match self {
            Self::Face(_) => Kind::Face,
            Self::Edge(_) => Kind::Edge,
            Self::Vert(_) => Kind::Vert,
        }
    }
    fn mask(&self, t: &Topo) -> Vec<bool> {
        match self {
            Self::Face(s) => face_mask(s, t),
            Self::Edge(s) => edge_mask(s, t),
            Self::Vert(s) => vert_mask(s, t),
        }
    }
}

/// A seed: a point (the nearest element is used) or a selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Seed {
    Point(Vec3),
    Sel(SelArg),
}

impl Seed {
    fn parse(s: &str, kind: Kind) -> Result<Self, String> {
        let s = s.trim();
        if s.starts_with('(') {
            if let Ok(p) = parse_point(s) {
                return Ok(Self::Point(p));
            }
        }
        Ok(Self::Sel(SelArg::parse(s, kind)?))
    }
    fn mask(&self, t: &Topo, kind: Kind) -> Vec<bool> {
        match self {
            Self::Point(p) => {
                let mut m = vec![false; t.count(kind)];
                if let Some(i) = t.nearest(kind, *p) {
                    m[i] = true;
                }
                m
            }
            Self::Sel(s) => convert(t, s.kind(), &s.mask(t), kind),
        }
    }
}

/// A region of space; elements are tested at their centre (face centroid, edge midpoint,
/// vertex position).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Region {
    Box { min: Vec3, max: Vec3 },
    Sphere { c: Vec3, r: f64 },
    /// Infinite cylinder about an axis through `c` (Z unless given), or a finite one from `a`
    /// to `b` when `finite`.
    Cyl { a: Vec3, b: Vec3, r: f64, finite: bool },
    /// Polygon in the XY plane, seen from the top (a lasso).
    Poly(Vec<(f64, f64)>),
}

impl Region {
    pub fn contains(&self, p: Vec3) -> bool {
        const E: f64 = 1e-9;
        match *self {
            Self::Box { min, max } => {
                p.x >= min.x - E && p.x <= max.x + E && p.y >= min.y - E && p.y <= max.y + E && p.z >= min.z - E && p.z <= max.z + E
            }
            Self::Sphere { c, r } => (p - c).len() <= r + E,
            Self::Cyl { a, b, r, finite } => {
                let ax = b - a;
                let l2 = ax.len_sq();
                let t = (p - a).dot(ax) / l2;
                if finite && !(-E..=1.0 + E).contains(&t) {
                    return false;
                }
                (p - (a + ax * t)).len() <= r + E
            }
            Self::Poly(ref pts) => {
                let n = pts.len();
                let mut inside = false;
                let mut j = n - 1;
                for i in 0..n {
                    let (xi, yi) = pts[i];
                    let (xj, yj) = pts[j];
                    if (yi > p.y) != (yj > p.y) && p.x < (xj - xi) * (p.y - yi) / (yj - yi) + xi {
                        inside = !inside;
                    }
                    j = i;
                }
                inside
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metric {
    /// Corners of a face.
    Sides,
    Area,
    Perim,
    /// Edge length.
    Length,
    /// Edges at a vertex.
    Valence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Gt,
    Lt,
    Ge,
    Le,
    /// Not equal (`nsides!=4`, Blender's Not Equal To).
    Ne,
}

impl CmpOp {
    fn test(self, a: f64, b: f64) -> bool {
        let e = 1e-9 * b.abs().fmax(1.0);
        match self {
            Self::Eq => (a - b).abs() <= e,
            Self::Gt => a > b,
            Self::Lt => a < b,
            Self::Ge => a >= b - e,
            Self::Le => a <= b + e,
            Self::Ne => (a - b).abs() > e,
        }
    }
}

/// Property compared by `similar(seed, what, tol)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Similar {
    Normal,
    /// Same plane: normal within the tolerance (degrees) and on the seed's plane.
    Coplanar,
    Dir,
    Area,
    Perim,
    Sides,
    Length,
    Material,
    Valence,
    /// Faces around an edge or a vertex (Blender's Amount of Faces Around an Edge / Adjacent Faces).
    Faces,
    /// Angle between the two faces of an edge (degrees; edges with exactly two faces).
    FaceAngle,
    /// Edge crease (`crease_edge`) or vertex crease (`crease_vert`).
    Crease,
    /// Edge bevel weight (`bevel_weight_edge`).
    Bevel,
    /// Seam mark (same state as the seeds; both states among the seeds select all).
    Seam,
    /// Sharp mark.
    Sharp,
    /// Vertex groups in which a seed vertex has a weight > 0.
    Groups,
}

/// How `similar` compares a numeric property with the seeds (Blender's Compare: Equal,
/// Greater, Less).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SimCmp {
    #[default]
    Equal,
    Greater,
    Less,
}

/// Edge marks that stop `linked`, `loop` and `ring` walks (Blender's Delimit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delimit {
    pub seam: bool,
    pub sharp: bool,
    /// Faces with opposite winding (Blender's Delimit Normal: non-contiguous edges).
    pub normal: bool,
    /// UV seams: the two faces' UVs differ along the edge.
    pub uv: bool,
    /// Different materials (`ring` only; `linked` keeps its own flag).
    pub mat: bool,
    /// Edge loops along open edges stop at a vertex with more than three edges (Blender's Inner
    /// Corners, off by default).
    #[serde(default)]
    pub inner_corners: bool,
    /// Edge loops along open edges stop at a two-edge corner (Blender's Outer Corners, on by
    /// default).
    #[serde(default = "yes")]
    pub outer_corners: bool,
    /// Edge loops along open edges stop where an n-gon's free rim meets other open edges; edge
    /// rings cross quads only, not even-sided n-gons (Blender's N-Gons, on by default).
    #[serde(default = "yes")]
    pub ngons: bool,
}

fn yes() -> bool {
    true
}

impl Default for Delimit {
    /// No marks; Blender's default Outer Corners and N-Gons switches on.
    fn default() -> Self {
        Self { seam: false, sharp: false, normal: false, uv: false, mat: false, inner_corners: false, outer_corners: true, ngons: true }
    }
}

impl Delimit {
    fn any(&self) -> bool {
        self.seam || self.sharp || self.normal || self.uv || self.mat
    }
}

/// Extended selector atom (works for faces, edges and vertices).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExtSel {
    Region(Region),
    Nearest(Vec3),
    /// Blender's Select More: `steps` times; the bool is Face Step (faces through shared
    /// vertices, vertices and edges through shared faces) or, when false, through shared edges.
    Grow(SelArg, usize, bool),
    /// Blender's Select Less, with the same Face Step switch.
    Shrink(SelArg, usize, bool),
    Linked {
        seed: Seed,
        delimit_deg: Option<f64>,
        /// Stop at faces with a different material (Blender's Delimit: Material).
        #[serde(default)]
        delimit_mat: bool,
        /// Stop at seam, sharp, non-contiguous (normal) or UV-seam edges (Blender's Delimit).
        #[serde(default)]
        delimit: Delimit,
    },
    Loop(Seed, Delimit),
    Ring(Seed, Delimit),
    /// Boundary loop of a face region.
    Boundary(Box<FaceSelector>),
    /// Blender's Select Similar Region: the selected faces plus every region elsewhere with the
    /// same topology as one of their connected groups; fewer than two faces select nothing new.
    SimilarRegion(SelArg),
    /// Faces enclosed by edges (all components but the largest), e.g. inside an edge loop; with
    /// the bool (Blender's Select Bigger) the largest component instead.
    Inside(Box<EdgeSelector>, bool),
    /// Blender's Checker Deselect: in a period of `n` (breadth-first steps from the start
    /// element), the last `keep` are kept: kept when `(offset + depth) % n >= n - keep`.
    Nth {
        sel: SelArg,
        n: usize,
        offset: usize,
        #[serde(default)]
        keep: usize,
        #[serde(default)]
        start: Option<Vec3>,
    },
    Random { sel: SelArg, ratio: f64, seed: u64 },
    Similar {
        seed: Seed,
        what: Similar,
        tol: f64,
        #[serde(default)]
        cmp: SimCmp,
    },
    /// Blender's Side of Active: elements on the positive (`sign` 1) or negative (-1) side of a
    /// point along an axis, or level with it (0), within `tol`.
    /// `dir` replaces the axis letter with any direction (Blender's orientation matrices).
    Side {
        at: Vec3,
        axis: char,
        sign: i8,
        tol: f64,
        #[serde(default)]
        dir: Option<Vec3>,
    },
    /// Faces whose every edge has more than two faces (Blender's Interior Faces).
    Interior,
    /// Loose geometry: vertices in no face, faces sharing no edge with another face.
    Loose,
    /// Vertices with zero weight in every vertex group (Blender's Ungrouped Vertices).
    Ungrouped,
    /// Mirror across the planes of `axes` in turn (x, y, z order); `extend` keeps the
    /// selection at each step (Blender's Select Mirror).
    Mirrored { sel: SelArg, axes: [bool; 3], extend: bool },
    /// Blender's Pick Shortest Path between the elements nearest two points.
    Path { a: Vec3, b: Vec3, topology: bool, fill: bool, face_step: bool },
    /// Blender's Select All by Trait > Pole Count: vertices whose edge count compares with `n`
    /// (edges / faces: those around them).
    Poles { n: usize, op: CmpOp, exclude_nonmanifold: bool },
    Cmp { metric: Metric, op: CmpOp, val: f64 },
    Material(String),
    /// Elements of another kind converted to the context kind (`faces(...)`, `edges(...)`,
    /// `verts(...)`).
    Convert(SelArg),
    /// Edge or vertex normal within a tolerance (face normals use `FaceSelector::Normal`).
    Normal { dir: Vec3, tol_deg: f64 },
    /// Edge direction (either sense) within a tolerance.
    Dir { dir: Vec3, tol_deg: f64 },
    /// Stored attribute test (`attr:name>0.5`, `vg:name`): the layer's value converted to the
    /// element kind; vectors and colours compare by length; no comparison means non-zero.
    Attr { name: String, test: Option<(CmpOp, f64)> },
    /// Blender's Select Non Manifold: boundary edges (one face), multiple-face edges (three or
    /// more), non-contiguous edges (two faces with opposite winding) and, for vertices,
    /// non-manifold vertices (bow ties, cone tips); faces with such an edge. Empty on a valid
    /// solid; the open boundary of a surface.
    NonManifold { boundary: bool, multi_face: bool, non_contiguous: bool, verts: bool },
}

// ---------------------------------------------------------------------------------------------
// Vertex selector
// ---------------------------------------------------------------------------------------------

/// Vertex selection. Face-selector words (`top`, `sides`, `tag:cap`, ...) select the vertices of
/// the matching faces; `x>0.4`-style tests, `max_z` ... `min_y` and `normal:` test the vertex itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum VertSelector {
    All,
    CoordGt { axis: char, val: f64 },
    CoordLt { axis: char, val: f64 },
    /// Vertices on the bounding-box extreme along an axis (`max_z`, `min_x`, ...).
    Extreme { axis: char, max: bool },
    /// Vertices of the faces a face selector matches.
    OfFaces(FaceSelector),
    Ext(Box<ExtSel>),
    And(Box<VertSelector>, Box<VertSelector>),
    Or(Box<VertSelector>, Box<VertSelector>),
    Not(Box<VertSelector>),
}

impl Combinable for VertSelector {
    fn atom(s: &str) -> Result<Self, String> {
        VertSelector::parse_atom(s)
    }
    fn and(a: Self, b: Self) -> Self {
        Self::And(Box::new(a), Box::new(b))
    }
    fn or(a: Self, b: Self) -> Self {
        Self::Or(Box::new(a), Box::new(b))
    }
    fn not(a: Self) -> Self {
        Self::Not(Box::new(a))
    }
}

impl VertSelector {
    /// Parse a vertex selector (atoms combined with `and` / `or` / `not` / parentheses).
    pub fn parse_simple(s: &str) -> Result<Self, String> {
        parse_combined::<Self>(s)
    }

    fn parse_atom(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if let Some(r) = parse_ext_atom(s, Kind::Vert) {
            return r.map(|e| Self::Ext(Box::new(e)));
        }
        if let Some(r) = crate::selector::parse_coord_test_pub(s) {
            let (axis, gt, val) = r?;
            return Ok(if gt { Self::CoordGt { axis, val } } else { Self::CoordLt { axis, val } });
        }
        let lower = s.to_ascii_lowercase();
        match lower.as_str() {
            "all" | "*" => return Ok(Self::All),
            "max_x" | "min_x" | "max_y" | "min_y" | "max_z" | "min_z" => {
                let axis = lower.chars().last().unwrap_or('z');
                return Ok(Self::Extreme { axis, max: lower.starts_with("max") });
            }
            _ => {}
        }
        Ok(Self::OfFaces(FaceSelector::parse_simple(s)?))
    }

    /// Selected vertex indices, ascending.
    pub fn select(&self, mesh: &PolyMesh) -> Vec<usize> {
        let t = Topo::new(mesh);
        let m = vert_mask(self, &t);
        (0..m.len()).filter(|&i| m[i]).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Topology cache
// ---------------------------------------------------------------------------------------------

/// Mesh topology for set-level selection: sorted unique edges, incidences and normals.
pub struct Topo<'a> {
    pub mesh: &'a PolyMesh,
    pub bb: Aabb,
    pub edges: Vec<(usize, usize)>,
    pub edge_faces: Vec<SmallVec<[usize; 2]>>,
    pub vert_edges: Vec<SmallVec<[usize; 6]>>,
    pub vert_faces: Vec<SmallVec<[usize; 6]>>,
    pub face_edges: Vec<SmallVec<[usize; 4]>>,
    pub face_normals: Vec<Vec3>,
    edge_idx: HashMap<(usize, usize), usize>,
}

impl<'a> Topo<'a> {
    pub fn new(mesh: &'a PolyMesh) -> Self {
        let nv = mesh.verts.len();
        let mut keys: Vec<(usize, usize)> = Vec::with_capacity(mesh.faces.len() * 2);
        for f in &mesh.faces {
            let k = f.verts.len();
            for i in 0..k {
                let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
                if u != v {
                    keys.push(edge_key(u, v));
                }
            }
        }
        keys.sort_unstable();
        keys.dedup();
        let edge_idx: HashMap<(usize, usize), usize> = keys.iter().enumerate().map(|(i, &k)| (k, i)).collect();
        let mut edge_faces = vec![SmallVec::new(); keys.len()];
        let mut face_edges = Vec::with_capacity(mesh.faces.len());
        let mut vert_faces = vec![SmallVec::new(); nv];
        for (fi, f) in mesh.faces.iter().enumerate() {
            let k = f.verts.len();
            let mut fe: SmallVec<[usize; 4]> = SmallVec::new();
            for i in 0..k {
                let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
                if u == v {
                    continue;
                }
                if let Some(&ei) = edge_idx.get(&edge_key(u, v)) {
                    edge_faces[ei].push(fi);
                    fe.push(ei);
                }
                let vf: &mut SmallVec<[usize; 6]> = &mut vert_faces[f.verts[i]];
                if vf.last() != Some(&fi) {
                    vf.push(fi);
                }
            }
            face_edges.push(fe);
        }
        let mut vert_edges = vec![SmallVec::new(); nv];
        for (ei, &(u, v)) in keys.iter().enumerate() {
            vert_edges[u].push(ei);
            vert_edges[v].push(ei);
        }
        let face_normals = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
        Self { mesh, bb: mesh.aabb(), edges: keys, edge_faces, vert_edges, vert_faces, face_edges, face_normals, edge_idx }
    }

    pub fn count(&self, kind: Kind) -> usize {
        match kind {
            Kind::Face => self.mesh.faces.len(),
            Kind::Edge => self.edges.len(),
            Kind::Vert => self.mesh.verts.len(),
        }
    }

    pub fn edge_index(&self, u: usize, v: usize) -> Option<usize> {
        self.edge_idx.get(&edge_key(u, v)).copied()
    }

    /// Centre of an element: face centroid, edge midpoint or vertex position.
    pub fn pos(&self, kind: Kind, i: usize) -> Vec3 {
        match kind {
            Kind::Face => self.mesh.face_centroid(i),
            Kind::Edge => {
                let (u, v) = self.edges[i];
                (self.mesh.verts[u] + self.mesh.verts[v]) * 0.5
            }
            Kind::Vert => self.mesh.verts[i],
        }
    }

    fn edge_normal(&self, ei: usize) -> Vec3 {
        let mut s = Vec3::ZERO;
        for &f in &self.edge_faces[ei] {
            s += self.face_normals[f];
        }
        s.normalized()
    }

    fn vert_normal(&self, vi: usize) -> Vec3 {
        let mut s = Vec3::ZERO;
        for &f in &self.vert_faces[vi] {
            let fv = &self.mesh.faces[f].verts;
            let k = fv.len();
            if let Some(c) = fv.iter().position(|&x| x == vi) {
                let p = self.mesh.verts[vi];
                let a = (self.mesh.verts[fv[(c + k - 1) % k]] - p).normalized();
                let b = (self.mesh.verts[fv[(c + 1) % k]] - p).normalized();
                s += self.face_normals[f] * a.dot(b).clamp(-1.0, 1.0).facos();
            }
        }
        s.normalized()
    }

    fn edge_len(&self, ei: usize) -> f64 {
        let (u, v) = self.edges[ei];
        (self.mesh.verts[u] - self.mesh.verts[v]).len()
    }

    fn face_perim(&self, fi: usize) -> f64 {
        let fv = &self.mesh.faces[fi].verts;
        let k = fv.len();
        (0..k).map(|i| (self.mesh.verts[fv[i]] - self.mesh.verts[fv[(i + 1) % k]]).len()).sum()
    }

    /// Element closest to a point (true distance to the face polygon or edge segment).
    pub fn nearest(&self, kind: Kind, p: Vec3) -> Option<usize> {
        let n = self.count(kind);
        let mut best: Option<(f64, usize)> = None;
        for i in 0..n {
            let d = match kind {
                Kind::Vert => {
                    if self.vert_faces[i].is_empty() {
                        continue;
                    }
                    (self.mesh.verts[i] - p).len_sq()
                }
                Kind::Edge => {
                    let (u, v) = self.edges[i];
                    seg_dist_sq(p, self.mesh.verts[u], self.mesh.verts[v])
                }
                Kind::Face => {
                    let mut d = f64::INFINITY;
                    for [a, b, c] in self.mesh.triangulate_face(i) {
                        d = d.fmin(tri_dist_sq(p, self.mesh.verts[a], self.mesh.verts[b], self.mesh.verts[c]));
                    }
                    d
                }
            };
            if best.is_none_or(|(bd, _)| d < bd - 1e-15) {
                best = Some((d, i));
            }
        }
        best.map(|b| b.1)
    }

    /// Neighbours used by grow / shrink / nth: faces sharing a vertex, edges sharing a vertex,
    /// vertices sharing an edge.
    fn neighbours(&self, kind: Kind, i: usize, out: &mut Vec<usize>) {
        out.clear();
        match kind {
            Kind::Vert => {
                for &e in &self.vert_edges[i] {
                    let (u, v) = self.edges[e];
                    out.push(if u == i { v } else { u });
                }
            }
            Kind::Edge => {
                let (u, v) = self.edges[i];
                for &e in self.vert_edges[u].iter().chain(self.vert_edges[v].iter()) {
                    if e != i {
                        out.push(e);
                    }
                }
            }
            Kind::Face => {
                for &v in &self.mesh.faces[i].verts {
                    for &f in &self.vert_faces[v] {
                        if f != i {
                            out.push(f);
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Neighbours through shared edges only (faces) for walks that should follow the surface.
    fn edge_neighbours(&self, kind: Kind, i: usize, out: &mut Vec<usize>) {
        if kind != Kind::Face {
            return self.neighbours(kind, i, out);
        }
        out.clear();
        for &e in &self.face_edges[i] {
            for &f in &self.edge_faces[e] {
                if f != i {
                    out.push(f);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
    }
}

fn seg_dist_sq(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).len_sq()
}

fn tri_dist_sq(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let n = (b - a).cross(c - a);
    let n2 = n.len_sq();
    if n2 > 1e-300 {
        let d = (p - a).dot(n) / n2;
        let q = p - n * d;
        let inside = (b - a).cross(q - a).dot(n) >= 0.0 && (c - b).cross(q - b).dot(n) >= 0.0 && (a - c).cross(q - c).dot(n) >= 0.0;
        if inside {
            return (p - q).len_sq();
        }
    }
    seg_dist_sq(p, a, b).fmin(seg_dist_sq(p, b, c)).fmin(seg_dist_sq(p, c, a))
}

// ---------------------------------------------------------------------------------------------
// Masks
// ---------------------------------------------------------------------------------------------

fn and_masks(mut a: Vec<bool>, b: &[bool]) -> Vec<bool> {
    a.iter_mut().zip(b).for_each(|(x, y)| *x = *x && *y);
    a
}
fn or_masks(mut a: Vec<bool>, b: &[bool]) -> Vec<bool> {
    a.iter_mut().zip(b).for_each(|(x, y)| *x = *x || *y);
    a
}
fn not_mask(mut a: Vec<bool>) -> Vec<bool> {
    a.iter_mut().for_each(|x| *x = !*x);
    a
}

/// True when a face selector needs mask evaluation (contains an extended atom).
pub fn face_has_ext(s: &FaceSelector) -> bool {
    match s {
        FaceSelector::Ext(_) => true,
        FaceSelector::And(a, b) | FaceSelector::Or(a, b) => face_has_ext(a) || face_has_ext(b),
        FaceSelector::Not(a) => face_has_ext(a),
        _ => false,
    }
}

/// True when an edge selector needs mask evaluation.
pub fn edge_has_ext(s: &EdgeSelector) -> bool {
    match s {
        EdgeSelector::Ext(_) => true,
        EdgeSelector::And(a, b) | EdgeSelector::Or(a, b) => edge_has_ext(a) || edge_has_ext(b),
        EdgeSelector::Not(a) => edge_has_ext(a),
        EdgeSelector::OnFaces(f) => face_has_ext(f),
        EdgeSelector::Between(a, b) => face_has_ext(a) || face_has_ext(b),
        _ => false,
    }
}

pub fn face_mask(s: &FaceSelector, t: &Topo) -> Vec<bool> {
    match s {
        FaceSelector::And(a, b) => and_masks(face_mask(a, t), &face_mask(b, t)),
        FaceSelector::Or(a, b) => or_masks(face_mask(a, t), &face_mask(b, t)),
        FaceSelector::Not(a) => not_mask(face_mask(a, t)),
        FaceSelector::Ext(e) => ext_mask(e, t, Kind::Face),
        leaf => (0..t.mesh.faces.len()).map(|fi| leaf.matches(t.mesh, fi, t.bb.min, t.bb.max, 1e-4)).collect(),
    }
}

pub fn edge_mask(s: &EdgeSelector, t: &Topo) -> Vec<bool> {
    match s {
        EdgeSelector::And(a, b) => and_masks(edge_mask(a, t), &edge_mask(b, t)),
        EdgeSelector::Or(a, b) => or_masks(edge_mask(a, t), &edge_mask(b, t)),
        EdgeSelector::Not(a) => not_mask(edge_mask(a, t)),
        EdgeSelector::Ext(e) => ext_mask(e, t, Kind::Edge),
        EdgeSelector::OnFaces(fs) => {
            let fm = face_mask(fs, t);
            t.edge_faces.iter().map(|fs| fs.iter().any(|&f| fm[f])).collect()
        }
        EdgeSelector::Between(a, b) => {
            let (ma, mb) = (face_mask(a, t), face_mask(b, t));
            t.edge_faces.iter().map(|fs| fs.iter().any(|&f| ma[f]) && fs.iter().any(|&f| mb[f])).collect()
        }
        leaf => t
            .edges
            .iter()
            .enumerate()
            .map(|(ei, &(u, v))| leaf.matches(t.mesh, u, v, &t.edge_faces[ei], t.bb.min, t.bb.max, 1e-3))
            .collect(),
    }
}

pub fn vert_mask(s: &VertSelector, t: &Topo) -> Vec<bool> {
    let nv = t.mesh.verts.len();
    let used = |v: usize| !t.vert_faces[v].is_empty();
    match s {
        VertSelector::All => (0..nv).map(used).collect(),
        VertSelector::CoordGt { axis, val } => (0..nv).map(|v| used(v) && comp(t.mesh.verts[v], *axis) > *val).collect(),
        VertSelector::CoordLt { axis, val } => (0..nv).map(|v| used(v) && comp(t.mesh.verts[v], *axis) < *val).collect(),
        VertSelector::Extreme { axis, max } => {
            let target = if *max { comp(t.bb.max, *axis) } else { comp(t.bb.min, *axis) };
            (0..nv).map(|v| used(v) && (comp(t.mesh.verts[v], *axis) - target).abs() < 1e-3).collect()
        }
        VertSelector::OfFaces(fs) => convert(t, Kind::Face, &face_mask(fs, t), Kind::Vert),
        VertSelector::Ext(e) => ext_mask(e, t, Kind::Vert),
        VertSelector::And(a, b) => and_masks(vert_mask(a, t), &vert_mask(b, t)),
        VertSelector::Or(a, b) => or_masks(vert_mask(a, t), &vert_mask(b, t)),
        VertSelector::Not(a) => {
            let m = not_mask(vert_mask(a, t));
            (0..nv).map(|v| m[v] && used(v)).collect()
        }
    }
}

fn comp(p: Vec3, axis: char) -> f64 {
    match axis {
        'x' => p.x,
        'y' => p.y,
        _ => p.z,
    }
}

/// Convert a mask between element kinds. Going down (faces to edges or vertices, edges to
/// vertices) keeps every part of a selected element; going up keeps elements whose vertices
/// (or edges) are all selected, as Blender does when switching select mode.
pub fn convert(t: &Topo, from: Kind, m: &[bool], to: Kind) -> Vec<bool> {
    if from == to {
        return m.to_vec();
    }
    let mut out = vec![false; t.count(to)];
    match (from, to) {
        (Kind::Face, Kind::Edge) => {
            for (fi, fe) in t.face_edges.iter().enumerate() {
                if m[fi] {
                    fe.iter().for_each(|&e| out[e] = true);
                }
            }
        }
        (Kind::Face, Kind::Vert) => {
            for (fi, f) in t.mesh.faces.iter().enumerate() {
                if m[fi] {
                    f.verts.iter().for_each(|&v| out[v] = true);
                }
            }
        }
        (Kind::Edge, Kind::Vert) => {
            for (ei, &(u, v)) in t.edges.iter().enumerate() {
                if m[ei] {
                    out[u] = true;
                    out[v] = true;
                }
            }
        }
        (Kind::Vert, Kind::Edge) => {
            for (ei, &(u, v)) in t.edges.iter().enumerate() {
                out[ei] = m[u] && m[v];
            }
        }
        (Kind::Vert, Kind::Face) => {
            for (fi, f) in t.mesh.faces.iter().enumerate() {
                out[fi] = !f.verts.is_empty() && f.verts.iter().all(|&v| m[v]);
            }
        }
        (Kind::Edge, Kind::Face) => {
            for (fi, fe) in t.face_edges.iter().enumerate() {
                out[fi] = !fe.is_empty() && fe.iter().all(|&e| m[e]);
            }
        }
        _ => {}
    }
    out
}

/// Evaluate an extended atom for elements of `kind`.
pub fn ext_mask(e: &ExtSel, t: &Topo, kind: Kind) -> Vec<bool> {
    let n = t.count(kind);
    match e {
        ExtSel::Region(r) => (0..n).map(|i| alive(t, kind, i) && r.contains(t.pos(kind, i))).collect(),
        ExtSel::Nearest(p) => {
            let mut m = vec![false; n];
            if let Some(i) = t.nearest(kind, *p) {
                m[i] = true;
            }
            m
        }
        ExtSel::Grow(s, steps, face_step) | ExtSel::Shrink(s, steps, face_step) => {
            let shrink = matches!(e, ExtSel::Shrink(..));
            let mut m = convert(t, s.kind(), &s.mask(t), kind);
            for _ in 0..*steps {
                m = region_step(t, kind, &m, shrink, *face_step);
            }
            m
        }
        ExtSel::Linked { seed, delimit_deg, delimit_mat, delimit } => {
            let seeds = linked_seed_faces(t, kind, &seed.mask(t, kind), delimit);
            let comp = linked_faces(t, &seeds, *delimit_deg, *delimit_mat, delimit);
            convert(t, Kind::Face, &comp, kind)
        }
        ExtSel::Loop(seed, delimit) => {
            let seeds = seed.mask(t, Kind::Edge);
            let lp = edge_loops(t, &seeds, delimit);
            match kind {
                Kind::Face => {
                    let mut m = vec![false; n];
                    for (ei, on) in lp.iter().enumerate() {
                        if *on {
                            t.edge_faces[ei].iter().for_each(|&f| m[f] = true);
                        }
                    }
                    m
                }
                _ => convert(t, Kind::Edge, &lp, kind),
            }
        }
        ExtSel::Ring(seed, delimit) => {
            let seeds = seed.mask(t, Kind::Edge);
            match kind {
                // Blender's face loop crosses quads only.
                Kind::Face => edge_rings(t, &seeds, &Delimit { ngons: true, ..*delimit }).1,
                _ => convert(t, Kind::Edge, &edge_rings(t, &seeds, delimit).0, kind),
            }
        }
        ExtSel::SimilarRegion(s) => {
            let fm = convert(t, s.kind(), &s.mask(t), Kind::Face);
            let m = crate::region_match::similar_regions(t.mesh, &fm).unwrap_or(fm);
            convert(t, Kind::Face, &m, kind)
        }
        ExtSel::Boundary(fs) => {
            let fm = face_mask(fs, t);
            let be: Vec<bool> = t
                .edge_faces
                .iter()
                .map(|f| f.iter().filter(|&&x| fm[x]).count() == 1 && f.iter().any(|&x| !fm[x]) || (f.len() == 1 && fm[f[0]]))
                .collect();
            match kind {
                Kind::Face => (0..n).map(|fi| fm[fi] && t.face_edges[fi].iter().any(|&e| be[e])).collect(),
                _ => convert(t, Kind::Edge, &be, kind),
            }
        }
        ExtSel::Inside(es, bigger) => {
            let em = edge_mask(es, t);
            let fm = inside_faces(t, &em, *bigger);
            convert(t, Kind::Face, &fm, kind)
        }
        ExtSel::Nth { sel, n: step, offset, keep, start } => {
            let m = convert(t, sel.kind(), &sel.mask(t), kind);
            let depth = bfs_depth(t, kind, &m, *start);
            let keep = (*keep).max(1).min(*step);
            (0..n).map(|i| m[i] && (*offset + depth[i]) % *step >= *step - keep).collect()
        }
        ExtSel::Random { sel, ratio, seed } => {
            // Blender's Select Random: exactly floor(count * ratio) elements (computed in single
            // precision, as Blender does), chosen by a seeded shuffle keyed on position so the
            // pick does not depend on element order.
            let m = convert(t, sel.kind(), &sel.mask(t), kind);
            let scale = t.bb.size().len().fmax(1e-12);
            let mut keyed: Vec<(u64, usize)> = (0..n)
                .filter(|&i| m[i])
                .map(|i| {
                    let p = (t.pos(kind, i) - t.bb.min) / scale;
                    let q = |x: f64| (x * 1e7).round() as i64 as u64;
                    (splitmix(seed ^ splitmix(q(p.x) ^ splitmix(q(p.y) ^ splitmix(q(p.z) ^ kind as u64)))), i)
                })
                .collect();
            let count = ((keyed.len() as f32) * (*ratio as f32)) as usize;
            keyed.sort_unstable();
            let mut out = vec![false; n];
            keyed.iter().take(count.min(keyed.len())).for_each(|&(_, i)| out[i] = true);
            out
        }
        ExtSel::Similar { seed, what, tol, cmp } => {
            let sm = seed.mask(t, kind);
            similar_mask(t, kind, &sm, *what, *tol, *cmp)
        }
        ExtSel::Side { at, axis, sign, tol, dir } => {
            // Vertices are tested; an edge or face is on the side when all its vertices are
            // (Blender's Select Side of Active). `dir` replaces the axis for other orientations.
            let coord = |p: Vec3| match dir {
                Some(d) => p.dot(*d),
                None => comp(p, *axis),
            };
            let a = coord(*at);
            let nv = t.count(Kind::Vert);
            let vm: Vec<bool> = (0..nv)
                .map(|i| {
                    let d = coord(t.pos(Kind::Vert, i)) - a;
                    alive(t, Kind::Vert, i)
                        && match sign {
                            1 => d >= -tol,
                            -1 => d <= *tol,
                            _ => d.abs() <= *tol,
                        }
                })
                .collect();
            let m = convert(t, Kind::Vert, &vm, kind);
            (0..n).map(|i| m[i] && alive(t, kind, i)).collect()
        }
        ExtSel::Interior => {
            let fm: Vec<bool> = t.face_edges.iter().map(|fe| !fe.is_empty() && fe.iter().all(|&e| t.edge_faces[e].len() > 2)).collect();
            convert(t, Kind::Face, &fm, kind)
        }
        ExtSel::Loose => match kind {
            Kind::Vert => (0..n).map(|v| t.vert_faces[v].is_empty() && t.vert_edges[v].is_empty()).collect(),
            Kind::Edge => (0..n).map(|e| t.edge_faces[e].is_empty()).collect(),
            Kind::Face => t.face_edges.iter().map(|fe| fe.iter().all(|&e| t.edge_faces[e].len() == 1)).collect(),
        },
        ExtSel::Ungrouped => {
            // Blender: vertices in no group (a weight-0 member is in its group).
            let groups: Vec<Vec<bool>> =
                crate::attributes::vertex_groups(t.mesh).iter().filter_map(|g| crate::vgroups::members(t.mesh, g)).collect();
            let vm: Vec<bool> = (0..t.mesh.verts.len())
                .map(|v| alive(t, Kind::Vert, v) && groups.iter().all(|w| !w.get(v).copied().unwrap_or(false)))
                .collect();
            convert(t, Kind::Vert, &vm, kind)
        }
        ExtSel::Mirrored { sel, axes, extend } => {
            let mut m = convert(t, sel.kind(), &sel.mask(t), kind);
            for (k, axis) in ['x', 'y', 'z'].into_iter().enumerate() {
                if axes[k] {
                    let mm = mirror_mask(t, kind, &m, axis);
                    m = if *extend { or_masks(m, &mm) } else { mm };
                }
            }
            m
        }
        ExtSel::Path { a, b, topology, fill, face_step } => {
            if kind == Kind::Face {
                let (Some(fa), Some(fb)) = (t.nearest(Kind::Face, *a), t.nearest(Kind::Face, *b)) else { return vec![false; n] };
                return if *fill { path_region(t, Kind::Face, fa, fb) } else { face_path(t, fa, fb, *topology, *face_step) };
            }
            let (Some(s), Some(g)) = (t.nearest(Kind::Vert, *a), t.nearest(Kind::Vert, *b)) else { return vec![false; n] };
            if *fill {
                let vm = path_region(t, Kind::Vert, s, g);
                return convert(t, Kind::Vert, &vm, kind);
            }
            let Some(path) = shortest_path(t, s, g, *topology, *face_step) else { return vec![false; n] };
            let mut vm = vec![false; t.mesh.verts.len()];
            path.iter().for_each(|&v| vm[v] = true);
            if kind == Kind::Vert {
                return vm;
            }
            let mut em = vec![false; t.edges.len()];
            for w in path.windows(2) {
                if let Some(e) = t.edge_index(w[0], w[1]) {
                    em[e] = true;
                }
            }
            em
        }
        ExtSel::Poles { n: count, op, exclude_nonmanifold } => {
            let vm: Vec<bool> = (0..t.mesh.verts.len())
                .map(|v| {
                    alive(t, Kind::Vert, v)
                        && op.test(t.vert_edges[v].len() as f64, *count as f64)
                        && (!exclude_nonmanifold || (vert_is_manifold(t, v) && t.vert_edges[v].iter().all(|&e| is_manifold(t, e))))
                })
                .collect();
            match kind {
                Kind::Vert => vm,
                Kind::Edge => t.edges.iter().map(|&(u, v)| vm[u] || vm[v]).collect(),
                Kind::Face => t.mesh.faces.iter().map(|f| f.verts.iter().any(|&v| vm[v])).collect(),
            }
        }
        ExtSel::Cmp { metric, op, val } => {
            // Metrics are defined on one kind; other kinds take the elements touching a match
            // (down-conversion) or made of matches.
            let (mk, vals): (Kind, Vec<f64>) = match metric {
                Metric::Sides => (Kind::Face, t.mesh.faces.iter().map(|f| f.verts.len() as f64).collect()),
                Metric::Area => (Kind::Face, (0..t.mesh.faces.len()).map(|f| t.mesh.face_area(f)).collect()),
                Metric::Perim => (Kind::Face, (0..t.mesh.faces.len()).map(|f| t.face_perim(f)).collect()),
                Metric::Length => (Kind::Edge, (0..t.edges.len()).map(|e| t.edge_len(e)).collect()),
                Metric::Valence => (Kind::Vert, t.vert_edges.iter().map(|e| e.len() as f64).collect()),
            };
            let m: Vec<bool> = vals.iter().enumerate().map(|(i, &x)| alive(t, mk, i) && op.test(x, *val)).collect();
            convert(t, mk, &m, kind)
        }
        ExtSel::Material(name) => {
            let fm: Vec<bool> = t
                .mesh
                .faces
                .iter()
                .map(|f| {
                    if t.mesh.materials.is_empty() {
                        name.eq_ignore_ascii_case("default")
                    } else {
                        t.mesh.materials.get(f.mat_id as usize).is_some_and(|m| m.name.eq_ignore_ascii_case(name))
                    }
                })
                .collect();
            convert(t, Kind::Face, &fm, kind)
        }
        ExtSel::Convert(s) => convert(t, s.kind(), &s.mask(t), kind),
        ExtSel::NonManifold { boundary, multi_face, non_contiguous, verts } => {
            // Blender's Select Non-Manifold flags. Faces: those whose edges all are flagged (none
            // on an open grid; Blender refuses face mode).
            let em: Vec<bool> = (0..t.edges.len())
                .map(|e| {
                    let c = t.edge_faces[e].len();
                    (*boundary && c == 1) || (*multi_face && c > 2) || (*non_contiguous && c == 2 && !edge_contiguous(t, e))
                })
                .collect();
            match kind {
                Kind::Vert => {
                    let mut vm = convert(t, Kind::Edge, &em, Kind::Vert);
                    if *verts {
                        for (v, on) in vm.iter_mut().enumerate() {
                            if alive(t, Kind::Vert, v) && !vert_is_manifold(t, v) {
                                *on = true;
                            }
                        }
                    }
                    vm
                }
                _ => convert(t, Kind::Edge, &em, kind),
            }
        }
        ExtSel::Attr { name, test } => {
            use crate::attributes::{self as at, Domain};
            // A bare vertex-group test means membership (Blender: weight-0 members count).
            let members = if test.is_none() { at::layer(t.mesh, &at::members_name(name)) } else { None };
            let Some(l) = members.or_else(|| at::layer(t.mesh, name)) else { return vec![false; n] };
            let dom = match kind {
                Kind::Face => Domain::Face,
                Kind::Edge => Domain::Edge,
                Kind::Vert => Domain::Point,
            };
            let vals = at::adapt(t.mesh, l, dom);
            let c = l.comps();
            (0..n)
                .map(|i| {
                    if !alive(t, kind, i) || (i + 1) * c > vals.len() {
                        return false;
                    }
                    let v = if c == 1 { vals[i] as f64 } else { vals[i * c..i * c + 3].iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt() };
                    match test {
                        None => v != 0.0,
                        Some((op, val)) => op.test(v, *val),
                    }
                })
                .collect()
        }
        ExtSel::Normal { dir, tol_deg } => {
            let c = tol_deg.to_radians().fcos();
            (0..n)
                .map(|i| {
                    let nrm = match kind {
                        Kind::Face => t.face_normals[i],
                        Kind::Edge => t.edge_normal(i),
                        Kind::Vert => t.vert_normal(i),
                    };
                    nrm.len_sq() > 0.5 && nrm.dot(*dir) >= c - 1e-12
                })
                .collect()
        }
        ExtSel::Dir { dir, tol_deg } => {
            let c = tol_deg.to_radians().fcos();
            let em: Vec<bool> = t
                .edges
                .iter()
                .map(|&(u, v)| {
                    let d = (t.mesh.verts[v] - t.mesh.verts[u]).normalized();
                    d.len_sq() > 0.5 && d.dot(*dir).abs() >= c - 1e-12
                })
                .collect();
            convert(t, Kind::Edge, &em, kind)
        }
    }
}

fn alive(t: &Topo, kind: Kind, i: usize) -> bool {
    match kind {
        Kind::Vert => !t.vert_faces[i].is_empty(),
        _ => true,
    }
}

fn splitmix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// One step of Blender's Select More / Less (`bmo_region_extend`). Faces: through shared
/// vertices (`face_step`) or shared edges. Vertices and edges work on vertices as Blender does:
/// growing from each selected vertex that has an unselected edge (its edges, or with `face_step`
/// its faces); shrinking drops each selected vertex next to an unselected edge (with `face_step`:
/// an unselected face) together with its edges.
fn region_step(t: &Topo, kind: Kind, m: &[bool], shrink: bool, face_step: bool) -> Vec<bool> {
    if kind == Kind::Face {
        let mut out = m.to_vec();
        let mut nb = Vec::new();
        for i in (0..m.len()).filter(|&i| m[i]) {
            if face_step {
                t.neighbours(Kind::Face, i, &mut nb);
            } else {
                t.edge_neighbours(Kind::Face, i, &mut nb);
            }
            if shrink {
                if nb.iter().any(|&j| !m[j]) {
                    out[i] = false;
                }
            } else {
                nb.iter().for_each(|&j| out[j] = true);
            }
        }
        return out;
    }
    let (vsel, esel): (Vec<bool>, Vec<bool>) = match kind {
        Kind::Vert => (m.to_vec(), t.edges.iter().map(|&(u, v)| m[u] && m[v]).collect()),
        _ => (convert(t, Kind::Edge, m, Kind::Vert), m.to_vec()),
    };
    let fsel: Vec<bool> = t.face_edges.iter().map(|fe| !fe.is_empty() && fe.iter().all(|&e| esel[e])).collect();
    let (mut vo, mut eo) = (vsel.clone(), esel.clone());
    for v in (0..vsel.len()).filter(|&v| vsel[v]) {
        let open_edge = t.vert_edges[v].iter().any(|&e| !esel[e]);
        if shrink {
            let found = if face_step { t.vert_faces[v].iter().any(|&f| !fsel[f]) } else { open_edge };
            if found {
                vo[v] = false;
                t.vert_edges[v].iter().for_each(|&e| eo[e] = false);
            }
        } else if open_edge {
            if face_step {
                for &f in &t.vert_faces[v] {
                    t.face_edges[f].iter().for_each(|&e| eo[e] = true);
                    t.mesh.faces[f].verts.iter().for_each(|&w| vo[w] = true);
                }
            } else {
                for &e in &t.vert_edges[v] {
                    eo[e] = true;
                    let (a, b) = t.edges[e];
                    vo[a] = true;
                    vo[b] = true;
                }
            }
        }
    }
    if kind == Kind::Vert { vo } else { eo }
}

/// Edges with a mark of `kind`, by edge index.
fn edge_flags(t: &Topo, kind: crate::marks::EdgeMark) -> Vec<bool> {
    let set = crate::marks::edge_marks(t.mesh, kind);
    if set.is_empty() {
        return vec![false; t.edges.len()];
    }
    t.edges.iter().map(|e| set.contains(e)).collect()
}

/// Values of a float edge layer by edge index (`None` without the layer).
fn edge_layer(t: &Topo, name: &str) -> Option<Vec<f64>> {
    let vals = crate::attributes::edge_values(t.mesh, name)?;
    Some(t.edges.iter().map(|e| vals.get(e).copied().unwrap_or(0.0)).collect())
}

/// Position of edge `(u, v)` in face `f`: `Some(true)` when the face runs u -> v.
fn face_runs(t: &Topo, f: usize, u: usize, v: usize) -> Option<bool> {
    let fv = &t.mesh.faces[f].verts;
    let k = fv.len();
    (0..k).find_map(|i| {
        let (a, b) = (fv[i], fv[(i + 1) % k]);
        if a == u && b == v {
            Some(true)
        } else if a == v && b == u {
            Some(false)
        } else {
            None
        }
    })
}

/// Blender's `BM_edge_is_contiguous`: two faces that run the edge in opposite directions.
fn edge_contiguous(t: &Topo, e: usize) -> bool {
    let fs = &t.edge_faces[e];
    let (u, v) = t.edges[e];
    fs.len() == 2 && face_runs(t, fs[0], u, v).is_some() && face_runs(t, fs[0], u, v) != face_runs(t, fs[1], u, v)
}

/// The UV at vertex `v` of face `f` (`None` without UVs).
fn corner_uv(t: &Topo, f: usize, v: usize) -> Option<[f32; 2]> {
    let face = &t.mesh.faces[f];
    if face.uvs.len() != face.verts.len() {
        return None;
    }
    face.verts.iter().position(|&x| x == v).map(|i| face.uvs[i])
}

/// The two faces of a manifold edge agree on the UVs at both ends (no UV seam).
fn edge_uv_contiguous(t: &Topo, e: usize) -> bool {
    let fs = &t.edge_faces[e];
    if fs.len() != 2 {
        return false;
    }
    let (u, v) = t.edges[e];
    [u, v].iter().all(|&w| corner_uv(t, fs[0], w) == corner_uv(t, fs[1], w))
}

/// Edges a `linked` walk does not cross.
fn delimited_edges(t: &Topo, delimit_deg: Option<f64>, delimit_mat: bool, d: &Delimit) -> Vec<bool> {
    use crate::marks::EdgeMark;
    let seams = if d.seam { edge_flags(t, EdgeMark::Seam) } else { Vec::new() };
    let sharp = if d.sharp { edge_flags(t, EdgeMark::Sharp) } else { Vec::new() };
    let cos_lim = delimit_deg.map(|d| d.to_radians().fcos());
    (0..t.edges.len())
        .map(|e| {
            let fs = &t.edge_faces[e];
            (d.seam && seams[e])
                || (d.sharp && sharp[e])
                || (d.normal && !edge_contiguous(t, e))
                || (d.uv && !edge_uv_contiguous(t, e))
                || ((delimit_mat || d.mat) && fs.iter().any(|&f| t.mesh.faces[f].mat_id != t.mesh.faces[fs[0]].mat_id))
                || cos_lim.is_some_and(|c| {
                    fs.iter().enumerate().any(|(i, &f)| fs[i + 1..].iter().any(|&g| t.face_normals[f].dot(t.face_normals[g]) < c - 1e-12))
                })
        })
        .collect()
}

/// Faces a `linked` walk starts from: the selected faces, or the faces around the selected
/// edges or vertices (Blender's loop-shell walk). With a delimit, a seed edge or vertex on a
/// delimiting edge next to a selected face is skipped, as in Blender.
fn linked_seed_faces(t: &Topo, kind: Kind, m: &[bool], d: &Delimit) -> Vec<bool> {
    let nf = t.mesh.faces.len();
    match kind {
        Kind::Face => m.to_vec(),
        Kind::Edge => {
            let fsel: Vec<bool> = t.face_edges.iter().map(|fe| !fe.is_empty() && fe.iter().all(|&e| m[e])).collect();
            let cut = if d.any() { delimited_edges(t, None, false, d) } else { vec![false; t.edges.len()] };
            let mut out = vec![false; nf];
            for e in (0..m.len()).filter(|&e| m[e]) {
                if cut[e] && t.edge_faces[e].iter().any(|&f| fsel[f]) {
                    continue;
                }
                t.edge_faces[e].iter().for_each(|&f| out[f] = true);
            }
            out
        }
        Kind::Vert => {
            let fsel: Vec<bool> = t.mesh.faces.iter().map(|f| !f.verts.is_empty() && f.verts.iter().all(|&v| m[v])).collect();
            let cut = if d.any() { delimited_edges(t, None, false, d) } else { vec![false; t.edges.len()] };
            let mut out = vec![false; nf];
            for v in (0..m.len()).filter(|&v| m[v]) {
                if t.vert_edges[v].iter().any(|&e| cut[e] && t.edge_faces[e].iter().any(|&f| fsel[f])) {
                    continue;
                }
                t.vert_faces[v].iter().for_each(|&f| out[f] = true);
            }
            out
        }
    }
}

/// Faces connected to the seed faces through shared edges, not crossing delimiting edges
/// (sharper than `delimit_deg`, material changes, marks).
fn linked_faces(t: &Topo, seeds: &[bool], delimit_deg: Option<f64>, delimit_mat: bool, d: &Delimit) -> Vec<bool> {
    let nf = t.mesh.faces.len();
    let cut = delimited_edges(t, delimit_deg, delimit_mat, d);
    let mut m = vec![false; nf];
    let mut q: VecDeque<usize> = VecDeque::new();
    for fi in 0..nf {
        if seeds[fi] {
            m[fi] = true;
            q.push_back(fi);
        }
    }
    while let Some(f) = q.pop_front() {
        for &e in &t.face_edges[f] {
            if cut[e] {
                continue;
            }
            for &g in &t.edge_faces[e] {
                if !m[g] {
                    m[g] = true;
                    q.push_back(g);
                }
            }
        }
    }
    m
}

/// Blender's `BM_vert_is_manifold`: the vertex has faces, no wire or 3+-face edge, at most two
/// open edges, and its faces form one fan across its two-face edges.
fn vert_is_manifold(t: &Topo, v: usize) -> bool {
    let es = &t.vert_edges[v];
    if es.is_empty() || t.vert_faces[v].is_empty() {
        return false;
    }
    if es.iter().any(|&e| t.edge_faces[e].is_empty() || t.edge_faces[e].len() > 2) {
        return false;
    }
    if es.iter().filter(|&&e| t.edge_faces[e].len() == 1).count() > 2 {
        return false;
    }
    let fs = &t.vert_faces[v];
    let mut seen = vec![false; fs.len()];
    let mut stack = vec![0usize];
    seen[0] = true;
    while let Some(i) = stack.pop() {
        for &e in &t.face_edges[fs[i]] {
            if t.edge_faces[e].len() != 2 || (t.edges[e].0 != v && t.edges[e].1 != v) {
                continue;
            }
            for &g in &t.edge_faces[e] {
                if let Some(j) = fs.iter().position(|&x| x == g) {
                    if !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
    }
    seen.iter().all(|&x| x)
}

/// A selection mirrored across the plane through the origin normal to `axis` (elements whose
/// mirrored centre lands on a selected element's centre).
fn mirror_mask(t: &Topo, kind: Kind, m: &[bool], axis: char) -> Vec<bool> {
    let n = m.len();
    let tol = t.bb.size().len().fmax(1e-12) * 1e-6;
    let cell = tol * 4.0;
    let key = |p: Vec3| ((p.x / cell).round() as i64, (p.y / cell).round() as i64, (p.z / cell).round() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
    for i in (0..n).filter(|&i| m[i]) {
        grid.entry(key(t.pos(kind, i))).or_default().push(i);
    }
    (0..n)
        .map(|i| {
            if !alive(t, kind, i) {
                return false;
            }
            let mut p = t.pos(kind, i);
            match axis {
                'x' => p.x = -p.x,
                'y' => p.y = -p.y,
                _ => p.z = -p.z,
            }
            let (kx, ky, kz) = key(p);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(l) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                            if l.iter().any(|&j| (t.pos(kind, j) - p).len() <= tol) {
                                return true;
                            }
                        }
                    }
                }
            }
            false
        })
        .collect()
}

/// The other edge of face `f` at vertex `v` (not `e`).
fn other_face_edge_at(t: &Topo, f: usize, v: usize, e: usize) -> Option<usize> {
    t.face_edges[f].iter().copied().find(|&x| x != e && (t.edges[x].0 == v || t.edges[x].1 == v))
}

/// How an edge loop walks, fixed by its first edge (Blender's edge-loop walker).
#[derive(Clone, Copy)]
enum LoopMode {
    /// Through four-edge (and two-edge) vertices to the opposite edge.
    Normal,
    /// Around an n-gon (5+ sides) through three-edge vertices: cylinder caps, prism ends.
    Hub(usize),
    /// Along open (one-face) edges; `single`: the free rim of a lone n-gon.
    Boundary { single: bool },
}

fn is_boundary(t: &Topo, e: usize) -> bool {
    t.edge_faces[e].len() == 1
}

fn is_manifold(t: &Topo, e: usize) -> bool {
    t.edge_faces[e].len() == 2
}

/// Blender's `bm_edge_is_single`: an open edge of an n-gon next to another open edge of it.
fn edge_is_single(t: &Topo, e: usize) -> bool {
    if !is_boundary(t, e) {
        return false;
    }
    let f = t.edge_faces[e][0];
    if t.mesh.faces[f].verts.len() <= 4 {
        return false;
    }
    let (u, v) = t.edges[e];
    [u, v].iter().any(|&w| other_face_edge_at(t, f, w, e).is_some_and(|x| is_boundary(t, x)))
}

fn loop_mode(t: &Topo, e: usize) -> LoopMode {
    if is_boundary(t, e) {
        return LoopMode::Boundary { single: edge_is_single(t, e) };
    }
    let (u, v) = t.edges[e];
    if t.vert_edges[u].len() == 3 || t.vert_edges[v].len() == 3 {
        if let Some(&f) = t.edge_faces[e].iter().max_by_key(|&&f| t.mesh.faces[f].verts.len()) {
            if t.mesh.faces[f].verts.len() > 4 {
                return LoopMode::Hub(f);
            }
        }
    }
    LoopMode::Normal
}

/// The other face of a manifold edge.
fn other_face(t: &Topo, e: usize, f: usize) -> Option<usize> {
    t.edge_faces[e].iter().copied().find(|&g| g != f)
}

/// Blender's mark delimit for edge loops: a loop that starts on marked edges stays on them;
/// otherwise it stops at a vertex touching a marked edge.
fn mark_stops(t: &Topo, marks: &[Vec<bool>], e: usize, v: usize, nx: usize) -> bool {
    marks.iter().any(|mk| if mk[e] { !mk[nx] } else { t.vert_edges[v].iter().any(|&x| mk[x]) })
}

/// Next edge of an edge loop arriving at vertex `v` along edge `e`, stopping at marked edges
/// (`marks`: the delimiting seam / sharp flags).
fn loop_step(t: &Topo, mode: LoopMode, e: usize, v: usize, marks: &[Vec<bool>], d: &Delimit) -> Option<usize> {
    let nx = loop_step_raw(t, mode, e, v, d)?;
    if !matches!(mode, LoopMode::Hub(_)) && mark_stops(t, marks, e, v, nx) {
        return None;
    }
    Some(nx)
}

fn loop_step_raw(t: &Topo, mode: LoopMode, e: usize, v: usize, d: &Delimit) -> Option<usize> {
    let val = t.vert_edges[v].len();
    match mode {
        LoopMode::Hub(f) => {
            if val != 3 {
                return None;
            }
            let nx = other_face_edge_at(t, f, v, e)?;
            (!is_boundary(t, nx)).then_some(nx)
        }
        LoopMode::Normal => {
            if val != 4 && val != 2 {
                return None;
            }
            // Walk val/2 faces round the fan from `e`, crossing manifold edges only.
            let mut f = *t.edge_faces[e].first()?;
            let mut cur = e;
            for _ in 0..val / 2 {
                let x = other_face_edge_at(t, f, v, cur)?;
                if !is_manifold(t, x) {
                    return None;
                }
                f = other_face(t, x, f)?;
                cur = x;
            }
            (cur != e).then_some(cur)
        }
        LoopMode::Boundary { single } => {
            // Blender's corner switches: Inner Corners stops at more than three edges, Outer
            // Corners at a two-edge corner (not on an n-gon's free rim).
            if (d.inner_corners && val > 3) || (d.outer_corners && val == 2 && !edge_is_single(t, e)) {
                return None;
            }
            // Next open edge round the fan at `v`.
            let mut f = *t.edge_faces[e].first()?;
            let mut cur = e;
            let mut guard = 0;
            let nx = loop {
                guard += 1;
                if guard > val + 2 {
                    return None;
                }
                let x = other_face_edge_at(t, f, v, cur)?;
                if is_manifold(t, x) {
                    f = other_face(t, x, f)?;
                    cur = x;
                } else if is_boundary(t, x) {
                    break x;
                } else {
                    return None;
                }
            };
            // N-Gons: stay on an n-gon's free rim, or off it.
            if d.ngons && single != edge_is_single(t, nx) {
                return None;
            }
            (nx != e).then_some(nx)
        }
    }
}

fn delimit_marks(t: &Topo, d: &Delimit) -> Vec<Vec<bool>> {
    use crate::marks::EdgeMark;
    let mut marks = Vec::new();
    if d.seam {
        marks.push(edge_flags(t, EdgeMark::Seam));
    }
    if d.sharp {
        marks.push(edge_flags(t, EdgeMark::Sharp));
    }
    marks
}

fn edge_loops(t: &Topo, seeds: &[bool], d: &Delimit) -> Vec<bool> {
    let marks = delimit_marks(t, d);
    let mut m = vec![false; t.edges.len()];
    for s in (0..t.edges.len()).filter(|&i| seeds[i]) {
        if m[s] {
            continue;
        }
        m[s] = true;
        let mode = loop_mode(t, s);
        for start_v in [t.edges[s].0, t.edges[s].1] {
            let (mut e, mut v) = (s, start_v);
            let mut guard = 0;
            while let Some(nx) = loop_step(t, mode, e, v, &marks, d) {
                guard += 1;
                if m[nx] || guard > t.edges.len() {
                    break;
                }
                m[nx] = true;
                let (a, b) = t.edges[nx];
                v = if a == v { b } else { a };
                e = nx;
            }
        }
    }
    m
}

/// Edge rings through the seeds (across quads to the opposite edge) and the quads crossed; a
/// delimiting edge (marked, or between materials) ends the ring after it, as in Blender.
fn edge_rings(t: &Topo, seeds: &[bool], d: &Delimit) -> (Vec<bool>, Vec<bool>) {
    let marks = delimit_marks(t, d);
    let stop = |e: usize| {
        let fs = &t.edge_faces[e];
        fs.len() == 2 && (marks.iter().any(|mk| mk[e]) || (d.mat && t.mesh.faces[fs[0]].mat_id != t.mesh.faces[fs[1]].mat_id))
    };
    let mut m = vec![false; t.edges.len()];
    let mut faces = vec![false; t.mesh.faces.len()];
    for s in (0..t.edges.len()).filter(|&i| seeds[i]) {
        if m[s] {
            continue;
        }
        m[s] = true;
        for &f0 in t.edge_faces[s].clone().iter() {
            let (mut e, mut f) = (s, f0);
            let mut guard = 0;
            loop {
                guard += 1;
                let len = t.mesh.faces[f].verts.len();
                let crosses = if d.ngons { len == 4 } else { len % 2 == 0 };
                if guard > t.mesh.faces.len() || !crosses || t.face_edges[f].len() != len {
                    break;
                }
                faces[f] = true;
                let k = t.face_edges[f].iter().position(|&x| x == e);
                let Some(k) = k else { break };
                let opp = t.face_edges[f][(k + len / 2) % len];
                if m[opp] {
                    break;
                }
                m[opp] = true;
                if stop(opp) {
                    break;
                }
                let Some(&nf) = t.edge_faces[opp].iter().find(|&&g| g != f) else { break };
                e = opp;
                f = nf;
            }
        }
    }
    (m, faces)
}

/// Faces separated from the largest region by the selected edges (Blender "Loop Inner-Region":
/// regions are compared by face count, then area; edges that separate nothing give the whole
/// connected region, as in Blender).
fn inside_faces(t: &Topo, em: &[bool], bigger: bool) -> Vec<bool> {
    let nf = t.mesh.faces.len();
    let mut comp = vec![usize::MAX; nf];
    let mut areas: Vec<(usize, f64)> = Vec::new();
    for s in 0..nf {
        if comp[s] != usize::MAX {
            continue;
        }
        let id = areas.len();
        let mut area = 0.0;
        let mut count = 0usize;
        let mut q = VecDeque::from([s]);
        comp[s] = id;
        while let Some(f) = q.pop_front() {
            area += t.mesh.face_area(f);
            count += 1;
            for &e in &t.face_edges[f] {
                if em[e] {
                    continue;
                }
                for &g in &t.edge_faces[e] {
                    if comp[g] == usize::MAX {
                        comp[g] = id;
                        q.push_back(g);
                    }
                }
            }
        }
        areas.push((count, area));
    }
    // Only regions bordered by a selected edge count (other shells stay unselected).
    let mut touched = vec![false; areas.len()];
    for (e, on) in em.iter().enumerate() {
        if *on {
            t.edge_faces[e].iter().for_each(|&f| touched[comp[f]] = true);
        }
    }
    let ids: Vec<usize> = (0..areas.len()).filter(|&i| touched[i]).collect();
    if ids.len() < 2 {
        return comp.iter().map(|&c| ids.contains(&c)).collect();
    }
    let largest = ids
        .iter()
        .copied()
        .max_by(|&a, &b| areas[a].0.cmp(&areas[b].0).then(areas[a].1.total_cmp(&areas[b].1)))
        .unwrap_or(0);
    if bigger {
        return comp.iter().map(|&c| c == largest).collect();
    }
    comp.iter().map(|&c| touched[c] && c != largest).collect()
}

/// Breadth-first depth inside the selection (faces across edges, edges and vertices through
/// vertices, as Blender's walkers), per connected piece, starting from the selected element
/// nearest `start` (Blender's active element) and otherwise from each piece's element lowest in
/// (x, y, z) order; used by `nth` / `checker`.
fn bfs_depth(t: &Topo, kind: Kind, m: &[bool], start: Option<Vec3>) -> Vec<usize> {
    let n = m.len();
    let mut depth = vec![usize::MAX; n];
    let mut order: Vec<usize> = (0..n).filter(|&i| m[i]).collect();
    order.sort_by(|&a, &b| {
        let (p, q) = (t.pos(kind, a), t.pos(kind, b));
        p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z)).then(a.cmp(&b))
    });
    if let Some(sp) = start {
        if let Some(k) = order.iter().position(|&i| Some(i) == nearest_in(t, kind, sp, m)) {
            let first = order.remove(k);
            order.insert(0, first);
        }
    }
    let mut nb = Vec::new();
    for s in order {
        if depth[s] != usize::MAX {
            continue;
        }
        depth[s] = 0;
        let mut piece = vec![s];
        let mut q = VecDeque::from([s]);
        while let Some(i) = q.pop_front() {
            t.edge_neighbours(kind, i, &mut nb);
            for &j in &nb {
                if m[j] && depth[j] == usize::MAX {
                    depth[j] = depth[i] + 1;
                    q.push_back(j);
                    piece.push(j);
                }
            }
        }
        // A closed loop (every element has two selected neighbours) is walked one way round,
        // as Blender does, so the pattern stays regular all along the loop.
        if piece.len() >= 3 {
            let sel_nb = |i: usize, nb: &mut Vec<usize>| -> Vec<usize> {
                t.edge_neighbours(kind, i, nb);
                let mut v: Vec<usize> = nb.iter().copied().filter(|&j| m[j] && j != i).collect();
                v.sort_unstable();
                v.dedup();
                v
            };
            if piece.iter().all(|&i| sel_nb(i, &mut nb).len() == 2) {
                let (mut prev, mut cur) = (s, *sel_nb(s, &mut nb).last().unwrap_or(&s));
                let mut d = 1;
                while cur != s && d <= piece.len() {
                    depth[cur] = d;
                    let nx = sel_nb(cur, &mut nb).into_iter().find(|&j| j != prev).unwrap_or(s);
                    prev = cur;
                    cur = nx;
                    d += 1;
                }
            }
        }
    }
    depth
}

/// The selected element closest to `p` (face: closest point on the face).
fn nearest_in(t: &Topo, kind: Kind, p: Vec3, m: &[bool]) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for i in (0..m.len()).filter(|&i| m[i]) {
        let d = match kind {
            Kind::Vert => (t.mesh.verts[i] - p).len_sq(),
            Kind::Edge => {
                let (u, v) = t.edges[i];
                seg_dist_sq(p, t.mesh.verts[u], t.mesh.verts[v])
            }
            Kind::Face => t
                .mesh
                .triangulate_face(i)
                .into_iter()
                .map(|[a, b, c]| tri_dist_sq(p, t.mesh.verts[a], t.mesh.verts[b], t.mesh.verts[c]))
                .fold(f64::INFINITY, f64::fmin),
        };
        if best.is_none_or(|(bd, _)| d < bd - 1e-15) {
            best = Some((d, i));
        }
    }
    best.map(|b| b.1)
}

fn similar_mask(t: &Topo, kind: Kind, seed: &[bool], what: Similar, tol: f64, cmp: SimCmp) -> Vec<bool> {
    let n = seed.len();
    let seeds: Vec<usize> = (0..n).filter(|&i| seed[i]).collect();
    if seeds.is_empty() {
        return vec![false; n];
    }
    // Vector-valued: normals or edge directions, compared by angle (degrees).
    let vec_of = |i: usize| -> Option<Vec3> {
        match (what, kind) {
            (Similar::Normal, Kind::Face) => Some(t.face_normals[i]),
            (Similar::Normal, Kind::Edge) => Some(t.edge_normal(i)),
            (Similar::Normal, Kind::Vert) => Some(t.vert_normal(i)),
            (Similar::Dir, Kind::Edge) => {
                let (u, v) = t.edges[i];
                Some((t.mesh.verts[v] - t.mesh.verts[u]).normalized())
            }
            _ => None,
        }
    };
    if matches!(what, Similar::Normal | Similar::Dir) {
        let c = tol.to_radians().fcos();
        let sv: Vec<Vec3> = seeds.iter().filter_map(|&i| vec_of(i)).collect();
        let either_sense = what == Similar::Dir;
        return (0..n)
            .map(|i| {
                let Some(v) = vec_of(i) else { return false };
                alive(t, kind, i)
                    && sv.iter().any(|s| {
                        let d = s.dot(v);
                        (if either_sense { d.abs() } else { d }) >= c - 1e-12
                    })
            })
            .collect();
    }
    if what == Similar::Coplanar {
        let c = tol.to_radians().fcos();
        let dist_tol = t.bb.size().len().fmax(1e-12) * 1e-6;
        let planes: Vec<(Vec3, Vec3)> = seeds.iter().map(|&i| (t.face_normals[i], t.mesh.face_centroid(i))).collect();
        return (0..n)
            .map(|i| {
                let (nrm, p) = (t.face_normals[i], t.mesh.face_centroid(i));
                planes.iter().any(|(sn, sp)| sn.dot(nrm) >= c - 1e-12 && (p - *sp).dot(*sn).abs() <= dist_tol)
            })
            .collect();
    }
    if what == Similar::Material {
        let mats: Vec<u16> = seeds.iter().filter_map(|&i| if kind == Kind::Face { Some(t.mesh.faces[i].mat_id) } else { None }).collect();
        return (0..n).map(|i| kind == Kind::Face && mats.contains(&t.mesh.faces[i].mat_id)).collect();
    }
    if matches!(what, Similar::Seam | Similar::Sharp) && kind == Kind::Edge {
        // Edges with the seeds' mark state; seeds with both states select every edge.
        let mk = edge_flags(t, if what == Similar::Seam { crate::marks::EdgeMark::Seam } else { crate::marks::EdgeMark::Sharp });
        let (on, off) = (seeds.iter().any(|&i| mk[i]), seeds.iter().any(|&i| !mk[i]));
        return (0..n).map(|i| seed[i] || (mk[i] && on) || (!mk[i] && off)).collect();
    }
    if what == Similar::Groups && kind == Kind::Vert {
        // Vertices with a weight above 0 in a group where some seed has one (Blender).
        let groups: Vec<Vec<f64>> =
            crate::attributes::vertex_groups(t.mesh).iter().filter_map(|g| crate::attributes::point_weights(t.mesh, g)).collect();
        let hit: Vec<&Vec<f64>> = groups.iter().filter(|w| seeds.iter().any(|&i| w.get(i).is_some_and(|&x| x > 0.0))).collect();
        return (0..n).map(|i| seed[i] || (alive(t, kind, i) && hit.iter().any(|w| w.get(i).is_some_and(|&x| x > 0.0)))).collect();
    }
    use crate::attributes as at;
    let layer = match (what, kind) {
        (Similar::Crease, Kind::Edge) => Some(edge_layer(t, at::CREASE_EDGE).unwrap_or_else(|| vec![0.0; n])),
        (Similar::Bevel, Kind::Edge) => Some(edge_layer(t, at::BEVEL_WEIGHT_EDGE).unwrap_or_else(|| vec![0.0; n])),
        (Similar::Crease, Kind::Vert) => Some(at::point_weights(t.mesh, at::CREASE_VERT).unwrap_or_else(|| vec![0.0; n])),
        _ => None,
    };
    let val = |i: usize| -> f64 {
        match (what, kind) {
            (Similar::Area, Kind::Face) => t.mesh.face_area(i),
            (Similar::Perim, Kind::Face) => t.face_perim(i),
            (Similar::Sides, Kind::Face) => t.mesh.faces[i].verts.len() as f64,
            (Similar::Length, Kind::Edge) => t.edge_len(i),
            (Similar::Valence, Kind::Vert) => t.vert_edges[i].len() as f64,
            (Similar::Faces, Kind::Edge) => t.edge_faces[i].len() as f64,
            (Similar::Faces, Kind::Vert) => t.vert_faces[i].len() as f64,
            (Similar::FaceAngle, Kind::Edge) => match t.edge_faces[i].as_slice() {
                [f, g] => t.face_normals[*f].dot(t.face_normals[*g]).clamp(-1.0, 1.0).facos().to_degrees(),
                _ => f64::NAN,
            },
            (Similar::Crease | Similar::Bevel, _) => layer.as_ref().and_then(|l| l.get(i).copied()).unwrap_or(f64::NAN),
            _ => f64::NAN,
        }
    };
    // As Blender: absolute difference <= tol; Greater / Less keep values >= the smallest seed
    // value - tol / <= the largest + tol, and for whole-number properties (sides, valence,
    // faces) strictly greater / less. The seeds themselves always stay selected.
    let whole = matches!(what, Similar::Sides | Similar::Valence | Similar::Faces);
    let sv: Vec<f64> = seeds.iter().map(|&i| val(i)).collect();
    let (lo, hi) = sv.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.fmin(x), b.fmax(x)));
    let eps = |s: f64| 1e-9 * s.abs().fmax(1e-12);
    (0..n)
        .map(|i| {
            let x = val(i);
            alive(t, kind, i)
                && x.is_finite()
                && (seed[i]
                    || match (cmp, whole) {
                        (SimCmp::Equal, _) => sv.iter().any(|&s| (x - s).abs() <= tol + eps(s)),
                        (SimCmp::Greater, false) => x - lo + tol >= -eps(lo),
                        (SimCmp::Less, false) => x - hi - tol <= eps(hi),
                        (SimCmp::Greater, true) => x > lo + 0.5,
                        (SimCmp::Less, true) => x < hi - 0.5,
                    })
        })
        .collect()
}

#[derive(PartialEq)]
struct HeapItem(f64, usize);
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for HeapItem {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// Blender's shortest vertex path from `s` to `g` (Dijkstra on edge lengths, or on edge
/// counts with `topology`; `face_step` also steps across faces to their other corners), as the
/// vertices in order.
fn shortest_path(t: &Topo, s: usize, g: usize, topology: bool, face_step: bool) -> Option<Vec<usize>> {
    let nv = t.mesh.verts.len();
    let mut dist = vec![f64::INFINITY; nv];
    let mut prev = vec![usize::MAX; nv];
    let mut done = vec![false; nv];
    let mut heap = BinaryHeap::new();
    dist[s] = 0.0;
    heap.push(HeapItem(0.0, s));
    let cut = |a: usize, b: usize| if topology { 1.0 } else { (t.mesh.verts[a] - t.mesh.verts[b]).len() };
    while let Some(HeapItem(_, v)) = heap.pop() {
        if v == g {
            break;
        }
        if done[v] {
            continue;
        }
        done[v] = true;
        let relax = |w: usize, dist: &mut Vec<f64>, prev: &mut Vec<usize>, heap: &mut BinaryHeap<HeapItem>| {
            if done[w] {
                return;
            }
            let nd = dist[v] + cut(v, w);
            if nd < dist[w] {
                dist[w] = nd;
                prev[w] = v;
                heap.push(HeapItem(nd, w));
            }
        };
        for &e in &t.vert_edges[v] {
            let (p, q) = t.edges[e];
            relax(if p == v { q } else { p }, &mut dist, &mut prev, &mut heap);
        }
        if face_step {
            for &f in &t.vert_faces[v] {
                let fv = &t.mesh.faces[f].verts;
                let k = fv.len();
                if k <= 3 {
                    continue;
                }
                let Some(c) = fv.iter().position(|&x| x == v) else { continue };
                for j in 2..k - 1 {
                    relax(fv[(c + j) % k], &mut dist, &mut prev, &mut heap);
                }
            }
        }
    }
    let mut path = vec![g];
    let mut v = g;
    while v != s && prev[v] != usize::MAX {
        v = prev[v];
        path.push(v);
    }
    (v == s).then(|| {
        path.reverse();
        path
    })
}

/// Blender's `facetag_cut_cost_*` step cost: the two legs' lengths (a leg from an end face's
/// centre is skipped), raised for sharp turns.
fn step_cost(v1: Vec3, v2: Vec3, v3: Vec3, skip12: bool, skip23: bool) -> f64 {
    let (d1, d2) = (v2 - v1, v3 - v2);
    let (c12, c23) = (d1.len(), d2.len());
    let (n1, n2) = (if c12 > 0.0 { d1 * (1.0 / c12) } else { Vec3::ZERO }, if c23 > 0.0 { d2 * (1.0 / c23) } else { Vec3::ZERO });
    let cost = (if skip12 { 0.0 } else { c12 }) + (if skip23 { 0.0 } else { c23 });
    cost * (1.0 + 0.5 * (2.0 - n1.dot(n2).abs().sqrt()))
}

/// Blender's `BM_face_calc_center_median_weighted`: corners weighted by their two edges' lengths.
fn face_center_weighted(t: &Topo, f: usize) -> Vec3 {
    let fv = &t.mesh.faces[f].verts;
    let k = fv.len();
    let p = |i: usize| t.mesh.verts[fv[i % k]];
    let (mut c, mut tw) = (Vec3::ZERO, 0.0);
    let mut w_prev = (p(0) - p(k - 1)).len();
    for i in 0..k {
        let w_cur = (p(i + 1) - p(i)).len();
        let w = w_cur + w_prev;
        c += p(i) * w;
        tw += w;
        w_prev = w_cur;
    }
    if tw != 0.0 { c * (1.0 / tw) } else { t.mesh.face_centroid(f) }
}

/// Blender's shortest face path (`BM_mesh_calc_path_face`): Dijkstra from face to face across
/// edges (and, with `face_step`, across corners), costed by `step_cost` through the crossing
/// point, or by face count with `topology`.
fn face_path(t: &Topo, fa: usize, fb: usize, topology: bool, face_step: bool) -> Vec<bool> {
    let nf = t.mesh.faces.len();
    let cent: Vec<Vec3> = (0..nf).map(|f| face_center_weighted(t, f)).collect();
    let mut cost = vec![f64::INFINITY; nf];
    let mut prev = vec![usize::MAX; nf];
    let mut done = vec![false; nf];
    let mut heap = BinaryHeap::new();
    cost[fa] = 0.0;
    heap.push(HeapItem(0.0, fa));
    let edge_point = |e: usize, a: Vec3, b: Vec3| -> Vec3 {
        // Closest point of the edge's line to the line between the centres, clamped to the edge.
        let (p, q) = (t.mesh.verts[t.edges[e].0], t.mesh.verts[t.edges[e].1]);
        let (u, w) = (q - p, b - a);
        let (uu, uw, ww) = (u.dot(u), u.dot(w), w.dot(w));
        let den = uu * ww - uw * uw;
        let r = p - a;
        let s = if den.abs() > 1e-30 { (uw * w.dot(r) - ww * u.dot(r)) / den } else { 0.5 };
        if s < 0.0 {
            p
        } else if s > 1.0 {
            q
        } else {
            p + u * s
        }
    };
    while let Some(HeapItem(_, f)) = heap.pop() {
        if f == fb {
            break;
        }
        if done[f] {
            continue;
        }
        done[f] = true;
        let relax = |g: usize, c: f64, cost: &mut Vec<f64>, prev: &mut Vec<usize>, heap: &mut BinaryHeap<HeapItem>| {
            let nc = cost[f] + c;
            if cost[g] > nc {
                cost[g] = nc;
                prev[g] = f;
                heap.push(HeapItem(nc, g));
            }
        };
        for &e in &t.face_edges[f] {
            for &g in &t.edge_faces[e] {
                if g != f && !done[g] {
                    let c = if topology { 1.0 } else { step_cost(cent[f], edge_point(e, cent[f], cent[g]), cent[g], f == fa, g == fb) };
                    relax(g, c, &mut cost, &mut prev, &mut heap);
                }
            }
        }
        if face_step {
            for &v in &t.mesh.faces[f].verts {
                for &g in &t.vert_faces[v] {
                    // Faces sharing an edge at `v` were reached above.
                    let shares = t.face_edges[f].iter().any(|&e| (t.edges[e].0 == v || t.edges[e].1 == v) && t.edge_faces[e].contains(&g));
                    if g != f && !done[g] && !shares {
                        let c = if topology { 1.0 } else { step_cost(cent[f], t.mesh.verts[v], cent[g], f == fa, g == fb) };
                        relax(g, c, &mut cost, &mut prev, &mut heap);
                    }
                }
            }
        }
    }
    let mut m = vec![false; nf];
    let mut f = fb;
    m[fb] = true;
    while f != fa && prev[f] != usize::MAX {
        f = prev[f];
        m[f] = true;
    }
    if f != fa {
        return vec![false; nf];
    }
    m
}

/// Blender's Fill Region (`BM_mesh_calc_path_region_*`): every element on some path of the
/// minimum topological (edge-count) distance between `src` and `dst` (vertices or faces),
/// with chains of two-edge vertices counted as one edge.
fn path_region(t: &Topo, kind: Kind, src: usize, dst: usize) -> Vec<bool> {
    let nv = t.mesh.verts.len();
    let elem_verts = |i: usize| -> Vec<usize> {
        match kind {
            Kind::Face => t.mesh.faces[i].verts.to_vec(),
            Kind::Edge => vec![t.edges[i].0, t.edges[i].1],
            Kind::Vert => vec![i],
        }
    };
    let ends = [elem_verts(src), elem_verts(dst)];
    let pair = |v: usize| t.vert_edges[v].len() == 2 && t.vert_edges[v].iter().all(|&e| is_manifold(t, e));
    let other = |e: usize, v: usize| if t.edges[e].0 == v { t.edges[e].1 } else { t.edges[e].0 };
    let next_edge = |e: usize, v: usize| t.vert_edges[v].iter().copied().find(|&x| x != e).unwrap_or(e);
    let pair_ends = |v: usize| -> Option<[usize; 2]> {
        let mut out = [0; 2];
        for (j, &e0) in t.vert_edges[v].iter().enumerate().take(2) {
            let (mut e, mut w) = (e0, other(e0, v));
            let mut guard = 0;
            while pair(w) {
                let ne = next_edge(e, w);
                w = other(ne, w);
                if w == v || guard > nv {
                    return None;
                }
                e = ne;
                guard += 1;
            }
            out[j] = w;
        }
        Some(out)
    };
    let mut depths = [vec![-1i64; nv], vec![-1i64; nv]];
    let mut pass = 0i64;
    let mut found_all = false;
    for side in 0..2 {
        let d = &mut depths[side];
        let mut stack: Vec<usize> = Vec::new();
        for &v in &ends[side] {
            d[v] = 0;
            if !t.vert_edges[v].is_empty() {
                stack.push(v);
            }
        }
        if kind != Kind::Face {
            for &v in &ends[side] {
                if pair(v) {
                    if let Some(pe) = pair_ends(v) {
                        for w in pe {
                            if d[w] == -1 {
                                d[w] = 0;
                                stack.push(w);
                            }
                        }
                    }
                }
            }
        }
        found_all = false;
        pass = 1;
        let mut stack_other: Vec<usize> = Vec::new();
        while !stack.is_empty() {
            while let Some(va) = stack.pop() {
                for &e in &t.vert_edges[va] {
                    let mut vb = other(e, va);
                    if d[vb] != -1 {
                        continue;
                    }
                    let mut ec = e;
                    let mut guard = 0;
                    while pair(vb) && d[vb] == -1 && guard <= nv {
                        d[vb] = pass;
                        let ne = next_edge(ec, vb);
                        vb = other(ne, vb);
                        ec = ne;
                        guard += 1;
                    }
                    if d[vb] == -1 {
                        d[vb] = pass;
                        stack_other.push(vb);
                    }
                }
            }
            found_all = ends[1 - side].iter().all(|&v| d[v] != -1);
            if found_all {
                pass += 1;
                break;
            }
            std::mem::swap(&mut stack, &mut stack_other);
            pass += 1;
        }
        if !found_all {
            break;
        }
    }
    let mut m = vec![false; t.count(kind)];
    if !found_all {
        m[src] = true;
        m[dst] = true;
        return m;
    }
    let test = |v: usize| depths[0][v] != -1 && depths[1][v] != -1 && depths[0][v] + depths[1][v] < pass;
    let test_chain = |v: usize| test(v) || (pair(v) && pair_ends(v).is_some_and(|[a, b]| test(a) && test(b)));
    match kind {
        Kind::Vert => (0..nv).for_each(|v| m[v] = test_chain(v)),
        Kind::Edge => (0..t.edges.len()).for_each(|e| m[e] = test_chain(t.edges[e].0) && test_chain(t.edges[e].1)),
        Kind::Face => {
            for (fi, f) in t.mesh.faces.iter().enumerate() {
                let fails = f.verts.iter().filter(|&&v| !test_chain(v)).count();
                m[fi] = fails <= usize::from(f.verts.len() > 3);
            }
        }
    }
    m
}

// ---------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------

/// Function-style atoms recognised inside selector strings (`grow(top, 1)` ...).
pub fn is_sel_fn(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "in_box"
            | "in_sphere"
            | "in_cyl"
            | "in_poly"
            | "nearest"
            | "grow"
            | "shrink"
            | "linked"
            | "loop"
            | "ring"
            | "boundary"
            | "similar_region"
            | "region"
            | "nth"
            | "checker"
            | "random"
            | "similar"
            | "mirrored"
            | "path"
            | "side_of"
            | "poles"
            | "non_manifold"
            | "faces"
            | "edges"
            | "verts"
    )
}

/// Split `a, (1,2,3), b` at depth-0 commas.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 {
            out.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() || !out.is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// `(x, y, z)` (or `[x, y, z]`).
pub fn parse_point(s: &str) -> Result<Vec3, String> {
    let s = s.trim();
    let inner = s
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
        .or_else(|| s.strip_prefix('[').and_then(|r| r.strip_suffix(']')))
        .ok_or_else(|| format!("expected a point (x,y,z), got '{s}'"))?;
    let comps: Vec<&str> = inner.split(',').map(str::trim).collect();
    if comps.len() != 3 {
        return Err(format!("expected a point (x,y,z) with 3 numbers, got '{s}'"));
    }
    let mut v = [0.0; 3];
    for (k, c) in comps.iter().enumerate() {
        v[k] = parse_num(c)?;
    }
    Ok(Vec3::new(v[0], v[1], v[2]))
}

fn parse_num(s: &str) -> Result<f64, String> {
    s.trim().parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| format!("'{}' is not a number", s.trim()))
}

fn parse_count(s: &str, what: &str) -> Result<usize, String> {
    let x = parse_num(s)?;
    if x < 0.0 || x.fract() != 0.0 || x > 1e6 {
        return Err(format!("{what} must be a whole number >= 0 (got {s})"));
    }
    Ok(x as usize)
}

fn parse_dir_tol(rest: &str, what: &str) -> Result<(Vec3, f64), String> {
    // Reuse the face normal parser for the syntax.
    match crate::selector::FaceSelector::parse_simple(&format!("normal:{rest}")) {
        Ok(FaceSelector::Normal { dir, tol_deg }) => Ok((dir, tol_deg)),
        Ok(_) => Err(format!("{what}: bad direction '{rest}'")),
        Err(e) => Err(e.replacen("normal selector", what, 1)),
    }
}

/// Parse an extended atom for `kind`, or `None` when `s` is not one (it is then parsed as a
/// plain selector atom).
pub fn parse_ext_atom(s: &str, kind: Kind) -> Option<Result<ExtSel, String>> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    // Comparisons: nsides=4, area>0.5, perim<2, length>0.3, valence=3.
    for (name, metric) in [
        ("nsides", Metric::Sides),
        ("area", Metric::Area),
        ("perim", Metric::Perim),
        ("length", Metric::Length),
        ("valence", Metric::Valence),
    ] {
        if let Some(rest) = lower.strip_prefix(name) {
            let (op, num) = if let Some(r) = rest.strip_prefix(">=") {
                (CmpOp::Ge, r)
            } else if let Some(r) = rest.strip_prefix("<=") {
                (CmpOp::Le, r)
            } else if let Some(r) = rest.strip_prefix("!=") {
                (CmpOp::Ne, r)
            } else if let Some(r) = rest.strip_prefix("==") {
                (CmpOp::Eq, r)
            } else if let Some(r) = rest.strip_prefix('=') {
                (CmpOp::Eq, r)
            } else if let Some(r) = rest.strip_prefix('>') {
                (CmpOp::Gt, r)
            } else if let Some(r) = rest.strip_prefix('<') {
                (CmpOp::Lt, r)
            } else {
                continue;
            };
            return Some(parse_num(num).map(|val| ExtSel::Cmp { metric, op, val }).map_err(|e| format!("selector '{s}': {e}")));
        }
    }
    if let Some(name) = s.strip_prefix("mat:").or_else(|| s.strip_prefix("material:")) {
        return Some(Ok(ExtSel::Material(name.trim().to_string())));
    }
    if let Some(rest) = s.strip_prefix("attr:").or_else(|| s.strip_prefix("vg:")) {
        return Some(parse_attr_test(rest).map_err(|e| format!("selector '{s}': {e}")));
    }
    if kind != Kind::Face {
        if let Some(rest) = s.strip_prefix("normal:") {
            return Some(parse_dir_tol(rest.trim(), "normal selector").map(|(dir, tol_deg)| ExtSel::Normal { dir, tol_deg }));
        }
    }
    if let Some(rest) = s.strip_prefix("dir:") {
        return Some(parse_dir_tol(rest.trim(), "dir selector").map(|(dir, tol_deg)| ExtSel::Dir { dir, tol_deg }));
    }
    if kind == Kind::Edge {
        if let Some(t) = s.strip_prefix("tag:") {
            return Some(Ok(ExtSel::Convert(SelArg::Face(FaceSelector::Tag(t.to_string())))));
        }
    }
    match lower.as_str() {
        "interior" => return Some(Ok(ExtSel::Interior)),
        "loose" => return Some(Ok(ExtSel::Loose)),
        "ungrouped" => return Some(Ok(ExtSel::Ungrouped)),
        "non_manifold" | "nonmanifold" => {
            return Some(Ok(ExtSel::NonManifold { boundary: true, multi_face: true, non_contiguous: true, verts: true }))
        }
        _ => {}
    }
    let open = s.find('(')?;
    let name = s[..open].trim().to_ascii_lowercase();
    if !is_sel_fn(&name) || !s.ends_with(')') {
        return None;
    }
    let raw = split_args(&s[open + 1..s.len() - 1]);
    Some(bind_args(&name, &raw).and_then(|args| parse_fn(&name, &args, kind)).map_err(|e| format!("selector '{s}': {e}")))
}

/// `name`, `name>0.5`, `name>=0.5`, `name<0.5`, `name<=0.5`, `name=2` after `attr:` / `vg:`.
fn parse_attr_test(rest: &str) -> Result<ExtSel, String> {
    let rest = rest.trim();
    let cut = rest.find(['>', '<', '=']);
    let (name, test) = match cut {
        None => (rest, None),
        Some(i) => {
            let (n, t) = rest.split_at(i);
            let (op, num) = if let Some(r) = t.strip_prefix(">=") {
                (CmpOp::Ge, r)
            } else if let Some(r) = t.strip_prefix("<=") {
                (CmpOp::Le, r)
            } else if let Some(r) = t.strip_prefix("==") {
                (CmpOp::Eq, r)
            } else if let Some(r) = t.strip_prefix('=') {
                (CmpOp::Eq, r)
            } else if let Some(r) = t.strip_prefix('>') {
                (CmpOp::Gt, r)
            } else if let Some(r) = t.strip_prefix('<') {
                (CmpOp::Lt, r)
            } else {
                return Err("expected a comparison such as >0.5".into());
            };
            (n, Some((op, parse_num(num)?)))
        }
    };
    let name = name.trim();
    if name.is_empty() {
        return Err("missing attribute name (attr:name>0.5, vg:name)".into());
    }
    Ok(ExtSel::Attr { name: name.to_string(), test })
}

/// Parameter names (first = canonical, then aliases) of each selector function, for keyword
/// arguments. `in_poly` takes corners only.
fn fn_params(name: &str) -> Option<&'static [&'static [&'static str]]> {
    Some(match name {
        "in_box" => &[&["min", "lo"], &["max", "hi"]],
        "in_sphere" => &[&["center", "c"], &["r", "radius"]],
        "in_cyl" => &[&["center", "p0", "c"], &["p1"], &["r", "radius"]],
        "nearest" => &[&["point", "at", "p"]],
        "grow" | "shrink" => &[&["sel"], &["steps", "n"], &["face_step"]],
        "linked" => &[&["seed", "at"], &["delimit", "deg", "angle"]],
        "loop" | "ring" => &[&["seed", "at"], &["delimit"]],
        "boundary" => &[&["faces", "sel"]],
        "similar_region" => &[&["faces", "sel"]],
        "region" => &[&["edges", "sel"], &["bigger"]],
        "nth" => &[&["sel"], &["n", "every"], &["offset"], &["keep"], &["start", "from"], &["skip"], &["nth"]],
        "checker" => &[&["sel"], &["offset"], &["start", "from"]],
        "random" => &[&["sel"], &["ratio"], &["seed"]],
        "similar" => &[&["seed", "at"], &["mode", "what", "by"], &["tol", "threshold"], &["compare", "cmp"]],
        "mirrored" => &[&["sel"], &["axis"], &["extend"]],
        "path" => &[&["start", "from"], &["end", "to"], &["topology"], &["fill"], &["face_step"]],
        "side_of" => &[&["at", "point", "p"], &["axis"], &["sign"], &["tol", "threshold"]],
        "poles" => &[&["n", "count"], &["compare", "cmp"], &["exclude_nonmanifold"]],
        "non_manifold" => &[&["boundary"], &["multi_face"], &["non_contiguous"], &["verts"]],
        "faces" | "edges" | "verts" => &[&["sel"]],
        _ => return None,
    })
}

/// The mode words a selector function takes at a positional slot, for error messages:
/// `(slot, words)`.
pub fn fn_mode_words(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "similar" => (
            1,
            &[
                "normal", "coplanar", "dir", "area", "perim", "sides", "length", "mat", "valence", "faces", "face_angle", "crease", "bevel", "seam",
                "sharp", "groups",
            ],
        ),
        "mirrored" => (1, &["x", "y", "z", "xy", "xz", "yz", "xyz"]),
        "poles" => (1, &["equal", "notequal", "greater", "less"]),
        "side_of" => (1, &["x", "y", "z"]),
        _ => return None,
    })
}

/// Words that are selectors written `word=value` (so not keyword arguments).
const CMP_WORDS: [&str; 5] = ["nsides", "area", "perim", "length", "valence"];

/// `ident = value` at depth 0 (not `==`, `<=`, `>=`), as (ident, value).
fn split_kw(arg: &str) -> Option<(&str, &str)> {
    let a = arg.trim();
    let eq = a.find('=')?;
    let (k, rest) = (a[..eq].trim(), &a[eq + 1..]);
    if rest.starts_with('=') || k.is_empty() || !k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    if !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((k, rest.trim()))
}

/// Check a selector function call's arguments (keyword names, order) without parsing the
/// selectors themselves; used when a script builds selector text.
pub fn check_fn_args(name: &str, raw: &[String]) -> Result<(), String> {
    bind_args(name, raw).map(|_| ())
}

/// Put keyword arguments (`seed=1`, `n=2`) into their positional slots; missing optional slots
/// become empty strings.
fn bind_args(name: &str, raw: &[String]) -> Result<Vec<String>, String> {
    let params = fn_params(name);
    let names = || params.map(|ps| ps.iter().map(|al| al[0]).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    let mut kws: Vec<(usize, String, String)> = Vec::new();
    for r in raw {
        if let Some((k, v)) = split_kw(r) {
            let kl = k.to_ascii_lowercase();
            if let Some(slot) = params.and_then(|ps| ps.iter().position(|al| al.contains(&kl.as_str()))) {
                kws.push((slot, k.to_string(), v.to_string()));
                continue;
            }
            if !CMP_WORDS.contains(&kl.as_str()) {
                return Err(match params {
                    Some(_) => format!("{name}() has no argument '{k}' (arguments: {})", names()),
                    None => format!("{name}() takes positional arguments only (got '{k}=')"),
                });
            }
        }
        if !kws.is_empty() {
            return Err(format!("{name}(): positional argument '{r}' after a keyword argument"));
        }
        out.push(r.clone());
    }
    for (slot, k, v) in kws {
        if slot < out.len() && !out[slot].is_empty() {
            return Err(format!("{name}(): argument '{k}' given twice"));
        }
        while out.len() <= slot {
            out.push(String::new());
        }
        out[slot] = v;
    }
    Ok(out)
}

fn parse_fn(name: &str, a: &[String], kind: Kind) -> Result<ExtSel, String> {
    let given = |i: usize| a.get(i).map(|s| s.trim()).filter(|s| !s.is_empty());
    let argc = |lo: usize, hi: usize, usage: &str| -> Result<(), String> {
        if a.len() > hi || (0..lo).any(|i| given(i).is_none()) {
            Err(format!("usage: {usage}"))
        } else {
            Ok(())
        }
    };
    let flag = |i: usize, what: &str, default: bool| -> Result<bool, String> {
        match given(i).map(|s| s.trim_matches('"').to_ascii_lowercase()) {
            None => Ok(default),
            Some(s) => match s.as_str() {
                "true" | "1" | "yes" => Ok(true),
                "false" | "0" | "no" => Ok(false),
                o => Err(format!("{what} must be true or false (got '{o}')")),
            },
        }
    };
    let axis_of = |s: &str, what: &str| -> Result<char, String> {
        match s.trim().trim_matches('"').to_ascii_lowercase().as_str() {
            "x" => Ok('x'),
            "y" => Ok('y'),
            "z" => Ok('z'),
            o => Err(format!("{what} must be \"x\", \"y\" or \"z\" (got '{o}'; quote it in a script: \"x\")")),
        }
    };
    Ok(match name {
        "in_box" => {
            argc(2, 2, "in_box((x0,y0,z0), (x1,y1,z1))")?;
            let (p, q) = (parse_point(&a[0])?, parse_point(&a[1])?);
            ExtSel::Region(Region::Box { min: p.min(q), max: p.max(q) })
        }
        "in_sphere" => {
            argc(2, 2, "in_sphere((x,y,z), r)")?;
            let r = parse_num(&a[1])?;
            if r <= 0.0 {
                return Err("radius must be > 0".into());
            }
            ExtSel::Region(Region::Sphere { c: parse_point(&a[0])?, r })
        }
        "in_cyl" => {
            // in_cyl(c, r) or in_cyl(p0, p1, r); r= may fill the last slot of either form.
            let args: Vec<&str> = a.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            if !(2..=3).contains(&args.len()) {
                return Err("usage: in_cyl((x,y,z), r) (infinite, along Z) or in_cyl((x0,y0,z0), (x1,y1,z1), r)".into());
            }
            let r = parse_num(args[args.len() - 1])?;
            if r <= 0.0 {
                return Err("radius must be > 0".into());
            }
            let p = parse_point(args[0])?;
            if args.len() == 2 {
                ExtSel::Region(Region::Cyl { a: p, b: p + Vec3::Z, r, finite: false })
            } else {
                let q = parse_point(args[1])?;
                if (q - p).len_sq() < 1e-24 {
                    return Err("the two axis points must differ".into());
                }
                ExtSel::Region(Region::Cyl { a: p, b: q, r, finite: true })
            }
        }
        "in_poly" => {
            if a.len() < 3 {
                return Err("usage: in_poly((x,y), (x,y), (x,y), ...) (at least 3 corners, seen from the top)".into());
            }
            let mut pts = Vec::with_capacity(a.len());
            for c in a {
                let inner = c
                    .trim()
                    .strip_prefix('(')
                    .and_then(|r| r.strip_suffix(')'))
                    .ok_or_else(|| format!("expected a corner (x,y), got '{c}'"))?;
                let xy: Vec<&str> = inner.split(',').collect();
                if xy.len() != 2 {
                    return Err(format!("expected a corner (x,y) with 2 numbers, got '{c}'"));
                }
                pts.push((parse_num(xy[0])?, parse_num(xy[1])?));
            }
            ExtSel::Region(Region::Poly(pts))
        }
        "nearest" => {
            argc(1, 1, "nearest((x,y,z))")?;
            ExtSel::Nearest(parse_point(&a[0])?)
        }
        "grow" | "shrink" => {
            argc(1, 3, &format!("{name}(selector, steps=1, face_step=true)"))?;
            let sel = SelArg::parse(&a[0], kind)?;
            let n = match given(1) {
                Some(x) => parse_count(x, "steps")?,
                None => 1,
            };
            let fs = flag(2, "face_step", true)?;
            if name == "grow" { ExtSel::Grow(sel, n, fs) } else { ExtSel::Shrink(sel, n, fs) }
        }
        "linked" => {
            argc(1, 2, "linked((x,y,z) | selector, delimit=deg | \"mat\" | \"seam\" | \"sharp\" | \"normal\" | \"uv\", joined with +)")?;
            let (mut delimit_deg, mut delimit_mat, mut delimit) = (None, false, Delimit::default());
            if let Some(d) = given(1) {
                for part in d.trim_matches('"').split('+') {
                    let part = part.trim().trim_matches('"');
                    match part.to_ascii_lowercase().as_str() {
                        "mat" | "material" => delimit_mat = true,
                        "seam" => delimit.seam = true,
                        "sharp" => delimit.sharp = true,
                        "normal" => delimit.normal = true,
                        "uv" => delimit.uv = true,
                        _ => {
                            let deg = parse_num(part).map_err(|_| {
                                format!("delimit must be an angle in degrees or \"mat\", \"seam\", \"sharp\", \"normal\", \"uv\" (got '{part}')")
                            })?;
                            if !(0.0..=180.0).contains(&deg) {
                                return Err("delimit angle must be degrees in 0..=180".into());
                            }
                            delimit_deg = Some(deg);
                        }
                    }
                }
            }
            ExtSel::Linked { seed: Seed::parse(&a[0], kind)?, delimit_deg, delimit_mat, delimit }
        }
        "loop" | "ring" => {
            let words = if name == "loop" {
                "\"outer_corners\" | \"inner_corners\" | \"ngons\" | \"seam\" | \"sharp\" | \"none\""
            } else {
                "\"ngons\" | \"seam\" | \"sharp\" | \"mat\" | \"none\""
            };
            argc(1, 2, &format!("{name}((x,y,z) | edge selector, delimit={words}, joined with +)"))?;
            let seed = Seed::parse(&a[0], Kind::Edge)?;
            let mut delimit = Delimit::default();
            if let Some(d) = given(1) {
                // Blender's Delimit set: exactly the switches named (default outer_corners+ngons
                // for loops, ngons for rings).
                delimit.outer_corners = false;
                delimit.ngons = false;
                for part in d.trim_matches('"').split('+') {
                    match part.trim().trim_matches('"').to_ascii_lowercase().as_str() {
                        "seam" => delimit.seam = true,
                        "sharp" => delimit.sharp = true,
                        "ngons" | "ngon" => delimit.ngons = true,
                        "none" | "" => {}
                        "outer_corners" if name == "loop" => delimit.outer_corners = true,
                        "inner_corners" if name == "loop" => delimit.inner_corners = true,
                        "mat" | "material" if name == "ring" => delimit.mat = true,
                        o => return Err(format!("delimit must be {words}, joined with + (got '{o}')")),
                    }
                }
            }
            if name == "loop" { ExtSel::Loop(seed, delimit) } else { ExtSel::Ring(seed, delimit) }
        }
        "similar_region" => {
            argc(1, 1, "similar_region(face selector)")?;
            ExtSel::SimilarRegion(SelArg::parse(&a[0], Kind::Face)?)
        }
        "boundary" => {
            argc(1, 1, "boundary(face selector)")?;
            ExtSel::Boundary(Box::new(FaceSelector::parse_simple(&a[0])?))
        }
        "region" => {
            argc(1, 2, "region(edge selector, bigger=false)")?;
            ExtSel::Inside(Box::new(EdgeSelector::parse_simple(&a[0])?), flag(1, "bigger", false)?)
        }
        "nth" | "checker" => {
            let (step, keep, off_idx, start_idx) = if name == "checker" {
                argc(1, 3, "checker(selector, offset=0, start=(x,y,z))")?;
                (2, 1, 1, 2)
            } else if given(5).is_some() || given(6).is_some() {
                // Blender's spelling: skip= unselected then nth= selected in each period.
                argc(1, 7, "nth(selector, skip=1, nth=1, offset=0, start=(x,y,z))")?;
                if given(1).is_some() || given(3).is_some() {
                    return Err("give either n= / keep= or Blender's skip= / nth=, not both".into());
                }
                let skip = match given(5) {
                    Some(k) => parse_count(k, "skip")?,
                    None => 1,
                };
                let keep = match given(6) {
                    Some(k) => parse_count(k, "nth")?,
                    None => 1,
                };
                if skip == 0 || keep == 0 {
                    return Err("skip and nth must be >= 1".into());
                }
                (skip + keep, keep, 2, 4)
            } else {
                argc(2, 5, "nth(selector, n, offset=0, keep=1, start=(x,y,z)) or nth(selector, skip=1, nth=1, offset=0)")?;
                let n = parse_count(given(1).unwrap_or("0"), "n")?;
                if n == 0 {
                    return Err("n must be >= 1".into());
                }
                let keep = match given(3) {
                    Some(k) => parse_count(k, "keep")?,
                    None => 1,
                };
                if keep == 0 || keep > n {
                    return Err(format!("keep must be 1..=n (got keep={keep}, n={n})"));
                }
                (n, keep, 2, 4)
            };
            if step == 0 {
                return Err("n must be >= 1".into());
            }
            let offset = match given(off_idx) {
                Some(o) => parse_count(o, "offset")?,
                None => 0,
            };
            let start = given(start_idx).map(parse_point).transpose()?;
            ExtSel::Nth { sel: SelArg::parse(&a[0], kind)?, n: step, offset, keep, start }
        }
        "random" => {
            argc(2, 3, "random(selector, ratio, seed=0)")?;
            let ratio = parse_num(&a[1])?;
            if !(0.0..=1.0).contains(&ratio) {
                return Err("ratio must be in 0..=1".into());
            }
            let seed = match given(2) {
                Some(s) => {
                    let x = parse_num(s)?;
                    if x.fract() != 0.0 {
                        return Err(format!("seed must be a whole number (got {s})"));
                    }
                    x as i64 as u64
                }
                None => 0,
            };
            ExtSel::Random { sel: SelArg::parse(&a[0], kind)?, ratio, seed }
        }
        "similar" => {
            const MODES: &str = "normal, coplanar, dir, area, perim, sides, length, mat, valence, faces, face_angle, crease, bevel, seam, sharp, groups";
            argc(2, 4, &format!("similar((x,y,z) | selector, \"mode\", tol, compare=\"equal\"|\"greater\"|\"less\") with mode one of {MODES}"))?;
            let mode = a[1].trim().trim_matches('"');
            let what = match mode.to_ascii_lowercase().as_str() {
                "normal" => Similar::Normal,
                "coplanar" => Similar::Coplanar,
                "dir" | "direction" => Similar::Dir,
                "area" => Similar::Area,
                "perim" | "perimeter" => Similar::Perim,
                "sides" | "nsides" => Similar::Sides,
                "length" | "len" => Similar::Length,
                "mat" | "material" => Similar::Material,
                "valence" | "edges" => Similar::Valence,
                "faces" => Similar::Faces,
                "face_angle" | "faceangle" => Similar::FaceAngle,
                "crease" => Similar::Crease,
                "bevel" | "bevel_weight" => Similar::Bevel,
                "seam" => Similar::Seam,
                "sharp" => Similar::Sharp,
                "groups" | "vgroups" | "vertex_groups" => Similar::Groups,
                o => return Err(format!("unknown mode '{o}' (one of {MODES}; quote it in a script: \"area\")")),
            };
            let ok = match what {
                Similar::Normal => true,
                Similar::Dir | Similar::Length | Similar::FaceAngle | Similar::Bevel | Similar::Seam | Similar::Sharp => kind == Kind::Edge,
                Similar::Area | Similar::Perim | Similar::Sides | Similar::Material | Similar::Coplanar => kind == Kind::Face,
                Similar::Valence | Similar::Groups => kind == Kind::Vert,
                Similar::Faces | Similar::Crease => kind != Kind::Face,
            };
            if !ok {
                return Err(format!("'{mode}' is not a {} property", kind.name()));
            }
            let tol = match given(2) {
                Some(s) => parse_num(s)?,
                None => match what {
                    Similar::Normal | Similar::Dir | Similar::Coplanar | Similar::FaceAngle => 1.0,
                    _ => 0.0,
                },
            };
            if tol < 0.0 {
                return Err("tolerance must be >= 0".into());
            }
            let cmp = match given(3).map(|c| c.trim_matches('"').to_ascii_lowercase()) {
                None => SimCmp::Equal,
                Some(c) => match c.as_str() {
                    "equal" | "eq" | "=" => SimCmp::Equal,
                    "greater" | "gt" | ">" => SimCmp::Greater,
                    "less" | "lt" | "<" => SimCmp::Less,
                    o => return Err(format!("compare must be \"equal\", \"greater\" or \"less\" (got '{o}')")),
                },
            };
            if cmp != SimCmp::Equal
                && matches!(
                    what,
                    Similar::Normal | Similar::Dir | Similar::Coplanar | Similar::Material | Similar::FaceAngle | Similar::Seam | Similar::Sharp | Similar::Groups
                )
            {
                return Err(format!("compare= works with numeric modes (area, perim, sides, length, valence, faces, crease, bevel), not '{mode}'"));
            }
            ExtSel::Similar { seed: Seed::parse(&a[0], kind)?, what, tol, cmp }
        }
        "mirrored" => {
            argc(2, 3, "mirrored(selector, \"x\"|\"y\"|\"z\"|\"xy\"|..., extend=false)")?;
            let word = a[1].trim().trim_matches('"').to_ascii_lowercase();
            let mut axes = [false; 3];
            for c in word.chars() {
                match c {
                    'x' => axes[0] = true,
                    'y' => axes[1] = true,
                    'z' => axes[2] = true,
                    _ => return Err(format!("axis must be letters from \"xyz\" such as \"x\" or \"xy\" (got '{word}'; quote it in a script: \"x\")")),
                }
            }
            if !axes.iter().any(|&x| x) {
                return Err("axis must name at least one of x, y, z".into());
            }
            ExtSel::Mirrored { sel: SelArg::parse(&a[0], kind)?, axes, extend: flag(2, "extend", false)? }
        }
        "path" => {
            argc(2, 5, "path((x0,y0,z0), (x1,y1,z1), topology=false, fill=false, face_step=false)")?;
            ExtSel::Path {
                a: parse_point(&a[0])?,
                b: parse_point(&a[1])?,
                topology: flag(2, "topology", false)?,
                fill: flag(3, "fill", false)?,
                face_step: flag(4, "face_step", false)?,
            }
        }
        "poles" => {
            argc(0, 3, "poles(n=4, \"notequal\"|\"equal\"|\"greater\"|\"less\", exclude_nonmanifold=true)")?;
            let count = match given(0) {
                Some(x) => parse_count(x, "n")?,
                None => 4,
            };
            let op = match given(1).map(|c| c.trim_matches('"').to_ascii_lowercase()) {
                None => CmpOp::Ne,
                Some(c) => match c.as_str() {
                    "notequal" | "not_equal" | "ne" | "!=" => CmpOp::Ne,
                    "equal" | "eq" | "=" => CmpOp::Eq,
                    "greater" | "gt" | ">" => CmpOp::Gt,
                    "less" | "lt" | "<" => CmpOp::Lt,
                    o => return Err(format!("compare must be \"notequal\", \"equal\", \"greater\" or \"less\" (got '{o}')")),
                },
            };
            ExtSel::Poles { n: count, op, exclude_nonmanifold: flag(2, "exclude_nonmanifold", true)? }
        }
        "non_manifold" => {
            argc(0, 4, "non_manifold(boundary=true, multi_face=true, non_contiguous=true, verts=true)")?;
            ExtSel::NonManifold {
                boundary: flag(0, "boundary", true)?,
                multi_face: flag(1, "multi_face", true)?,
                non_contiguous: flag(2, "non_contiguous", true)?,
                verts: flag(3, "verts", true)?,
            }
        }
        "side_of" => {
            argc(2, 4, "side_of((x,y,z), \"x\"|\"y\"|\"z\"|(dx,dy,dz), \"pos\"|\"neg\"|\"align\", tol=0.0001)")?;
            let sign = match given(2).map(|s| s.trim_matches('"').to_ascii_lowercase()) {
                None => 1,
                Some(s) => match s.as_str() {
                    "pos" | "positive" | "+" => 1,
                    "neg" | "negative" | "-" => -1,
                    "align" | "aligned" | "level" | "=" => 0,
                    o => return Err(format!("sign must be \"pos\", \"neg\" or \"align\" (got '{o}')")),
                },
            };
            let tol = match given(3) {
                Some(s) => parse_num(s)?,
                None => 1e-4,
            };
            if tol < 0.0 {
                return Err("tolerance must be >= 0".into());
            }
            let at = parse_point(&a[0])?;
            if a[1].trim().starts_with('(') {
                let d = parse_point(&a[1])?;
                if d.len_sq() < 1e-24 {
                    return Err("the axis direction must not be zero".into());
                }
                ExtSel::Side { at, axis: 'z', sign, tol, dir: Some(d.normalized()) }
            } else {
                ExtSel::Side { at, axis: axis_of(&a[1], "axis")?, sign, tol, dir: None }
            }
        }
        "faces" | "edges" | "verts" => {
            argc(1, 1, &format!("{name}(selector)"))?;
            let k = match name {
                "faces" => Kind::Face,
                "edges" => Kind::Edge,
                _ => Kind::Vert,
            };
            ExtSel::Convert(SelArg::parse(&a[0], k)?)
        }
        other => return Err(format!("unknown selector function '{other}'")),
    })
}
