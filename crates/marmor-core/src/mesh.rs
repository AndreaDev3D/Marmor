//! Polyhedral B-Rep mesh with double-precision vertices, half-edge adjacency queries,
//! persistent topological lineage, and semantic face tags.

use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use crate::hash::HashMap;
use std::collections::BTreeMap;

pub type LineageId = u64;

#[inline]
fn default_emissive_strength() -> f32 {
    1.0
}

#[inline]
fn default_ior() -> f32 {
    1.5
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Material {
    pub name: String,
    /// Display sRGB `[r, g, b]` plus linear `alpha` in `0.0..=1.0`.
    /// Converted to linear RGB on glTF 2.0 `baseColorFactor` export.
    pub color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Display sRGB emissive color `[r, g, b]` in `0.0..=1.0` (all zeros = non-emissive).
    #[serde(default)]
    pub emissive: [f32; 3],
    /// Emissive intensity multiplier (`>= 0.0`, default `1.0`; emits `KHR_materials_emissive_strength` when `!= 1.0`).
    #[serde(default = "default_emissive_strength")]
    pub emissive_strength: f32,
    /// Optical transmission factor `0.0..=1.0` (`KHR_materials_transmission`) for glass/water.
    #[serde(default)]
    pub transmission: f32,
    /// Index of refraction (`1.0..=3.0`, default `1.5`; emits `KHR_materials_ior` when `!= 1.5`).
    #[serde(default = "default_ior")]
    pub ior: f32,
    /// Render both sides of faces (emits glTF `doubleSided: true`).
    #[serde(default)]
    pub double_sided: bool,
    /// Image textures, alpha mode, UV transform and clearcoat; see [`crate::texture`]. Not
    /// serialized with the mesh (`.glb` carries them).
    #[serde(skip)]
    pub maps: Option<std::sync::Arc<crate::texture::MaterialMaps>>,
    /// Paint layers over the values and textures above, until `bake` turns them into textures.
    #[serde(skip)]
    pub paint: Option<std::sync::Arc<crate::paint::Paint>>,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: "default".into(),
            color: [0.78, 0.80, 0.84, 1.0],
            metallic: 0.0,
            roughness: 0.55,
            emissive: [0.0, 0.0, 0.0],
            emissive_strength: 1.0,
            transmission: 0.0,
            ior: 1.5,
            double_sided: false,
            maps: None,
            paint: None,
        }
    }
}

impl Material {
    /// True when the material uses alpha blending (`color[3] < 1.0`).
    #[inline]
    pub fn is_alpha_blended(&self) -> bool {
        self.color[3] < 1.0 - 1e-4
    }

    /// True when the material reads image textures (its faces need UVs).
    pub fn has_textures(&self) -> bool {
        self.maps.as_ref().is_some_and(|m| m.has_textures())
    }

