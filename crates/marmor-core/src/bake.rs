//! Texture baking: lay parts out in one atlas, walk its texels, evaluate each surface's material
//! and paint layers ([`crate::paint`]) there, and write glTF textures.
//!
//! The surface that is painted (the source) may be the parts themselves or a more detailed model;
//! then each texel looks along its normal for the source surface, and the difference in shape
//! goes into the normal map.

use crate::bvh::TriBvh;
use crate::cache;
use crate::export::linear_to_srgb;
use crate::fmath::Fmath;
use crate::geomask::{self, EdgeField};
use crate::image::RgbaImage;
use crate::math::{Aabb, Vec3};
use crate::mesh::{Material, PolyMesh};
use crate::paint::{self, Look, Paint, Site};
use crate::texture::{Finish, MaterialMaps, Texture};
use crate::timing;
use crate::hash::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub mod ao;
mod layout;
mod unfold;

/// Smallest and largest texture side.
pub const MIN_SIDE: usize = 16;
/// The smallest texture for paint on glass, unless a smaller one was asked for.
const LEAST_GLASS: usize = 128;
/// Largest texture of a trial build ([`crate::scene::Scene::draft`]).
pub const DRAFT_SIDE: usize = 512;
pub const MAX_SIDE: usize = 8192;
/// Occlusion and thickness are computed up to this fine, above it at a quarter of the texture, and
/// interpolated.
const MASK_SIDE: usize = 512;

/// A baked data map besides the glTF ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    BaseColor,
    Normal,
    Orm,
    Emissive,
    Height,
    Ao,
    Curvature,
    Thickness,
    Position,
    WorldNormal,
    Id,
}

pub const MAP_NAMES: [&str; 11] =
    ["basecolor", "normal", "orm", "emissive", "height", "ao", "curvature", "thickness", "position", "world_normal", "id"];

impl MapKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "basecolor" | "base_color" | "color" | "albedo" => Self::BaseColor,
            "normal" => Self::Normal,
            "orm" | "roughness" | "metallic" => Self::Orm,
            "emissive" | "emission" => Self::Emissive,
            "height" => Self::Height,
            "ao" | "occlusion" => Self::Ao,
            "curvature" | "edges" => Self::Curvature,
            "thickness" => Self::Thickness,
            "position" => Self::Position,
            "world_normal" | "object_normal" => Self::WorldNormal,
            "id" | "material_id" => Self::Id,
            o => return Err(format!("unknown map '{o}' (use {})", MAP_NAMES.join(", "))),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::BaseColor => "BaseColor",
            Self::Normal => "Normal",
            Self::Orm => "ORM",
            Self::Emissive => "Emissive",
            Self::Height => "Height",
            Self::Ao => "AO",
            Self::Curvature => "Curvature",
            Self::Thickness => "Thickness",
            Self::Position => "Position",
            Self::WorldNormal => "WorldNormal",
            Self::Id => "ID",
        }
    }
}

/// How the target gets its UVs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UvMode {
    /// Keep a single part's UVs when they are inside the unit square and do not overlap, and of
    /// several parts those that bring a layout of their own ([`PolyMesh::own_uvs`]).
    Auto,
    /// Keep only the layouts of parts that bring one; the caller has looked at them ([`own_layout`]).
    Own,
    /// Keep them or fail.
    Keep,
    /// Always unwrap again.
    Unwrap,
    /// The targets were laid out for this bake: take their UVs as they are.
    Given,
}

#[derive(Debug, Clone)]
pub struct BakeOptions {
    pub name: String,
    pub resolution: usize,
    /// The texture may grow to this side when the UV islands do not fit `resolution` (0: an error).
    pub grow: usize,
    /// Free pixels around each island (`None`: resolution / 256, at least 2).
    pub padding: Option<usize>,
    /// Samples per texel: 1, 4, 9 or 16.
    pub samples: usize,
    /// Occlusion rays per texel.
    pub rays: u32,
    /// Farthest an occluder counts (`None`: a fifth of the scene's diagonal).
    pub ao_distance: Option<f64>,
    /// The poses that occlusion is measured in: a clip at a time (`talk:0.5`), a shape key
    /// (`jawOpen`) or `rest`. Of several the lightest value counts, so that shade stays only where
    /// it is dark in all of them. Callers that know the scene hand the posed parts to [`bake`].
    pub ao_pose: Vec<String>,
    /// Parts that move against the others (`*` stands for any letters): the parts that fit one entry
    /// shade each other and nothing else, and nothing else shades them.
    pub ao_alone: Vec<String>,
    /// The set each target and then each context part shades with, 0 for the common one; filled in
    /// from `ao_alone` by the callers that know the part names (empty: all 0).
    pub circles: Vec<usize>,
    /// Extra maps to keep next to the glTF ones.
    pub maps: Vec<MapKind>,
    pub uv: UvMode,
    /// How far in front of and behind the target the source is looked for (`None`: 2 % of the diagonal).
    pub cage: Option<f64>,
    /// Target `k` reads only source `k` (parts next to each other do not bleed into one another).
    pub paired: bool,
    /// Parts that get `focus_scale` times the texels per unit (small screens, labels). `*` stands for any text.
    pub focus: Vec<String>,
    pub focus_scale: f64,
    /// The same per target, filled in from `focus` by the callers that know the part names (empty: 1).
    pub boost: Vec<f64>,
    /// Length after which paint repeats along x, y and z (0: never), for textures that tile.
    pub tile: [f64; 3],
    /// Where the source has a gap the texture is cut out instead of filled.
    pub cutout: bool,
    /// Bake the painted faces of this glass, their opacity included, instead of the opaque ones.
    pub glass: Option<Glass>,
}

impl BakeOptions {
    /// Work out `boost` for targets with these names.
    pub fn focus_on(&mut self, names: &[&str]) -> Result<(), String> {
        if let Some(f) = self.focus.iter().find(|f| !names.iter().any(|n| crate::game_ready::fits(f, n))) {
            return Err(format!("focus: '{f}' is not one of the baked parts ({})", names.join(", ")));
        }
        self.boost = names.iter().map(|n| if self.focus.iter().any(|f| crate::game_ready::fits(f, n)) { self.focus_scale } else { 1.0 }).collect();
        Ok(())
    }

    /// The set that a part shades with: 0 for the common one, else that of its entry in `ao_alone`.
    pub(crate) fn circle(&self, part: &str) -> usize {
        self.ao_alone.iter().position(|w| crate::game_ready::fits(w, part)).map_or(0, |i| i + 1)
    }

    /// Refuse an entry of `ao_alone` that none of `parts` fits.
    pub(crate) fn check_alone(&self, parts: &[&str]) -> Result<(), String> {
        match self.ao_alone.iter().find(|w| !parts.iter().any(|n| crate::game_ready::fits(w, n))) {
            Some(w) => Err(format!("ao_alone: no part fits '{w}' (parts: {})", parts.join(", "))),
            None => Ok(()),
        }
    }
}

impl Default for BakeOptions {
    fn default() -> Self {
        Self { name: "atlas".into(), resolution: 1024, grow: 0, padding: None, samples: 4, rays: 24, ao_distance: None, ao_pose: Vec::new(), ao_alone: Vec::new(), circles: Vec::new(), maps: Vec::new(), uv: UvMode::Auto, cage: None, paired: false, focus: Vec::new(), focus_scale: 3.0, boost: Vec::new(), tile: [0.0; 3], cutout: false, glass: None }
    }
}

/// What a bake did with the UV layouts that its parts brought along.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnUvs {
    /// The targets that kept theirs.
    pub kept: Vec<usize>,
    /// They were packed beside other islands, each layout as one block at another size.
    pub blocks: bool,
    /// The targets that were unwrapped again, and why.
    pub again: Vec<(usize, String)>,
}

impl OwnUvs {
    /// For the log: ", own UVs kept"; empty when no part brought any. `names`: of the targets.
    pub fn note(&self, names: &[&str]) -> String {
        let list = |ids: &[usize]| {
            let of = |ids: &[usize]| ids.iter().map(|&i| names.get(i).copied().unwrap_or("part")).collect::<Vec<_>>().join(", ");
            if ids.len() > 4 { format!("{} and {} more", of(&ids[..3]), ids.len() - 3) } else { of(ids) }
        };
        let mut s = match (self.kept.is_empty(), self.blocks) {
            (true, _) => String::new(),
            (_, false) => ", own UVs kept".into(),
            (_, true) => format!(", own UVs kept, packed as one block each: {}", list(&self.kept)),
        };
        let mut left = &self.again[..];
        while let Some((_, why)) = left.first() {
            let n = left.iter().take_while(|a| a.1 == *why).count();
            s.push_str(&format!(", own UVs of {} repacked because {why}", list(&left[..n].iter().map(|a| a.0).collect::<Vec<_>>())));
            left = &left[n..];
        }
        s
    }
}

#[derive(Debug, Clone, Default)]
pub struct BakeReport {
    pub resolution: usize,
    pub islands: usize,
    /// Share of the texture covered by islands.
    pub coverage: f64,
    /// Texels per model unit.
    pub density: f64,
    pub unwrapped: bool,
    /// Texels with no source surface within the cage, out of `texels`.
    pub misses: usize,
    pub texels: usize,
    /// Parts left as they are (glass and other see-through materials).
    pub skipped_faces: usize,
    /// Height map: the distance from black to white, in model units. Middle grey is the surface.
    pub height: Option<f64>,
    pub own: OwnUvs,
    /// Paint on see-through faces: the side and the number of faces of each texture set.
    pub glass: Vec<(usize, usize)>,
}

impl BakeReport {
    /// What the height map measures, for the log; empty without one. `metres`: one model unit.
    pub fn height_note(&self, metres: f64) -> String {
        match self.height {
            None => String::new(),
            Some(h) if h <= 1e-9 => ", the height map is flat: only from= and paint with height= give it relief".into(),
            Some(h) => format!(", height map 16 bit: middle grey is the surface, black to white {} mm", crate::render::fmt_num(h * metres * 1000.0)),
        }
    }
}

/// A finished map before it is compressed.
enum Pixels {
    Color(RgbaImage),
    Grey16(Vec<u16>),
}

/// Occlusion and thickness maps of a finished bake, reusable while the shapes stay the same.
pub struct MaskMap {
    side: usize,
    /// UV island of each texel (`u32::MAX`: none); neighbours on another island are not mixed in.
    island: Vec<u32>,
    occlusion: Vec<f32>,
    thickness: Vec<f32>,
}

impl MaskMap {
    fn write(&self) -> Vec<u8> {
        let mut p = cache::Pack::default();
        p.num(self.side as u64);
        for i in 0..self.side * self.side {
            p.singles(&[f32::from_bits(self.island[i]), self.occlusion[i], self.thickness[i]]);
        }
        p.0
    }

    fn unpack(bytes: &[u8]) -> Option<Self> {
        let mut p = cache::Unpack(bytes);
        let side = p.count().filter(|s| *s <= MAX_SIDE)?;
        let mut m = Self { side, island: Vec::new(), occlusion: Vec::new(), thickness: Vec::new() };
        for _ in 0..side * side {
            let [i, o, t] = p.singles()?;
            m.island.push(i.to_bits());
            m.occlusion.push(o);
            m.thickness.push(t);
        }
        Some(m)
    }
}

/// Mask maps by geometry, UV layout and ray settings.
#[derive(Clone, Default)]
pub struct MaskCache {
    entries: Vec<(u64, Arc<MaskMap>)>,
}

impl std::fmt::Debug for MaskCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MaskCache({})", self.entries.len())
    }
}

pub(crate) use crate::par::each as parallel;

/// See-through materials keep their own look: one opaque texture cannot stand in for them.
pub fn is_see_through(m: &Material) -> bool {
    m.transmission > 1e-3 || m.color[3] < 0.999 || m.maps.as_ref().is_some_and(|x| x.alpha != crate::texture::AlphaMode::Opaque)
}

/// What a see-through material keeps when the paint on it becomes a picture. Its colour, roughness
/// and opacity go into the texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    transmission: f32,
    ior: f32,
    double_sided: bool,
    finish: Finish,
}

impl Glass {
    /// `None` for what is opaque or has no paint, and for cut-out pictures.
    fn of(m: &Material) -> Option<Self> {
        let holes = m.maps.as_ref().is_some_and(|x| matches!(x.alpha, crate::texture::AlphaMode::Mask(_)));
        (is_layered(m) && !holes && is_see_through(m)).then(|| Self { transmission: m.transmission, ior: m.ior, double_sided: m.double_sided, finish: m.maps.as_ref().map(|x| x.finish).unwrap_or_default() })
    }
}

fn is_layered(m: &Material) -> bool {
    m.paint.as_ref().is_some_and(|p| !p.layers.is_empty())
}

fn faces_with(m: &PolyMesh, material: usize) -> Vec<usize> {
    let last = m.materials.len().max(1) - 1;
    (0..m.faces.len()).filter(|&f| (m.faces[f].mat_id as usize).min(last) == material).collect()
}

/// For each material of `m`: is it glass whose paint becomes a picture? Leaves and hair cards that
/// share one see-through picture are not, as paint on one of them cannot change the others.
fn glasses(m: &PolyMesh) -> Vec<Option<Glass>> {
    let alone = |i: usize, x: &Material| {
        let pictured = x.maps.as_ref().is_some_and(|q| q.base_color.is_some() && q.alpha != crate::texture::AlphaMode::Opaque);
        !pictured || uvs_usable(m, &faces_with(m, i)).is_ok()
    };
    m.materials.iter().enumerate().map(|(i, x)| Glass::of(x).filter(|_| alone(i, x))).collect()
}

/// Has the part glass whose paint becomes a picture (see [`glass`])?
pub fn has_painted_glass(m: &PolyMesh) -> bool {
    glasses(m).iter().enumerate().any(|(i, g)| g.is_some() && !faces_with(m, i).is_empty())
}

/// Does the part wear paint that no bake shows, on a see-through picture?
pub fn hides_paint(m: &PolyMesh) -> bool {
    let lost = |(i, x): (usize, &Material)| is_layered(x) && is_see_through(x) && !faces_with(m, i).is_empty() && glasses(m)[i].is_none();
    m.materials.iter().enumerate().any(lost)
}

/// A surface of a shared sheet (tiles, trims) with nothing painted over it.
pub fn wears_sheet(m: &Material) -> bool {
    m.paint.is_none() && m.maps.as_ref().is_some_and(|x| x.shared && x.has_textures())
}

/// Faces of this material keep it in a bake: glass, and what wears a shared sheet.
pub fn is_kept(m: &Material) -> bool {
    is_see_through(m) || wears_sheet(m)
}

