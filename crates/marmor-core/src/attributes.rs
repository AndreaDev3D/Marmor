//! Stored data layers (parity backlog F3): named attributes on points (vertices), edges, faces
//! and face corners, with float, int, bool, vec3 and colour values.
//!
//! Storage is one field, [`PolyMesh::attrs`]. Every layer keeps its values as `f32` with 1, 3 or
//! 4 components per element:
//!
//! - point: one entry per vertex, in vertex order;
//! - edge: one entry per undirected edge, in the order of [`mesh_edges`] (sorted vertex pairs);
//! - face: one entry per face;
//! - corner: one entry per face corner, faces in order, corners in each face's order.
//!
//! Layers are stamped with the topology fingerprint of [`crate::marks::topo_hash`]; a stamp that
//! no longer matches the mesh means the data is stale and is ignored.
//!
//! Vertex groups are float point layers with the [`Role::VertexGroup`] role; shape keys are vec3
//! point layers (offsets from the basis) with [`Role::ShapeKey`]; colours are [`AttrType::Color`]
//! layers. Blender's built-in names are used for edge data: `crease_edge`, `crease_vert`,
//! `bevel_weight_edge`, `bevel_weight_vert`.
//!
//! # Propagation (what operations do to the layers)
//!
//! [`AttrCarry`] runs around every script operation:
//!
//! 1. **Topology kept** (moves, rotations, scales, deformers, materials, smoothing, transforms of
//!    a selection): every layer is kept as it is, element by element.
//! 2. **Topology changed** (booleans, bevel, extrude, inset, knife / imprint, subdivide, mirror,
//!    array, merge, dissolve, decimate, remesh, ...): the layers are re-sampled from the
//!    operation's inputs. Before the operation every face of the input (and of mesh operands such
//!    as a boolean tool) is stamped with its origin in the face lineage, which the kernel already
//!    carries through its operations. Afterwards:
//!    - a **vertex** lying on one of the faces its new faces came from is interpolated there
//!      (mean value coordinates inside the face, linear along an edge, copied at a corner): split
//!      faces, cut lines, inset and bevel rims on the old surface, booleans;
//!    - a vertex of a face that is a moved copy of its origin (same corners, congruent: mirror,
//!      array, extrude caps) takes the value of the matching corner;
//!    - a vertex that moved off its origin faces (subdivision smoothing, offsets) takes the value
//!      of the nearest point on those faces; a vertex with no usable origin (new walls far from
//!      the old surface) takes the value of the nearest vertex that has one, along the edges;
//!    - an **edge** keeps its value when both ends come from one old edge (an edge split in two
//!      keeps it on both halves); new edges get 0;
//!    - a **face** copies the value of the face it came from; new faces take the nearest old face;
//!    - a **corner** is interpolated like a vertex, inside the face its face came from.
//!
//!    Integer and boolean values are not blended: they take the value of the strongest source.
//!    Layers of an operand (a boolean tool) are carried onto the faces taken from it; elements
//!    from a mesh without the layer get 0.
//! 3. Operations with an exact rule of their own (`subsurf`, `subdivide`) carry the layers
//!    themselves and stamp the result; the carry then leaves it alone.

use crate::fmath::Fmath;
use crate::bvh::TriBvh;
use crate::marks::topo_hash;
use crate::math::{Aabb, Vec3};
use crate::mesh::{edge_key, PolyMesh};
use crate::timing;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use crate::hash::HashMap;
use std::collections::VecDeque;
use std::sync::OnceLock;

/// Blender's built-in attribute names for edge and vertex creases and bevel weights.
pub const CREASE_EDGE: &str = "crease_edge";
pub const CREASE_VERT: &str = "crease_vert";
pub const BEVEL_WEIGHT_EDGE: &str = "bevel_weight_edge";
pub const BEVEL_WEIGHT_VERT: &str = "bevel_weight_vert";

/// Where the values of a layer live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Domain {
    Point,
    Edge,
    Face,
    Corner,
}

impl Domain {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "point" | "points" | "vert" | "verts" | "vertex" | "vertices" => Ok(Self::Point),
            "edge" | "edges" => Ok(Self::Edge),
            "face" | "faces" => Ok(Self::Face),
            "corner" | "corners" | "loop" | "face_corner" => Ok(Self::Corner),
            o => Err(format!("unknown domain '{o}' (use \"point\", \"edge\", \"face\" or \"corner\")")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Edge => "edge",
            Self::Face => "face",
            Self::Corner => "corner",
        }
    }
}

/// Value type of a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttrType {
    Float,
    Int,
    Bool,
    Vec3,
    Color,
}

impl AttrType {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "float" | "number" | "num" | "f32" => Ok(Self::Float),
            "int" | "integer" | "i32" => Ok(Self::Int),
            "bool" | "boolean" => Ok(Self::Bool),
            "vec3" | "vector" | "float3" | "vec" => Ok(Self::Vec3),
            "color" | "colour" | "rgba" | "col" => Ok(Self::Color),
            o => Err(format!("unknown attribute type '{o}' (use \"float\", \"int\", \"bool\", \"vec3\" or \"color\")")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Vec3 => "vec3",
            Self::Color => "color",
        }
    }
    /// Components per element.
    pub fn comps(self) -> usize {
        match self {
            Self::Float | Self::Int | Self::Bool => 1,
            Self::Vec3 => 3,
            Self::Color => 4,
        }
    }
    /// Blended by interpolation (`false`: the strongest source wins).
    pub fn blends(self) -> bool {
        matches!(self, Self::Float | Self::Vec3 | Self::Color)
    }
}

/// What a layer is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Role {
    #[default]
    Generic,
    /// A vertex group: float point weights in 0..=1.
    VertexGroup,
    /// A shape key: vec3 point offsets from the basis.
    ShapeKey,
    /// Hidden bool point layer `<group>!m`: which vertices belong to a vertex group (Blender
    /// tells "not in the group" from "in it with weight 0"). Carried with Blender's rule: a new
    /// vertex belongs when any vertex it is interpolated from does.
    Members,
    /// Hidden layer (name starting with `!`) that carries seams, sharp marks, UV maps, custom
    /// normals or face strengths through one operation ([`crate::marks_layers`]); never listed
    /// and removed again after the operation.
    Internal,
    /// Hidden corner layers `!paint<k>`: where the surface was when it was painted
    /// ([`crate::paint`]). Carried like any attribute, never listed.
    Paint,
}

/// Corner vec3 layer of the carried custom normals (world space; see [`crate::marks_layers`]).
pub const NORMAL_LAYER: &str = "!normal";

/// Name of the membership layer of vertex group `group` (not a valid user name: `!`).
pub fn members_name(group: &str) -> String {
    format!("{group}!m")
}

/// One named layer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    pub name: String,
    pub domain: Domain,
    pub ty: AttrType,
    #[serde(default)]
    pub role: Role,
    /// `comps` values per element.
    pub data: Vec<f32>,
}

impl Layer {
    pub fn comps(&self) -> usize {
        self.ty.comps()
    }
    pub fn len(&self) -> usize {
        self.data.len() / self.comps()
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    pub fn get(&self, i: usize) -> &[f32] {
        let c = self.comps();
        &self.data[i * c..i * c + c]
    }
    /// First component of element `i` (0 when out of range).
    pub fn scalar(&self, i: usize) -> f32 {
        self.data.get(i * self.comps()).copied().unwrap_or(0.0)
    }
    /// Short description: `w(point float)`.
    pub fn describe(&self) -> String {
        let kind = match self.role {
            Role::VertexGroup => "vgroup".to_string(),
            Role::ShapeKey => "shape key".to_string(),
            Role::Members => "members".to_string(),
            Role::Internal => "internal".to_string(),
            Role::Paint => "paint".to_string(),
            Role::Generic => format!("{} {}", self.domain.name(), self.ty.name()),
        };
        format!("{}({kind})", self.name)
    }
}

/// One bone of a part's armature (`armature`), in model coordinates.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bone {
    pub name: String,
    pub head: Vec3,
    pub tail: Vec3,
    /// Index of the parent bone (always listed earlier).
    pub parent: Option<usize>,
    /// Blender's roll, B-bone, envelope and deform settings and the pending pose channel.
    #[serde(default, skip_serializing_if = "crate::armature_blender::BoneExt::is_default")]
    pub ext: crate::armature_blender::BoneExt,
}