    /// True when any emissive channel is non-zero with positive strength.
    #[inline]
    pub fn has_emissive(&self) -> bool {
        self.emissive_strength > 1e-4
            && (self.emissive[0] > 1e-6 || self.emissive[1] > 1e-6 || self.emissive[2] > 1e-6)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Face {
    pub verts: SmallVec<[usize; 4]>,
    pub lineage: LineageId,
    pub tags: SmallVec<[String; 2]>,
    pub op_id: u32,
    #[serde(default)]
    pub mat_id: u16,
    #[serde(default)]
    pub uvs: Vec<[f32; 2]>,
}

impl Face {
    pub fn new(verts: impl Into<SmallVec<[usize; 4]>>, lineage: LineageId, op_id: u32) -> Self {
        Self {
            verts: verts.into(),
            lineage,
            tags: SmallVec::new(),
            op_id,
            mat_id: 0,
            uvs: Vec::new(),
        }
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        let t = tag.into();
        if !self.tags.iter().any(|x| x == &t) {
            self.tags.push(t);
        }
        self
    }

    pub fn add_tag(&mut self, tag: impl Into<String>) {
        let t = tag.into();
        if !self.tags.iter().any(|x| x == &t) {
            self.tags.push(t);
        }
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// Canonical undirected edge key (min_v, max_v).
#[inline]
pub fn edge_key(a: usize, b: usize) -> (usize, usize) {
    if a < b { (a, b) } else { (b, a) }
}

/// Adjacency index computed on demand for O(1) topological queries.
#[derive(Debug, Clone)]
pub struct EdgeAdjacency {
    /// Undirected edge -> list of incident face indices.
    pub edge_faces: HashMap<(usize, usize), SmallVec<[usize; 2]>>,
    /// Directed half-edge (u, v) -> count of faces using it in that direction.
    pub directed_counts: HashMap<(usize, usize), usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolyMesh {
    pub verts: Vec<Vec3>,
    pub faces: Vec<Face>,
    #[serde(default)]
    pub materials: Vec<Material>,
    #[serde(default)]
    pub smooth_angle_deg: Option<f64>,
    #[serde(default)]
    pub weighted_normals: bool,
    /// Open-surface part kind (opt-in, see [`crate::surface`]): open boundary edges are allowed
    /// and solid-only checks, operations and exports do not apply. `false` = closed solid.
    #[serde(default)]
    pub surface: bool,
    /// The active UV map is a layout made for this part, by a UV op or by whoever wrote the file it
    /// was read from, and not the usual one of a primitive: a bake keeps it where it can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_uvs: bool,
    /// Stored edge marks (seams, sharp), extra UV maps and custom normals; see [`crate::marks`].
    #[serde(default, skip_serializing_if = "crate::marks::MeshMarks::is_empty")]
    pub marks: crate::marks::MeshMarks,
    /// Named data layers on points, edges, faces and corners; see [`crate::attributes`].
    #[serde(default, skip_serializing_if = "crate::attributes::Attributes::is_empty")]
    pub attrs: crate::attributes::Attributes,
    /// Multiresolution stack (base cage, levels, displacement); see [`crate::multires`].
    #[serde(skip)]
    pub multires: Option<std::sync::Arc<crate::multires::Multires>>,
    /// The part's object origin in world coordinates (Blender's object location): (0,0,0) for a
    /// new part, set by a primitive's `at=` / `center=` / `z0=`, moved with the whole part by
    /// [`PolyMesh::translate_object`], [`PolyMesh::rotate_object_deg`] and
    /// [`PolyMesh::scale_object`]; geometry edits leave it where it is. Simple Deform, Wave,
    /// Cast, Displace (local), Normal Edit and Vertex Weight Proximity work about it, as Blender's
    /// modifiers work about the object origin. The plain `translate` / `rotate_deg` / `scale`
    /// move the vertices only.
    #[serde(default = "origin_zero", skip_serializing_if = "origin_is_zero")]
    pub origin: Vec3,
    next_lineage: LineageId,
}

fn origin_zero() -> Vec3 {
    Vec3::ZERO
}

fn origin_is_zero(o: &Vec3) -> bool {
    *o == Vec3::ZERO
}

impl Default for PolyMesh {
    fn default() -> Self {
        Self::new()
    }
}

/// Auto-smooth dihedral threshold in degrees: new parts are auto smoothed at Blender's Shade
/// Auto Smooth / Smooth by Angle default (30), and `smooth(by_angle=true)` uses it too.
pub const DEFAULT_SMOOTH_ANGLE_DEG: f64 = 30.0;

impl PolyMesh {
    pub fn new() -> Self {
        Self {
            verts: Vec::new(),
            faces: Vec::new(),
            materials: Vec::new(),
            smooth_angle_deg: Some(DEFAULT_SMOOTH_ANGLE_DEG),
            // Corner-angle weighting, as Blender's Shade Smooth (`smooth(weight="area")` opts in).
            weighted_normals: false,
            surface: false,
            own_uvs: false,
            marks: Default::default(),
            attrs: Default::default(),
            multires: None,
            origin: Vec3::ZERO,
            next_lineage: 1,
        }
    }

    /// All that decides what comes out of a step that reads this mesh, for [`crate::cache`]. The
    /// numbers that only tell faces and steps apart are left out: they change with every line
    /// added above.
    pub fn write_key(&self, k: &mut crate::cache::Key) {
        // Named one by one, so that a new field cannot be forgotten here.
        let Self { verts, faces, materials, smooth_angle_deg, weighted_normals, surface, own_uvs, marks, attrs, multires, origin, next_lineage: _ } = self;
        k.word(verts.len() as u64);
        verts.iter().for_each(|v| [v.x, v.y, v.z].iter().for_each(|x| k.word(x.to_bits())));
        k.word(faces.len() as u64);
        for Face { verts, lineage: _, tags, op_id: _, mat_id, uvs } in faces {
            k.word((verts.len() as u64) << 32 | (uvs.len() as u64) << 16 | u64::from(*mat_id));
            verts.iter().for_each(|&v| k.word(v as u64));
            uvs.iter().for_each(|uv| k.word(u64::from(uv[0].to_bits()) << 32 | u64::from(uv[1].to_bits())));
            if !tags.is_empty() {
                k.all(tags);
            }
        }
        k.all(&(materials, smooth_angle_deg, weighted_normals, surface, own_uvs, marks, attrs, multires, origin));
    }

    /// Compute per-face-corner shading normals respecting `smooth_angle_deg` and `weighted_normals`.
    /// When `smooth_angle_deg` is `None`, returns flat face normals with guaranteed unit-length
    /// fallback from incident non-degenerate faces on collinear/micro-sliver faces.
    pub fn compute_corner_normals(&self) -> Vec<Vec<Vec3>> {
        // Custom split normals and per-edge sharp marks (crate::normals) take over when present.
        if let Some(out) = crate::normals::marked_corner_normals(self) {
            return out;
        }
        // Smooth shading groups flat patches, so splitting faces without changing the shape
        // (imprint, knife, seams) does not change it (crate::shading).
        if let Some(angle) = self.smooth_angle_deg {
            let w = if self.weighted_normals { crate::normals::Weighting::AreaAngle } else { crate::normals::Weighting::Angle };
            return crate::shading::corner_normals(self, Some(angle), &crate::hash::HashSet::default(), w);
        }
        let nf = self.faces.len();
        let face_n: Vec<Vec3> = (0..nf).map(|fi| self.face_normal(fi)).collect();
        let any_degen = face_n.iter().any(|n| n.len_sq() <= 1e-18);

        if self.smooth_angle_deg.is_none() && !any_degen {
            return (0..nf)
                .map(|fi| vec![face_n[fi]; self.faces[fi].verts.len()])
                .collect();
        }

        let cos_thresh = self
            .smooth_angle_deg
            .map(|deg| deg.clamp(0.0, 180.0).to_radians().fcos());
        let face_area: Vec<f64> = if self.weighted_normals || any_degen {
            (0..nf).map(|fi| self.face_area(fi).fmax(1e-12)).collect()
        } else {
            vec![1.0; nf]
        };

        let mut v_faces: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.verts.len()];
        for (fi, f) in self.faces.iter().enumerate() {
            for (ci, &vi) in f.verts.iter().enumerate() {
                if vi < v_faces.len() {
                    v_faces[vi].push((fi, ci));
                }
            }
        }

        let incident_fallback = |vi: usize| -> Vec3 {
            let mut acc = Vec3::ZERO;
            if vi < v_faces.len() {
                for &(nfi, _) in &v_faces[vi] {
                    let fn1 = face_n[nfi];
                    if fn1.len_sq() > 1e-18 {
                        acc += fn1 * face_area[nfi];
                    }
                }
            }
            acc
        };

        let mut out = Vec::with_capacity(nf);
        for (fi, f) in self.faces.iter().enumerate() {
            let fn0 = face_n[fi];
            let fn0_valid = fn0.len_sq() > 1e-18;
            let mut cn = Vec::with_capacity(f.verts.len());
            for &vi in &f.verts {
                let mut acc = Vec3::ZERO;
                if let Some(ct) = cos_thresh {
                    if fn0_valid && vi < v_faces.len() {
                        for &(nfi, nci) in &v_faces[vi] {
                            let fn1 = face_n[nfi];
                            if fn1.len_sq() > 1e-18 && fn0.dot(fn1) >= ct - 1e-6 {
                                let mut w = if self.weighted_normals { face_area[nfi] } else { 1.0 };
                                // Multiply by corner opening angle at vertex vi for exact angle+area weighting
                                let nf_verts = &self.faces[nfi].verts;
                                let k = nf_verts.len();
                                if k >= 3 {
                                    let p = self.verts[nf_verts[nci]];
                                    let prev = self.verts[nf_verts[(nci + k - 1) % k]];
                                    let next = self.verts[nf_verts[(nci + 1) % k]];
                                    let e1 = (prev - p).normalized();
                                    let e2 = (next - p).normalized();
                                    let ang = e1.dot(e2).clamp(-1.0, 1.0).facos().fmax(1e-4);
                                    w *= ang;
                                }
                                acc += fn1 * w;
                            }
                        }
                    }
                } else if fn0_valid {
                    acc = fn0;
                }

                let n = if acc.len_sq() > 1e-18 {
                    acc.normalized()
                } else if fn0_valid {
                    fn0.normalized()
                } else {
                    // Degenerate/collinear sliver face: inherit unit normal from incident valid faces
                    let fb = incident_fallback(vi);
                    if fb.len_sq() > 1e-18 {
                        fb.normalized()
                    } else {
                        let mut face_fb = Vec3::ZERO;
                        for &ovi in &f.verts {
                            face_fb += incident_fallback(ovi);
                        }
                        if face_fb.len_sq() > 1e-18 {
                            face_fb.normalized()
                        } else {
                            Vec3::Z
                        }
                    }
                };
                cn.push(n);
            }
            out.push(cn);
        }
        out
    }

    /// Triangulate face `fi` returning local corner index triples `[ci0, ci1, ci2]` into `faces[fi].verts`
    /// (see `crate::triangulate` for the rules every consumer shares).
    pub fn triangulate_face_corners(&self, fi: usize) -> Vec<[usize; 3]> {
        let pts: SmallVec<[Vec3; 16]> = self.faces[fi].verts.iter().map(|&v| self.verts[v]).collect();
        crate::triangulate::triangulate_stable(&pts).into_vec()
    }

    /// [`Self::triangulate_face_corners`] for exports and rendering: the same surface, with
    /// well-shaped triangles on flat faces (`crate::triangulate`).
    pub fn triangulate_face_corners_out(&self, fi: usize) -> Vec<[usize; 3]> {
        let pts: SmallVec<[Vec3; 16]> = self.faces[fi].verts.iter().map(|&v| self.verts[v]).collect();
        crate::triangulate::triangulate(&pts).into_vec()
    }

    /// Register a PBR material on this mesh (deduplicating by name/params) and return its material slot index.
    pub fn add_material(&mut self, mat: Material) -> u16 {
        if let Some(pos) = self.materials.iter().position(|m| m == &mat) {
            return pos as u16;
        }
        let idx = self.materials.len() as u16;
        self.materials.push(mat);
        idx
    }

    /// Assign a PBR material to all faces (or only faces matching `tag_filter` if `Some`).
    pub fn assign_material(&mut self, mat: Material, tag_filter: Option<&str>) {
        // Ensure slot 0 exists if we're assigning a subset of faces so untagged faces keep default
        if tag_filter.is_some() && self.materials.is_empty() {
            self.materials.push(Material::default());
        }
        let id = self.add_material(mat);
        for f in &mut self.faces {
            if tag_filter.is_none_or(|t| f.has_tag(t)) {
                f.mat_id = id;
            }
        }
    }

    pub fn alloc_lineage(&mut self) -> LineageId {
        let id = self.next_lineage;
        self.next_lineage += 1;
        id
    }

    pub fn add_vert(&mut self, p: Vec3) -> usize {
        let idx = self.verts.len();
        self.verts.push(p);
        idx
    }

    pub fn add_face(&mut self, verts: impl Into<SmallVec<[usize; 4]>>, op_id: u32, tag: Option<&str>) -> usize {
        let lid = self.alloc_lineage();
        let mut f = Face::new(verts, lid, op_id);
        if let Some(t) = tag {
            f.add_tag(t);
        }
        let idx = self.faces.len();
        self.faces.push(f);
        idx
    }

    pub fn add_face_with_tags(
        &mut self,
        verts: impl Into<SmallVec<[usize; 4]>>,
        op_id: u32,
        lineage: Option<LineageId>,
        tags: &[String],
    ) -> usize {
        let lid = lineage.unwrap_or_else(|| self.alloc_lineage());
        let mut f = Face::new(verts, lid, op_id);
        for t in tags {
            f.add_tag(t.clone());
        }
        let idx = self.faces.len();
        self.faces.push(f);
        idx
    }

    pub fn tag_all_faces(&mut self, tag: &str) {
        for f in &mut self.faces {
            f.add_tag(tag);
        }
    }

    pub fn aabb(&self) -> Aabb {
        let mut bb = Aabb::empty();
        for &v in &self.verts {
            bb.include(v);
        }
        bb
    }

    /// Origin-shifted Newell's method for translation-invariant, robust polygon normal.
    pub fn face_normal(&self, fi: usize) -> Vec3 {
        let fv = &self.faces[fi].verts;
        let n = fv.len();
        if n < 3 {
            return Vec3::ZERO;
        }
        let origin = self.verts[fv[0]];
        if n == 3 {
            let e1 = self.verts[fv[1]] - origin;
            let e2 = self.verts[fv[2]] - origin;
            return e1.cross(e2).normalized();
        }
        let mut norm = Vec3::ZERO;
        for i in 0..n {
            let a = self.verts[fv[i]] - origin;
            let b = self.verts[fv[(i + 1) % n]] - origin;
            norm.x += (a.y - b.y) * (a.z + b.z);
            norm.y += (a.z - b.z) * (a.x + b.x);
            norm.z += (a.x - b.x) * (a.y + b.y);
        }
        norm.normalized()
    }

    pub fn face_area(&self, fi: usize) -> f64 {
        let fv = &self.faces[fi].verts;
        if fv.len() < 3 {
            return 0.0;
        }
        let mut area_vec = Vec3::ZERO;
        let v0 = self.verts[fv[0]];
        for i in 1..(fv.len() - 1) {
            let e1 = self.verts[fv[i]] - v0;
            let e2 = self.verts[fv[i + 1]] - v0;
            area_vec += e1.cross(e2);
        }
        0.5 * area_vec.len()
    }

    pub fn face_centroid(&self, fi: usize) -> Vec3 {
        let fv = &self.faces[fi].verts;
        if fv.is_empty() {
            return Vec3::ZERO;
        }
        let mut sum = Vec3::ZERO;
        for &vi in fv {
            sum += self.verts[vi];
        }
        sum / (fv.len() as f64)
    }

    pub fn build_adjacency(&self) -> EdgeAdjacency {
        let mut edge_faces: HashMap<(usize, usize), SmallVec<[usize; 2]>> = HashMap::default();
        let mut directed_counts: HashMap<(usize, usize), usize> = HashMap::default();
        for (fi, f) in self.faces.iter().enumerate() {
            let n = f.verts.len();
            for i in 0..n {
                let u = f.verts[i];
                let v = f.verts[(i + 1) % n];
                if u == v {
                    continue;
                }
                edge_faces.entry(edge_key(u, v)).or_default().push(fi);
                *directed_counts.entry((u, v)).or_insert(0) += 1;
            }
        }
        EdgeAdjacency {
            edge_faces,
            directed_counts,
        }
    }

    /// Dihedral angle (in radians, 0 = coplanar, pi/2 = 90deg corner) between two incident faces.
    pub fn dihedral_angle(&self, f0: usize, f1: usize) -> f64 {
        let n0 = self.face_normal(f0);
        let n1 = self.face_normal(f1);
        let d = n0.dot(n1).clamp(-1.0, 1.0);
        d.facos()
    }

    /// Triangulate a single face into vertex-index triples (modelling, booleans, checks, volume;
    /// `crate::triangulate`).
    pub fn triangulate_face(&self, fi: usize) -> SmallVec<[[usize; 3]; 2]> {
        let fv = &self.faces[fi].verts;
        if fv.len() == 3 {
            let mut out = SmallVec::new();
            out.push([fv[0], fv[1], fv[2]]);
            return out;
        }
        let pts: SmallVec<[Vec3; 16]> = fv.iter().map(|&v| self.verts[v]).collect();
        crate::triangulate::triangulate_stable(&pts).into_iter().map(|[a, b, c]| [fv[a], fv[b], fv[c]]).collect()
    }

    /// [`Self::triangulate_face`] of every face (vertex indices), made to agree across faces: two
    /// faces sharing a path of edges through a vertex only they use would otherwise cut the same
    /// diagonal and give the same triangle twice, so the triangle soup of a valid solid had doubled
    /// edges and every boolean or imprint on the part failed, however far from it the cut was.
    /// Only clashing faces differ from [`Self::triangulate_face`].
    pub fn kernel_triangles(&self) -> Vec<SmallVec<[[usize; 3]; 2]>> {
        match crate::triangulate::mesh_triangles(self, false) {
            Ok(t) => t
                .into_iter()
                .zip(&self.faces)
                .map(|(ts, f)| ts.into_iter().map(|c| c.map(|k| f.verts[k])).collect())
                .collect(),
            Err(_) => (0..self.faces.len()).map(|fi| self.triangulate_face(fi)).collect(),
        }
    }

    /// [`Self::triangulate_face`] for exports and rendering: the same surface, with well-shaped
    /// triangles on flat faces (best ears, Delaunay flips; `crate::triangulate`).
    pub fn triangulate_face_out(&self, fi: usize) -> SmallVec<[[usize; 3]; 2]> {
        let fv = &self.faces[fi].verts;
        let pts: SmallVec<[Vec3; 16]> = fv.iter().map(|&v| self.verts[v]).collect();
        crate::triangulate::triangulate(&pts).into_iter().map(|[a, b, c]| [fv[a], fv[b], fv[c]]).collect()
    }

    /// Triangles of every face for exports: [`Self::triangulate_face_out`] per face, made to
    /// agree across faces (no diagonal cut by two faces, none on an edge) and checked, so the
    /// triangle mesh of a valid solid is a valid solid; an error names the place otherwise
    /// ([`crate::triangulate::resolve_clashes`]). Corner indices per face.
    pub fn export_triangles(&self) -> Result<Vec<SmallVec<[[usize; 3]; 2]>>, String> {
        crate::triangulate::mesh_triangles(self, true).map_err(|e| format!("export {e}"))
    }

    /// [`Self::export_triangles`] for drawing: falls back to each face on its own when the
    /// faces cannot be made to agree (the picture is the same).
    pub fn render_triangles(&self) -> Vec<SmallVec<[[usize; 3]; 2]>> {
        self.export_triangles()
            .unwrap_or_else(|_| (0..self.faces.len()).map(|fi| self.triangulate_face_corners_out(fi).into_iter().collect()).collect())
    }

    /// The part in triangles: [`Self::triangulate_face_corners`] of every face, made to agree
    /// across faces as in [`Self::kernel_triangles`], so a valid solid stays one.
    pub fn triangulated(&self) -> PolyMesh {
        let tris: Vec<SmallVec<[[usize; 3]; 2]>> = crate::triangulate::mesh_triangles(self, false)
            .unwrap_or_else(|_| (0..self.faces.len()).map(|fi| self.triangulate_face_corners(fi).into_iter().collect()).collect());
        let mut out = PolyMesh::new();
        out.verts = self.verts.clone();
        out.materials = self.materials.clone();
        out.smooth_angle_deg = self.smooth_angle_deg;
        out.weighted_normals = self.weighted_normals;
        out.surface = self.surface;
        out.own_uvs = self.own_uvs;
        out.next_lineage = self.next_lineage;
        for (f, ts) in self.faces.iter().zip(tris) {
            let has_uvs = f.uvs.len() == f.verts.len();
            for t in ts {
                let mut nf = Face::new(SmallVec::from_slice(&t.map(|c| f.verts[c])), f.lineage, f.op_id);
                nf.tags = f.tags.clone();
                nf.mat_id = f.mat_id;
                if has_uvs {
                    nf.uvs = t.iter().map(|&c| f.uvs[c]).collect();
                }
                out.faces.push(nf);
            }
        }
        out
    }

    pub fn translate(&mut self, delta: Vec3) {
        for v in &mut self.verts {
            *v += delta;
        }
    }

    pub fn scale(&mut self, s: Vec3) {
        for v in &mut self.verts {
            v.x *= s.x;
            v.y *= s.y;
            v.z *= s.z;
        }
        // Flip winding if odd number of negative scale axes
        if s.x * s.y * s.z < 0.0 {
            self.mirror_winding();
        }
    }

    pub fn rotate_deg(&mut self, rx: f64, ry: f64, rz: f64) {
        let m = Vec3::euler_xyz_deg_matrix(rx, ry, rz);
        for v in &mut self.verts {
            *v = v.mul_mat3(&m);
        }
    }

    /// Move the whole part, its origin included (an object move).
    pub fn translate_object(&mut self, delta: Vec3) {
        self.translate(delta);
        self.origin += delta;
    }

    /// Rotate the whole part about the world origin, its origin included (Marmor's `rot`).
    pub fn rotate_object_deg(&mut self, rx: f64, ry: f64, rz: f64) {
        self.rotate_deg(rx, ry, rz);
        self.origin = self.origin.mul_mat3(&Vec3::euler_xyz_deg_matrix(rx, ry, rz));
    }

    /// Scale the whole part about the world origin, its origin included (Marmor's `scale`).
    pub fn scale_object(&mut self, s: Vec3) {
        self.scale(s);
        self.origin = Vec3::new(self.origin.x * s.x, self.origin.y * s.y, self.origin.z * s.z);
    }

    /// Turn the surface over: every face the other way round, stored corner data and custom
    /// normals with it. For points that were mirrored, see [`Self::mirror_winding`].
    pub fn flip_winding(&mut self) {
        self.reverse_faces(false);
    }

    /// After the points were mirrored (or scaled by a negative volume factor): every face the
    /// other way round, so it faces outward again. Custom normals become their mirror images.
    pub fn mirror_winding(&mut self) {
        self.reverse_faces(true);
    }

    fn reverse_faces(&mut self, mirrored: bool) {
        let attrs_valid = crate::attributes::valid(self);
        let marks = crate::marks::reversed(self, mirrored);
        for f in &mut self.faces {
            f.verts.reverse();
            if f.uvs.len() == f.verts.len() {
                f.uvs.reverse();
            }
        }
        if attrs_valid {
            crate::attributes::reverse_corners(self);
        }
        if let Some((marks, normals)) = marks {
            self.marks = marks;
            self.marks.topo = crate::marks::topo_hash(self);
            if let Some(world) = normals {
                crate::marks::set_custom_normals(self, &world);
            }
        }
    }

    pub fn signed_volume(&self) -> f64 {
        let mut vol6 = 0.0;
        for fi in 0..self.faces.len() {
            for [a, b, c] in self.triangulate_face(fi) {
                let va = self.verts[a];
                let vb = self.verts[b];
                let vc = self.verts[c];
                vol6 += va.dot(vb.cross(vc));
            }
        }
        vol6 / 6.0
    }

    pub fn ensure_outward_winding(&mut self) -> bool {
        // An open surface has no inside: its winding is the author's choice, never "fixed".
        if self.surface {
            return false;
        }
        if self.signed_volume() < 0.0 {
            self.flip_winding();
            true
        } else {
            false
        }
    }

    /// Weld duplicate vertices within `tol` using a deterministic O(N log N) X-sorted spatial sweep
    /// (zero HashMaps, zero per-cell heap allocations), drop degenerate faces, and compact vertices.
    pub fn weld_and_clean(&mut self, tol: f64) {
        let nv = self.verts.len();
        if nv == 0 {
            return;
        }
        let tol_sq = tol * tol;
        // Points with the same coordinates first: a triangle soup names each point about six times.
        let mut first: HashMap<[u64; 3], u32> = crate::hash::map_for(nv / 4);
        let mut points: Vec<Vec3> = Vec::with_capacity(nv / 4);
        let same: Vec<u32> = self
            .verts
            .iter()
            .map(|v| {
                *first.entry([v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]).or_insert_with(|| {
                    points.push(*v);
                    points.len() as u32 - 1
                })
            })
            .collect();
        // Inline `x` into sort key so 99% of sort comparisons avoid indirect `points[idx]` cache misses.
        let mut order: Vec<(f64, u32)> = points.iter().enumerate().map(|(i, v)| (v.x, i as u32)).collect();
        order.sort_unstable_by(|&(ax, ai), &(bx, bi)| {
            ax.total_cmp(&bx).then_with(|| {
                let va = points[ai as usize];
                let vb = points[bi as usize];
                va.y.total_cmp(&vb.y)
                    .then_with(|| va.z.total_cmp(&vb.z))
                    .then_with(|| ai.cmp(&bi))
            })
        });

        let mut remap: Vec<usize> = vec![0; points.len()];
        let mut new_verts: Vec<Vec3> = Vec::with_capacity(points.len());
        // The new points of each cell of a coarse grid, the last one first (`before`: the one before
        // it): a point joins the last new one within `tol`, nearly always looked for in one cell.
        let cell = (tol * 64.0).fmax(1e-300);
        let mut last: HashMap<[i64; 3], u32> = crate::hash::map_for(points.len());
        let mut before: Vec<u32> = Vec::with_capacity(points.len());
        for &(_, i) in &order {
            let p = points[i as usize];
            let near = |v: f64| [((v - tol) / cell).floor() as i64, ((v + tol) / cell).floor() as i64];
            let (nx, ny, nz) = (near(p.x), near(p.y), near(p.z));
            let mut found: Option<u32> = None;
            for x in nx[0]..=nx[1] {
                for y in ny[0]..=ny[1] {
                    for z in nz[0]..=nz[1] {
                        let mut k = last.get(&[x, y, z]).copied().unwrap_or(u32::MAX);
                        while k != u32::MAX && found.is_none_or(|f| k > f) {
                            if (p - new_verts[k as usize]).len_sq() <= tol_sq {
                                found = Some(k);
                                break;
                            }
                            k = before[k as usize];
                        }
                    }
                }
            }
            remap[i as usize] = match found {
                Some(k) => k as usize,
                None => {
                    let k = new_verts.len() as u32;
                    new_verts.push(p);
                    let own = [p.x, p.y, p.z].map(|v| (v / cell).floor() as i64);
                    before.push(last.insert(own, k).unwrap_or(u32::MAX));
                    k as usize
                }
            };
        }
        let remap: Vec<usize> = same.iter().map(|&i| remap[i as usize]).collect();

        self.verts = new_verts;
        let mut clean_faces: Vec<Face> = Vec::with_capacity(self.faces.len());
        for mut f in self.faces.drain(..) {
            let has_uvs = f.uvs.len() == f.verts.len();
            let mut dedup: SmallVec<[usize; 4]> = SmallVec::new();
            let mut dedup_uvs: Vec<[f32; 2]> = Vec::with_capacity(f.uvs.len());
            for (idx, &vi) in f.verts.iter().enumerate() {
                let nvi = remap[vi];
                if dedup.last().copied() != Some(nvi) {
                    dedup.push(nvi);
                    if has_uvs {
                        dedup_uvs.push(f.uvs[idx]);
                    }
                }
            }
            if dedup.len() > 1 && dedup.first() == dedup.last() {
                dedup.pop();
                if has_uvs {
                    dedup_uvs.pop();
                }
            }
            if dedup.len() < 3 {
                continue;
            }
            f.verts = dedup;
            if has_uvs {
                f.uvs = dedup_uvs;
            }
            let v0 = self.verts[f.verts[0]];
            let mut area2 = Vec3::ZERO;
            for k in 1..(f.verts.len() - 1) {
                area2 += (self.verts[f.verts[k]] - v0).cross(self.verts[f.verts[k + 1]] - v0);
            }
            if area2.len_sq() > 1e-24 {
                clean_faces.push(f);
            }
        }
        self.faces = clean_faces;
        self.compact_unused_verts();
    }

    pub fn compact_unused_verts(&mut self) {
        let mut used = vec![false; self.verts.len()];
        for f in &self.faces {
            for &vi in &f.verts {
                if vi < used.len() {
                    used[vi] = true;
                }
            }
        }
        let mut remap = vec![usize::MAX; self.verts.len()];
        let mut new_verts = Vec::with_capacity(self.verts.len());
        for (i, &u) in used.iter().enumerate() {
            if u {
                remap[i] = new_verts.len();
                new_verts.push(self.verts[i]);
            }
        }
        self.verts = new_verts;
        for f in &mut self.faces {
            for vi in &mut f.verts {
                *vi = remap[*vi];
            }
        }
    }

    /// Merge another mesh's geometry and materials into self (disjoint append, no boolean).
    pub fn append_mesh(&mut self, other: &PolyMesh) {
        // Appending open-surface geometry yields open geometry.
        self.surface |= other.surface;
        let offset = self.verts.len();
        self.verts.extend_from_slice(&other.verts);
        let default_other_mat = if other.materials.is_empty() && !self.materials.is_empty() && !other.faces.is_empty() {
            Some(self.add_material(Material::default()))
        } else {
            None
        };
        let mat_remap: Vec<u16> = if other.materials.is_empty() {
            Vec::new()
        } else {
            if self.materials.is_empty() && !self.faces.is_empty() {
                self.materials.push(Material::default());
            }
            other.materials.iter().map(|m| self.add_material(m.clone())).collect()
        };
        for f in &other.faces {
            let mut nf = f.clone();
            for vi in &mut nf.verts {
                *vi += offset;
            }
            if !mat_remap.is_empty() {
                nf.mat_id = mat_remap.get(nf.mat_id as usize).copied().unwrap_or(0);
            } else if let Some(def_id) = default_other_mat {
                nf.mat_id = def_id;
            }
            // Origin stamps of the attribute carry (crate::attributes) stay; others are renewed.
            if f.lineage & crate::attributes::PROV_BIT == 0 {
                nf.lineage = self.alloc_lineage();
            }
            self.faces.push(nf);
        }
    }

    pub fn tag_histogram(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for f in &self.faces {
            for t in &f.tags {
                *map.entry(t.clone()).or_insert(0) += 1;
            }
        }
        map
    }
}