fn material_of(m: &PolyMesh, fi: usize) -> Option<&Material> {
    m.materials.get((m.faces[fi].mat_id as usize).min(m.materials.len().max(1) - 1))
}

// ---------------------------------------------------------------------------------------------
// Tangents
// ---------------------------------------------------------------------------------------------

/// Tangent (xyz) and bitangent sign (w) per face corner, built as MikkTSpace does: triangle
/// tangents averaged by corner angle over corners that share position, normal, UV and handedness.
/// The bitangent (`w * n x t`) points to +V, up in the image. Faces without UVs get zeros.
pub fn corner_tangents(mesh: &PolyMesh, normals: &[Vec<Vec3>], tris: &[impl AsRef<[[usize; 3]]>]) -> Vec<Vec<[f32; 4]>> {
    type Key = (usize, [i64; 3], [u32; 2], bool);
    let key = |fi: usize, c: usize, right: bool| -> Key {
        let f = &mesh.faces[fi];
        let n = normals[fi][c];
        (f.verts[c], [n.x, n.y, n.z].map(|x| (x * 1e4).round() as i64), f.uvs[c].map(f32::to_bits), right)
    };
    let mut sum: HashMap<Key, Vec3> = HashMap::default();
    let mut hand: Vec<Vec<Option<bool>>> = mesh.faces.iter().map(|f| vec![None; f.verts.len()]).collect();
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.uvs.len() != f.verts.len() {
            continue;
        }
        for t in tris[fi].as_ref() {
            let p = t.map(|c| mesh.verts[f.verts[c]]);
            let uv = t.map(|c| [f.uvs[c][0] as f64, f.uvs[c][1] as f64]);
            let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
            let (a, b) = ([uv[1][0] - uv[0][0], uv[1][1] - uv[0][1]], [uv[2][0] - uv[0][0], uv[2][1] - uv[0][1]]);
            let det = a[0] * b[1] - b[0] * a[1];
            if det.abs() < 1e-20 {
                continue;
            }
            let right = det > 0.0;
            let tangent = ((e1 * b[1] - e2 * a[1]) * det.signum()).normalized();
            for (k, &c) in t.iter().enumerate() {
                let n = normals[fi][c];
                let flat = |v: Vec3| (v - n * n.dot(v)).normalized();
                let (x, y) = (flat(p[(k + 1) % 3] - p[k]), flat(p[(k + 2) % 3] - p[k]));
                let angle = x.dot(y).clamp(-1.0, 1.0).facos();
                *sum.entry(key(fi, c, right)).or_insert(Vec3::ZERO) += flat(tangent) * angle;
                hand[fi][c].get_or_insert(right);
            }
        }
    }
    let mut out = Vec::with_capacity(mesh.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        out.push(
            (0..f.verts.len())
                .map(|c| {
                    let n = normals[fi][c];
                    let right = hand[fi][c].unwrap_or(true);
                    let t = if f.uvs.len() == f.verts.len() { sum.get(&key(fi, c, right)).copied().unwrap_or(Vec3::ZERO) } else { Vec3::ZERO };
                    let t = (t - n * n.dot(t)).normalized();
                    let t = if t.len_sq() > 0.5 { t } else { geomask::basis(n).0 };
                    let [x, y, z] = t.to_f32_array();
                    [x, y, z, if right { 1.0 } else { -1.0 }]
                })
                .collect(),
        );
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------------------------

/// A triangle of a surface, with what the evaluator needs at its corners.
struct Tri {
    p: [Vec3; 3],
    n: [Vec3; 3],
    uv: [[f32; 2]; 3],
    tangent: [[f32; 4]; 3],
    mat: u32,
    item: u32,
    /// First entry of the triangle's paint spaces in `Surface::rest`.
    rest: u32,
    /// First entry of the triangle's relief in `Surface::relief`.
    relief: u32,
}

impl Tri {
    fn uv_at(&self, b: [f64; 3]) -> [f32; 2] {
        std::array::from_fn(|k| (0..3).map(|c| self.uv[c][k] * b[c] as f32).sum())
    }
}

/// The texel of a bake that keeps the part's layout: its middle in UVs, and the side of the image.
/// An image of that size is read there, texel for texel, so that nothing gets softer.
type Texel = ([f32; 2], usize);

fn read(t: &Texture, uv: [f32; 2], texel: Option<Texel>) -> [f32; 4] {
    let same = texel.filter(|(at, side)| t.size() == Some((*side, *side)) && (0..2).all(|k| (at[k] - uv[k]).abs() * *side as f32 <= 0.75));
    t.sample(same.map_or(uv, |s| s.0), 0)
}

/// The painted model: every triangle of every item, with its materials.
struct Surface {
    tris: Vec<Tri>,
    /// Corner positions per paint space, `MAX space + 1` entries a triangle, in `Tri::rest` order.
    rest: Vec<[Vec3; 3]>,
    /// The reaches that each item's paint measures relief over, and the corner values per triangle.
    reaches: Vec<Vec<f64>>,
    relief: Vec<[f32; 3]>,
    mats: Vec<Material>,
    /// Each material's own values, before its textures and paint.
    looks: Vec<Look>,
    bounds: Vec<Aabb>,
    edges: EdgeField,
    bvh: TriBvh,
    /// One BVH per item with its first triangle, when targets read only their own item.
    own: Vec<(TriBvh, u32)>,
    diag: f64,
    tile: [f64; 3],
}

/// The source of a bake and then its context as they stand in each pose that occlusion is measured
/// in. A pose without parts is the model as it is, and so is a list without poses.
pub type Poses<'a> = [Vec<&'a PolyMesh>];

/// The triangles of a [`Surface`] in one pose that occlusion is measured in, corner by corner.
struct Posed {
    tris: Vec<([Vec3; 3], [Vec3; 3])>,
    /// Those that cast shadows, with the rest of the scene, per set of parts that shade each other.
    occluders: Vec<TriBvh>,
}

impl Posed {
    /// `items`: what the surface was built from; `posed`: the same and then the context, posed;
    /// `circles`: the set each of those shades with.
    fn build(items: &[&PolyMesh], posed: &[&PolyMesh], circles: &[usize]) -> Result<Self, String> {
        let set = |k: usize| circles.get(k).copied().unwrap_or(0);
        let (mut tris, mut solids) = (Vec::new(), vec![PolyMesh::new(); circles.iter().max().map_or(1, |m| m + 1)]);
        for (k, (m, there)) in items.iter().zip(posed).enumerate() {
            let solid = &mut solids[set(k)];
            if m.verts.len() != there.verts.len() || m.faces.len() != there.faces.len() {
                return Err("ao_pose: a part has other faces in the pose".into());
            }
            let normals = there.compute_corner_normals();
            // Cut as at rest: a bent quad may prefer its other diagonal.
            for (fi, cut) in m.export_triangles()?.iter().enumerate() {
                let f = &m.faces[fi];
                let glass = material_of(m, fi).is_some_and(is_see_through);
                for t in cut.iter() {
                    let p = t.map(|c| there.verts[f.verts[c]]);
                    tris.push((p, t.map(|c| normals[fi][c])));
                    if !glass {
                        let v = solid.verts.len();
                        solid.verts.extend(p);
                        solid.add_face(vec![v, v + 1, v + 2], 0, None);
                    }
                }
            }
        }
        for (k, m) in posed.iter().enumerate().skip(items.len()) {
            solids[set(k)].append_mesh(without_glass(m).as_ref().unwrap_or(m));
        }
        Ok(Self { tris, occluders: solids.iter().map(TriBvh::build).collect() })
    }
}

fn lerp3(v: &[Vec3; 3], b: [f64; 3]) -> Vec3 {
    v[0] * b[0] + v[1] * b[1] + v[2] * b[2]
}

/// A material without its textures and paint.
fn bare_look(m: &Material) -> Look {
    let c = crate::export::srgb_rgba_to_linear(m.color);
    let e = crate::export::srgb_rgba_to_linear([m.emissive[0], m.emissive[1], m.emissive[2], 1.0]);
    Look {
        color: [c[0], c[1], c[2]],
        metallic: m.metallic,
        roughness: m.roughness,
        emissive: [e[0], e[1], e[2]].map(|v| v * m.emissive_strength),
        height: 0.0,
        coat: m.maps.as_ref().map_or([0.0; 2], |x| [x.clearcoat, x.clearcoat_roughness]),
        alpha: c[3],
        bare: 1.0,
    }
}

/// Keeps the colour of a texel that is wholly clear.
const VEIL: f32 = 1e-4;

/// What a texel carries besides colour, metal, roughness and relief, when a source material needs
/// it: clear coat (strength, roughness), sheen (colour, roughness), iridescence.
type Extra = [f32; 7];

/// The light effects of a bake's source materials, as far as one material can hold them.
struct Effects {
    coat: bool,
    sheen: bool,
    film: bool,
    /// Factors the images are multiplied by.
    finish: Finish,
}

impl Effects {
    /// `None` when no source material has any.
    fn of(mats: &[Material]) -> Option<Self> {
        let of = |m: &Material| m.maps.as_ref().map(|x| x.finish).unwrap_or_default();
        let coat = mats.iter().any(|m| m.maps.as_ref().is_some_and(|x| x.clearcoat > 0.0) || m.paint.as_ref().is_some_and(|p| p.has_coat()));
        let first = of(mats.first()?);
        // What all of them share goes into the material's own values.
        let mut finish = if mats.iter().all(|m| of(m) == first) { first } else { Finish::default() };
        finish.thickness = 0.0;
        let sheen = mats.iter().any(|m| of(m).has_sheen());
        if sheen {
            (finish.sheen, finish.sheen_roughness) = ([1.0; 3], 1.0);
        }
        let strongest = mats.iter().map(of).fold(Finish::default(), |a, b| if b.iridescence > a.iridescence { b } else { a });
        let film = strongest.iridescence > 0.0;
        if film {
            (finish.iridescence, finish.iridescence_ior, finish.iridescence_thickness) = (1.0, strongest.iridescence_ior, strongest.iridescence_thickness);
        }
        (coat || sheen || film || !finish.is_plain()).then_some(Self { coat, sheen, film, finish })
    }
}

impl Surface {
    fn build(items: &[&PolyMesh], paired: bool) -> Result<Self, String> {
        let mut s = Self { tris: Vec::new(), rest: Vec::new(), reaches: Vec::new(), relief: Vec::new(), mats: Vec::new(), looks: Vec::new(), bounds: Vec::new(), edges: EdgeField::build(&[], &[]), bvh: TriBvh::build(&PolyMesh::new()), own: Vec::new(), diag: 1.0, tile: [0.0; 3] };
        let mut soup = PolyMesh::new();
        let mut all = Aabb::empty();
        let mut wanted: Vec<(f64, bool)> = Vec::new();
        for (k, m) in items.iter().enumerate() {
            let base = s.mats.len() as u32;
            if m.materials.is_empty() {
                s.mats.push(Material::default());
            }
            s.mats.extend(m.materials.iter().cloned());
            let spaces = m.materials.iter().filter_map(|x| x.paint.as_ref()).flat_map(|p| &p.layers).map(|l| l.space + 1).max().unwrap_or(0);
            wanted.extend(m.materials.iter().filter_map(|x| x.paint.as_ref()).flat_map(|p| p.edge_reaches()));
            let stored: Vec<Option<Vec<Vec3>>> = (0..spaces).map(|q| paint::space_positions(m, q)).collect();
            let mut reaches: Vec<f64> = m.materials.iter().filter_map(|x| x.paint.as_ref()).flat_map(|p| p.relief_reaches()).collect();
            reaches.sort_by(f64::total_cmp);
            reaches.dedup();
            let relief: Vec<Vec<f32>> = reaches.iter().map(|r| crate::geomask::relief(m, *r)).collect();
            s.reaches.push(reaches);
            let first = crate::attributes::corner_offsets(m);
            let normals = m.compute_corner_normals();
            let tris = m.export_triangles()?;
            let mapped = m.materials.iter().any(|x| x.maps.as_ref().is_some_and(|q| q.normal.is_some()));
            let tangents = if mapped { Some(corner_tangents(m, &normals, &tris)) } else { None };
            s.bounds.push(m.aabb());
            all.include(m.aabb().min);
            all.include(m.aabb().max);
            let mut single = PolyMesh::new();
            let first_tri = s.tris.len() as u32;
            for (fi, f) in m.faces.iter().enumerate() {
                let has_uv = f.uvs.len() == f.verts.len();
                for t in tris[fi].iter() {
                    let p = t.map(|c| m.verts[f.verts[c]]);
                    let rest = s.rest.len() as u32;
                    let at = s.relief.len() as u32;
                    s.relief.extend(relief.iter().map(|v| t.map(|c| v[f.verts[c]])));
                    for q in &stored {
                        s.rest.push(q.as_ref().map_or(p, |q| t.map(|c| q[first[fi] + c])));
                    }
                    s.tris.push(Tri {
                        p,
                        n: t.map(|c| normals[fi][c]),
                        uv: if has_uv { t.map(|c| f.uvs[c]) } else { [[0.0; 2]; 3] },
                        tangent: tangents.as_ref().map_or([[0.0; 4]; 3], |g| t.map(|c| g[fi][c])),
                        mat: base + (f.mat_id as u32).min(m.materials.len().max(1) as u32 - 1),
                        item: k as u32,
                        rest,
                        relief: at,
                    });
                    let add = |to: &mut PolyMesh| {
                        let v = to.verts.len();
                        to.verts.extend(p);
                        to.add_face(vec![v, v + 1, v + 2], 0, None);
                    };
                    add(&mut soup);
                    if paired {
                        add(&mut single);
                    }
                }
            }
            if paired {
                s.own.push((TriBvh::build(&single), first_tri));
            }
        }
        if s.tris.is_empty() {
            return Err("nothing to bake: the parts have no faces".into());
        }
        s.diag = all.size().len().fmax(1e-9);
        s.looks = s.mats.iter().map(bare_look).collect();
        s.edges = EdgeField::build(items, &wanted);
        // One face per triangle, in order: a hit's face is the triangle.
        s.bvh = TriBvh::build(&soup);
        Ok(s)
    }