/// All layers of a mesh.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Attributes {
    /// Topology fingerprint the layers belong to.
    #[serde(default)]
    pub topo: u64,
    #[serde(default)]
    pub layers: Vec<Layer>,
    /// The armature whose bones the vertex groups of the same names follow (`armature`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bones: Vec<Bone>,
    /// Per shape key settings (Relative To, absolute frame); keys without an entry use the
    /// defaults (relative to the basis, frame 10 x position).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape_meta: Vec<ShapeMeta>,
    /// Vertex groups whose weights are locked (Blender's per-group Lock).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vgroup_locks: Vec<String>,
    /// Posed with `contact=true` (skin may press into skin), or read from a file Marmor wrote whose
    /// shells lie in each other: the scene keeps the part although it passes through itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub touching: bool,
}

/// Settings of one shape key (Blender's Relative To, absolute-key frame, Vertex Group, Range
/// Min / Max, Mute and Interpolation).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ShapeMeta {
    pub name: String,
    /// The key this one is relative to (`None`: the basis).
    #[serde(default)]
    pub relative_to: Option<String>,
    /// Frame of the key for absolute evaluation (`None`: 10 x its position, as Blender).
    #[serde(default)]
    pub frame: Option<f64>,
    /// Vertex group whose weights scale the key in relative mixes (`None`: every vertex fully).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vgroup: Option<String>,
    /// Range Min of the value (`None`: 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slider_min: Option<f64>,
    /// Range Max of the value (`None`: 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slider_max: Option<f64>,
    /// A muted key is left out of relative mixes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mute: bool,
    /// Interpolation into this key for absolute evaluation: `linear`, `cardinal`, `catmull_rom`
    /// or `bspline` (`None`: the evaluation's default, linear).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolation: Option<String>,
}

impl ShapeMeta {
    /// True when every setting is the default (no entry needs storing).
    pub fn is_default(&self) -> bool {
        self.relative_to.is_none()
            && self.frame.is_none()
            && self.vgroup.is_none()
            && self.slider_min.is_none()
            && self.slider_max.is_none()
            && !self.mute
            && self.interpolation.is_none()
    }
}

impl Attributes {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty() && self.bones.is_empty() && self.shape_meta.is_empty() && self.vgroup_locks.is_empty() && !self.touching
    }
}

/// The part's armature bones (empty when none).
pub fn bones(mesh: &PolyMesh) -> &[Bone] {
    &mesh.attrs.bones
}

/// Move the bones of a part whose points were moved by `to`.
pub fn move_bones(mesh: &mut PolyMesh, to: impl Fn(Vec3) -> Vec3) {
    for b in &mut mesh.attrs.bones {
        (b.head, b.tail) = (to(b.head), to(b.tail));
    }
}

/// Store the armature bones.
pub fn set_bones(mesh: &mut PolyMesh, bones: Vec<Bone>) {
    mesh.attrs.bones = bones;
}

// ---------------------------------------------------------------------------------------------
// Domains
// ---------------------------------------------------------------------------------------------

/// Undirected edges in the edge-domain order: sorted, unique, without degenerate pairs (the
/// same order as the selection language's edge list).
pub fn mesh_edges(mesh: &PolyMesh) -> Vec<(usize, usize)> {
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
    keys
}

/// Index of every edge in [`mesh_edges`] order.
pub fn edge_index(edges: &[(usize, usize)]) -> HashMap<(usize, usize), usize> {
    edges.iter().enumerate().map(|(i, &e)| (e, i)).collect()
}

/// First corner index of each face (plus the total at the end).
pub fn corner_offsets(mesh: &PolyMesh) -> Vec<usize> {
    let mut out = Vec::with_capacity(mesh.faces.len() + 1);
    let mut acc = 0;
    for f in &mesh.faces {
        out.push(acc);
        acc += f.verts.len();
    }
    out.push(acc);
    out
}

/// Number of elements of a domain.
pub fn domain_len(mesh: &PolyMesh, d: Domain) -> usize {
    match d {
        Domain::Point => mesh.verts.len(),
        Domain::Edge => mesh_edges(mesh).len(),
        Domain::Face => mesh.faces.len(),
        Domain::Corner => mesh.faces.iter().map(|f| f.verts.len()).sum(),
    }
}

// ---------------------------------------------------------------------------------------------
// Access
// ---------------------------------------------------------------------------------------------

/// True when the stored layers belong to the mesh's current topology.
pub fn valid(mesh: &PolyMesh) -> bool {
    !mesh.attrs.layers.is_empty() && mesh.attrs.topo == topo_hash(mesh)
}

/// Drop stale layers and stamp the (possibly empty) set with the current topology. Every
/// operation that writes layers calls this first.
pub fn refresh(mesh: &mut PolyMesh) {
    let h = topo_hash(mesh);
    if !mesh.attrs.layers.is_empty() && mesh.attrs.topo != h {
        mesh.attrs.layers.clear();
    }
    mesh.attrs.topo = h;
}

/// The valid layers (empty when none or stale).
pub fn layers(mesh: &PolyMesh) -> &[Layer] {
    if valid(mesh) { &mesh.attrs.layers } else { &[] }
}

/// A valid layer by name.
pub fn layer<'a>(mesh: &'a PolyMesh, name: &str) -> Option<&'a Layer> {
    layers(mesh).iter().find(|l| l.name == name)
}

/// One-line listing for reports: `attrs: w(point float) col(corner color)`.
pub fn summary(mesh: &PolyMesh) -> Option<String> {
    let ls: Vec<&Layer> = layers(mesh).iter().filter(|l| !matches!(l.role, Role::Members | Role::Internal | Role::Paint)).collect();
    if ls.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = ls.iter().take(10).map(|l| l.describe()).collect();
    if ls.len() > 10 {
        parts.push(format!("+{} more", ls.len() - 10));
    }
    Some(format!("attrs: {}", parts.join(" ")))
}

/// Check a layer name.
pub fn check_name(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("the attribute name is empty".into());
    }
    if n.len() > 64 {
        return Err(format!("attribute name '{n}' is longer than 64 characters"));
    }
    if n.chars().any(|c| c.is_whitespace() || "()[],=<>!\"'".contains(c)) {
        return Err(format!("attribute name '{n}' may not contain spaces, brackets, quotes, commas or comparison signs"));
    }
    Ok(())
}

/// Index of the layer `name`, creating it (zero-filled) when missing. An existing layer with
/// another domain or type is an error.
pub fn ensure_layer(mesh: &mut PolyMesh, name: &str, domain: Domain, ty: AttrType, role: Role) -> Result<usize, String> {
    if !matches!(role, Role::Members | Role::Internal | Role::Paint) {
        check_name(name)?;
    }
    refresh(mesh);
    if let Some(i) = mesh.attrs.layers.iter().position(|l| l.name == name) {
        let l = &mesh.attrs.layers[i];
        if l.domain != domain || l.ty != ty {
            return Err(format!(
                "attribute '{name}' already exists as a {} {} layer (asked for {} {}); remove it first with attr_remove(\"{name}\")",
                l.domain.name(),
                l.ty.name(),
                domain.name(),
                ty.name()
            ));
        }
        if role != Role::Generic && l.role != role {
            mesh.attrs.layers[i].role = role;
        }
        return Ok(i);
    }
    if mesh.attrs.layers.len() >= 256 {
        return Err("at most 256 attribute layers per part".into());
    }
    let n = domain_len(mesh, domain);
    mesh.attrs.layers.push(Layer { name: name.to_string(), domain, ty, role, data: vec![0.0; n * ty.comps()] });
    Ok(mesh.attrs.layers.len() - 1)
}

/// Write values into layer `li` for the given elements. `value(i)` returns up to 4 components.
pub fn write(mesh: &mut PolyMesh, li: usize, elems: &[usize], mut value: impl FnMut(usize) -> [f32; 4]) {
    let l = &mut mesh.attrs.layers[li];
    let c = l.comps();
    let n = l.len();
    for &e in elems {
        if e < n {
            let v = value(e);
            l.data[e * c..e * c + c].copy_from_slice(&v[..c]);
        }
    }
}

/// Remove a layer. Returns whether it existed.
pub fn remove(mesh: &mut PolyMesh, name: &str) -> bool {
    refresh(mesh);
    let before = mesh.attrs.layers.len();
    let m = members_name(name);
    mesh.attrs.layers.retain(|l| l.name != name && l.name != m);
    before != mesh.attrs.layers.len()
}

