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
mod unfold;

/// Smallest and largest texture side.
pub const MIN_SIDE: usize = 16;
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
    /// Keep a single part's UVs when they are inside the unit square and do not overlap.
    Auto,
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
    /// The pose that occlusion is measured in: a clip at a time (`talk:0.5`) or a shape key
    /// (`jawOpen`). Callers that know the scene hand the posed parts to [`bake`].
    pub ao_pose: Option<String>,
    /// Extra maps to keep next to the glTF ones.
    pub maps: Vec<MapKind>,
    pub uv: UvMode,
    /// How far in front of and behind the target the source is looked for (`None`: 2 % of the diagonal).
    pub cage: Option<f64>,
    /// Target `k` reads only source `k` (parts next to each other do not bleed into one another).
    pub paired: bool,
    /// Parts that get `focus_scale` times the texels per unit (small screens, labels).
    pub focus: Vec<String>,
    pub focus_scale: f64,
    /// The same per target, filled in from `focus` by the callers that know the part names (empty: 1).
    pub boost: Vec<f64>,
    /// Length after which paint repeats along x, y and z (0: never), for textures that tile.
    pub tile: [f64; 3],
    /// Where the source has a gap the texture is cut out instead of filled.
    pub cutout: bool,
}

impl BakeOptions {
    /// Work out `boost` for targets with these names.
    pub fn focus_on(&mut self, names: &[&str]) -> Result<(), String> {
        if let Some(f) = self.focus.iter().find(|f| !names.contains(&f.as_str())) {
            return Err(format!("focus: '{f}' is not one of the baked parts ({})", names.join(", ")));
        }
        self.boost = names.iter().map(|n| if self.focus.iter().any(|f| f == n) { self.focus_scale } else { 1.0 }).collect();
        Ok(())
    }
}