    fn site(&self, t: &Tri, b: [f64; 3], n: Vec3, space: u8, foot: f64, occlusion: f64) -> Site<'_> {
        let rest = self.rest.get(t.rest as usize + space as usize).copied().unwrap_or(t.p);
        let rn = (rest[1] - rest[0]).cross(rest[2] - rest[0]).normalized();
        Site {
            p: lerp3(&t.p, b),
            n,
            rest: lerp3(&rest, b),
            rest_n: rn,
            uv: t.uv_at(b),
            item: t.item,
            bounds: &self.bounds[t.item as usize],
            edges: &self.edges,
            occlusion,
            foot,
            tile: self.tile,
            relief: {
                let reaches = &self.reaches[t.item as usize];
                paint::Relief { reaches, at: &self.relief[t.relief as usize..t.relief as usize + reaches.len()], b }
            },
        }
    }

    /// The shade that a part's own occlusion image holds at a point.
    fn held_shade(&self, t: &Tri, b: [f64; 3], texel: Option<Texel>) -> f64 {
        let maps = self.mats[t.mat as usize].maps.as_ref().filter(|m| !m.occlusion_uv2);
        maps.and_then(|m| Some(f64::from(1.0 - read(m.occlusion.as_ref()?, m.uv.apply(t.uv_at(b)), texel)[0]))).unwrap_or(0.0)
    }

    /// The material's own values and textures, then its paint. `texel`: see [`Texel`].
    fn look(&self, t: &Tri, b: [f64; 3], n: Vec3, foot: f64, occlusion: f64, texel: Option<Texel>) -> (Look, Vec3) {
        let m = &self.mats[t.mat as usize];
        let mut look = self.looks[t.mat as usize];
        let mut n = n;
        if let Some(maps) = m.maps.as_ref().filter(|q| q.has_textures()) {
            let uv = maps.uv.apply(t.uv_at(b));
            let read = |x: &Option<Arc<Texture>>| x.as_ref().map(|x| read(x, uv, texel));
            if let Some(c) = read(&maps.base_color) {
                (0..3).for_each(|k| look.color[k] *= crate::export::srgb_to_linear(c[k]));
                if maps.alpha == crate::texture::AlphaMode::Blend {
                    look.alpha *= c[3];
                }
            }
            if let Some(c) = read(&maps.metallic_roughness) {
                look.roughness *= c[1];
                look.metallic *= c[2];
            }
            if let Some(c) = read(&maps.emissive) {
                (0..3).for_each(|k| look.emissive[k] *= crate::export::srgb_to_linear(c[k]));
            }
            if let Some(c) = read(&maps.normal) {
                let tg = lerp3(&t.tangent.map(|v| Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64)), b);
                let bt = n.cross(tg) * t.tangent[0][3] as f64;
                let k = maps.normal_strength as f64;
                let v = c.map(|x| x as f64 * 2.0 - 1.0);
                n = (tg * (v[0] * k) + bt * (v[1] * k) + n * v[2].fmax(1e-3)).normalized();
            }
        }
        if let Some(p) = &m.paint {
            p.apply(&mut look, |space| self.site(t, b, n, space, foot, occlusion));
        }
        (look, n)
    }

    fn paint(&self, t: &Tri) -> Option<&Paint> {
        self.mats[t.mat as usize].paint.as_deref()
    }

    /// The normal bent by the paint's height, from two steps of `foot` along the surface.
    fn bend(&self, t: &Tri, b: [f64; 3], n: Vec3, foot: f64, occlusion: f64) -> Vec3 {
        let Some(paint) = self.paint(t).filter(|p| p.has_height()) else { return n };
        let face = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalized();
        let (x, y) = geomask::basis(face);
        let g = (t.p[1] - t.p[0], t.p[2] - t.p[0]);
        let (d00, d01, d11) = (g.0.len_sq(), g.0.dot(g.1), g.1.len_sq());
        let det = d00 * d11 - d01 * d01;
        if det <= 0.0 {
            return n;
        }
        let at = |d: Vec3| {
            let (e0, e1) = (d.dot(g.0), d.dot(g.1));
            let (v, w) = ((d11 * e0 - d01 * e1) / det, (d00 * e1 - d01 * e0) / det);
            let b = [b[0] - v - w, b[1] + v, b[2] + w];
            paint.height(|space| self.site(t, b, n, space, foot, occlusion))
        };
        let h = at(Vec3::ZERO);
        // Taller than wide is noise at this resolution, not shape.
        let slope = |v: f64| ((v - h) / foot).clamp(-2.0, 2.0);
        (n - x * slope(at(x * foot)) - y * slope(at(y * foot))).normalized()
    }
}

// ---------------------------------------------------------------------------------------------
// Atlas
// ---------------------------------------------------------------------------------------------

/// The UVs of the baked faces of each target, all in one unit square.
struct Atlas {
    side: usize,
    /// Per target, per face: `None` for faces left out.
    uvs: Vec<Vec<Option<Vec<[f32; 2]>>>>,
    /// Per target, per face: its island.
    island: Vec<Vec<u32>>,
    islands: usize,
    unwrapped: bool,
    own: OwnUvs,
}

/// Can the layout that a part brings along ([`PolyMesh::own_uvs`]) stay in a bake? `None` without one.
pub fn own_layout(m: &PolyMesh) -> Option<Result<(), String>> {
    let faces = baked_faces(m);
    (m.own_uvs && !faces.is_empty()).then(|| uvs_usable(m, &faces))
}

/// The faces that go into the texture: not glass, nor what wears a shared sheet.
fn baked_faces(m: &PolyMesh) -> Vec<usize> {
    (0..m.faces.len()).filter(|&f| !material_of(m, f).is_some_and(is_kept)).collect()
}

fn faces_of_glass(m: &PolyMesh, g: Glass) -> Vec<usize> {
    let of: Vec<bool> = glasses(m).into_iter().map(|x| x == Some(g)).collect();
    if !of.contains(&true) {
        return Vec::new();
    }
    (0..m.faces.len()).filter(|&f| of.get((m.faces[f].mat_id as usize).min(of.len().max(1) - 1)) == Some(&true)).collect()
}

fn uvs_usable(m: &PolyMesh, faces: &[usize]) -> Result<(), String> {
    for &fi in faces {
        let f = &m.faces[fi];
        if f.uvs.len() != f.verts.len() {
            return Err("some faces have no UVs".into());
        }
        if f.uvs.iter().flatten().any(|x| !(-1e-4..=1.0001).contains(x)) {
            return Err("some UVs are outside the unit square".into());
        }
        let (mut a, n) = (0.0f64, f.uvs.len());
        for i in 0..n {
            let (p, q) = (f.uvs[i], f.uvs[(i + 1) % n]);
            a += p[0] as f64 * q[1] as f64 - q[0] as f64 * p[1] as f64;
        }
        if a.abs() < 1e-12 && m.face_area(fi) > 1e-12 {
            return Err("some faces have no area in the UV map".into());
        }
    }
    // Scraps of an old layout, as a remesh leaves them, waste nearly the whole image.
    let islands = crate::marks::uv_islands(m).len();
    if islands > 64 && islands * 3 > faces.len() {
        return Err(format!("the UV map is in {islands} pieces for {} faces", faces.len()));
    }
    // More area than the square has must overlap: copies of a part all lie on each other, and to
    // compare every pair of them takes long.
    let area: f64 = faces.iter().map(|&f| uv_area(&m.faces[f].uvs)).sum();
    if area > 1.001 {
        return Err(format!("the faces overlap in the UV map, whose area is {area:.1} times the square"));
    }
    let (over, _) = crate::uv_tools::overlaps(m, Some(faces));
    if over.is_empty() { Ok(()) } else { Err(format!("{} faces overlap in the UV map", over.len())) }
}

/// An island's corners (target, face, corner) and its UVs in model units.
struct Island {
    corners: Vec<(u32, u32, u32)>,
    pts: Vec<[f64; 2]>,
    size: [f64; 2],
    low: [f64; 2],
}

impl Island {
    /// Add face `f` of target `k` with these UVs, `s` times as large.
    fn take(&mut self, k: u32, f: usize, uv: &[[f32; 2]], s: f64) {
        for (c, uv) in uv.iter().enumerate() {
            self.corners.push((k, f as u32, c as u32));
            self.pts.push([uv[0] as f64 * s, uv[1] as f64 * s]);
        }
    }

    /// A long bent island straight, so that the box around it is full.
    fn unbend(&mut self) {
        let mut faces: Vec<std::ops::Range<usize>> = Vec::new();
        for (i, c) in self.corners.iter().enumerate() {
            match faces.last_mut() {
                Some(r) if (self.corners[r.start].0, self.corners[r.start].1) == (c.0, c.1) => r.end = i + 1,
                _ => faces.push(i..i + 1),
            }
        }
        crate::uv_unbend::unbend(&mut self.pts, &faces);
    }

    fn measure(&mut self) {
        let mut hi = [f64::NEG_INFINITY; 2];
        self.low = [f64::INFINITY; 2];
        for p in &self.pts {
            for a in 0..2 {
                self.low[a] = self.low[a].fmin(p[a]);
                hi[a] = hi[a].fmax(p[a]);
            }
        }
        self.size = [hi[0] - self.low[0], hi[1] - self.low[1]];
    }
}

/// Do layouts of different targets lie over each other?
fn layouts_cross(targets: &[&PolyMesh], faces: &[Vec<usize>]) -> bool {
    let mut all = PolyMesh::new();
    let (mut of, mut chosen) = (Vec::new(), Vec::new());
    for (k, (m, fs)) in targets.iter().zip(faces).enumerate() {
        chosen.extend(fs.iter().map(|f| f + of.len()));
        all.append_mesh(m);
        of.resize(all.faces.len(), k);
    }
    let islands = crate::marks::uv_islands(&all);
    crate::uv_tools::overlaps(&all, Some(&chosen)).1.iter().any(|(a, b)| of[islands[*a][0]] != of[islands[*b][0]])
}

/// The layout that a part has, as one piece at the texel density of the others, and how much of
/// the box around it is filled.
fn block(m: &PolyMesh, faces: &[usize], k: u32, boost: f64) -> (Island, f64) {
    let area2: f64 = faces.iter().map(|&f| uv_area(&m.faces[f].uvs)).sum();
    let s = unit_scale(m, faces) * boost;
    let mut i = Island { corners: Vec::new(), pts: Vec::new(), size: [0.0; 2], low: [0.0; 2] };
    for &f in faces {
        i.take(k, f, &m.faces[f].uvs, s);
    }
    i.measure();
    let fill = area2 * s * s / (i.size[0] * i.size[1]).fmax(1e-300);
    (i, fill)
}

/// The scale that brings the UVs of `faces` to model units, by area. Triangles without width have
/// areas that are only rounding, and their quotient can be anything: one of them, 25 cm long, was laid
/// out kilometres long and left no pixels for the rest. So the edges set a limit: no layout gets much
/// longer than the edges it shows.
fn unit_scale(m: &PolyMesh, faces: &[usize]) -> f64 {
    let (mut area3, mut area2, mut len3, mut len2) = (0.0, 0.0, 0.0, 0.0);
    for face in faces.iter().map(|&f| (f, &m.faces[f])).filter(|(_, x)| x.uvs.len() == x.verts.len()) {
        let (f, x) = face;
        area3 += m.face_area(f);
        area2 += uv_area(&x.uvs);
        for i in 0..x.verts.len() {
            let j = (i + 1) % x.verts.len();
            len3 += (m.verts[x.verts[j]] - m.verts[x.verts[i]]).len();
            let (du, dv) = ((x.uvs[j][0] - x.uvs[i][0]) as f64, (x.uvs[j][1] - x.uvs[i][1]) as f64);
            len2 += (du * du + dv * dv).sqrt();
        }
    }
    if area2 <= 1e-18 || len2 <= 0.0 {
        return 0.0;
    }
    (area3 / area2).sqrt().fmin(LONGEST_EDGES * len3 / len2)
}

/// How much longer than on the model the edges of a layout may be, all together. Unwrapping by area
/// stays far below that, also where it stretches.
const LONGEST_EDGES: f64 = 4.0;

fn uv_area(uv: &[[f32; 2]]) -> f64 {
    (0..uv.len()).map(|i| (uv[i], uv[(i + 1) % uv.len()])).map(|(p, q)| p[0] as f64 * q[1] as f64 - q[0] as f64 * p[1] as f64).sum::<f64>().abs() * 0.5
}

/// Least share of its box that a layout must fill to be packed as one block: a sparser one would
/// make all the others smaller.
const LEAST_BLOCK: f64 = 0.25;

fn build_atlas(targets: &[&PolyMesh], faces: &[Vec<usize>], o: &BakeOptions, side: usize) -> Result<Atlas, String> {
    let as_is = |own: OwnUvs, whole: bool| {
        let uvs = targets.iter().zip(faces).map(|(m, fs)| { let mut v = vec![None; m.faces.len()]; fs.iter().for_each(|&f| v[f] = Some(m.faces[f].uvs.clone())); v }).collect();
        let mut islands = 0;
        let mut number = |m: &PolyMesh| {
            let mut island = vec![islands as u32; m.faces.len()];
            let list = if whole { vec![(0..m.faces.len()).collect()] } else { crate::marks::uv_islands(m) };
            list.iter().enumerate().for_each(|(i, fs)| fs.iter().for_each(|&f| island[f] = (islands + i) as u32));
            islands += list.len();
            island
        };
        let island = targets.iter().map(|m| number(m)).collect();
        Atlas { side, uvs, island, islands, unwrapped: false, own }
    };
    let mut own = OwnUvs::default();
    match o.uv {
        UvMode::Unwrap => {}
        UvMode::Given => return Ok(as_is(own, true)),
        _ => {
            let one = targets.len() == 1;
            for (k, (m, fs)) in targets.iter().zip(faces).enumerate().filter(|(_, (_, fs))| !fs.is_empty()) {
                let asked = o.uv == UvMode::Keep || one && o.uv == UvMode::Auto;
                if !asked && !m.own_uvs {
                    continue;
                }
                match if o.uv == UvMode::Own { Ok(()) } else { uvs_usable(m, fs) } {
                    Ok(()) => own.kept.push(k),
                    Err(e) if o.uv == UvMode::Keep => return Err(if one { format!("uv=\"keep\": {e}") } else { format!("uv=\"keep\": part {} of {}: {e}", k + 1, targets.len()) }),
                    Err(e) if m.own_uvs => own.again.push((k, e)),
                    Err(_) => {}
                }
            }
            if own.kept.len() == faces.iter().filter(|f| !f.is_empty()).count() && (one || !layouts_cross(targets, faces)) {
                return Ok(as_is(own, false));
            }
            if o.uv == UvMode::Keep {
                return Err("uv=\"keep\": the UVs of these parts lie over each other in one image; leave uv= out to pack each part's layout as one block".into());
            }
        }
    }
    let boost = |k: usize| o.boost.get(k).copied().unwrap_or(1.0);
    own.blocks = true;
    let mut held: Vec<Island> = Vec::new();
    for k in std::mem::take(&mut own.kept) {
        let (island, fill) = block(targets[k], &faces[k], k as u32, boost(k));
        if fill < LEAST_BLOCK {
            own.again.push((k, format!("its islands fill only {:.0} % of the box around them", fill * 100.0)));
        } else {
            own.kept.push(k);
            held.push(island);
        }
    }
    own.again.sort_by_key(|a| a.0);
    let per_target: Vec<Result<Vec<Island>, String>> = parallel(targets.len(), |k| if own.kept.contains(&k) { Ok(Vec::new()) } else { unwrap_islands(targets[k], &faces[k], k as u32, boost(k)) });
    let mut islands = held;
    for r in per_target {
        islands.extend(r?);
    }
    let mut side = side;
    loop {
        match place_islands(targets, faces, &islands, side, o.padding) {
            Err(_) if side * 2 <= o.grow => side *= 2,
            Err(e) => return Err(e),
            Ok(mut a) => {
                // A block has several islands, and shade must not run from one to the next.
                for &k in &own.kept {
                    for isl in crate::marks::uv_islands(targets[k]).iter().skip(1) {
                        isl.iter().for_each(|&f| a.island[k][f] = a.islands as u32);
                        a.islands += 1;
                    }
                }
                a.own = own;
                return Ok(a);
            }
        }
    }
}