/// After every face's corner list was reversed (`flip_winding`): reverse the corner layers to
/// match and re-stamp. Points, edges and faces keep their order.
pub fn reverse_corners(mesh: &mut PolyMesh) {
    let off = corner_offsets(mesh);
    for l in &mut mesh.attrs.layers {
        if l.domain != Domain::Corner {
            continue;
        }
        let c = l.comps();
        for fi in 0..mesh.faces.len() {
            let (a, b) = (off[fi], off[fi + 1]);
            if b > a && b * c <= l.data.len() {
                let k = b - a;
                for i in 0..k / 2 {
                    for comp in 0..c {
                        l.data.swap((a + i) * c + comp, (b - 1 - i) * c + comp);
                    }
                }
            }
        }
    }
    mesh.attrs.topo = topo_hash(mesh);
}

/// Names of the vertex groups, in order.
pub fn vertex_groups(mesh: &PolyMesh) -> Vec<String> {
    layers(mesh).iter().filter(|l| l.role == Role::VertexGroup).map(|l| l.name.clone()).collect()
}

/// Per-vertex weights of a vertex group (or any float point layer); `None` when missing.
pub fn point_weights(mesh: &PolyMesh, name: &str) -> Option<Vec<f64>> {
    let l = layer(mesh, name)?;
    let vals = adapt(mesh, l, Domain::Point);
    Some((0..mesh.verts.len()).map(|i| vals[i * l.comps()] as f64).collect())
}

/// Per-edge values of a float edge layer in [`mesh_edges`] order (`None` when missing).
pub fn edge_values(mesh: &PolyMesh, name: &str) -> Option<HashMap<(usize, usize), f64>> {
    let l = layer(mesh, name)?;
    let vals = adapt(mesh, l, Domain::Edge);
    let c = l.comps();
    Some(mesh_edges(mesh).into_iter().enumerate().map(|(i, e)| (e, vals[i * c] as f64)).collect())
}

// ---------------------------------------------------------------------------------------------
// Domain adaptation (Blender's implicit conversion: averages)
// ---------------------------------------------------------------------------------------------

fn finish_avg(sum: &mut [f64], cnt: &[u32], c: usize, ty: AttrType) -> Vec<f32> {
    let mut out = vec![0f32; sum.len()];
    for (i, &n) in cnt.iter().enumerate() {
        for k in 0..c {
            let v = if n > 0 { sum[i * c + k] / n as f64 } else { 0.0 };
            out[i * c + k] = match ty {
                AttrType::Bool => {
                    if v >= 1.0 - 1e-6 { 1.0 } else { 0.0 }
                }
                AttrType::Int => v.round() as f32,
                _ => v as f32,
            };
        }
    }
    out
}

/// Values of `l` converted to domain `to` (`comps` values per element of `to`). Point to face,
/// edge or corner and the other directions average the touching elements, as Blender does; a
/// boolean converted to a larger element is true only when all its parts are.
pub fn adapt(mesh: &PolyMesh, l: &Layer, to: Domain) -> Vec<f32> {
    if l.domain == to {
        return l.data.clone();
    }
    let c = l.comps();
    let nv = mesh.verts.len();
    let nf = mesh.faces.len();
    let off = corner_offsets(mesh);
    let edges = mesh_edges(mesh);
    let eidx = edge_index(&edges);
    let n_to = match to {
        Domain::Point => nv,
        Domain::Edge => edges.len(),
        Domain::Face => nf,
        Domain::Corner => off[nf],
    };
    let mut sum = vec![0f64; n_to * c];
    let mut cnt = vec![0u32; n_to];
    let mut add = |dst: usize, src: &[f32]| {
        for k in 0..c {
            sum[dst * c + k] += src[k] as f64;
        }
        cnt[dst] += 1;
    };
    match (l.domain, to) {
        (Domain::Point, Domain::Edge) => {
            for (ei, &(u, v)) in edges.iter().enumerate() {
                add(ei, l.get(u));
                add(ei, l.get(v));
            }
        }
        (Domain::Point, Domain::Face) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                for &v in &f.verts {
                    add(fi, l.get(v));
                }
            }
        }
        (Domain::Point, Domain::Corner) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                for (ci, &v) in f.verts.iter().enumerate() {
                    add(off[fi] + ci, l.get(v));
                }
            }
        }
        (Domain::Edge, Domain::Point) => {
            for (ei, &(u, v)) in edges.iter().enumerate() {
                add(u, l.get(ei));
                add(v, l.get(ei));
            }
        }
        (Domain::Edge, Domain::Face) | (Domain::Edge, Domain::Corner) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                let k = f.verts.len();
                for ci in 0..k {
                    let (a, b) = (f.verts[ci], f.verts[(ci + 1) % k]);
                    let Some(&ei) = eidx.get(&edge_key(a, b)) else { continue };
                    if to == Domain::Face {
                        add(fi, l.get(ei));
                    } else {
                        // A corner touches the edge after it and the edge before it.
                        add(off[fi] + ci, l.get(ei));
                        add(off[fi] + (ci + 1) % k, l.get(ei));
                    }
                }
            }
        }
        (Domain::Face, Domain::Point) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                for &v in &f.verts {
                    add(v, l.get(fi));
                }
            }
        }
        (Domain::Face, Domain::Edge) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                let k = f.verts.len();
                for ci in 0..k {
                    if let Some(&ei) = eidx.get(&edge_key(f.verts[ci], f.verts[(ci + 1) % k])) {
                        add(ei, l.get(fi));
                    }
                }
            }
        }
        (Domain::Face, Domain::Corner) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                for ci in 0..f.verts.len() {
                    add(off[fi] + ci, l.get(fi));
                }
            }
        }
        (Domain::Corner, Domain::Point) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                for (ci, &v) in f.verts.iter().enumerate() {
                    add(v, l.get(off[fi] + ci));
                }
            }
        }
        (Domain::Corner, Domain::Face) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                for ci in 0..f.verts.len() {
                    add(fi, l.get(off[fi] + ci));
                }
            }
        }
        (Domain::Corner, Domain::Edge) => {
            for (fi, f) in mesh.faces.iter().enumerate() {
                let k = f.verts.len();
                for ci in 0..k {
                    if let Some(&ei) = eidx.get(&edge_key(f.verts[ci], f.verts[(ci + 1) % k])) {
                        add(ei, l.get(off[fi] + ci));
                        add(ei, l.get(off[fi] + (ci + 1) % k));
                    }
                }
            }
        }
        _ => {}
    }
    finish_avg(&mut sum, &cnt, c, l.ty)
}

// ---------------------------------------------------------------------------------------------
// Interpolation inside a polygon
// ---------------------------------------------------------------------------------------------

fn closest_on_seg(p: Vec3, a: Vec3, b: Vec3) -> (f64, f64) {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 1e-300 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((a + ab * t - p).len_sq(), t)
}

/// Corner weights of the point of polygon `fi` (offset by `off`) closest to `p`, and the squared
/// distance to it. Inside the polygon: mean value coordinates of the projected point; on the
/// boundary: linear along the edge.
pub fn face_weights(mesh: &PolyMesh, fi: usize, off: Vec3, p: Vec3) -> (f64, SmallVec<[(usize, f64); 4]>) {
    FacePoly::new(mesh, fi, off).weights(p)
}

/// One polygon of a mesh, to read several points from: what a point far from every corner needs
/// is worked out once.
struct FacePoly<'a> {
    mesh: &'a PolyMesh,
    fi: usize,
    pts: SmallVec<[Vec3; 8]>,
    inner: std::cell::OnceCell<(Vec<[usize; 3]>, f64, Vec3)>,
}

impl<'a> FacePoly<'a> {
    fn new(mesh: &'a PolyMesh, fi: usize, off: Vec3) -> Self {
        let pts = mesh.faces[fi].verts.iter().map(|&v| mesh.verts[v] + off).collect();
        FacePoly { mesh, fi, pts, inner: std::cell::OnceCell::new() }
    }