impl Default for BakeOptions {
    fn default() -> Self {
        Self { name: "atlas".into(), resolution: 1024, grow: 0, padding: None, samples: 4, rays: 24, ao_distance: None, ao_pose: None, maps: Vec::new(), uv: UvMode::Auto, cage: None, paired: false, focus: Vec::new(), focus_scale: 3.0, boost: Vec::new(), tile: [0.0; 3], cutout: false }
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

/// The triangles of a [`Surface`] in the pose that occlusion is measured in, corner by corner.
struct Posed {
    tris: Vec<([Vec3; 3], [Vec3; 3])>,
    /// Those that cast shadows, with the rest of the scene.
    occluders: TriBvh,
}

impl Posed {
    /// `items`: what the surface was built from; `posed`: the same and then the context, posed.
    fn build(items: &[&PolyMesh], posed: &[&PolyMesh]) -> Result<Self, String> {
        let (mut tris, mut solid) = (Vec::new(), PolyMesh::new());
        for (m, there) in items.iter().zip(posed) {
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
        for m in posed.iter().skip(items.len()) {
            solid.append_mesh(without_glass(m).as_ref().unwrap_or(m));
        }
        Ok(Self { tris, occluders: TriBvh::build(&solid) })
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
    }
}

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
            uv: std::array::from_fn(|k| (0..3).map(|c| t.uv[c][k] * b[c] as f32).sum()),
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

    /// The material's own values and textures, then its paint.
    fn look(&self, t: &Tri, b: [f64; 3], n: Vec3, foot: f64, occlusion: f64) -> (Look, Vec3) {
        let m = &self.mats[t.mat as usize];
        let mut look = self.looks[t.mat as usize];
        let mut n = n;
        if let Some(maps) = m.maps.as_ref().filter(|q| q.has_textures()) {
            let uv: [f32; 2] = std::array::from_fn(|k| (0..3).map(|c| t.uv[c][k] * b[c] as f32).sum());
            let uv = maps.uv.apply(uv);
            let read = |x: &Option<Arc<Texture>>| x.as_ref().map(|x| x.sample(uv, 0));
            if let Some(c) = read(&maps.base_color) {
                (0..3).for_each(|k| look.color[k] *= crate::export::srgb_to_linear(c[k]));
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

fn build_atlas(targets: &[&PolyMesh], faces: &[Vec<usize>], o: &BakeOptions, side: usize, pad: usize) -> Result<Atlas, String> {
    if targets.len() == 1 && !matches!(o.uv, UvMode::Unwrap | UvMode::Given) {
        match uvs_usable(targets[0], &faces[0]) {
            Ok(()) => {
                let m = targets[0];
                let mut uvs = vec![None; m.faces.len()];
                faces[0].iter().for_each(|&f| uvs[f] = Some(m.faces[f].uvs.clone()));
                let islands = crate::marks::uv_islands(m);
                let mut island = vec![0; m.faces.len()];
                islands.iter().enumerate().for_each(|(i, fs)| fs.iter().for_each(|&f| island[f] = i as u32));
                return Ok(Atlas { side, uvs: vec![uvs], island: vec![island], islands: islands.len(), unwrapped: false });
            }
            Err(e) if o.uv == UvMode::Keep => return Err(format!("uv=\"keep\": {e}")),
            Err(_) => {}
        }
    } else if o.uv == UvMode::Given {
        let uvs = targets.iter().zip(faces).map(|(m, fs)| { let mut v = vec![None; m.faces.len()]; fs.iter().for_each(|&f| v[f] = Some(m.faces[f].uvs.clone())); v }).collect();
        let island = targets.iter().enumerate().map(|(k, m)| vec![k as u32; m.faces.len()]).collect();
        return Ok(Atlas { side, uvs, island, islands: targets.len(), unwrapped: false });
    } else if o.uv == UvMode::Keep {
        return Err("uv=\"keep\" works for one part at a time; several parts share a new atlas".into());
    }
    let per_target: Vec<Result<Vec<Island>, String>> = parallel(targets.len(), |k| unwrap_islands(targets[k], &faces[k], k as u32, o.boost.get(k).copied().unwrap_or(1.0)));
    let mut islands = Vec::new();
    for r in per_target {
        islands.extend(r?);
    }
    let mut side = side;
    loop {
        let pad = if o.padding.is_some() { pad } else { default_padding(islands.len(), side) };
        match place_islands(targets, faces, &islands, side, pad) {
            Err(_) if side * 2 <= o.grow => side *= 2,
            done => return done,
        }
    }
}

/// Pack `islands` and write down where every face went.
fn place_islands(targets: &[&PolyMesh], faces: &[Vec<usize>], islands: &[Island], side: usize, pad: usize) -> Result<Atlas, String> {
    let place = pack(islands, side, pad)?;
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
            let (x, y) = if pl.2 { (y, isl.size[0] * place.scale - x) } else { (x, y) };
            let uv = [((pl.0 as f64 + x) / side as f64) as f32, ((pl.1 as f64 + y) / side as f64) as f32];
            if let Some(v) = &mut uvs[k as usize][f as usize] {
                v[c as usize] = uv;
            }
        }
    }
    Ok(Atlas { side, uvs, island, islands: islands.len(), unwrapped: true })
}

/// Unwrap the chosen faces and scale every island to `boost` times model units, longest side along x or y.
fn unwrap_islands(m: &PolyMesh, faces: &[usize], k: u32, boost: f64) -> Result<Vec<Island>, String> {
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    let mut w = m.clone();
    w.marks = Default::default();
    w.attrs = Default::default();
    let chosen: crate::hash::HashSet<usize> = faces.iter().copied().collect();
    let o = crate::uv_project::SmartOptions { faces: Some(faces.to_vec()), ..Default::default() };
    crate::uv_project::smart_project(&mut w, &o)?;
    let mut out = Vec::new();
    let islands = crate::marks::uv_islands(&w).into_iter().map(|isl| isl.into_iter().filter(|f| chosen.contains(f)).collect::<Vec<_>>());
    for isl in split_folds(&w, islands.collect()) {
        let (mut area3, mut area2) = (0.0, 0.0);
        for &f in &isl {
            let uv = &w.faces[f].uvs;
            if uv.len() != w.faces[f].verts.len() {
                continue;
            }
            area3 += w.face_area(f);
            let a: f64 = (0..uv.len()).map(|i| (uv[i], uv[(i + 1) % uv.len()])).map(|(p, q)| p[0] as f64 * q[1] as f64 - q[0] as f64 * p[1] as f64).sum();
            area2 += a.abs() * 0.5;
        }
        let s = if area2 > 1e-18 { (area3 / area2).sqrt() * boost } else { 0.0 };
        let mut i = Island { corners: Vec::new(), pts: Vec::new(), size: [0.0; 2], low: [0.0; 2] };
        for &f in &isl {
            for (c, uv) in w.faces[f].uvs.iter().enumerate() {
                i.corners.push((k, f as u32, c as u32));
                i.pts.push([uv[0] as f64 * s, uv[1] as f64 * s]);
            }
        }
        if i.pts.is_empty() {
            continue;
        }
        let mut hi = [f64::NEG_INFINITY; 2];
        i.low = [f64::INFINITY; 2];
        for p in &i.pts {
            for a in 0..2 {
                i.low[a] = i.low[a].fmin(p[a]);
                hi[a] = hi[a].fmax(p[a]);
            }
        }
        i.size = [hi[0] - i.low[0], hi[1] - i.low[1]];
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
fn folds(m: &PolyMesh, isl: &[usize]) -> HashMap<usize, Vec<usize>> {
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

struct Placement {
    /// Texels per model unit.
    scale: f64,
    /// Lower-left pixel of each island and whether it is turned by 90 degrees.
    at: Vec<(usize, usize, bool)>,
}

/// 1/256 of the side, and less when many small islands (bolts, treads) would spend more than an
/// eighth of the texture on the gaps between them.
fn default_padding(islands: usize, side: usize) -> usize {
    let mut pad = (side / 256).max(2);
    while pad > 2 && islands * (2 * pad + 1) * (2 * pad + 1) > side * side / 8 {
        pad -= 1;
    }
    pad
}

/// Pack the islands' boxes at the largest common scale (skyline, tallest first), at least `pad`
/// free pixels apart and from the border.
fn pack(islands: &[Island], side: usize, pad: usize) -> Result<Placement, String> {
    let area: f64 = islands.iter().map(|i| i.size[0] * i.size[1]).sum();
    let longest = islands.iter().fold(0.0f64, |a, i| a.fmax(i.size[0]).fmax(i.size[1]));
    if longest <= 0.0 {
        return Err("the parts have no surface to unwrap".into());
    }
    let mut order: Vec<usize> = (0..islands.len()).collect();
    order.sort_by(|&a, &b| {
        let short = |i: usize| islands[i].size[0].fmin(islands[i].size[1]);
        short(b).total_cmp(&short(a)).then(a.cmp(&b))
    });
    // Too fine a search is wasted: a try costs a full packing.
    let (mut lo, mut hi) = (0.0, (side as f64 / longest).fmin(side as f64 / area.fmax(1e-300).sqrt()));
    let mut best = None;
    for _ in 0..14 {
        let s = (lo + hi) * 0.5;
        match skyline(islands, &order, side, pad, s) {
            Some(at) => {
                best = Some(Placement { scale: s, at });
                lo = s;
            }
            None => hi = s,
        }
    }
    best.ok_or_else(|| format!("{} UV islands with {pad} px padding do not fit in {side} px; use a larger resolution or less padding", islands.len()))
}

fn skyline(islands: &[Island], order: &[usize], side: usize, pad: usize, scale: f64) -> Option<Vec<(usize, usize, bool)>> {
    let mut at = vec![(0, 0, false); islands.len()];
    // Runs of (x, y, width) along the top of what is placed.
    let mut sky: Vec<(usize, usize, usize)> = vec![(0, 0, side)];
    for &i in order {
        let px = |v: f64| (v * scale).ceil() as usize + 2 * pad + 1;
        let (w, h) = (px(islands[i].size[0]), px(islands[i].size[1]));
        let mut best: Option<(usize, usize, usize, bool)> = None;
        for turned in [false, true] {
            let (w, h) = if turned { (h, w) } else { (w, h) };
            for s in 0..sky.len() {
                let x = sky[s].0;
                if x + w > side {
                    break;
                }
                let mut y = 0;
                for r in &sky[s..] {
                    if r.0 >= x + w {
                        break;
                    }
                    y = y.max(r.1);
                }
                if y + h <= side && best.is_none_or(|b| (y + h, x) < (b.0, b.1)) {
                    best = Some((y + h, x, w, turned));
                }
            }
        }
        let (top, x, w, turned) = best?;
        let h = if turned { px(islands[i].size[0]) } else { px(islands[i].size[1]) };
        at[i] = (x + pad, top - h + pad, turned);
        let mut next: Vec<(usize, usize, usize)> = Vec::with_capacity(sky.len() + 2);
        let mut added = false;
        for &(rx, ry, rw) in &sky {
            let (a, b) = (rx, rx + rw);
            if a < x {
                next.push((a, ry, b.min(x) - a));
            }
            if !added && b > x {
                next.push((x, top, w));
                added = true;
            }
            if b > x + w {
                let s = a.max(x + w);
                next.push((s, ry, b - s));
            }
        }
        next.dedup_by(|b, a| a.1 == b.1 && a.0 + a.2 == b.0 && { a.2 += b.2; true });
        sky = next;
    }
    Some(at)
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
        Hit { tri: face as u32, b: [1.0 - v - w, v, w] }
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
    for turn in 0..10 {
        if turn >= 6 && best.is_none() {
            break;
        }
        let Some(h) = bvh.raycast_range(from, -n, 1e-7, left, None) else { break };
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
        let step = h.t + cage * 1e-5;
        from = from - n * step;
        left -= step;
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

/// Occlusion and thickness over the atlas, at a reduced size.
#[expect(clippy::too_many_arguments, reason = "one call site; the arguments are the bake's own locals")]
fn ray_masks(cells: &[Cell], src: &Surface, occluders: &TriBvh, posed: Option<&Posed>, reach: f64, rays: u32, side: usize, full: usize, want_thickness: bool, over: &[TriBvh], cage: f64) -> MaskMap {
    let k = side as f64 / full as f64;
    let small: Vec<Cell> = cells
        .iter()
        .map(|c| Cell { p: c.p, n: c.n, tangent: c.tangent, px: c.px.map(|q| [q[0] * k, q[1] * k]), same: c.same, target: c.target, island: c.island, foot: c.foot / k })
        .collect();
    let rows = 8;
    let bins = band_cells(&small, side, rows);
    let parts = parallel(bins.len(), |bi| {
        let y0 = bi * rows;
        let y1 = (y0 + rows).min(side);
        let mut out = vec![(f32::NAN, 1.0f32, u32::MAX); side * (y1 - y0)];
        let mut inside = vec![f64::NEG_INFINITY; out.len()];
        for &ci in &bins[bi] {
            let c = &small[ci as usize];
            let Some([a, b, r0, r1]) = c.span(side, y0, y1) else { continue };
            for y in r0..r1 {
                for x in a..b {
                    let i = (y - y0) * side + x;
                    let bc = c.bary(x as f64 + 0.5, y as f64 + 0.5);
                    let m = bc[0].fmin(bc[1]).fmin(bc[2]);
                    // A texel the triangle only grazes takes its nearest point.
                    if inside[i] >= 0.0 || m <= inside[i] {
                        continue;
                    }
                    let Some(w) = (if m >= 0.0 { Some(bc) } else { c.nearest(x as f64 + 0.5, y as f64 + 0.5, 0.8) }) else { continue };
                    let q = lerp3(&c.p, w);
                    inside[i] = m;
                    let n = lerp3(&c.n, w).normalized();
                    let hit = c.same.map(|tri| Hit { tri, b: w }).or_else(|| project(src, over, c.target, q, n, cage, true));
                    let q = if c.same.is_some() { q } else { hit.as_ref().map_or(q, |h| lerp3(&src.tris[h.tri as usize].p, h.b)) };
                    let turn = paint::cell_rand(x as i64, y as i64, 1, 0xA0);
                    let there = posed.zip(hit.as_ref()).map(|(s, h)| {
                        let (p, n) = &s.tris[h.tri as usize];
                        (&s.occluders, lerp3(p, h.b), lerp3(n, h.b).normalized())
                    });
                    let (solid, at, out_of) = there.unwrap_or((occluders, q, n));
                    let occ = if rays > 0 { geomask::occlusion(solid, at, out_of, reach, rays, turn) } else { 0.0 };
                    let th = if want_thickness { geomask::thickness(&src.bvh, q, n, reach, rays.max(8), turn) } else { 1.0 };
                    out[i] = (occ as f32, th as f32, c.island);
                }
            }
        }
        out
    });
    let flat: Vec<(f32, f32, u32)> = parts.into_iter().flatten().collect();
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
        let BakeReport { resolution, islands, coverage, density, unwrapped, misses, texels, skipped_faces, height } = &self.report;
        [resolution, islands, misses, texels, skipped_faces].into_iter().for_each(|n| p.num(*n as u64));
        [*coverage, *density, height.unwrap_or(f64::NAN), f64::from(self.glow.unwrap_or(f32::NAN))].into_iter().for_each(|x| p.float(x));
        p.num(u64::from(*unwrapped));
        // A bake sets the images, the finish, the coat and the cut-out, and nothing else.
        let m = &self.maps;
        let Finish {
            sheen, sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint, tint_distance, specular, specular_color, dispersion,
        } = m.finish;
        [sheen, tint, specular_color].iter().for_each(|c| p.singles(c));
        p.singles(&[sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint_distance, specular, dispersion]);
        p.singles(&[m.clearcoat, m.clearcoat_roughness, if let crate::texture::AlphaMode::Mask(at) = m.alpha { at } else { -1.0 }]);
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
        let report = BakeReport { resolution, islands, coverage, density, unwrapped, misses, texels, skipped_faces, height: (!height.is_nan()).then_some(height) };
        let (sheen, tint, specular_color) = (p.singles()?, p.singles()?, p.singles()?);
        let [sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint_distance, specular, dispersion] = p.singles()?;
        let finish = Finish {
            sheen, sheen_roughness, anisotropy, anisotropy_turn, iridescence, iridescence_ior, iridescence_thickness, thickness, tint, tint_distance, specular, specular_color, dispersion,
        };
        let [clearcoat, clearcoat_roughness, cut] = p.singles()?;
        let mut maps = MaterialMaps { finish, clearcoat, clearcoat_roughness, ..Default::default() };
        if cut >= 0.0 {
            maps.alpha = crate::texture::AlphaMode::Mask(cut);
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

    const SLOTS: usize = 9;

    fn slots(m: &mut MaterialMaps) -> [&mut Option<Arc<Texture>>; Self::SLOTS] {
        [
            &mut m.base_color, &mut m.metallic_roughness, &mut m.occlusion, &mut m.normal, &mut m.emissive, &mut m.clearcoat_map, &mut m.clearcoat_roughness_map, &mut m.sheen_map,
            &mut m.iridescence_map,
        ]
    }

    /// The targets in their new clothes.
    fn dress(self, targets: &[&PolyMesh], name: &str) -> Baked {
        let material = Material {
            name: name.to_string(),
            color: [1.0; 4],
            metallic: 1.0,
            roughness: 1.0,
            emissive: if self.glow.is_some() { [1.0; 3] } else { [0.0; 3] },
            emissive_strength: self.glow.unwrap_or(1.0),
            double_sided: targets.iter().flat_map(|m| &m.materials).any(|m| m.double_sided),
            maps: Some(Arc::new(self.maps)),
            ..Material::default()
        };
        let meshes = targets.iter().zip(self.uvs).map(|(m, uvs)| {
            let mut w = (*m).clone();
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
        });
        Baked { meshes: meshes.collect(), material, report: self.report }
    }
}

/// Bake `targets` into one texture set. `source`: the painted model to read (`None`: the targets
/// themselves). `context`: further parts that cast occlusion. `posed`: the source and then the
/// context in the pose that occlusion is measured in (empty: as they are). A bake that took a while is kept on
/// disk when [`crate::cache`] is open, and found there the next time.
pub fn bake(targets: &[&PolyMesh], source: Option<&[&PolyMesh]>, context: &[&PolyMesh], posed: &[&PolyMesh], o: &BakeOptions, cache: &mut MaskCache) -> Result<Baked, String> {
    let key = cache::key("bake", |k| {
        k.all(o);
        for set in [targets, source.unwrap_or(&[]), context, posed] {
            k.word(set.len() as u64);
            set.iter().for_each(|m| m.write_key(k));
        }
        k.word(u64::from(source.is_some()));
    });
    if let Some(kept) = key.and_then(|k| cache::load("bake", k)) {
        let _timed = timing::stage("bake: read a kept one");
        if let Some(kept) = Kept::read(&kept, targets) {
            return Ok(kept.dress(targets, &o.name));
        }
    }
    let begun = key.map(|k| (k, std::time::Instant::now()));
    let made = work_out(targets, source, context, posed, o, cache)?;
    if let Some((k, t)) = begun {
        if t.elapsed().as_millis() > 150 {
            cache::save("bake", k, &made.write());
        }
    }
    Ok(made.dress(targets, &o.name))
}

fn work_out(targets: &[&PolyMesh], source: Option<&[&PolyMesh]>, context: &[&PolyMesh], posed: &[&PolyMesh], o: &BakeOptions, cache: &mut MaskCache) -> Result<Kept, String> {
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
    let pad = o.padding.unwrap_or(2);
    if pad * 8 > side {
        return Err(format!("padding {pad} is too large for a {side} px texture"));
    }
    let faces: Vec<Vec<usize>> = targets.iter().map(|m| (0..m.faces.len()).filter(|&f| !material_of(m, f).is_some_and(is_kept)).collect()).collect();
    if faces.iter().all(|f| f.is_empty()) {
        return Err("nothing to bake: every face is see-through (glass keeps its own material) or wears a shared sheet".into());
    }
    let mut at = timing::stage("bake: unwrap and pack");
    let atlas = build_atlas(targets, &faces, o, side, pad)?;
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
    let mask_side = side.min(MASK_SIDE.max(side / 4));
    let want_thickness = o.maps.contains(&MapKind::Thickness);
    // Light passes through glass: what stands in a flask or behind a pane is not in its shade.
    let items = || source.unwrap_or(targets).iter().chain(context);
    let solid: Vec<Option<PolyMesh>> = items().map(|m| without_glass(m)).collect();
    let clear = solid.iter().any(Option::is_some);
    let occ_items: Vec<&PolyMesh> = items().zip(&solid).map(|(m, s)| s.as_ref().unwrap_or(m)).collect();
    let shadows: Vec<&PolyMesh> = occ_items.iter().chain(posed).copied().collect();
    let key = mask_key(&cells, &src, &shadows, [reach, o.rays as f64, mask_side as f64, cage]) ^ u64::from(want_thickness);
    let posed = if posed.is_empty() { None } else { Some(Posed::build(source.unwrap_or(targets), posed)?) };
    let masks = match cache.entries.iter().find(|e| e.0 == key) {
        Some(e) => Arc::clone(&e.1),
        None => {
            // Kept for longer too: a change of paint alone needs no new rays.
            let disk = cache::key("rays", |k| k.word(key));
            let found = disk.and_then(|k| cache::load("rays", k)).and_then(|b| MaskMap::unpack(&b));
            let m = Arc::new(found.unwrap_or_else(|| {
                let begun = disk.map(|k| (k, std::time::Instant::now()));
                let own;
                let occluders = if context.is_empty() && !clear {
                    &src.bvh
                } else {
                    let mut all = PolyMesh::new();
                    occ_items.iter().for_each(|m| all.append_mesh(m));
                    own = TriBvh::build(&all);
                    &own
                };
                let m = ray_masks(&cells, &src, occluders, posed.as_ref(), reach, o.rays, mask_side, side, want_thickness, &over, cage);
                if let Some((k, _)) = begun.filter(|b| b.1.elapsed().as_millis() > 150) {
                    cache::save("rays", k, &m.write());
                }
                m
            }));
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

    let rows = 16;
    let bins = band_cells(&cells, side, rows);
    let misses = AtomicUsize::new(0);
    let effects = Effects::of(&src.mats);
    let bands: Vec<(Vec<Acc>, Vec<Extra>)> = parallel(bins.len(), |bi| {
        let y0 = bi * rows;
        let y1 = (y0 + rows).min(side);
        let mut out = vec![Acc { cell: u32::MAX, ..Acc::default() }; side * (y1 - y0)];
        let mut more: Vec<Extra> = vec![[0.0; 7]; if effects.is_some() { out.len() } else { 0 }];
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
                    for s in 0..if slim { 1 } else { grid * grid } {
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
                        let (tri, sb) = match c.same {
                            Some(t) => (t, b),
                            None => match project(&src, &over, c.target, lerp3(&c.p, b), n, cage, !o.cutout) {
                                Some(h) => (h.tri, h.b),
                                None => {
                                    missed += usize::from(a.n == 0);
                                    continue;
                                }
                            },
                        };
                        let t = &src.tris[tri as usize];
                        let sn = if c.same.is_some() { n } else { lerp3(&t.n, sb).normalized() };
                        let occ = masks.read(&masks.occlusion, c.island, sx, sy, side);
                        let foot = c.foot / grid as f64;
                        let (look, bent) = src.look(t, sb, sn, foot, occ);
                        // Fine relief does not need every sample.
                        let bent = if s == 0 || a.n == 0 || src.paint(t).is_some_and(|p| p.has_height()) && s % 2 == 0 { src.bend(t, sb, bent, c.foot, occ) } else { bent };
                        let tg = lerp3(&c.tangent.map(|v| Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64)), b);
                        let tg = (tg - n * n.dot(tg)).normalized();
                        let bt = n.cross(tg) * c.tangent[0][3] as f64;
                        let local = [bent.dot(tg), bent.dot(bt), bent.dot(n)];
                        (0..3).for_each(|k| {
                            a.color[k] += look.color[k];
                            a.emissive[k] += look.emissive[k];
                            a.normal[k] += local[k] as f32;
                        });
                        if let Some(m) = more.get_mut((y - y0) * side + x) {
                            let f = src.mats[t.mat as usize].maps.as_ref().map(|m| m.finish).unwrap_or_default();
                            let v = [look.coat[0], look.coat[1], f.sheen[0], f.sheen[1], f.sheen[2], f.sheen_roughness, f.iridescence];
                            m.iter_mut().zip(v).for_each(|(m, v)| *m += v);
                        }
                        a.mr[0] += look.metallic;
                        a.mr[1] += look.roughness;
                        a.occlusion += occ as f32;
                        a.height += look.height as f32;
                        if c.same.is_none() {
                            // What the other model adds to this one: a displacement map.
                            a.height += (lerp3(&t.p, sb) - lerp3(&c.p, b)).dot(n) as f32;
                        }
                        if let Some(f) = &curve {
                            let q = lerp3(&t.p, sb);
                            let e = |(d, s): (f64, f64)| s * (1.0 - d / curve_reach).fmax(0.0);
                            a.curvature += (e(f.convex(q, sn, t.item, curve_reach)) - e(f.concave(q, sn, t.item, curve_reach))) as f32;
                        }
                        a.n += 1;
                        if a.cell == u32::MAX {
                            a.cell = ci;
                            a.tri = tri;
                        }
                    }
                }
            }
            if !seen && !slim {
                thin.push(ci);
            }
        }
        misses.fetch_add(missed, Ordering::Relaxed);
        (out, more)
    });
    let (accs, more): (Vec<Vec<Acc>>, Vec<Vec<Extra>>) = bands.into_iter().unzip();
    let (accs, more): (Vec<Acc>, Vec<Extra>) = (accs.into_iter().flatten().collect(), more.into_iter().flatten().collect());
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
    let mut color = image(&|a| a.color.map(|v| byte(linear_to_srgb(mean(a, v)))));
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
        let draw = |f: &(dyn Fn(usize) -> [u8; 4] + Sync)| -> Pixels {
            let rgba: Vec<Vec<u8>> = parallel(near.len().div_ceil(side), |y| near[y * side..((y + 1) * side).min(near.len())].iter().flat_map(|&i| f((i as usize).min(accs.len() - 1))).collect());
            Pixels::Color(RgbaImage { width: side, height: side, rgba: rgba.concat() })
        };
        maps.finish = fx.finish;
        if fx.coat {
            (maps.clearcoat, maps.clearcoat_roughness) = (1.0, 1.0);
            match even(0..2) {
                Some(v) => (maps.clearcoat, maps.clearcoat_roughness) = (v[0], v[1]),
                None => made.push(("Clearcoat", draw(&|i| [byte(of(i, 0)), byte(of(i, 1)), 0, 255]))),
            }
        }
        if fx.sheen {
            match even(2..6) {
                Some(v) => (maps.finish.sheen, maps.finish.sheen_roughness) = ([v[0], v[1], v[2]], v[3]),
                None => made.push(("Sheen", draw(&|i| {
                    let c = |k| byte(linear_to_srgb(of(i, k)));
                    [c(2), c(3), c(4), byte(of(i, 5))]
                }))),
            }
        }
        if fx.film {
            match even(6..7) {
                Some(v) => maps.finish.iridescence = v[0],
                None => made.push(("Iridescence", draw(&|i| { let v = byte(of(i, 6)); [v, v, v, 255] }))),
            }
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
                maps.occlusion = (o.rays > 0).then(|| Arc::clone(&t));
                maps.metallic_roughness = Some(t);
            }
            "Normal" => maps.normal = Some(t),
            "Emissive" => maps.emissive = Some(t),
            "Clearcoat" => (maps.clearcoat_map, maps.clearcoat_roughness_map) = (Some(Arc::clone(&t)), Some(t)),
            "Sheen" => maps.sheen_map = Some(t),
            "Iridescence" => maps.iridescence_map = Some(t),
            n => maps.extra.push((n.to_string(), t)),
        }
    }

    let report = BakeReport {
        resolution: side,
        islands: atlas.islands,
        coverage: texels as f64 / (side * side) as f64,
        density: (area2 / area3.fmax(1e-300)).sqrt(),
        unwrapped: atlas.unwrapped,
        misses: misses.into_inner(),
        texels,
        skipped_faces: targets.iter().zip(&faces).map(|(m, f)| m.faces.len() - f.len()).sum(),
        height,
    };
    Ok(Kept { uvs: atlas.uvs, maps, glow: glow.then_some(strength), report })
}