/// Pack `islands` and write down where every face went.
fn place_islands(targets: &[&PolyMesh], faces: &[Vec<usize>], islands: &[Island], side: usize, gap: Option<usize>) -> Result<Atlas, String> {
    let place = layout::lay_out(islands, targets, side, gap)?;
    let mut uvs: Vec<Vec<Option<Vec<[f32; 2]>>>> = targets
        .iter()
        .zip(faces)
        .map(|(m, fs)| {
            let mut v = vec![None; m.faces.len()];
            fs.iter().for_each(|&f| v[f] = Some(vec![[0.0; 2]; m.faces[f].verts.len()]));
            v
        })
        .collect();
    let mut island: Vec<Vec<u32>> = targets.iter().map(|m| vec![0; m.faces.len()]).collect();
    for (i, (isl, pl)) in islands.iter().zip(&place.at).enumerate() {
        for (&(k, f, c), p) in isl.corners.iter().zip(&isl.pts) {
            island[k as usize][f as usize] = i as u32;
            let (x, y) = ((p[0] - isl.low[0]) * place.scale, (p[1] - isl.low[1]) * place.scale);
            let (x, y) = layout::turned([x, y], isl.size.map(|s| s * place.scale), pl.2).into();
            let uv = [((pl.0 as f64 + x) / side as f64) as f32, ((pl.1 as f64 + y) / side as f64) as f32];
            if let Some(v) = &mut uvs[k as usize][f as usize] {
                v[c as usize] = uv;
            }
        }
    }
    Ok(Atlas { side, uvs, island, islands: islands.len(), unwrapped: true, own: OwnUvs::default() })
}

/// Unwrap the chosen faces and scale every island to `boost` times model units, longest side along x or y.
fn unwrap_islands(m: &PolyMesh, faces: &[usize], k: u32, boost: f64) -> Result<Vec<Island>, String> {
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    let mut w = m.clone();
    w.marks = Default::default();
    let mut flat = faces.to_vec();
    if crate::seam_hide::is_marked(m) {
        flat = crate::seam_hide::open_shells(&mut w, faces)?;
    }
    w.attrs = Default::default();
    let chosen: crate::hash::HashSet<usize> = faces.iter().copied().collect();
    if !flat.is_empty() {
        let o = crate::uv_project::SmartOptions { faces: Some(flat), ..Default::default() };
        crate::uv_project::smart_project(&mut w, &o)?;
    }
    let mut out = Vec::new();
    let islands = crate::marks::uv_islands(&w).into_iter().map(|isl| isl.into_iter().filter(|f| chosen.contains(f)).collect::<Vec<_>>());
    let islands = split_folds(&w, islands.collect());
    let islands = crate::uv_join::join(&mut w, islands);
    for isl in split_folds(&w, islands) {
        let s = unit_scale(&w, &isl) * boost;
        let mut i = Island { corners: Vec::new(), pts: Vec::new(), size: [0.0; 2], low: [0.0; 2] };
        for &f in &isl {
            i.take(k, f, &w.faces[f].uvs, s);
        }
        if i.pts.is_empty() {
            continue;
        }
        i.unbend();
        i.measure();
        out.push(i);
    }
    Ok(out)
}