    /// See [`face_weights`].
    fn weights(&self, p: Vec3) -> (f64, SmallVec<[(usize, f64); 4]>) {
        let pts = &self.pts;
        let k = pts.len();
        let mut w: SmallVec<[(usize, f64); 4]> = SmallVec::new();
        if k == 0 {
            return (f64::INFINITY, w);
        }
        // On a corner, as nearly every point of a surface that an operation left alone.
        if let Some(i) = pts.iter().position(|q| *q == p) {
            w.push((i, 1.0));
            return (0.0, w);
        }
        // Closest boundary point.
        let mut best_b = (f64::INFINITY, 0usize, 0.0f64);
        for i in 0..k {
            let (d, t) = closest_on_seg(p, pts[i], pts[(i + 1) % k]);
            if d < best_b.0 {
                best_b = (d, i, t);
            }
        }
        // Closest interior point (over the face's triangles).
        let mut best_in = f64::INFINITY;
        let mut proj = p;
        let (tris, scale, n) = self.inner.get_or_init(|| {
            let scale = pts.iter().fold(0.0f64, |m, q| m.fmax((*q - pts[0]).len_sq())).sqrt().fmax(1e-12);
            (self.mesh.triangulate_face_corners(self.fi), scale, self.mesh.face_normal(self.fi))
        });
        for &[a, b, c] in tris {
            let q = crate::bvh::closest_pt_on_tri(p, pts[a], pts[b], pts[c]);
            let d = (q - p).len_sq();
            if d < best_in {
                best_in = d;
                proj = q;
            }
        }
        // The boundary point of the projected point (an interior point very close to the boundary
        // counts as on it).
        let mut at_proj = (f64::INFINITY, 0usize, 0.0f64);
        for i in 0..k {
            let (d, t) = closest_on_seg(proj, pts[i], pts[(i + 1) % k]);
            if d < at_proj.0 {
                at_proj = (d, i, t);
            }
        }
        let boundary_first = best_b.0 <= best_in + (scale * 1e-9).powi(2);
        if boundary_first || at_proj.0 <= (scale * 1e-7).powi(2) {
            let (_, i, t) = if boundary_first { best_b } else { at_proj };
            let d = best_b.0.fmin(best_in);
            if t <= 1e-12 {
                w.push((i, 1.0));
            } else if t >= 1.0 - 1e-12 {
                w.push(((i + 1) % k, 1.0));
            } else {
                w.push((i, 1.0 - t));
                w.push(((i + 1) % k, t));
            }
            return (d, w);
        }
        // Mean value coordinates (Floater) at the projected interior point.
        let mut raw: SmallVec<[f64; 8]> = SmallVec::new();
        let mut tans: SmallVec<[f64; 8]> = SmallVec::new();
        let r: SmallVec<[f64; 8]> = pts.iter().map(|q| (*q - proj).len()).collect();
        for i in 0..k {
            let a = pts[i] - proj;
            let b = pts[(i + 1) % k] - proj;
            let ang = a.cross(b).len().fatan2(a.dot(b));
            // Signed by the face orientation so concave polygons stay correct.
            let s = if a.cross(b).dot(*n) < 0.0 { -1.0 } else { 1.0 };
            tans.push((s * ang * 0.5).ftan());
        }
        let mut total = 0.0;
        for i in 0..k {
            let prev = tans[(i + k - 1) % k];
            let v = (prev + tans[i]) / r[i].fmax(1e-300);
            raw.push(v);
            total += v;
        }
        if !total.is_finite() || total.abs() < 1e-300 {
            // Degenerate: nearest corner.
            let (ci, _) = r.iter().enumerate().fold((0, f64::INFINITY), |a, (i, &d)| if d < a.1 { (i, d) } else { a });
            w.push((ci, 1.0));
            return (best_in, w);
        }
        for (i, v) in raw.into_iter().enumerate() {
            let x = v / total;
            if x.abs() > 1e-12 {
                w.push((i, x));
            }
        }
        (best_in, w)
    }
}

/// Blend element values: interpolate (`blends`) or take the value with the largest weight.
fn blend(ty: AttrType, role: Role, c: usize, parts: &[(f64, &[f32])], out: &mut [f32]) {
    out[..c].iter_mut().for_each(|x| *x = 0.0);
    if parts.is_empty() {
        return;
    }
    if role == Role::Members {
        // Blender's vertex-group interpolation: in the group when any source vertex is.
        out[0] = if parts.iter().any(|(w, v)| *w > 1e-9 && v[0] > 0.5) { 1.0 } else { 0.0 };
        return;
    }
    if ty.blends() {
        let tot: f64 = parts.iter().map(|p| p.0).sum();
        let norm = if tot.abs() > 1e-12 { 1.0 / tot } else { 1.0 };
        for k in 0..c {
            let mut s = 0.0f64;
            for (w, v) in parts {
                s += w * v[k] as f64;
            }
            out[k] = (s * norm) as f32;
        }
    } else {
        let best = parts.iter().fold(&parts[0], |a, b| if b.0 > a.0 { b } else { a });
        out[..c].copy_from_slice(&best.1[..c]);
    }
}

// ---------------------------------------------------------------------------------------------
// Carrying layers through other operations
// ---------------------------------------------------------------------------------------------

/// Provenance stamp in a face's lineage: `PROV_BIT | group << 40 | face`.
pub const PROV_BIT: u64 = 1 << 62;
const PROV_GROUP_SHIFT: u32 = 40;
const PROV_FACE_MASK: u64 = (1 << PROV_GROUP_SHIFT) - 1;

/// One source mesh of a carry (the input, an operand, or a placed copy of an operand).
struct Src {
    mesh: PolyMesh,
    group: usize,
    off: Vec3,
    bvh: OnceLock<TriBvh>,
}

/// Layers captured before an operation, to be carried onto its result.
pub struct AttrCarry {
    srcs: Vec<Src>,
    input_topo: u64,
    input_attrs: Attributes,
    orig_lineage: Vec<Vec<u64>>,
    /// Prefer reflected corner matches (mirror-type operations).
    pub mirror_like: bool,
    /// Symmetrize: (point, unit normal towards the replaced half). Points in that half read
    /// the old surface at their mirror image.
    pub mirror_back: Option<(Vec3, Vec3)>,
}

/// How an output vertex or corner gets its value.
#[derive(Clone)]
enum Res {
    None,
    /// Interpolate inside face `face` of source `src` with these corner weights.
    Face { src: usize, face: usize, w: SmallVec<[(usize, f64); 4]> },
}

fn stamp(mesh: &mut PolyMesh, group: usize) -> Vec<u64> {
    let mut orig = Vec::with_capacity(mesh.faces.len());
    for (fi, f) in mesh.faces.iter_mut().enumerate() {
        orig.push(f.lineage);
        f.lineage = PROV_BIT | ((group as u64) << PROV_GROUP_SHIFT) | (fi as u64 & PROV_FACE_MASK);
    }
    orig
}

impl AttrCarry {
    /// Prepare to carry the layers of `input` and of the `operands` (each with its placements,
    /// empty = in place) through an operation. Stamps the faces' lineage with their origin;
    /// [`AttrCarry::finish`] restores it. `None` (nothing stamped) when no mesh has layers.
    pub fn prepare(input: &mut PolyMesh, operands: &mut [(&mut PolyMesh, Vec<Vec3>)]) -> Option<Self> {
        let any = valid(input) || operands.iter().any(|(m, _)| valid(m));
        if !any {
            return None;
        }
        let input_topo = topo_hash(input);
        let input_attrs = if valid(input) { input.attrs.clone() } else { Attributes::default() };
        let mut orig_lineage = Vec::new();
        let mut srcs = Vec::new();
        let mut snap = input.clone();
        if !valid(&snap) {
            snap.attrs = Attributes::default();
        }
        orig_lineage.push(stamp(input, 0));
        srcs.push(Src { mesh: snap, group: 0, off: Vec3::ZERO, bvh: OnceLock::new() });
        for (gi, (m, offs)) in operands.iter_mut().enumerate() {
            let group = gi + 1;
            let mut snap = (**m).clone();
            if !valid(&snap) {
                snap.attrs = Attributes::default();
            }
            orig_lineage.push(stamp(m, group));
            if offs.is_empty() {
                srcs.push(Src { mesh: snap, group, off: Vec3::ZERO, bvh: OnceLock::new() });
            } else {
                for &o in offs.iter() {
                    srcs.push(Src { mesh: snap.clone(), group, off: o, bvh: OnceLock::new() });
                }
            }
        }
        Some(Self { srcs, input_topo, input_attrs, orig_lineage, mirror_like: false, mirror_back: None })
    }

    /// Restore the lineage of `mesh` (a mesh that was stamped but is not the result, e.g. when
    /// the operation failed and the caller keeps it).
    pub fn restore_lineage(&self, mesh: &mut PolyMesh) {
        for f in &mut mesh.faces {
            if let Some((g, j)) = decode(f.lineage) {
                if let Some(&l) = self.orig_lineage.get(g).and_then(|v| v.get(j)) {
                    f.lineage = l;
                }
            }
        }
    }

    /// Put the captured layers on `out` (the operation's result) and restore its faces'
    /// lineage. Returns a note when something could not be carried exactly.
    pub fn finish(self, out: &mut PolyMesh) -> Option<String> {
        // Provenance per output face, then restore the lineage.
        let mut prov: Vec<Option<(usize, usize)>> = Vec::with_capacity(out.faces.len());
        for f in &mut out.faces {
            match decode(f.lineage) {
                Some((g, j)) => {
                    match self.orig_lineage.get(g).and_then(|v| v.get(j)) {
                        Some(&l) => {
                            f.lineage = l;
                            prov.push(Some((g, j)));
                        }
                        None => {
                            f.lineage &= !PROV_BIT;
                            prov.push(None);
                        }
                    }
                }
                None => prov.push(None),
            }
        }
        let h = topo_hash(out);
        // Bones: kept unless the operation set its own; they follow a move, rotation, scale or
        // mirror of the whole part (fitted from the vertices), not a deformation.
        let in_bones = self.input_attrs.bones.clone();
        let out_set_bones = out.attrs.bones != in_bones && !out.attrs.bones.is_empty();
        let moved_bones = if in_bones.is_empty() || out_set_bones {
            None
        } else {
            let mut b = in_bones;
            if let Some(m) = crate::armature::fit_affine(&self.srcs[0].mesh.verts, &out.verts) {
                for x in &mut b {
                    crate::armature_blender::map_bone(x, &m.rows, m.t);
                }
            }
            Some(b)
        };
        if out.attrs.topo == h {
            if let Some(b) = moved_bones {
                out.attrs.bones = b;
            }
            return None; // kept in place, or set (or cleared) by the operation itself
        }
        if h == self.input_topo {
            out.attrs = self.input_attrs;
            if let Some(b) = moved_bones {
                out.attrs.bones = b;
            }
            return None;
        }
        // Layer specs: the input's, then layers only an operand has.
        let mut specs: Vec<(String, Domain, AttrType, Role)> = Vec::new();
        for s in &self.srcs {
            for l in &s.mesh.attrs.layers {
                if !specs.iter().any(|x| x.0 == l.name) {
                    specs.push((l.name.clone(), l.domain, l.ty, l.role));
                }
            }
        }
        let bones = if out_set_bones { out.attrs.bones.clone() } else { moved_bones.unwrap_or_default() };
        let mut shape_meta = self.input_attrs.shape_meta.clone();
        for sm in self.srcs.iter().flat_map(|s| s.mesh.attrs.shape_meta.iter()) {
            if !shape_meta.iter().any(|x| x.name == sm.name) {
                shape_meta.push(sm.clone());
            }
        }
        let mut vgroup_locks = self.input_attrs.vgroup_locks.clone();
        for g in self.srcs.iter().flat_map(|s| s.mesh.attrs.vgroup_locks.iter()) {
            if !vgroup_locks.contains(g) {
                vgroup_locks.push(g.clone());
            }
        }
        // What the op itself allowed stays: join(overlap=true), eyelids, feathers.
        let touching = out.attrs.touching;
        out.attrs = Attributes { topo: h, layers: Vec::new(), bones, shape_meta, vgroup_locks, touching };
        if specs.is_empty() || out.faces.is_empty() {
            return None;
        }
        let mut at = timing::stage("carry: find the old corners");
        let rs = self.resolve(out, &prov);
        at.next("carry: write the layers");
        let mut notes = Vec::new();
        if rs.filled > 0 {
            notes.push(format!("{} vertices far from the old surface took the values of their nearest neighbours", rs.filled));
        }
        let out_edges = mesh_edges(out);
        let out_off = corner_offsets(out);
        // Shape-key offsets are vectors: on a moved copy (mirror, array) they turn with it.
        // So are carried custom normals, which also flip with a reversed face (flip, solidify).
        let turns: Vec<Option<[Vec3; 3]>> = if specs.iter().any(|s| s.3 == Role::ShapeKey || s.0 == NORMAL_LAYER) {
            self.copy_turns(out, &prov)
        } else {
            Vec::new()
        };
        let only_internal = specs.iter().all(|s| s.3 == Role::Internal);
        for (name, domain, ty, role) in specs {
            let c = ty.comps();
            // Source layer per source index (None when the source lacks it or it differs).
            let src_layers: Vec<Option<&Layer>> = self
                .srcs
                .iter()
                .map(|s| s.mesh.attrs.layers.iter().find(|l| l.name == name && l.domain == domain && l.ty == ty))
                .collect();
            let n = match domain {
                Domain::Point => out.verts.len(),
                Domain::Edge => out_edges.len(),
                Domain::Face => out.faces.len(),
                Domain::Corner => out_off[out.faces.len()],
            };
            let mut data = vec![0f32; n * c];
            match domain {
                Domain::Point => {
                    for (vi, r) in rs.verts.iter().enumerate() {
                        if let Res::Face { src, face, w } = r {
                            if let Some(l) = src_layers[*src] {
                                let sm = &self.srcs[*src].mesh;
                                let parts: SmallVec<[(f64, &[f32]); 4]> = w.iter().map(|&(ci, wt)| (wt, l.get(sm.faces[*face].verts[ci]))).collect();
                                blend(ty, role, c, &parts, &mut data[vi * c..vi * c + c]);
                                if let (Role::ShapeKey, Some(Some(m))) = (role, turns.get(vi)) {
                                    let d = &mut data[vi * c..vi * c + 3];
                                    let v = Vec3::new(d[0] as f64, d[1] as f64, d[2] as f64);
                                    d.copy_from_slice(&[m[0].dot(v) as f32, m[1].dot(v) as f32, m[2].dot(v) as f32]);
                                }
                            }
                        }
                    }
                }
                Domain::Corner => {
                    let mut soff: Vec<Option<Vec<usize>>> = vec![None; self.srcs.len()];
                    for (fi, f) in out.faces.iter().enumerate() {
                        for ci in 0..f.verts.len() {
                            let oi = out_off[fi] + ci;
                            if let Res::Face { src, face, w } = &rs.corners[oi] {
                                if let Some(l) = src_layers[*src] {
                                    let so = soff[*src].get_or_insert_with(|| corner_offsets(&self.srcs[*src].mesh));
                                    let base = so[*face];
                                    let parts: SmallVec<[(f64, &[f32]); 4]> = w.iter().map(|&(cj, wt)| (wt, l.get(base + cj))).collect();
                                    blend(ty, role, c, &parts, &mut data[oi * c..oi * c + c]);
                                }
                            }
                        }
                    }
                    if name == NORMAL_LAYER && c == 3 {
                        self.turn_normals(out, &rs, &turns, &out_off, &mut data);
                    }
                }
                Domain::Face => {
                    for (fi, r) in rs.faces.iter().enumerate() {
                        if let Some((src, face)) = r {
                            if let Some(l) = src_layers[*src] {
                                data[fi * c..fi * c + c].copy_from_slice(l.get(*face));
                            }
                        }
                    }
                }
                Domain::Edge => {
                    let mut sidx: Vec<Option<HashMap<(usize, usize), usize>>> = vec![None; self.srcs.len()];
                    for (ei, &(a, b)) in out_edges.iter().enumerate() {
                        let found = if rs.kept { Some((0, edge_key(a, b))) } else { edge_source(&rs.verts[a], &rs.verts[b], &self.srcs) };
                        let Some((src, e)) = found else { continue };
                        let Some(l) = src_layers[src] else { continue };
                        let idx = sidx[src].get_or_insert_with(|| edge_index(&mesh_edges(&self.srcs[src].mesh)));
                        if let Some(&si) = idx.get(&e) {
                            data[ei * c..ei * c + c].copy_from_slice(l.get(si));
                        }
                    }
                }
            }
            out.attrs.layers.push(Layer { name, domain, ty, role, data });
        }
        let what = if only_internal { "marks" } else { "attributes" };
        if notes.is_empty() { None } else { Some(format!("{what}: {}", notes.join("; "))) }
    }

    /// Carried corner normals: turn them with a moved copy (mirror, array) and negate them on an
    /// output face that faces the other way from its (turned) source face (flip, inner shells).
    fn turn_normals(&self, out: &PolyMesh, rs: &Resolution, turns: &[Option<[Vec3; 3]>], off: &[usize], data: &mut [f32]) {
        for (fi, f) in out.faces.iter().enumerate() {
            let Some(Some((src, j))) = rs.faces.get(fi) else { continue };
            let turn = f.verts.first().and_then(|&v| turns.get(v)).copied().flatten();
            let apply = |m: &[Vec3; 3], v: Vec3| Vec3::new(m[0].dot(v), m[1].dot(v), m[2].dot(v));
            let mut ns = self.srcs[*src].mesh.face_normal(*j);
            if let Some(m) = &turn {
                ns = apply(m, ns);
            }
            let no = out.face_normal(fi);
            let flip = ns.dot(no) < -1e-12 * ns.len() * no.len();
            for ci in 0..f.verts.len() {
                let d = &mut data[(off[fi] + ci) * 3..(off[fi] + ci) * 3 + 3];
                let mut v = Vec3::new(d[0] as f64, d[1] as f64, d[2] as f64);
                if let Some(m) = &turn {
                    v = apply(m, v);
                }
                if flip {
                    v = v * -1.0;
                }
                d.copy_from_slice(&[v.x as f32, v.y as f32, v.z as f32]);
            }
        }
    }
}