/// Islands whose faces lie over each other in the UV map (a flat projection of a scoop and the
/// panel under it) cut into layers that do not, along the sharpest edges.
fn split_folds(m: &PolyMesh, islands: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let mut linked: Option<HashMap<usize, Vec<(u32, usize)>>> = None;
    let mut out = Vec::with_capacity(islands.len());
    for isl in islands {
        let over = folds(m, &isl);
        if over.is_empty() {
            out.push(isl);
            continue;
        }
        let near = linked.get_or_insert_with(|| {
            let mut near: HashMap<usize, Vec<(u32, usize)>> = HashMap::default();
            for (_, f, g, c) in crate::marks::edge_face_pairs(m) {
                let (a, b) = (&m.faces[f].uvs, &m.faces[g].uvs);
                let same = |p: usize, q: usize| a.get(p).zip(b.get(q)).is_some_and(|(p, q)| (p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5);
                if same(c[0], c[2]) && same(c[1], c[3]) {
                    let bend = ((1.0 - m.face_normal(f).dot(m.face_normal(g))) * 1e6).round() as u32;
                    near.entry(f).or_default().push((bend, g));
                    near.entry(g).or_default().push((bend, f));
                }
            }
            near
        });
        // Grow a layer over the flattest edges first; what lies over it waits for the next one.
        let mut open: std::collections::BTreeSet<usize> = isl.into_iter().collect();
        while let Some(&seed) = open.first() {
            let mut layer = std::collections::BTreeSet::new();
            let mut front = std::collections::BTreeSet::from([(0u32, seed)]);
            while let Some((_, f)) = front.pop_first() {
                if !open.contains(&f) || over.get(&f).is_some_and(|o| o.iter().any(|g| layer.contains(g))) {
                    continue;
                }
                open.remove(&f);
                layer.insert(f);
                front.extend(near.get(&f).into_iter().flatten().filter(|n| open.contains(&n.1)));
            }
            out.push(layer.into_iter().collect());
        }
    }
    out
}

/// Which faces of an island cover each other in the UV map.
pub(crate) fn folds(m: &PolyMesh, isl: &[usize]) -> HashMap<usize, Vec<usize>> {
    let mut tris: Vec<(f64, f64, usize, [[f64; 2]; 3])> = Vec::new();
    for &f in isl.iter().filter(|&&f| m.faces[f].uvs.len() == m.faces[f].verts.len()) {
        for t in m.triangulate_face_corners(f) {
            let p = t.map(|c| m.faces[f].uvs[c].map(f64::from));
            // Slightly smaller, so that neighbours only touching do not count.
            let mid = [0, 1].map(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0);
            let p = p.map(|q| [mid[0] + (q[0] - mid[0]) * 0.98, mid[1] + (q[1] - mid[1]) * 0.98]);
            tris.push((p[0][0].fmin(p[1][0]).fmin(p[2][0]), p[0][0].fmax(p[1][0]).fmax(p[2][0]), f, p));
        }
    }
    tris.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut out: HashMap<usize, Vec<usize>> = HashMap::default();
    for (i, a) in tris.iter().enumerate() {
        for b in tris[i + 1..].iter().take_while(|b| b.0 < a.1) {
            if a.2 != b.2 && crate::uv_unwrap::tris_overlap(&a.3, &b.3) {
                out.entry(a.2).or_default().push(b.2);
                out.entry(b.2).or_default().push(a.2);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Raster
// ---------------------------------------------------------------------------------------------

/// A target triangle in the atlas.
struct Cell {
    p: [Vec3; 3],
    n: [Vec3; 3],
    tangent: [[f32; 4]; 3],
    /// Pixel coordinates, y down.
    px: [[f64; 2]; 3],
    /// The same triangle in the source, when the target is the source.
    same: Option<u32>,
    target: u32,
    island: u32,
    /// Model units per texel.
    foot: f64,
}

impl Cell {
    /// Barycentric coordinates of a pixel position.
    fn bary(&self, x: f64, y: f64) -> [f64; 3] {
        let [a, b, c] = self.px;
        let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        let v = ((x - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (y - a[1])) / det;
        let w = ((b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])) / det;
        [1.0 - v - w, v, w]
    }

    /// The triangle's point nearest to a pixel position outside it, when within `reach` pixels.
    fn nearest(&self, x: f64, y: f64, reach: f64) -> Option<[f64; 3]> {
        let mut best = (reach, None);
        for i in 0..3 {
            let k = (i + 1) % 3;
            let (p, q) = (self.px[i], self.px[k]);
            let d = [q[0] - p[0], q[1] - p[1]];
            let len2 = d[0] * d[0] + d[1] * d[1];
            let t = if len2 > 0.0 { (((x - p[0]) * d[0] + (y - p[1]) * d[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let dist = (p[0] + d[0] * t - x).fhypot(p[1] + d[1] * t - y);
            if dist < best.0 {
                let mut b = [0.0; 3];
                b[i] = 1.0 - t;
                b[k] = t;
                best = (dist, Some(b));
            }
        }
        best.1
    }

    /// Visit the pixels of rows `y0..y1` the triangle's box touches.
    fn span(&self, side: usize, y0: usize, y1: usize) -> Option<[usize; 4]> {
        let lo = |k: usize| self.px[0][k].fmin(self.px[1][k]).fmin(self.px[2][k]).floor().fmax(0.0) as usize;
        let hi = |k: usize| (self.px[0][k].fmax(self.px[1][k]).fmax(self.px[2][k]).ceil().fmax(0.0) as usize).min(side);
        let (a, b, c, d) = (lo(0), hi(0), lo(1).max(y0), hi(1).min(y1));
        (a < b && c < d).then_some([a, b, c, d])
    }
}

/// Triangles touching each band of rows.
fn band_cells(cells: &[Cell], side: usize, rows: usize) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); side.div_ceil(rows)];
    for (i, c) in cells.iter().enumerate() {
        if let Some([_, _, y0, y1]) = c.span(side, 0, side) {
            for b in out.iter_mut().take((y1 - 1) / rows + 1).skip(y0 / rows) {
                b.push(i as u32);
            }
        }
    }
    out
}

struct Hit {
    tri: u32,
    b: [f64; 3],
    /// The back of a surface that is seen from both sides.
    back: bool,
}

/// The targets as rays meet them: one tree per target when each reads only its own source, or one of
/// them all.
fn target_trees(targets: &[&PolyMesh], src: &Surface) -> Vec<TriBvh> {
    if !src.own.is_empty() {
        return targets.iter().map(|m| TriBvh::build(m)).collect();
    }
    let mut all = PolyMesh::new();
    targets.iter().for_each(|m| all.append_mesh(m));
    vec![TriBvh::build(&all)]
}

/// The source surface seen from a point of target `k`. `over`: see [`target_trees`].
fn project(src: &Surface, over: &[TriBvh], k: u32, p: Vec3, n: Vec3, cage: f64, near: bool) -> Option<Hit> {
    let (bvh, first) = src.own.get(k as usize).map_or((&src.bvh, 0), |o| (&o.0, o.1 as usize));
    let hit = |face: usize, at: Vec3| {
        let face = face + first;
        let t = &src.tris[face];
        let (e1, e2, d) = (t.p[1] - t.p[0], t.p[2] - t.p[0], at - t.p[0]);
        let (d00, d01, d11) = (e1.len_sq(), e1.dot(e2), e2.len_sq());
        let (d20, d21) = (d.dot(e1), d.dot(e2));
        let det = (d00 * d11 - d01 * d01).fmax(1e-300);
        let (v, w) = ((d11 * d20 - d01 * d21) / det, (d00 * d21 - d01 * d20) / det);
        Hit { tri: face as u32, b: [1.0 - v - w, v, w], back: false }
    };
    // Leaves drawn on cards: where the picture is empty one looks through, and both sides count.
    let empty = |h: &Hit| {
        let t = &src.tris[h.tri as usize];
        src.mats[t.mat as usize].maps.as_ref().is_some_and(|m| match (m.alpha, &m.base_color) {
            (crate::texture::AlphaMode::Mask(cut), Some(x)) => read(x, m.uv.apply(t.uv_at(h.b)), None)[3] < cut,
            _ => false,
        })
    };
    // From the cage inwards: the outermost surface facing the same way is the visible one. It may
    // lie deeper than the cage is high, as the floor of a recess does.
    //
    // It may also belong to another part of the target that hangs over the point (a cuff over a
    // hand): a source point is the business of the target surface nearest to it. Then a surface
    // behind it that lies closer to the point is the right one.
    let over = over.get(k as usize).or(over.first());
    let off = |at: Vec3| (at - p).len();
    // About 1 when the target is nowhere nearer than here, near 0 on another part of it.
    let own = |at: Vec3| {
        let d = off(at);
        if d <= cage * 1e-3 { 1.0 } else { over.and_then(|b| b.closest_point(at)).map_or(1.0, |c| c.dist / d) }
    };
    let mut from = p + n * cage;
    let mut left = 7.0 * cage;
    // The closest surface so far, and whether the outermost one clearly belongs elsewhere.
    let mut best: Option<(usize, Vec3)> = None;
    let mut foreign = false;
    let (mut turn, mut holes) = (0, 0);
    while turn < 10 && holes < 200 {
        if turn >= 6 && best.is_none() {
            break;
        }
        let Some(h) = bvh.raycast_range(from, -n, 1e-7, left, None) else { break };
        let step = h.t + cage * 1e-5;
        let there = hit(h.face_idx, h.point);
        if empty(&there) {
            (from, left, holes) = (from - n * step, left - step, holes + 1);
            continue;
        }
        let back = !near && src.mats[src.tris[there.tri as usize].mat as usize].double_sided;
        if back && h.normal.dot(n) < -0.05 {
            return Some(Hit { back, ..there });
        }
        if h.normal.dot(n) > 0.05 && best.is_none_or(|b| off(h.point) < off(b.1)) {
            // The outermost is only given up for a closer one, so it may be judged strictly.
            let own = own(h.point);
            if own > if best.is_none() { 0.8 } else { 0.5 } {
                return Some(hit(h.face_idx, h.point));
            }
            foreign |= best.is_none() && own <= 0.5;
            if best.is_none() || foreign {
                best = Some((h.face_idx, h.point));
            }
        }
        (from, left, turn) = (from - n * step, left - step, turn + 1);
    }
    if let Some((face, at)) = best {
        return Some(hit(face, at));
    }
    // `near`: beside an opening, take the surface next to it.
    let c = bvh.closest_point(p).filter(|_| near)?;
    (c.dist <= cage && c.normal.dot(n) > 0.0).then(|| hit(c.face_idx, c.point))
}

/// How far the source stands proud of the targets, so that rays from there start outside it.
fn fitting_cage(targets: &[&PolyMesh], source: &[&PolyMesh], diag: f64) -> f64 {
    let bvhs: Vec<TriBvh> = targets.iter().map(|m| TriBvh::build(m)).collect();
    let total: usize = source.iter().map(|m| m.verts.len()).sum();
    let points: Vec<Vec3> = source.iter().flat_map(|m| m.verts.iter().copied()).step_by(total / 100_000 + 1).collect();
    let proud = parallel(points.len(), |i| {
        let near = bvhs.iter().filter_map(|b| b.closest_point(points[i])).min_by(|a, b| a.dist.total_cmp(&b.dist));
        near.map_or(0.0, |c| if (points[i] - c.point).dot(c.normal) > 0.0 { c.dist } else { 0.0 })
    });
    (proud.into_iter().fold(0.0, f64::fmax) * 1.05).clamp(diag * 0.02, diag * 0.15)
}

fn fnv(h: &mut u64, v: u64) {
    *h = (*h ^ v).wrapping_mul(0x0100_0000_01b3).rotate_left(5);
}

/// The mesh without its see-through faces, or `None` when it has none.
fn without_glass(m: &PolyMesh) -> Option<PolyMesh> {
    let glass = |f: usize| material_of(m, f).is_some_and(is_see_through);
    if !(0..m.faces.len()).any(glass) {
        return None;
    }
    let mut out = PolyMesh::new();
    out.verts.clone_from(&m.verts);
    out.faces = (0..m.faces.len()).filter(|&f| !glass(f)).map(|f| m.faces[f].clone()).collect();
    Some(out)
}

fn mask_key(cells: &[Cell], src: &Surface, occ: &[&PolyMesh], settings: [f64; 4]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    let mut p = |v: Vec3| [v.x, v.y, v.z].iter().for_each(|x| fnv(&mut h, x.to_bits()));
    for c in cells {
        c.p.iter().chain(&c.n).for_each(|q| p(*q));
        c.px.iter().for_each(|q| p(Vec3::new(q[0], q[1], 0.0)));
    }
    src.tris.iter().flat_map(|t| t.p).for_each(&mut p);
    occ.iter().flat_map(|m| &m.verts).for_each(|v| p(*v));
    occ.iter().flat_map(|m| &m.faces).for_each(|f| f.verts.iter().for_each(|&v| p(Vec3::new(v as f64, f.verts.len() as f64, 0.0))));
    p(Vec3::new(settings[0], settings[1], settings[2]));
    p(Vec3::new(settings[3], src.tris.len() as f64, 0.0));
    h
}

/// What a texel of the ray masks holds: occlusion (NaN: no part of a triangle, infinite: nothing to
/// measure from), thickness, island.
type Spot = (f32, f32, u32);

/// The rays of a bake, the same from every texel in each pose.
struct Rays<'a> {
    /// The triangles at the size of the masks.
    cells: Vec<Cell>,
    src: &'a Surface,
    over: &'a [TriBvh],
    /// The set of each target, of the parts that shade each other.
    circles: &'a [usize],
    reach: f64,
    rays: u32,
    side: usize,
    cage: f64,
}

/// What rays can hit: the parts at rest, one tree for each set, and the same in a pose, which
/// counts first.
#[derive(Clone, Copy)]
struct World<'a> {
    rest: Option<&'a [&'a TriBvh]>,
    posed: Option<&'a Posed>,
}

impl Rays<'_> {
    /// Occlusion and thickness over the atlas; with `gaps` only where that has nothing yet.
    fn cast(&self, world: World<'_>, want_thickness: bool, gaps: Option<&[Spot]>) -> Vec<Spot> {
        let Rays { cells: small, src, over, circles, reach, rays, side, cage } = self;
        let (reach, rays, side, cage) = (*reach, *rays, *side, *cage);
        let rows = 8;
        let bins = band_cells(small, side, rows);
        let parts = parallel(bins.len(), |bi| {
            let y0 = bi * rows;
            let y1 = (y0 + rows).min(side);
            let mut out = vec![(f32::NAN, 1.0f32, u32::MAX); side * (y1 - y0)];
            let mut inside = vec![f64::NEG_INFINITY; out.len()];
            for &ci in &bins[bi] {
                let c = &small[ci as usize];
                let set = circles.get(c.target as usize).copied().unwrap_or(0);
                let Some([a, b, r0, r1]) = c.span(side, y0, y1) else { continue };
                for y in r0..r1 {
                    for x in a..b {
                        let i = (y - y0) * side + x;
                        let bc = c.bary(x as f64 + 0.5, y as f64 + 0.5);
                        let m = bc[0].fmin(bc[1]).fmin(bc[2]);
                        // A texel the triangle only grazes takes its nearest point.
                        if inside[i] >= 0.0 || m <= inside[i] || gaps.is_some_and(|g| g[y * side + x].0 != f32::INFINITY) {
                            continue;
                        }
                        let Some(w) = (if m >= 0.0 { Some(bc) } else { c.nearest(x as f64 + 0.5, y as f64 + 0.5, 0.8) }) else { continue };
                        let q = lerp3(&c.p, w);
                        inside[i] = m;
                        let n = lerp3(&c.n, w).normalized();
                        let hit = c.same.map(|tri| Hit { tri, b: w, back: false }).or_else(|| project(src, over, c.target, q, n, cage, true));
                        let q = if c.same.is_some() { q } else { hit.as_ref().map_or(q, |h| lerp3(&src.tris[h.tri as usize].p, h.b)) };
                        let turn = paint::cell_rand(x as i64, y as i64, 1, 0xA0);
                        let there = world.posed.zip(hit.as_ref()).map(|(s, h)| {
                            let (p, n) = &s.tris[h.tri as usize];
                            (&s.occluders[set], lerp3(p, h.b), lerp3(n, h.b).normalized())
                        });
                        let occ = match there.or_else(|| Some((world.rest?[set], q, n))) {
                            None => f64::INFINITY,
                            Some((solid, at, out_of)) if rays > 0 => geomask::occlusion(solid, at, out_of, reach, rays, turn),
                            Some(_) => 0.0,
                        };
                        let th = if want_thickness { geomask::thickness(&src.bvh, q, n, reach, rays.max(8), turn) } else { 1.0 };
                        out[i] = (occ as f32, th as f32, c.island);
                    }
                }
            }
            out
        });
        parts.into_iter().flatten().collect()
    }
}

/// The shade over all poses: where one of them is open, none stays. Only one ray tree is there at a
/// time, for they are what takes the memory. `rest` builds those of the model as it is.
fn shade_in(rays: &Rays<'_>, poses: &Poses<'_>, items: &[&PolyMesh], rest: &dyn Fn() -> Vec<TriBvh>, want_thickness: bool) -> Result<Vec<Spot>, String> {
    let at_rest = |posed: Option<&Posed>, want_thickness: bool, gaps: Option<&[Spot]>| {
        let own = rest();
        let trees: Vec<&TriBvh> = if own.is_empty() { vec![&rays.src.bvh] } else { own.iter().collect() };
        rays.cast(World { rest: Some(&trees), posed }, want_thickness, gaps)
    };
    if let [] | [_] = poses {
        let posed = poses.first().filter(|p| !p.is_empty()).map(|p| Posed::build(items, p, rays.circles)).transpose()?;
        return Ok(at_rest(posed.as_ref(), want_thickness, None));
    }
    let mut out: Vec<Spot> = Vec::new();
    for (k, pose) in poses.iter().enumerate() {
        let next = if pose.is_empty() {
            at_rest(None, want_thickness && k == 0, None)
        } else {
            rays.cast(World { rest: None, posed: Some(&Posed::build(items, pose, rays.circles)?) }, want_thickness && k == 0, None)
        };
        if k == 0 {
            out = next;
        } else {
            out.iter_mut().zip(next).for_each(|(a, b)| a.0 = a.0.fmin(b.0));
        }
    }
    // Where a coarse level strays from the model there is no point to follow into a pose.
    if out.iter().any(|s| s.0 == f32::INFINITY) {
        let more = at_rest(None, false, Some(&out));
        out.iter_mut().zip(more).filter(|(a, _)| a.0 == f32::INFINITY).for_each(|(a, b)| a.0 = b.0);
    }
    Ok(out)
}

/// The texels of a ray pass as masks, without the noise of the rays.
fn soft_masks(flat: &[Spot], side: usize) -> MaskMap {
    let covered: Vec<bool> = flat.iter().map(|v| !v.0.is_nan()).collect();
    let near = nearest_covered(&covered, side, 6);
    let island: Vec<u32> = near.iter().map(|&s| if s == u32::MAX { s } else { flat[s as usize].2 }).collect();
    let pick = |f: fn(&(f32, f32, u32)) -> f32, empty: f32| -> Vec<f32> {
        let raw: Vec<f32> = near.iter().map(|&s| if s == u32::MAX { empty } else { f(&flat[s as usize]) }).collect();
        // Smooth the ray noise with a 3 x 3 tent, inside the islands' reach.
        (0..side * side)
            .map(|i| {
                let (x, y) = ((i % side) as i64, (i / side) as i64);
                let (mut s, mut w) = (0.0, 0.0);
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        let (u, v) = (x + dx, y + dy);
                        if u < 0 || v < 0 || u >= side as i64 || v >= side as i64 {
                            continue;
                        }
                        let j = v as usize * side + u as usize;
                        if near[j] == u32::MAX || island[j] != island[i] {
                            continue;
                        }
                        let k = (2 - dx.abs()) as f32 * (2 - dy.abs()) as f32;
                        s += raw[j] * k;
                        w += k;
                    }
                }
                if w > 0.0 { s / w } else { empty }
            })
            .collect()
    };
    let (occlusion, thickness) = (pick(|v| v.0, 0.0), pick(|v| v.1, 1.0));
    MaskMap { side, island, occlusion, thickness }
}

impl MaskMap {
    /// Bilinear read at `(x, y)` in the full texture of size `full`, on one UV island: what is
    /// packed next to it must not shade it.
    fn read(&self, v: &[f32], island: u32, x: f64, y: f64, full: usize) -> f64 {
        let k = self.side as f64 / full as f64;
        let (x, y) = ((x * k - 0.5).fmax(0.0), (y * k - 0.5).fmax(0.0));
        let at = |f: f64| (f as usize).min(self.side - 1);
        let (x0, y0) = (at(x), at(y));
        let (x1, y1) = ((x0 + 1).min(self.side - 1), (y0 + 1).min(self.side - 1));
        let (tx, ty) = ((x - x0 as f64).fmin(1.0) as f32, (y - y0 as f64).fmin(1.0) as f32);
        let taps = [(x0, y0, (1.0 - tx) * (1.0 - ty)), (x1, y0, tx * (1.0 - ty)), (x0, y1, (1.0 - tx) * ty), (x1, y1, tx * ty)];
        let mean = |own: bool| {
            let (mut sum, mut weight) = (0.0, 0.0);
            for (x, y, w) in taps {
                let i = y * self.side + x;
                if !own || self.island[i] == island {
                    sum += v[i] * w;
                    weight += w;
                }
            }
            (weight > 1e-6).then_some((sum / weight) as f64)
        };
        mean(true).or_else(|| mean(false)).unwrap_or(0.0)
    }
}

/// For every pixel the index of a covered pixel within `reach` steps (itself when covered),
/// `u32::MAX` when there is none.
fn nearest_covered(covered: &[bool], side: usize, reach: usize) -> Vec<u32> {
    let mut from: Vec<u32> = covered.iter().enumerate().map(|(i, c)| if *c { i as u32 } else { u32::MAX }).collect();
    let mut edge: Vec<u32> = (0..covered.len() as u32).filter(|&i| covered[i as usize]).collect();
    for _ in 0..reach {
        let mut next = Vec::new();
        for &i in &edge {
            let (x, y) = (i as usize % side, i as usize / side);
            let mut step = |ok: bool, j: usize| {
                if ok && from[j] == u32::MAX {
                    from[j] = from[i as usize];
                    next.push(j as u32);
                }
            };
            let i = i as usize;
            step(x > 0, i.wrapping_sub(1));
            step(x + 1 < side, i + 1);
            step(y > 0, i.wrapping_sub(side));
            step(y + 1 < side, i + side);
        }
        if next.is_empty() {
            break;
        }
        edge = next;
    }
    from
}

/// One sample, as far as it tells whether a texel needs more of them.
struct Shade {
    color: [f32; 3],
    emissive: [f32; 3],
    other: [f32; 3],
    opacity: f32,
    normal: [f32; 3],
    /// The paint's relief in texels, with the height over the target when a map of it is wanted.
    height: f32,
    /// 0 unless a map of it is wanted.
    curvature: f32,
}

impl Shade {
    /// `opacity`: 1 unless glass is baked. `rise`: the height over the target.
    fn of(look: &Look, n: Vec3, occlusion: f64, foot: f64, opacity: f32, rise: f64, curvature: f32) -> Shade {
        Shade { color: look.color, emissive: look.emissive, other: [look.metallic, look.roughness, occlusion as f32], opacity, normal: [n.x as f32, n.y as f32, n.z as f32], height: ((look.height + rise) / foot) as f32, curvature }
    }

    /// Close enough that two more samples would move their mean by a step or two of an 8-bit image.
    /// Colours are compared by their share: the image holds dark ones in finer steps.
    fn alike(&self, b: &Shade) -> bool {
        let k = 0.1;
        let light = |a: &[f32; 3], b: &[f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= k * a.fmax(*b).fmax(0.02));
        let plain = |a: &[f32; 3], b: &[f32; 3], most: f32| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= most);
        light(&self.color, &b.color) && light(&self.emissive, &b.emissive) && plain(&self.other, &b.other, 0.5 * k) && plain(&self.normal, &b.normal, 0.5 * k) && (self.opacity - b.opacity).abs() <= 0.5 * k && (self.height - b.height).abs() <= 2.0 * k && (self.curvature - b.curvature).abs() <= k
    }
}

/// Summed samples of one texel.
#[derive(Clone, Copy, Default)]
struct Acc {
    color: [f32; 3],
    emissive: [f32; 3],
    mr: [f32; 2],
    occlusion: f32,
    normal: [f32; 3],
    height: f32,
    curvature: f32,
    n: u32,
    cell: u32,
    tri: u32,
}

/// The finished maps and the targets' new UVs.
pub struct Baked {
    /// Each target with its atlas UVs and, on every baked face, the baked material.
    pub meshes: Vec<PolyMesh>,
    pub material: Material,
    pub report: BakeReport,
}

/// What a bake works out: the UVs of every baked face, the images and the report. The rest comes
/// from the targets, so this is all that has to be kept.
struct Kept {
    /// Per target, per face: `None` for faces left out.
    uvs: Vec<Vec<Option<Vec<[f32; 2]>>>>,
    maps: MaterialMaps,
    /// Strength of the emissive image.
    glow: Option<f32>,
    report: BakeReport,
}

impl Kept {
    fn write(&self) -> Vec<u8> {
        let mut p = cache::Pack::default();
        for m in &self.uvs {
            for f in m {
                p.num(f.as_ref().map_or(u64::MAX, |uv| uv.len() as u64));
                f.iter().flatten().for_each(|uv| p.singles(uv));
            }
        }
        let BakeReport { resolution, islands, coverage, density, unwrapped, misses, texels, skipped_faces, height, own, glass: _ } = &self.report;
        [resolution, islands, misses, texels, skipped_faces].into_iter().for_each(|n| p.num(*n as u64));
        [*coverage, *density, height.unwrap_or(f64::NAN), f64::from(self.glow.unwrap_or(f32::NAN))].into_iter().for_each(|x| p.float(x));
        p.num(u64::from(*unwrapped));
        [u64::from(own.blocks), own.kept.len() as u64, own.again.len() as u64].into_iter().for_each(|n| p.num(n));
        own.kept.iter().for_each(|k| p.num(*k as u64));
        own.again.iter().for_each(|(k, why)| { p.num(*k as u64); p.bytes(why.as_bytes()); });
        // A bake sets the images, the finish, the coat and the cut-out, and nothing else.
        let m = &self.maps;
        let Finish {
            sheen, sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint, tint_distance, specular, specular_color, dispersion,
        } = m.finish;
        [sheen, tint, specular_color].iter().for_each(|c| p.singles(c));
        p.singles(&[sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint_distance, specular, dispersion]);
        p.singles(&[m.clearcoat, m.clearcoat_roughness, match m.alpha {
            crate::texture::AlphaMode::Mask(at) => at,
            crate::texture::AlphaMode::Opaque => -1.0,
            crate::texture::AlphaMode::Blend => -2.0,
        }]);
        let mut files: Vec<&Arc<Texture>> = Vec::new();
        let slots = Self::slots(&mut m.clone()).map(|s| s.clone());
        let place: Vec<u64> = slots
            .iter()
            .map(Option::as_ref)
            .chain(m.extra.iter().map(|e| Some(&e.1)))
            .map(|t| {
                let Some(t) = t else { return u64::MAX };
                let old = files.iter().position(|f| Arc::ptr_eq(f, t));
                old.unwrap_or_else(|| { files.push(t); files.len() - 1 }) as u64
            })
            .collect();
        p.num(m.extra.len() as u64);
        m.extra.iter().for_each(|e| p.bytes(e.0.as_bytes()));
        place.into_iter().for_each(|i| p.num(i));
        p.num(files.len() as u64);
        for t in files {
            p.bytes(t.name.as_bytes());
            p.bytes(&t.bytes);
        }
        p.0
    }

    /// `None` when the bytes are not those of a bake of these targets.
    fn read(bytes: &[u8], targets: &[&PolyMesh]) -> Option<Self> {
        let mut p = cache::Unpack(bytes);
        let mut uvs = Vec::with_capacity(targets.len());
        for m in targets {
            let mut of = Vec::with_capacity(m.faces.len());
            for f in &m.faces {
                of.push(match p.num()? {
                    u64::MAX => None,
                    n if n == f.verts.len() as u64 => Some((0..n).map(|_| p.singles::<2>()).collect::<Option<Vec<_>>>()?),
                    _ => return None,
                });
            }
            uvs.push(of);
        }
        let (resolution, islands, misses, texels, skipped_faces) = (p.count()?, p.count()?, p.count()?, p.count()?, p.count()?);
        let (coverage, density, height, glow) = (p.float()?, p.float()?, p.float()?, p.float()?);
        let unwrapped = p.num()? == 1;
        let (blocks, kept, again) = (p.num()? == 1, p.count()?, p.count()?);
        let kept = (0..kept).map(|_| p.count()).collect::<Option<Vec<_>>>()?;
        let again = (0..again).map(|_| Some((p.count()?, std::str::from_utf8(p.bytes()?).ok()?.to_string()))).collect::<Option<Vec<_>>>()?;
        let own = OwnUvs { kept, blocks, again };
        let report = BakeReport { resolution, islands, coverage, density, unwrapped, misses, texels, skipped_faces, height: (!height.is_nan()).then_some(height), own, glass: Vec::new() };
        let (sheen, tint, specular_color) = (p.singles()?, p.singles()?, p.singles()?);
        let [sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint_distance, specular, dispersion] = p.singles()?;
        let finish = Finish {
            sheen, sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint, tint_distance, specular, specular_color, dispersion,
        };
        let [clearcoat, clearcoat_roughness, cut] = p.singles()?;
        let mut maps = MaterialMaps { finish, clearcoat, clearcoat_roughness, ..Default::default() };
        if cut >= 0.0 {
            maps.alpha = crate::texture::AlphaMode::Mask(cut);
        } else if cut == -2.0 {
            maps.alpha = crate::texture::AlphaMode::Blend;
        }
        let extra = (0..p.count()?).map(|_| Some(std::str::from_utf8(p.bytes()?).ok()?.to_string())).collect::<Option<Vec<_>>>()?;
        let place = (0..Self::SLOTS + extra.len()).map(|_| p.num()).collect::<Option<Vec<_>>>()?;
        let files = (0..p.count()?).map(|_| Some((std::str::from_utf8(p.bytes()?).ok()?, p.bytes()?))).collect::<Option<Vec<_>>>()?;
        let files: Vec<Option<Arc<Texture>>> = parallel(files.len(), |i| Texture::decode(files[i].0, files[i].1.to_vec()).ok().map(Arc::new));
        let file = |i: u64| -> Option<Arc<Texture>> { files.get(i as usize)?.clone() };
        for (slot, &i) in Self::slots(&mut maps).into_iter().zip(&place) {
            if i != u64::MAX {
                *slot = Some(file(i)?);
            }
        }
        for (name, &i) in extra.into_iter().zip(&place[Self::SLOTS..]) {
            maps.extra.push((name, file(i)?));
        }
        Some(Self { uvs, maps, glow: (!glow.is_nan()).then_some(glow as f32), report })
    }

    const SLOTS: usize = 10;

    fn slots(m: &mut MaterialMaps) -> [&mut Option<Arc<Texture>>; Self::SLOTS] {
        [
            &mut m.base_color, &mut m.metallic_roughness, &mut m.occlusion, &mut m.normal, &mut m.emissive, &mut m.clearcoat_map, &mut m.clearcoat_roughness_map, &mut m.sheen_map,
            &mut m.iridescence_map, &mut m.transmission_map,
        ]
    }

    /// The material that wears the images.
    fn material(&self, name: &str) -> Material {
        Material {
            name: name.to_string(),
            color: [1.0; 4],
            metallic: 1.0,
            roughness: 1.0,
            emissive: if self.glow.is_some() { [1.0; 3] } else { [0.0; 3] },
            emissive_strength: self.glow.unwrap_or(1.0),
            maps: Some(Arc::new(self.maps.clone())),
            ..Material::default()
        }
    }

    /// The targets in their new clothes.
    fn dress(self, targets: &[&PolyMesh], name: &str) -> Baked {
        let material = Material {
            double_sided: targets.iter().flat_map(|m| &m.materials).any(|m| m.double_sided),
            ..self.material(name)
        };
        // The layout of one part alone is its own from now on; a share of a common one is not.
        let own = |m: &PolyMesh| if self.report.unwrapped { targets.len() == 1 } else { m.own_uvs || targets.len() == 1 };
        let meshes = targets.iter().zip(self.uvs).map(|(m, uvs)| {
            let mut w = clothed(m, uvs, &material);
            w.own_uvs = own(m);
            w
        });
        Baked { meshes: meshes.collect(), material, report: self.report }
    }
}

/// `m` with new UVs and `material` on the faces that have some.
fn clothed(m: &PolyMesh, uvs: Vec<Option<Vec<[f32; 2]>>>, material: &Material) -> PolyMesh {
    let mut w = m.clone();
    // Keep only the see-through materials that are still used, after the baked one.
    let mut mats = vec![material.clone()];
    let old = std::mem::take(&mut w.materials);
    let mut remap: HashMap<usize, u16> = HashMap::default();
    for (f, uv) in w.faces.iter_mut().zip(uvs) {
        f.mat_id = if let Some(uv) = uv {
            f.uvs = uv;
            0
        } else {
            let i = (f.mat_id as usize).min(old.len().max(1) - 1);
            *remap.entry(i).or_insert_with(|| {
                mats.push(Material { paint: None, ..old.get(i).cloned().unwrap_or_default() });
                (mats.len() - 1) as u16
            })
        };
    }
    w.materials = mats;
    paint::drop_spaces(&mut w);
    w
}

/// A coarser level of a part whose texture is baked already: it has the same UV layout, so it wears
/// the same images.
pub fn dress_like(m: &PolyMesh, material: &Material) -> PolyMesh {
    let mut uvs = vec![None; m.faces.len()];
    baked_faces(m).into_iter().for_each(|f| uvs[f] = Some(m.faces[f].uvs.clone()));
    clothed(m, uvs, material)
}

/// Bake `targets` into one texture set. `source`: the painted model to read (`None`: the targets
/// themselves). `context`: further parts that cast occlusion. `poses`: see [`Poses`]. A bake that
/// took a while is kept on disk when [`crate::cache`] is open, and found there the next time.
pub fn bake(targets: &[&PolyMesh], source: Option<&[&PolyMesh]>, context: &[&PolyMesh], poses: &Poses<'_>, o: &BakeOptions, cache: &mut MaskCache) -> Result<Baked, String> {
    Ok(kept_or_new(targets, source, context, poses, o, cache)?.dress(targets, &o.name))
}

/// [`bake`] parts as they are painted, glass included: paint on see-through faces goes into
/// pictures of its own first, the rest into the common texture set.
pub fn bake_painted(targets: &[&PolyMesh], context: &[&PolyMesh], poses: &Poses<'_>, o: &BakeOptions, cache: &mut MaskCache) -> Result<Baked, String> {
    let Some(mut clear) = glass(targets, context, poses, o, cache)? else { return bake(targets, None, context, poses, o, cache) };
    if clear.meshes.iter().all(|m| baked_faces(m).is_empty()) {
        return Ok(clear);
    }
    let dressed: Vec<&PolyMesh> = clear.meshes.iter().collect();
    let mut out = bake(&dressed, None, context, poses, o, cache)?;
    out.report.skipped_faces -= clear.report.glass.iter().map(|g| g.1).sum::<usize>().min(out.report.skipped_faces);
    out.report.glass = std::mem::take(&mut clear.report.glass);
    Ok(out)
}

/// The targets with the paint on their see-through faces as pictures, whose alpha channel tells
/// how much of what lies behind is hidden: one texture set for each kind of glass, as fine as the
/// texture of the opaque faces. `None` when no such face is painted.
pub fn glass(targets: &[&PolyMesh], context: &[&PolyMesh], poses: &Poses<'_>, o: &BakeOptions, cache: &mut MaskCache) -> Result<Option<Baked>, String> {
    let mut kinds: Vec<Glass> = Vec::new();
    for g in targets.iter().flat_map(|m| glasses(m)).flatten() {
        if !kinds.contains(&g) {
            kinds.push(g);
        }
    }
    kinds.retain(|g| targets.iter().any(|m| !faces_of_glass(m, *g).is_empty()));
    if kinds.is_empty() {
        return Ok(None);
    }
    let area = |pick: &dyn Fn(&PolyMesh) -> Vec<usize>| -> f64 {
        targets.iter().enumerate().map(|(k, m)| pick(m).into_iter().map(|f| m.face_area(f)).sum::<f64>() * o.boost.get(k).map_or(1.0, |b| b * b)).sum()
    };
    let solid = area(&baked_faces);
    let mut meshes: Vec<PolyMesh> = targets.iter().copied().cloned().collect();
    let mut out: Option<(Material, BakeReport)> = None;
    let mut sets = Vec::new();
    for (i, g) in kinds.iter().enumerate() {
        let mut b = o.clone();
        b.glass = Some(*g);
        b.maps.retain(|k| *k == MapKind::Normal);
        b.name = match (i, solid > 0.0) {
            (0, false) => o.name.clone(),
            (0, true) => format!("{}_glass", o.name),
            _ => format!("{}_glass_{}", o.name, i + 1),
        };
        if solid > 0.0 {
            let wanted = o.resolution as f64 * (area(&|m| faces_of_glass(m, *g)) / solid).sqrt();
            b.resolution = (wanted.ceil() as usize).clamp(1, o.resolution).next_power_of_two().clamp(LEAST_GLASS.min(o.resolution), o.resolution);
        }
        b.grow = o.grow.max(o.resolution);
        b.padding = o.padding.map(|p| (p * b.resolution).div_ceil(o.resolution));
        let kept = kept_or_new(targets, None, context, poses, &b, cache)?;
        let material = Material { transmission: g.transmission, ior: g.ior, double_sided: g.double_sided, ..kept.material(&b.name) };
        sets.push((kept.report.resolution, kept.uvs.iter().flatten().flatten().count()));
        for (m, uvs) in meshes.iter_mut().zip(kept.uvs) {
            wear(m, uvs, &material);
        }
        out.get_or_insert((material, kept.report));
    }
    for m in &mut meshes {
        if m.materials.iter().all(|x| x.paint.is_none()) {
            paint::drop_spaces(m);
        }
    }
    Ok(out.map(|(material, report)| Baked { meshes, material, report: BakeReport { glass: sets, skipped_faces: 0, ..report } }))
}