/// The faces around every vertex.
fn vertex_faces(mesh: &PolyMesh) -> Vec<SmallVec<[usize; 6]>> {
    let mut out = vec![SmallVec::new(); mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            if let Some(l) = out.get_mut(v) {
                if !l.contains(&fi) {
                    l.push(fi);
                }
            }
        }
    }
    out
}

fn decode(l: u64) -> Option<(usize, usize)> {
    if l & PROV_BIT == 0 {
        return None;
    }
    let g = ((l & !PROV_BIT) >> PROV_GROUP_SHIFT) as usize;
    Some((g, (l & PROV_FACE_MASK) as usize))
}

/// The old edge both ends of a new edge come from (their weights lie on one old edge), as
/// `(source, edge key)`.
fn edge_source(a: &Res, b: &Res, srcs: &[Src]) -> Option<(usize, (usize, usize))> {
    let (Res::Face { src: sa, face: fa, w: wa }, Res::Face { src: sb, face: fb, w: wb }) = (a, b) else { return None };
    if sa != sb {
        return None;
    }
    let m = &srcs[*sa].mesh;
    let mut vs: SmallVec<[usize; 4]> = SmallVec::new();
    for &(ci, w) in wa.iter() {
        if w.abs() > 1e-9 {
            vs.push(m.faces[*fa].verts[ci]);
        }
    }
    for &(ci, w) in wb.iter() {
        if w.abs() > 1e-9 {
            vs.push(m.faces[*fb].verts[ci]);
        }
    }
    vs.sort_unstable();
    vs.dedup();
    if vs.len() != 2 {
        return None;
    }
    let e = edge_key(vs[0], vs[1]);
    // Must be an edge of the source (consecutive corners of a face).
    let is_edge = [(*fa), (*fb)].iter().any(|&fi| {
        let f = &m.faces[fi];
        let k = f.verts.len();
        (0..k).any(|i| edge_key(f.verts[i], f.verts[(i + 1) % k]) == e)
    });
    is_edge.then_some((*sa, e))
}

struct Resolution {
    verts: Vec<Res>,
    corners: Vec<Res>,
    faces: Vec<Option<(usize, usize)>>,
    filled: usize,
    /// The operation kept the input's vertex indices (`index_kept`).
    kept: bool,
}

impl AttrCarry {
    fn srcs_of_group(&self, g: usize) -> impl Iterator<Item = usize> + '_ {
        self.srcs.iter().enumerate().filter(move |(_, s)| s.group == g).map(|(i, _)| i)
    }

    fn global_nearest(&self, p: Vec3, groups: &[bool]) -> Option<(usize, usize, f64)> {
        let mut best: Option<(usize, usize, f64)> = None;
        for (si, s) in self.srcs.iter().enumerate() {
            if !groups.get(s.group).copied().unwrap_or(false) || s.mesh.faces.is_empty() {
                continue;
            }
            let bvh = s.bvh.get_or_init(|| {
                if s.off == Vec3::ZERO {
                    return TriBvh::build(&s.mesh);
                }
                let mut m = s.mesh.clone();
                m.translate(s.off);
                TriBvh::build(&m)
            });
            if let Some(hit) = bvh.closest_point(p) {
                if best.is_none_or(|b| hit.dist_sq < b.2) {
                    best = Some((si, hit.face_idx, hit.dist_sq));
                }
            }
        }
        best
    }

    /// A deformer that also split faces (non-planar quads triangulated after the move) keeps the
    /// vertex numbering: every output face uses only vertices of the face it came from. Then
    /// every vertex, corner and edge maps back by index, wherever the vertices moved.
    fn index_kept(&self, out: &PolyMesh, prov: &[Option<(usize, usize)>]) -> Option<Resolution> {
        let s0 = self.srcs.first()?;
        let (nv, nf) = (out.verts.len(), out.faces.len());
        if nv != s0.mesh.verts.len() || nf == 0 || s0.off != Vec3::ZERO {
            return None;
        }
        let ok = out.faces.iter().enumerate().all(|(fi, f)| match prov[fi] {
            Some((g, j)) if g == s0.group && j < s0.mesh.faces.len() => f.verts.iter().all(|v| s0.mesh.faces[j].verts.contains(v)),
            _ => false,
        });
        if !ok {
            return None;
        }
        let off = corner_offsets(out);
        let mut verts = vec![Res::None; nv];
        let mut corners = vec![Res::None; off[nf]];
        let mut faces = vec![None; nf];
        for (fi, f) in out.faces.iter().enumerate() {
            let (_, j) = prov[fi]?;
            faces[fi] = Some((0, j));
            for (ci, &v) in f.verts.iter().enumerate() {
                let sc = s0.mesh.faces[j].verts.iter().position(|&x| x == v)?;
                let mut w = SmallVec::new();
                w.push((sc, 1.0));
                let r = Res::Face { src: 0, face: j, w };
                if matches!(verts[v], Res::None) {
                    verts[v] = r.clone();
                }
                corners[off[fi] + ci] = r;
            }
        }
        Some(Resolution { verts, corners, faces, filled: 0, kept: true })
    }

    fn resolve(&self, out: &PolyMesh, prov: &[Option<(usize, usize)>]) -> Resolution {
        let nv = out.verts.len();
        let nf = out.faces.len();
        let mut bb = Aabb::empty();
        for s in &self.srcs {
            for &p in &s.mesh.verts {
                bb.include(p + s.off);
            }
        }
        for &p in &out.verts {
            bb.include(p);
        }
        let diag = if bb.is_valid() { bb.size().len().fmax(1e-9) } else { 1.0 };
        let eps_on = (diag * 1e-7).powi(2);
        // Faces around each vertex and edge lengths.
        let mut vfaces: Vec<SmallVec<[(usize, usize); 6]>> = vec![SmallVec::new(); nv];
        let mut vlen = vec![0f64; nv];
        for (fi, f) in out.faces.iter().enumerate() {
            let k = f.verts.len();
            for ci in 0..k {
                let (a, b) = (f.verts[ci], f.verts[(ci + 1) % k]);
                vfaces[a].push((fi, ci));
                let l = (out.verts[a] - out.verts[b]).len();
                vlen[a] = vlen[a].fmax(l);
                vlen[b] = vlen[b].fmax(l);
            }
        }
        if let Some(r) = self.index_kept(out, prov) {
            return r;
        }
        // Source candidates per provenance (group, face).
        let cands = |carry: &AttrCarry, g: usize, j: usize| -> SmallVec<[usize; 2]> {
            carry.srcs_of_group(g).filter(|&si| j < carry.srcs[si].mesh.faces.len()).collect()
        };
        // Corner alignments of copied faces: out face -> (src, src corner per out corner).
        type Copied = Option<(usize, SmallVec<[usize; 8]>)>;
        let align: Vec<OnceLock<Copied>> = (0..nf).map(|_| OnceLock::new()).collect();
        let align = |fi: usize| align[fi].get_or_init(|| self.align_face(out, fi, prov[fi]));
        let mut contributing = vec![false; self.orig_lineage.len()];
        contributing[0] = true;
        for p in prov.iter().flatten() {
            if let Some(c) = contributing.get_mut(p.0) {
                *c = true;
            }
        }
        let vertex = |vi: usize| -> Res {
            if vfaces[vi].is_empty() {
                return Res::None;
            }
            let p = self.read_at(out.verts[vi]);
            let mut best: Option<(f64, Res)> = None;
            for &(fi, _) in &vfaces[vi] {
                // Nothing beats a point on the input itself.
                if matches!(&best, Some((d, Res::Face { src, .. })) if *d == 0.0 && self.srcs[*src].group == 0) {
                    break;
                }
                let Some((g, j)) = prov[fi] else { continue };
                for si in cands(self, g, j) {
                    let s = &self.srcs[si];
                    let (d, w) = face_weights(&s.mesh, j, s.off, p);
                    // On the surface of several sources (a boolean seam): the input wins.
                    let d = if d <= eps_on { 0.0 } else { d };
                    let better = match &best {
                        None => true,
                        Some((bd, Res::Face { src: bs, .. })) => d < *bd || (d == *bd && self.srcs[si].group < self.srcs[*bs].group),
                        Some(_) => true,
                    };
                    if better {
                        best = Some((d, Res::Face { src: si, face: j, w }));
                    }
                }
            }
            if best.as_ref().is_some_and(|(d, _)| *d <= eps_on) {
                return best.map_or(Res::None, |b| b.1);
            }
            // A corner of a copied (congruent) face.
            for &(fi, ci) in &vfaces[vi] {
                if let Some((si, map)) = align(fi) {
                    let (_, j) = prov[fi].expect("faces with an alignment have a provenance");
                    let mut w = SmallVec::new();
                    w.push((map[ci], 1.0));
                    return Res::Face { src: *si, face: j, w };
                }
            }
            let far = (vlen[vi] * 1.0).fmax(diag * 1e-4);
            if let Some((d, r)) = best {
                return if d <= far * far { r } else { Res::None };
            }
            // No provenance: the nearest point of the old surface.
            match self.global_nearest(p, &contributing) {
                Some((si, fj, d2)) if d2 <= far * far => {
                    let s = &self.srcs[si];
                    let (_, w) = face_weights(&s.mesh, fj, s.off, p);
                    Res::Face { src: si, face: fj, w }
                }
                _ => Res::None,
            }
        };
        let mut verts: Vec<Res> = crate::par::runs(nv, 1000, |run| run.map(vertex).collect::<Vec<_>>()).into_iter().flatten().collect();
        let resolved: Vec<bool> = verts.iter().map(|r| matches!(r, Res::Face { .. })).collect();
        // Unresolved vertices: nearest resolved vertex along the edges; whole shells without
        // any: the nearest point of the old surface.
        let mut filled = 0;
        if resolved.iter().enumerate().any(|(i, r)| !r && !vfaces[i].is_empty()) {
            let mut adj: Vec<SmallVec<[usize; 6]>> = vec![SmallVec::new(); nv];
            for f in &out.faces {
                let k = f.verts.len();
                for ci in 0..k {
                    let (a, b) = (f.verts[ci], f.verts[(ci + 1) % k]);
                    adj[a].push(b);
                    adj[b].push(a);
                }
            }
            let mut q: VecDeque<usize> = (0..nv).filter(|&i| resolved[i]).collect();
            let mut seen = resolved;
            while let Some(v) = q.pop_front() {
                for &u in &adj[v] {
                    if !seen[u] {
                        seen[u] = true;
                        verts[u] = verts[v].clone();
                        filled += 1;
                        q.push_back(u);
                    }
                }
            }
            for vi in 0..nv {
                if !seen[vi] && !vfaces[vi].is_empty() {
                    if let Some((si, fj, _)) = self.global_nearest(out.verts[vi], &contributing) {
                        let s = &self.srcs[si];
                        let (_, w) = face_weights(&s.mesh, fj, s.off, out.verts[vi]);
                        verts[vi] = Res::Face { src: si, face: fj, w };
                        filled += 1;
                    }
                }
            }
        }
        // Corners: inside the face the output face came from. A face without a provenance (an op
        // that does not stamp lineage, e.g. a midpoint split) takes the old face nearest its
        // centroid, so all its corners read one old face: at a UV seam the vertex alone would
        // pick any of the faces around it.
        let src_vfaces: Vec<OnceLock<Vec<SmallVec<[usize; 6]>>>> = self.srcs.iter().map(|_| OnceLock::new()).collect();
        let corners_of = |fi: usize, corners: &mut Vec<Res>| {
            let f = &out.faces[fi];
            let mut plan: SmallVec<[Option<Res>; 8]> = SmallVec::new();
            let mut old: SmallVec<[(usize, FacePoly); 2]> = SmallVec::new();
            match prov[fi] {
                None => {
                    if let Some((si, fj, _)) = self.global_nearest(out.face_centroid(fi), &contributing) {
                        let vf = src_vfaces[si].get_or_init(|| vertex_faces(&self.srcs[si].mesh));
                        plan = self.unstamped_corners(out, fi, si, fj, vf, eps_on, &vlen, diag);
                    }
                }
                Some((g, j)) => old.extend(cands(self, g, j).into_iter().map(|si| (si, FacePoly::new(&self.srcs[si].mesh, j, self.srcs[si].off)))),
            }
            let mut tris = None;
            let mut corner = |ci: usize, v: usize| -> Res {
                if let Some(r) = plan.get_mut(ci).and_then(|r| r.take()) {
                    return r;
                }
                let Some((_, j)) = prov[fi] else { return verts[v].clone() };
                let pt = self.read_at(out.verts[v]);
                let mut best: Option<(f64, Res)> = None;
                for (si, poly) in &old {
                    if best.as_ref().is_some_and(|b| b.0 == 0.0) {
                        break;
                    }
                    let (d, w) = poly.weights(pt);
                    if best.as_ref().is_none_or(|b| d < b.0) {
                        best = Some((d, Res::Face { src: *si, face: j, w }));
                    }
                }
                if best.as_ref().is_some_and(|(d, _)| *d <= eps_on) {
                    return best.map_or(Res::None, |b| b.1);
                }
                if let Some((si, map)) = align(fi) {
                    let mut w = SmallVec::new();
                    w.push((map[ci], 1.0));
                    return Res::Face { src: *si, face: j, w };
                }
                // Flat pieces joined again: the face reaches over several old ones but names only
                // one. Outside that one, read the old face that lies under this corner.
                if best.is_some() {
                    let tris = tris.get_or_insert_with(|| out.triangulate_face_corners(fi));
                    if let Some(t) = tris.iter().find(|t| t.contains(&ci)) {
                        let mid = (out.verts[f.verts[t[0]]] + out.verts[f.verts[t[1]]] + out.verts[f.verts[t[2]]]) * (1.0 / 3.0);
                        let inside = self.read_at(out.verts[v] + (mid - out.verts[v]) * 1e-3);
                        if let Some((si, fj, d2)) = self.global_nearest(inside, &contributing) {
                            let s = &self.srcs[si];
                            let (d, w) = face_weights(&s.mesh, fj, s.off, pt);
                            if d2 <= eps_on && d <= eps_on {
                                return Res::Face { src: si, face: fj, w };
                            }
                        }
                    }
                }
                if let Some((d, r)) = best {
                    let far = vlen[v].fmax(diag * 1e-4);
                    if d <= far * far {
                        return r;
                    }
                }
                verts[v].clone()
            };
            for (ci, &v) in f.verts.iter().enumerate() {
                corners.push(corner(ci, v));
            }
        };
        let corners: Vec<Res> = crate::par::runs(nf, 500, |run| {
            let mut c = Vec::with_capacity(run.len() * 4);
            for fi in run {
                corners_of(fi, &mut c);
            }
            c
        })
        .into_iter()
        .flatten()
        .collect();
        // Faces: their origin, else the old face nearest the centroid.
        let mut faces: Vec<Option<(usize, usize)>> = vec![None; nf];
        for fi in 0..nf {
            if let Some((g, j)) = prov[fi] {
                let c = out.face_centroid(fi);
                let mut best: Option<(f64, usize)> = None;
                for si in cands(self, g, j) {
                    let s = &self.srcs[si];
                    let d = (s.mesh.face_centroid(j) + s.off - c).len_sq();
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, si));
                    }
                }
                if let Some((_, si)) = best {
                    faces[fi] = Some((si, j));
                    continue;
                }
            }
            let c = out.face_centroid(fi);
            if let Some((si, fj, _)) = self.global_nearest(c, &contributing) {
                faces[fi] = Some((si, fj));
            }
        }
        Resolution { verts, corners, faces, filled, kept: false }
    }

    /// Per output vertex: the linear part (rows) of the rigid motion that made its face a moved
    /// copy of the source face (rotation for arrays, reflection for mirrors), when not identity.
    fn copy_turns(&self, out: &PolyMesh, prov: &[Option<(usize, usize)>]) -> Vec<Option<[Vec3; 3]>> {
        let mut turns: Vec<Option<[Vec3; 3]>> = vec![None; out.verts.len()];
        let mut done = vec![false; out.verts.len()];
        for (fi, f) in out.faces.iter().enumerate() {
            if f.verts.iter().all(|&v| done[v]) {
                continue;
            }
            let Some((si, map)) = self.align_face(out, fi, prov[fi]) else { continue };
            let k = f.verts.len();
            let s = &self.srcs[si].mesh;
            let Some((_, j)) = prov[fi] else { continue };
            let sf = &s.faces[j];
            let p: SmallVec<[Vec3; 8]> = f.verts.iter().map(|&v| out.verts[v]).collect();
            let q: SmallVec<[Vec3; 8]> = (0..k).map(|i| s.verts[sf.verts[map[i]]]).collect();
            // A face still on its source face did not move: a symmetric face (a square) also
            // matches reversed, which must not read as a reflection.
            let scale = q.iter().fold(0.0f64, |m, x| m.fmax((*x - q[0]).len())).fmax(1e-12);
            if p.iter().all(|a| q.iter().any(|b| (*a - *b).len() <= scale * 1e-6)) {
                for &v in &f.verts {
                    done[v] = true;
                }
                continue;
            }
            let reversed = k >= 3 && map[1] == (map[0] + k - 1) % k;
            let (a, b) = (q[1] - q[0], q[2] - q[0]);
            let (a2, b2) = (p[1] - p[0], p[2] - p[0]);
            let n = a.cross(b);
            let n2 = a2.cross(b2) * if reversed { -1.0 } else { 1.0 };
            let Some(inv) = inverse_cols(a, b, n) else { continue };
            // M = [a2 b2 n2] * [a b n]^-1, as rows.
            let m = mul_cols_rows([a2, b2, n2], inv);
            let ident = (m[0] - Vec3::X).len() + (m[1] - Vec3::Y).len() + (m[2] - Vec3::Z).len() < 1e-9;
            for &v in &f.verts {
                if !done[v] {
                    done[v] = true;
                    turns[v] = if ident { None } else { Some(m) };
                }
            }
        }
        turns
    }

    /// Where an output point reads the old surface: its mirror image when it lies in the half a
    /// symmetrize replaced, else itself.
    fn read_at(&self, p: Vec3) -> Vec3 {
        match self.mirror_back {
            Some((o, n)) => {
                let d = (p - o).dot(n);
                if d > 0.0 { p - n * (2.0 * d) } else { p }
            }
            None => p,
        }
    }

    /// Corners of an output face without a provenance, read from `home` (the old face of source
    /// `si` nearest the face's centroid) and its neighbours:
    /// - a face that is a shrunk or grown copy of `home` (same corner count, every corner nearest
    ///   its own old corner, in order: an inner shell, an offset copy) takes the old corners as
    ///   they are, as Blender copies the loops;
    /// - otherwise each corner lying on old faces around `home` reads the one of them nearest the
    ///   face's centroid (so a corner at a UV seam reads the side the face lies on), else its
    ///   projection onto `home` when near it.
    #[expect(clippy::too_many_arguments, reason = "internal step of resolve() sharing its precomputed tables")]
    fn unstamped_corners(
        &self,
        out: &PolyMesh,
        fi: usize,
        si: usize,
        home: usize,
        vf: &[SmallVec<[usize; 6]>],
        eps_on: f64,
        vlen: &[f64],
        diag: f64,
    ) -> SmallVec<[Option<Res>; 8]> {
        let s = &self.srcs[si];
        let f = &out.faces[fi];
        let k = f.verts.len();
        let p: SmallVec<[Vec3; 8]> = f.verts.iter().map(|&v| out.verts[v]).collect();
        let hf = &s.mesh.faces[home];
        let q: SmallVec<[Vec3; 8]> = hf.verts.iter().map(|&v| s.mesh.verts[v] + s.off).collect();
        if hf.verts.len() == k && k >= 3 {
            let min_edge = (0..k).map(|i| (q[(i + 1) % k] - q[i]).len()).fold(f64::INFINITY, f64::fmin);
            let map: SmallVec<[usize; 8]> = p
                .iter()
                .map(|a| (0..k).min_by(|&x, &y| (q[x] - *a).len_sq().total_cmp(&(q[y] - *a).len_sq())).unwrap_or(0))
                .collect();
            let near = p.iter().zip(&map).all(|(a, &m)| (q[m] - *a).len() < 0.25 * min_edge);
            let fwd = (0..k).all(|i| map[(i + 1) % k] == (map[i] + 1) % k);
            let bwd = (0..k).all(|i| map[(i + 1) % k] == (map[i] + k - 1) % k);
            if near && (fwd || bwd) {
                return map
                    .iter()
                    .map(|&m| {
                        let mut w = SmallVec::new();
                        w.push((m, 1.0));
                        Some(Res::Face { src: si, face: home, w })
                    })
                    .collect();
            }
        }
        let c = out.face_centroid(fi);
        let mut cands: SmallVec<[(f64, usize); 16]> = SmallVec::new();
        for &v in &hf.verts {
            for &cf in &vf[v] {
                if !cands.iter().any(|x| x.1 == cf) {
                    cands.push((face_weights(&s.mesh, cf, s.off, c).0, cf));
                }
            }
        }
        cands.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        f.verts
            .iter()
            .map(|&v| {
                let pt = out.verts[v];
                for &(_, cf) in &cands {
                    let (d, w) = face_weights(&s.mesh, cf, s.off, pt);
                    if d <= eps_on {
                        return Some(Res::Face { src: si, face: cf, w });
                    }
                }
                let (d, w) = face_weights(&s.mesh, home, s.off, pt);
                let far = vlen[v].fmax(diag * 1e-4);
                (d <= far * far).then_some(Res::Face { src: si, face: home, w })
            })
            .collect()
    }

    /// Corner map of an output face that is a moved copy of its origin face (same corner count,
    /// same shape). Prefers the identity order (reversed for mirror-type operations).
    fn align_face(&self, out: &PolyMesh, fi: usize, prov: Option<(usize, usize)>) -> Option<(usize, SmallVec<[usize; 8]>)> {
        let (g, j) = prov?;
        let f = &out.faces[fi];
        let k = f.verts.len();
        let p: SmallVec<[Vec3; 8]> = f.verts.iter().map(|&v| out.verts[v]).collect();
        for si in self.srcs_of_group(g) {
            let s = &self.srcs[si];
            let Some(sf) = s.mesh.faces.get(j) else { continue };
            if sf.verts.len() != k || k < 3 {
                continue;
            }
            let q: SmallVec<[Vec3; 8]> = sf.verts.iter().map(|&v| s.mesh.verts[v]).collect();
            let scale = q.iter().fold(0.0f64, |m, x| m.fmax((*x - q[0]).len())).fmax(1e-12);
            let tol = scale * 1e-5;
            let mut orders: SmallVec<[(bool, usize); 16]> = SmallVec::new();
            if self.mirror_like {
                orders.push((true, k - 1));
            }
            orders.push((false, 0));
            for sh in 1..k {
                orders.push((false, sh));
            }
            for sh in 0..k {
                if !(self.mirror_like && sh == k - 1) {
                    orders.push((true, sh));
                }
            }
            for (rev, sh) in orders {
                let map = |i: usize| if rev { (sh + k - i) % k } else { (sh + i) % k };
                let ok = (0..k).all(|a| {
                    (1..k).all(|step| {
                        let b = (a + step) % k;
                        ((p[a] - p[b]).len() - (q[map(a)] - q[map(b)]).len()).abs() <= tol
                    })
                });
                if ok {
                    // Must actually have moved (else the on-face rule already applied).
                    return Some((si, (0..k).map(map).collect()));
                }
            }
        }
        None
    }
}