/// Give the faces of `m` that have new UVs `material`; the others stay as they are.
fn wear(m: &mut PolyMesh, uvs: Vec<Option<Vec<[f32; 2]>>>, material: &Material) {
    if uvs.iter().all(Option::is_none) {
        return;
    }
    let new = m.materials.len() as u16;
    m.materials.push(material.clone());
    for (f, uv) in m.faces.iter_mut().zip(uvs) {
        if let Some(uv) = uv {
            (f.uvs, f.mat_id) = (uv, new);
        }
    }
    let used: Vec<bool> = (0..m.materials.len()).map(|i| m.faces.iter().any(|f| (f.mat_id as usize).min(m.materials.len() - 1) == i)).collect();
    let mut place = 0u16;
    let to: Vec<u16> = used.iter().map(|u| { place += u16::from(*u); place.saturating_sub(1) }).collect();
    let last = m.materials.len() - 1;
    m.faces.iter_mut().for_each(|f| f.mat_id = to[(f.mat_id as usize).min(last)]);
    let mut i = 0;
    m.materials.retain(|_| { i += 1; used[i - 1] });
}

/// The bake as it was kept on disk, or a new one.
fn kept_or_new(targets: &[&PolyMesh], source: Option<&[&PolyMesh]>, context: &[&PolyMesh], poses: &Poses<'_>, o: &BakeOptions, cache: &mut MaskCache) -> Result<Kept, String> {
    let key = cache::key("bake", |k| {
        k.all(o);
        let poses = poses.iter().map(Vec::as_slice);
        for set in [targets, source.unwrap_or(&[]), context].into_iter().chain(poses) {
            k.word(set.len() as u64);
            set.iter().for_each(|m| m.write_key(k));
        }
        k.word(u64::from(source.is_some()));
    });
    if let Some(kept) = key.and_then(|k| cache::load("bake", k)) {
        let _timed = timing::stage("bake: read a kept one");
        if let Some(kept) = Kept::read(&kept, targets) {
            return Ok(kept);
        }
    }
    let begun = key.map(|k| (k, std::time::Instant::now()));
    let made = work_out(targets, source, context, poses, o, cache)?;
    if let Some((k, t)) = begun {
        if t.elapsed().as_millis() > 150 {
            cache::save("bake", k, &made.write());
        }
    }
    Ok(made)
}

fn work_out(targets: &[&PolyMesh], source: Option<&[&PolyMesh]>, context: &[&PolyMesh], poses: &Poses<'_>, o: &BakeOptions, cache: &mut MaskCache) -> Result<Kept, String> {
    let side = o.resolution;
    if !(MIN_SIDE..=MAX_SIDE).contains(&side) {
        return Err(format!("resolution must be between {MIN_SIDE} and {MAX_SIDE} (got {side})"));
    }
    let grid = match o.samples {
        1 => 1,
        4 => 2,
        9 => 3,
        16 => 4,
        n => return Err(format!("samples must be 1, 4, 9 or 16 per texel (got {n})")),
    };
    if let Some(pad) = o.padding.filter(|pad| pad * 8 > side) {
        return Err(format!("padding {pad} is too large for a {side} px texture"));
    }
    let faces: Vec<Vec<usize>> = targets.iter().map(|m| o.glass.map_or_else(|| baked_faces(m), |g| faces_of_glass(m, g))).collect();
    if faces.iter().all(|f| f.is_empty()) {
        return Err("nothing to bake: every face is see-through (glass keeps its own material) or wears a shared sheet".into());
    }
    let mut at = timing::stage("bake: unwrap and pack");
    let atlas = build_atlas(targets, &faces, o, side)?;
    let side = atlas.side;
    at.next("bake: read the source");
    let mut src = Surface::build(source.unwrap_or(targets), o.paired && source.is_some())?;
    src.tile = o.tile;
    let cage = match (o.cage, source) {
        (Some(c), _) => c,
        (None, Some(high)) => fitting_cage(targets, high, src.diag),
        (None, None) => src.diag * 0.02,
    };
    let over = if source.is_some() { target_trees(targets, &src) } else { Vec::new() };

    at.next("bake: place the triangles");
    // Target triangles in the atlas.
    let mut cells = Vec::new();
    let mut src_tri = 0u32;
    let (mut area3, mut area2) = (0.0, 0.0);
    for (k, m) in targets.iter().enumerate() {
        let mut w = (*m).clone();
        let kept: Vec<Option<Vec<[f32; 2]>>> = atlas.uvs[k].clone();
        for (f, uv) in w.faces.iter_mut().zip(kept) {
            if let Some(uv) = uv {
                f.uvs = uv;
            }
        }
        let normals = w.compute_corner_normals();
        let tris = w.export_triangles()?;
        let tangents = corner_tangents(&w, &normals, &tris);
        for (fi, f) in w.faces.iter().enumerate() {
            for t in tris[fi].iter() {
                let id = src_tri;
                src_tri += 1;
                if atlas.uvs[k][fi].is_none() {
                    continue;
                }
                let p = t.map(|c| w.verts[f.verts[c]]);
                let px = t.map(|c| [f.uvs[c][0] as f64 * side as f64, (1.0 - f.uvs[c][1] as f64) * side as f64]);
                let a2 = 0.5 * ((px[1][0] - px[0][0]) * (px[2][1] - px[0][1]) - (px[2][0] - px[0][0]) * (px[1][1] - px[0][1])).abs();
                let a3 = 0.5 * (p[1] - p[0]).cross(p[2] - p[0]).len();
                if a2 <= 1e-9 || a3 <= 0.0 {
                    continue;
                }
                area2 += a2;
                area3 += a3;
                cells.push(Cell { p, n: t.map(|c| normals[fi][c]), tangent: t.map(|c| tangents[fi][c]), px, same: source.is_none().then_some(id), target: k as u32, island: atlas.island[k][fi], foot: (a3 / a2).sqrt() });
            }
        }
    }

    at.next("bake: occlusion rays");
    // Ray masks, from the cache when only the paint changed.
    let reach = o.ao_distance.unwrap_or(src.diag * 0.2);
    // In a well filled image a texel of the mask lies on less of the surface: as many rays as for one
    // filled to 30 % are enough.
    let share = area2 / (side * side) as f64;
    let mask_side = (side.min(MASK_SIDE.max(side / 4)) as f64 * (0.3 / share.fmax(0.3)).sqrt()).round() as usize;
    let want_thickness = o.maps.contains(&MapKind::Thickness);
    // Light passes through glass: what stands in a flask or behind a pane is not in its shade.
    let items = || source.unwrap_or(targets).iter().chain(context);
    let solid: Vec<Option<PolyMesh>> = items().map(|m| without_glass(m)).collect();
    let clear = solid.iter().any(Option::is_some);
    let occ_items: Vec<&PolyMesh> = items().zip(&solid).map(|(m, s)| s.as_ref().unwrap_or(m)).collect();
    let shadows: Vec<&PolyMesh> = occ_items.iter().chain(poses.iter().flatten()).copied().collect();
    let key = mask_key(&cells, &src, &shadows, [reach, o.rays as f64, mask_side as f64, cage]) ^ u64::from(want_thickness);
    // Parts that shade only themselves: one tree for each set.
    let sets = o.circles.iter().max().map_or(1, |m| m + 1);
    let key = o.circles.iter().filter(|_| sets > 1).fold(key, |mut h, k| { fnv(&mut h, *k as u64); h });
    let key = poses.iter().filter(|_| poses.len() > 1).fold(key, |mut h, p| { fnv(&mut h, p.len() as u64); h });
    let masks = match cache.entries.iter().find(|e| e.0 == key) {
        Some(e) => Arc::clone(&e.1),
        None => {
            // Kept for longer too: a change of paint alone needs no new rays.
            let disk = cache::key("rays", |k| k.word(key));
            let m = match disk.and_then(|k| cache::load("rays", k)).and_then(|b| MaskMap::unpack(&b)) {
                Some(m) => m,
                None => {
                    let begun = disk.map(|k| (k, std::time::Instant::now()));
                    let k = mask_side as f64 / side as f64;
                    let small = cells
                        .iter()
                        .map(|c| Cell { p: c.p, n: c.n, tangent: c.tangent, px: c.px.map(|q| [q[0] * k, q[1] * k]), same: c.same, target: c.target, island: c.island, foot: c.foot / k })
                        .collect();
                    let rays = Rays { cells: small, src: &src, over: &over, circles: &o.circles, reach, rays: o.rays, side: mask_side, cage };
                    let rest = || {
                        if context.is_empty() && !clear && sets == 1 {
                            return Vec::new();
                        }
                        let mut all = vec![PolyMesh::new(); sets];
                        occ_items.iter().enumerate().for_each(|(k, m)| all[o.circles.get(k).copied().unwrap_or(0)].append_mesh(m));
                        all.iter().map(TriBvh::build).collect()
                    };
                    let m = soft_masks(&shade_in(&rays, poses, source.unwrap_or(targets), &rest, want_thickness)?, mask_side);
                    if let Some((k, _)) = begun.filter(|b| b.1.elapsed().as_millis() > 150) {
                        cache::save("rays", k, &m.write());
                    }
                    m
                }
            };
            let m = Arc::new(m);
            cache.entries.push((key, Arc::clone(&m)));
            if cache.entries.len() > 6 {
                cache.entries.remove(0);
            }
            m
        }
    };

    at.next("bake: paint the texels");
    // Curvature is measured over a hundredth of the diagonal.
    let curve_reach = src.diag * 0.012;
    let curve_items = source.unwrap_or(targets);
    let curve = o.maps.contains(&MapKind::Curvature).then(|| EdgeField::build(curve_items, &[(curve_reach, true), (curve_reach, false)]));
    let tall = o.maps.contains(&MapKind::Height);

    let rows = 16;
    let bins = band_cells(&cells, side, rows);
    let misses = AtomicUsize::new(0);
    let effects = match o.glass {
        None => Effects::of(&src.mats),
        Some(g) => Effects::of(&src.mats.iter().filter(|m| Glass::of(m) == Some(g)).cloned().collect::<Vec<_>>()),
    };
    // Parts whose own layout stayed keep the shade in their occlusion image, and their texels.
    let held: Vec<bool> = targets.iter().enumerate().map(|(k, m)| m.own_uvs && atlas.own.kept.contains(&k)).collect();
    let shaded = held.contains(&true) && src.mats.iter().any(|m| m.maps.as_ref().is_some_and(|x| x.occlusion.is_some() && !x.occlusion_uv2));
    type Band = (Vec<Acc>, Vec<Extra>, Vec<[f32; 2]>);
    let bands: Vec<Band> = parallel(bins.len(), |bi| {
        let y0 = bi * rows;
        let y1 = (y0 + rows).min(side);
        let mut out = vec![Acc { cell: u32::MAX, ..Acc::default() }; side * (y1 - y0)];
        let mut more: Vec<Extra> = vec![[0.0; 7]; if effects.is_some() { out.len() } else { 0 }];
        // Of glass: the opacity, and the share without paint.
        let mut veil: Vec<[f32; 2]> = vec![[0.0; 2]; if o.glass.is_some() { out.len() } else { 0 }];
        let mut missed = 0;
        // Triangles thinner than the gaps between samples. The free texels they touch are theirs
        // too: left empty, those would be filled with the colour of whatever is packed nearby.
        let mut thin: Vec<u32> = Vec::new();
        let count = bins[bi].len();
        for turn in 0.. {
            let slim = turn >= count;
            let Some(&ci) = (if slim { thin.get(turn - count) } else { bins[bi].get(turn) }) else { break };
            let c = &cells[ci as usize];
            let Some([xa, xb, r0, r1]) = c.span(side, y0, y1) else { continue };
            let mut seen = false;
            for y in r0..r1 {
                for x in xa..xb {
                    let a = &mut out[(y - y0) * side + x];
                    let mut first: Option<Shade> = None;
                    for pick in 0..if slim { 1 } else { grid * grid } {
                        // Of four samples two on a diagonal come first: where they look alike, that is
                        // the texel.
                        let s = if grid == 2 { [0, 3, 1, 2][pick] } else { pick };
                        let (mut sx, mut sy) = (x as f64 + ((s % grid) as f64 + 0.5) / grid as f64, y as f64 + ((s / grid) as f64 + 0.5) / grid as f64);
                        let mut b = c.bary(sx, sy);
                        if slim {
                            (sx, sy) = (x as f64 + 0.5, y as f64 + 0.5);
                            match c.nearest(sx, sy, 0.75).filter(|_| a.n == 0) {
                                Some(near) => b = near,
                                None => continue,
                            }
                        }
                        // A border shared by two triangles may count twice; that is a fair average.
                        if b[0] < -1e-9 || b[1] < -1e-9 || b[2] < -1e-9 {
                            continue;
                        }
                        seen = true;
                        let n = lerp3(&c.n, b).normalized();
                        let (tri, sb, back) = match c.same {
                            Some(t) => (t, b, false),
                            None => match project(&src, &over, c.target, lerp3(&c.p, b), n, cage, !o.cutout) {
                                Some(h) => (h.tri, h.b, h.back),
                                None => {
                                    missed += usize::from(a.n == 0);
                                    continue;
                                }
                            },
                        };
                        let t = &src.tris[tri as usize];
                        let sn = if c.same.is_some() { n } else { lerp3(&t.n, sb).normalized() };
                        let sn = if back { -sn } else { sn };
                        let mut occ = masks.read(&masks.occlusion, c.island, sx, sy, side);
                        let mut texel = None;
                        if held[c.target as usize] {
                            texel = (!atlas.own.blocks).then_some(([(x as f32 + 0.5) / side as f32, 1.0 - (y as f32 + 0.5) / side as f32], side));
                            occ = occ.fmax(src.held_shade(t, sb, texel));
                        }
                        let foot = c.foot / grid as f64;
                        let (look, bent) = src.look(t, sb, sn, foot, occ, texel);
                        let unpainted = bent;
                        // Fine relief does not need every sample.
                        let bent = if s == 0 || a.n == 0 || src.paint(t).is_some_and(|p| p.has_height()) && s % 2 == 0 { src.bend(t, sb, bent, c.foot, occ) } else { bent };
                        let tg = lerp3(&c.tangent.map(|v| Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64)), b);
                        let tg = (tg - n * n.dot(tg)).normalized();
                        let bt = n.cross(tg) * c.tangent[0][3] as f64;
                        let local = [bent.dot(tg), bent.dot(bt), bent.dot(n)];
                        // Of two samples the clearer one says less about the colour of their texel.
                        let (opacity, weight) = if o.glass.is_some() { (look.opacity(), look.opacity() + VEIL) } else { (1.0, 1.0) };
                        // What the other model adds to this one: a displacement map.
                        let rise = if c.same.is_none() { (lerp3(&t.p, sb) - lerp3(&c.p, b)).dot(n) } else { 0.0 };
                        let curvature = curve.as_ref().map_or(0.0, |f| {
                            let q = lerp3(&t.p, sb);
                            let e = |(d, s): (f64, f64)| s * (1.0 - d / curve_reach).fmax(0.0);
                            (e(f.convex(q, sn, t.item, curve_reach)) - e(f.concave(q, sn, t.item, curve_reach))) as f32
                        });
                        let shade = Shade::of(&look, unpainted, occ, c.foot, opacity, if tall { rise } else { 0.0 }, curvature);
                        let enough = grid == 2 && pick == 1 && first.as_ref().is_some_and(|f| f.alike(&shade));
                        first.get_or_insert(shade);
                        (0..3).for_each(|k| {
                            a.color[k] += look.color[k] * weight;
                            a.emissive[k] += look.emissive[k];
                            a.normal[k] += local[k] as f32;
                        });
                        if let Some(m) = more.get_mut((y - y0) * side + x) {
                            let f = src.mats[t.mat as usize].maps.as_ref().map(|m| m.finish).unwrap_or_default();
                            let v = [look.coat[0], look.coat[1], f.sheen[0], f.sheen[1], f.sheen[2], f.sheen_roughness, f.iridescence];
                            m.iter_mut().zip(v).for_each(|(m, v)| *m += v);
                        }
                        if let Some(v) = veil.get_mut((y - y0) * side + x) {
                            (v[0], v[1]) = (v[0] + opacity, v[1] + look.bare);
                        }
                        a.mr[0] += look.metallic;
                        a.mr[1] += look.roughness;
                        a.occlusion += occ as f32;
                        a.height += look.height as f32;
                        a.height += rise as f32;
                        a.curvature += curvature;
                        a.n += 1;
                        if a.cell == u32::MAX {
                            a.cell = ci;
                            a.tri = tri;
                        }
                        if enough {
                            break;
                        }
                    }
                }
            }
            if !seen && !slim {
                thin.push(ci);
            }
        }
        misses.fetch_add(missed, Ordering::Relaxed);
        (out, more, veil)
    });
    let (mut accs, mut more, mut veil): Band = Default::default();
    for (a, m, v) in bands {
        accs.extend(a);
        more.extend(m);
        veil.extend(v);
    }
    let covered: Vec<bool> = accs.iter().map(|a| a.n > 0).collect();
    let texels = covered.iter().filter(|c| **c).count();
    if texels == 0 {
        return Err(if source.is_some() { "no texel found the source model: raise cage=, or check that both models are in the same place".into() } else { "the UV islands are smaller than a texel; raise the resolution".to_string() });
    }
    at.next("bake: images");
    let near = nearest_covered(&covered, side, side);

    let image = |f: &(dyn Fn(&Acc) -> [u8; 3] + Sync)| -> RgbaImage {
        let bands: Vec<&[u32]> = near.chunks(side * rows).collect();
        let px = parallel(bands.len(), |i| {
            bands[i]
                .iter()
                .flat_map(|&i| {
                    let [r, g, b] = f(&accs[(i as usize).min(accs.len() - 1)]);
                    [r, g, b, 255]
                })
                .collect::<Vec<u8>>()
        });
        RgbaImage { width: side, height: side, rgba: px.concat() }
    };
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let base_name = o.name.as_str();
    // The finished images; compressing them takes long, so it waits until all can go at once.
    let mut made: Vec<(&'static str, Pixels)> = Vec::new();
    let mut height = None;
    let mean = |a: &Acc, v: f32| v / a.n.max(1) as f32;
    let mut maps = MaterialMaps { ..Default::default() };
    let draw = |f: &(dyn Fn(usize) -> [u8; 4] + Sync)| -> RgbaImage {
        let rgba: Vec<Vec<u8>> = parallel(near.len().div_ceil(side), |y| near[y * side..((y + 1) * side).min(near.len())].iter().flat_map(|&i| f((i as usize).min(accs.len() - 1))).collect());
        RgbaImage { width: side, height: side, rgba: rgba.concat() }
    };
    let mut color = if o.glass.is_some() {
        maps.alpha = crate::texture::AlphaMode::Blend;
        draw(&|i| {
            let (a, v) = (&accs[i], veil[i][0]);
            let [r, g, b] = a.color.map(|c| byte(linear_to_srgb(c / (v + VEIL * a.n as f32).fmax(VEIL))));
            [r, g, b, byte(mean(a, v))]
        })
    } else {
        image(&|a| a.color.map(|v| byte(linear_to_srgb(mean(a, v)))))
    };
    if o.cutout && covered.iter().any(|c| !c) {
        color.rgba.chunks_exact_mut(4).zip(&covered).filter(|(_, c)| !**c).for_each(|(p, _)| p[3] = 0);
        maps.alpha = crate::texture::AlphaMode::Mask(0.5);
    }
    made.push(("BaseColor", Pixels::Color(color)));
    made.push(("ORM", Pixels::Color(image(&|a| [byte(1.0 - mean(a, a.occlusion)), byte(mean(a, a.mr[1])), byte(mean(a, a.mr[0]))]))));
    let bent = accs.iter().any(|a| a.n > 0 && (a.normal[0].abs() + a.normal[1].abs()) / a.n as f32 > 0.004);
    if bent || o.maps.contains(&MapKind::Normal) {
        made.push(("Normal", Pixels::Color(image(&|a| {
            let n = Vec3::new(a.normal[0] as f64, a.normal[1] as f64, a.normal[2] as f64).normalized();
            let n = if n.len_sq() > 0.5 { n } else { Vec3::Z };
            n.to_f32_array().map(|v| byte(v * 0.5 + 0.5))
        }))));
    }
    let brightest = accs.iter().filter(|a| a.n > 0).flat_map(|a| a.emissive.map(|v| v / a.n as f32)).fold(0.0f32, |m, v| m.fmax(v));
    let glow = brightest > 1e-4;
    let strength = brightest.fmax(1.0);
    if glow {
        made.push(("Emissive", Pixels::Color(image(&|a| a.emissive.map(|v| byte(linear_to_srgb(mean(a, v) / strength)))))));
    }
    if let Some(fx) = &effects {
        // One value all over needs no image.
        let of = |i: usize, k: usize| more[i][k] / accs[i].n.max(1) as f32;
        let span = |k: usize| (0..accs.len()).filter(|&i| covered[i]).map(|i| of(i, k)).fold((f32::INFINITY, f32::NEG_INFINITY), |r, v| (r.0.fmin(v), r.1.fmax(v)));
        let even = |ks: std::ops::Range<usize>| -> Option<Vec<f32>> { ks.map(span).map(|(lo, hi)| (hi - lo < 0.004).then_some(hi)).collect() };
        maps.finish = fx.finish;
        if fx.coat {
            (maps.clearcoat, maps.clearcoat_roughness) = (1.0, 1.0);
            match even(0..2) {
                Some(v) => (maps.clearcoat, maps.clearcoat_roughness) = (v[0], v[1]),
                None => made.push(("Clearcoat", Pixels::Color(draw(&|i| [byte(of(i, 0)), byte(of(i, 1)), 0, 255])))),
            }
        }
        if fx.sheen {
            match even(2..6) {
                Some(v) => (maps.finish.sheen, maps.finish.sheen_roughness) = ([v[0], v[1], v[2]], v[3]),
                None => made.push(("Sheen", Pixels::Color(draw(&|i| {
                    let c = |k| byte(linear_to_srgb(of(i, k)));
                    [c(2), c(3), c(4), byte(of(i, 5))]
                })))),
            }
        }
        if fx.film {
            match even(6..7) {
                Some(v) => maps.finish.iridescence = v[0],
                None => made.push(("Iridescence", Pixels::Color(draw(&|i| { let v = byte(of(i, 6)); [v, v, v, 255] })))),
            }
        }
    }
    if let Some(g) = o.glass {
        (maps.finish.thickness, maps.finish.tint, maps.finish.tint_distance) = (g.finish.thickness, g.finish.tint, g.finish.tint_distance);
        if g.transmission > 1e-3 {
            made.push(("Transmission", Pixels::Color(draw(&|i| { let v = byte(mean(&accs[i], veil[i][1])); [v, v, v, 255] }))));
        }
    }
    // Data maps.
    let bb = src.bounds.iter().fold(Aabb::empty(), |mut b, x| {
        b.include(x.min);
        b.include(x.max);
        b
    });
    for kind in &o.maps {
        let img = match kind {
            MapKind::BaseColor | MapKind::Normal | MapKind::Orm | MapKind::Emissive => continue,
            MapKind::Ao => image(&|a| [byte(1.0 - mean(a, a.occlusion)); 3]),
            MapKind::Height => {
                // Middle grey is the surface itself, as displacement in Blender, Maya and Unreal expects it.
                let most = accs.iter().filter(|a| a.n > 0).map(|a| (a.height / a.n as f32).abs()).fold(0.0, f32::fmax);
                height = Some(2.0 * most as f64);
                let grey = near.iter().map(|&i| {
                    let a = &accs[(i as usize).min(accs.len() - 1)];
                    ((0.5 + 0.5 * mean(a, a.height) / most.fmax(1e-12)).clamp(0.0, 1.0) * 65535.0).round() as u16
                });
                made.push((kind.name(), Pixels::Grey16(grey.collect())));
                continue;
            }
            MapKind::Curvature => image(&|a| [byte(0.5 + 0.5 * mean(a, a.curvature)); 3]),
            MapKind::Thickness => {
                let mut img = image(&|_| [0; 3]);
                for (i, p) in img.rgba.chunks_exact_mut(4).enumerate() {
                    let j = near[i] as usize;
                    let island = cells.get(accs[j].cell as usize).map_or(u32::MAX, |c| c.island);
                    let v = byte(masks.read(&masks.thickness, island, (j % side) as f64 + 0.5, (j / side) as f64 + 0.5, side) as f32);
                    p[..3].copy_from_slice(&[v; 3]);
                }
                img
            }
            MapKind::Position | MapKind::WorldNormal => {
                let mut img = image(&|_| [0; 3]);
                let size = bb.size();
                for (i, px) in img.rgba.chunks_exact_mut(4).enumerate() {
                    let j = near[i] as usize;
                    let c = &cells[accs[j].cell as usize];
                    let b = c.bary((j % side) as f64 + 0.5, (j / side) as f64 + 0.5).map(|v| v.clamp(0.0, 1.0));
                    let v = if *kind == MapKind::Position {
                        let d = lerp3(&c.p, b) - bb.min;
                        [d.x / size.x.fmax(1e-12), d.y / size.y.fmax(1e-12), d.z / size.z.fmax(1e-12)]
                    } else {
                        let n = lerp3(&c.n, b).normalized();
                        [n.x, n.y, n.z].map(|v| v * 0.5 + 0.5)
                    };
                    (0..3).for_each(|k| px[k] = byte(v[k] as f32));
                }
                img
            }
            MapKind::Id => image(&|a| {
                let t = &src.tris[a.tri as usize];
                std::array::from_fn(|k| (60.0 + 190.0 * paint::cell_rand(t.mat as i64, t.item as i64, k as u64, 77)) as u8)
            }),
        };
        made.push((kind.name(), Pixels::Color(img)));
    }
    let made: Vec<(&'static str, Mutex<Option<Pixels>>)> = made.into_iter().map(|(n, i)| (n, Mutex::new(Some(i)))).collect();
    at.next("bake: compress the images");
    let packed = parallel(made.len(), |i| {
        let img = made[i].1.lock().unwrap_or_else(|e| e.into_inner()).take();
        let name = format!("{base_name}_{}", made[i].0);
        img.map(|img| Arc::new(match img {
            Pixels::Color(img) => Texture::from_image(&name, img),
            Pixels::Grey16(g) => Texture::from_grey16(&name, side, side, &g),
        }))
    });
    for (i, t) in packed.into_iter().enumerate() {
        // The first ones fill the material's own slots, in the order they were made above.
        let Some(t) = t else { continue };
        match made[i].0 {
            "BaseColor" if i == 0 => maps.base_color = Some(t),
            "ORM" if i == 1 => {
                maps.occlusion = (o.rays > 0 || shaded).then(|| Arc::clone(&t));
                maps.metallic_roughness = Some(t);
            }
            "Normal" => maps.normal = Some(t),
            "Emissive" => maps.emissive = Some(t),
            "Clearcoat" => (maps.clearcoat_map, maps.clearcoat_roughness_map) = (Some(Arc::clone(&t)), Some(t)),
            "Sheen" => maps.sheen_map = Some(t),
            "Iridescence" => maps.iridescence_map = Some(t),
            "Transmission" => maps.transmission_map = Some(t),
            n => maps.extra.push((n.to_string(), t)),
        }
    }

    let report = BakeReport {
        resolution: side,
        islands: atlas.islands,
        coverage: texels as f64 / (side * side) as f64,
        density: (area2 / area3.fmax(1e-300)).sqrt(),
        unwrapped: atlas.unwrapped,
        own: atlas.own,
        misses: misses.into_inner(),
        texels,
        skipped_faces: targets.iter().zip(&faces).map(|(m, f)| m.faces.len() - f.len()).sum(),
        height,
        glass: Vec::new(),
    };
    Ok(Kept { uvs: atlas.uvs, maps, glow: glow.then_some(strength), report })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mesh of one triangle with these corners and UVs.
    fn triangle(at: [[f64; 3]; 3], uvs: [[f32; 2]; 3]) -> PolyMesh {
        let mut m = PolyMesh::new();
        m.verts.extend(at.iter().map(|p| Vec3::new(p[0], p[1], p[2])));
        let f = m.add_face(vec![0, 1, 2], 0, None);
        m.faces[f].uvs = uvs.to_vec();
        m
    }

    #[test]
    fn a_triangle_without_width_does_not_grow_in_the_layout() {
        let normal = triangle([[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]], [[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]]);
        assert!((unit_scale(&normal, &[0]) - 4.0).abs() < 1e-9, "by area, as before");
        // 25 cm long and a hair wide; its UVs lie on a line but for rounding.
        let sliver = triangle([[0.0, 0.0, 0.0], [0.25, 0.0, 0.0], [0.1, 1e-4, 0.0]], [[0.0, 0.0], [0.25, 0.0], [0.1, 1e-14]]);
        let long = unit_scale(&sliver, &[0]) * 0.25;
        assert!(long <= 0.25 * LONGEST_EDGES * 1.01, "laid out {long} m long");
    }
}