/// Carry the layers of `src` onto `dst` by position only (no provenance): used by operations
/// that build their result outside the script carry (e.g. a deformer's internal subdivision).
pub fn carry_by_position(src: &PolyMesh, dst: &mut PolyMesh) -> Option<String> {
    if !valid(src) {
        return None;
    }
    let mut s = src.clone();
    let mut carry = AttrCarry::prepare(&mut s, &mut [])?;
    // No provenance on dst: every vertex goes through the nearest-surface rule.
    carry.orig_lineage[0].clear();
    carry.finish(dst)
}

/// Rows of the inverse of the matrix with columns `a b c` (`None` when singular).
fn inverse_cols(a: Vec3, b: Vec3, c: Vec3) -> Option<[Vec3; 3]> {
    let det = a.dot(b.cross(c));
    if det.abs() < 1e-300 || !det.is_finite() {
        return None;
    }
    Some([b.cross(c) * (1.0 / det), c.cross(a) * (1.0 / det), a.cross(b) * (1.0 / det)])
}

/// Rows of `[x y z] * R` where `x y z` are columns and `R` is given by rows.
fn mul_cols_rows(cols: [Vec3; 3], r: [Vec3; 3]) -> [Vec3; 3] {
    // (C R)_{ij} = sum_k C_{ik} R_{kj}; C_{ik} = cols[k][i].
    let comp = |v: Vec3, i: usize| match i {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    };
    let row = |i: usize| {
        let c0 = comp(cols[0], i);
        let c1 = comp(cols[1], i);
        let c2 = comp(cols[2], i);
        r[0] * c0 + r[1] * c1 + r[2] * c2
    };
    [row(0), row(1), row(2)]
}
