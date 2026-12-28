//! USD export: `.usda` (text, images in a folder beside it) and `.usdz` (one package).
//!
//! The model keeps its own axes and unit (`upAxis = "Z"`, `metersPerUnit`). Every part is an
//! `Xform` with the part's pivot, holding a `Mesh` with the part's polygons; joints nest the parts
//! as in the `.glb`. Materials are `UsdPreviewSurface` networks, levels of detail a variant set
//! `LOD`, bones a `UsdSkel` skeleton, clips a variant set `Clip` and the collision shape a guide mesh
//! with the physics schema.
//! The same scene gives the same bytes on every platform.

use crate::animation::{axis_quat, euler_quat, nearest_quat, quat_mul, Clip, Curve, Motion, Track};
use crate::attributes::Bone;
use crate::export::{coord, fixed, srgb_rgba_to_linear, srgb_to_linear, NodeRig};
use crate::fmath::Fmath;
use crate::hash::HashMap;
use crate::instancing::{mat3_to_quat, SceneExportNode, Trs};
use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use crate::scene::{Scene, SceneError};
use crate::texture::{AlphaMode, MaterialMaps, Texture};
use crate::units::Unit;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;

/// A finished layer and the images it names, which belong into the folder given when it was made.
#[derive(Debug, Clone)]
pub struct UsdFiles {
    pub layer: String,
    pub textures: Vec<(String, Arc<Texture>)>,
}

/// True for the two formats written here.
pub fn is_usd(ext: &str) -> bool {
    matches!(ext, "usda" | "usdz")
}

/// `x` with at most `prec` decimals and no trailing zeros.
pub(crate) fn num(x: f64, prec: usize) -> String {
    let s = fixed(x, prec);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

pub(crate) fn tuple(v: &[f64], prec: usize) -> String {
    format!("({})", v.iter().map(|x| num(*x, prec)).collect::<Vec<_>>().join(","))
}

/// A point; rounding noise such as `0.00000000000000006` is written as 0.
fn point(v: [f32; 3]) -> String {
    let c = |x: f32| coord(if x.abs() < 1e-12 { 0.0 } else { x as f64 });
    format!("({},{},{})", c(v[0]), c(v[1]), c(v[2]))
}

/// Text for a quoted value.
pub(crate) fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', ""))
}

/// `s` as a prim name: letters, digits and underscores, not starting with a digit.
pub(crate) fn ident(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if out.is_empty() || out.as_bytes()[0].is_ascii_digit() {
        out.insert(0, '_');
    }
    out
}

/// A prim name for `s` that no sibling has yet.
pub(crate) fn unique(used: &mut BTreeSet<String>, s: &str) -> String {
    let base = ident(s);
    let mut name = base.clone();
    let mut n = 1;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// The polygons of a mesh as every viewer can fill them.
struct Polygons {
    counts: Vec<usize>,
    /// `(face, corner)` of the mesh, polygon after polygon.
    corners: Vec<(usize, usize)>,
    /// The mesh face each polygon comes from.
    face: Vec<usize>,
}

/// USD viewers fill a polygon as a fan from its first corner. Each face therefore starts at a
/// corner whose fan is right (the `.glb`'s triangles, where they are a fan), and a face without
/// such a corner (a U, the end of a gear) is split into a few convex polygons.
fn polygons(mesh: &PolyMesh) -> Result<Polygons, String> {
    let tris = mesh.export_triangles()?;
    let mut out = Polygons { counts: Vec::new(), corners: Vec::new(), face: Vec::new() };
    let mut put = |fi: usize, list: &mut dyn Iterator<Item = usize>| {
        let before = out.corners.len();
        out.corners.extend(list.map(|c| (fi, c)));
        out.counts.push(out.corners.len() - before);
        out.face.push(fi);
    };
    for (fi, f) in mesh.faces.iter().enumerate() {
        let (n, t) = (f.verts.len(), &tris[fi]);
        if n < 3 || t.is_empty() {
            continue;
        }
        let twice = (1..n).any(|i| f.verts[..i].contains(&f.verts[i]));
        let start = (0..n).find(|c| t.iter().all(|t| t.contains(c))).or_else(|| fan_fits(mesh, fi).then_some(0));
        match start {
            Some(s) if !twice => put(fi, &mut (0..n).map(|i| (s + i) % n)),
            _ => convex_pieces(mesh, fi, t).into_iter().for_each(|p| put(fi, &mut p.into_iter())),
        }
    }
    Ok(out)
}

/// Does the fan from the first corner fill the face, with no triangle turned over?
fn fan_fits(mesh: &PolyMesh, fi: usize) -> bool {
    let v = &mesh.faces[fi].verts;
    let (n, a) = (mesh.face_normal(fi), mesh.verts[v[0]]);
    let least = -1e-9 * mesh.face_area(fi);
    (1..v.len() - 1).all(|i| (mesh.verts[v[i]] - a).cross(mesh.verts[v[i + 1]] - a).dot(n) >= least)
}

/// Join the triangles of a face across their shared sides as long as the pieces stay convex.
fn convex_pieces(mesh: &PolyMesh, fi: usize, tris: &[[usize; 3]]) -> Vec<Vec<usize>> {
    let v = &mesh.faces[fi].verts;
    let (n, least) = (mesh.face_normal(fi), -1e-9 * mesh.face_area(fi));
    let at = |c: usize| mesh.verts[v[c]];
    let bulges = |a: usize, b: usize, c: usize| (at(b) - at(a)).cross(at(c) - at(b)).dot(n) >= least;
    let mut pieces: Vec<Vec<usize>> = tris.iter().map(|t| t.to_vec()).collect();
    let mut owner: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (i, t) in tris.iter().enumerate() {
        (0..3).for_each(|k| { owner.insert((t[k], t[(k + 1) % 3]), i); });
    }
    let sides: Vec<(usize, usize)> = owner.keys().copied().filter(|&(a, b)| a < b && owner.contains_key(&(b, a))).collect();
    for (a, b) in sides {
        let (p, q) = (owner[&(a, b)], owner[&(b, a)]);
        if p == q {
            continue;
        }
        // From b around to a in one piece, then on from a to b in the other.
        let turn = |i: usize, from: usize| -> Vec<usize> {
            let l = &pieces[i];
            let s = l.iter().position(|&c| c == from).unwrap_or(0);
            l[s..].iter().chain(&l[..s]).copied().collect()
        };
        let (one, two) = (turn(p, b), turn(q, a));
        let (m, k) = (one.len(), two.len());
        let joined: Vec<usize> = one.iter().chain(&two[1..k - 1]).copied().collect();
        let twice = (1..joined.len()).any(|i| joined[..i].iter().any(|&c| v[c] == v[joined[i]]));
        if twice || !bulges(one[m - 2], a, two[1]) || !bulges(two[k - 2], b, one[1]) {
            continue;
        }
        for i in 0..k {
            owner.insert((two[i], two[(i + 1) % k]), p);
        }
        pieces[p] = joined;
        pieces[q].clear();
    }
    pieces.retain(|p| !p.is_empty());
    pieces
}

/// Values without repeats and the index of each corner's value.
struct Indexed {
    values: Vec<String>,
    index: Vec<u32>,
}

impl Indexed {
    /// One value per item: `key` decides which are equal, `text` writes a new one.
    fn new<T: Copy, K: std::hash::Hash + Eq>(items: impl Iterator<Item = T>, key: impl Fn(T) -> K, text: impl Fn(T) -> String) -> Self {
        let mut seen: HashMap<K, u32> = HashMap::default();
        let mut out = Indexed { values: Vec::new(), index: Vec::new() };
        for x in items {
            let next = out.values.len() as u32;
            let i = *seen.entry(key(x)).or_insert_with(|| {
                out.values.push(text(x));
                next
            });
            out.index.push(i);
        }
        out
    }
}

/// A mesh inside a prim.
struct Body<'a> {
    name: &'a str,
    mesh: &'a PolyMesh,
    /// Place relative to the prim that holds it.
    place: Trs,
    /// The collision shape of a game asset.
    collider: bool,
}

/// A group, a part or a skeleton with its meshes.
struct Prim<'a> {
    name: &'a str,
    /// Place in the scene, and relative to the parent prim.
    world: Trs,
    local: Trs,
    joint: Option<(crate::rig::Joint, Option<&'a str>)>,
    bones: Option<&'a [Bone]>,
    /// The bone is only there because USD moves shape keys by way of a skeleton.
    still: bool,
    meshes: Vec<Body<'a>>,
    /// Levels of detail, the full one first.
    levels: Vec<(usize, Body<'a>)>,
    /// Shows this prototype instead of meshes of its own.
    copy_of: Option<usize>,
    /// An empty place where an engine attaches something.
    socket: bool,
    children: Vec<usize>,
}

/// The skeleton of a part that only has shape keys: one bone at its origin that never moves.
fn still_bone() -> &'static [Bone] {
    static BONES: std::sync::OnceLock<[Bone; 1]> = std::sync::OnceLock::new();
    BONES.get_or_init(|| [Bone { name: "root".into(), head: Vec3::ZERO, tail: Vec3::Y, parent: None, ext: Default::default() }])
}

const BONE: [Motion; 3] = [Motion::Turn, Motion::Move, Motion::Scale];

struct Names {
    skeleton: String,
    motion: String,
    meshes: Vec<String>,
    children: Vec<String>,
    levels: Vec<String>,
}

/// The scene as a tree of prims.
struct Tree<'a> {
    prims: Vec<Prim<'a>>,
    roots: Vec<usize>,
    prototypes: Vec<(&'a str, &'a PolyMesh)>,
}

impl<'a> Tree<'a> {
    fn push(&mut self, name: &'a str, world: Trs) -> usize {
        self.prims.push(Prim { name, world, local: world, joint: None, bones: None, still: false, meshes: Vec::new(), levels: Vec::new(), copy_of: None, socket: false, children: Vec::new() });
        self.prims.len() - 1
    }

    fn hang(&mut self, id: usize, parent: Option<usize>) {
        match parent {
            Some(q) => self.prims[q].children.push(id),
            None => self.roots.push(id),
        }
    }

    /// Names of the prims right below a prim, all different.
    fn names(&self, id: usize) -> Names {
        let p = &self.prims[id];
        let mut used = BTreeSet::new();
        let skeleton = if p.bones.is_some() { unique(&mut used, &format!("{}_armature", p.name)) } else { String::new() };
        let motion = if p.bones.is_some() { unique(&mut used, "Motion") } else { String::new() };
        let meshes = p.meshes.iter().map(|b| unique(&mut used, b.name)).collect();
        let children = p.children.iter().map(|&c| unique(&mut used, self.prims[c].name)).collect();
        let levels = p.levels.iter().map(|l| unique(&mut used, l.1.name)).collect();
        Names { skeleton, motion, meshes, children, levels }
    }

    /// The track of a clip that moves this part on its joint.
    fn joint_track<'c>(&self, id: usize, clip: &'c Clip) -> Option<&'c Track> {
        let p = &self.prims[id];
        p.joint?;
        clip.tracks.iter().find(|t| t.motion == Motion::Joint && t.target == p.name)
    }

    /// The track of a clip that changes bone `b` of the skeleton under this prim.
    fn bone_track<'c>(&self, id: usize, clip: &'c Clip, b: &Bone, motion: Motion) -> Option<&'c Track> {
        let p = &self.prims[id];
        if p.still {
            return None;
        }
        let mut parts = p.meshes.iter().chain(p.levels.iter().map(|l| &l.1));
        clip.tracks.iter().find(|t| t.motion == motion && t.target == b.name && t.part.as_deref().is_none_or(|n| parts.any(|b| b.name == n)))
    }

    /// The shape keys of the meshes under this prim, each with the track of the clip that moves it.
    fn key_tracks<'c>(&self, id: usize, clip: &'c Clip) -> Vec<(String, Option<&'c Track>)> {
        let p = &self.prims[id];
        let mut out: Vec<(String, Option<&'c Track>)> = Vec::new();
        for b in p.meshes.iter().chain(p.levels.iter().map(|l| &l.1)) {
            for k in crate::shape_keys::live_keys(b.mesh) {
                let track = clip.tracks.iter().find(|t| t.motion == Motion::Shape && t.target == k && t.on_levels_of(b.name));
                match out.iter_mut().find(|x| x.0 == k) {
                    Some(x) => x.1 = x.1.or(track),
                    None => out.push((k, track)),
                }
            }
        }
        out
    }

    fn keyed(&self, id: usize, clips: &[Clip]) -> bool {
        clips.iter().any(|c| self.key_tracks(id, c).iter().any(|k| k.1.is_some()))
    }

    /// True when a clip moves the prim or one below it.
    fn moves(&self, id: usize, clips: &[Clip]) -> bool {
        self.jointed(id, clips) || self.boned(id, clips) || self.keyed(id, clips) || self.prims[id].children.iter().any(|&c| self.moves(c, clips))
    }

    fn jointed(&self, id: usize, clips: &[Clip]) -> bool {
        clips.iter().any(|c| self.joint_track(id, c).is_some())
    }

    fn boned(&self, id: usize, clips: &[Clip]) -> bool {
        let bones = self.prims[id].bones.unwrap_or(&[]);
        clips.iter().any(|c| bones.iter().any(|b| BONE.iter().any(|m| self.bone_track(id, c, b, *m).is_some())))
    }

    /// True when the prim or one below it has levels of detail.
    fn leveled(&self, id: usize) -> bool {
        let p = &self.prims[id];
        !p.levels.is_empty() || p.children.iter().any(|&c| self.leveled(c))
    }

    /// The prim of a group path, made with the groups above it when it is new.
    fn group(&mut self, path: Option<&'a str>, known: &mut BTreeMap<String, usize>) -> Option<usize> {
        let (mut at, mut full) = (None, String::new());
        for seg in path?.split('/').map(str::trim).filter(|s| !s.is_empty()) {
            full.push('/');
            full.push_str(seg);
            let id = known.get(&full).copied().unwrap_or_else(|| {
                let id = self.push(seg, Trs::IDENTITY);
                self.hang(id, at);
                id
            });
            known.insert(full.clone(), id);
            at = Some(id);
        }
        at
    }
}

/// `chair_LOD2` as `("chair", 2)`.
fn level_of(name: &str) -> Option<(&str, usize)> {
    let (stem, k) = name.rsplit_once("_LOD")?;
    let k = k.bytes().all(|b| b.is_ascii_digit()).then(|| k.parse().ok())??;
    (!stem.is_empty()).then_some((stem, k))
}

fn tree<'a>(nodes: &[SceneExportNode<'a>], rig: &BTreeMap<&str, NodeRig<'a>>, sockets: &'a [crate::socket::Socket]) -> Tree<'a> {
    let mut t = Tree { prims: Vec::new(), roots: Vec::new(), prototypes: Vec::new() };
    let nodes: Vec<SceneExportNode<'a>> = nodes.iter().filter(|n| !n.mesh.faces.is_empty() && !n.mesh.verts.is_empty()).copied().collect();
    let group_of: BTreeMap<&str, Option<&str>> = nodes.iter().map(|n| (n.name, n.group)).collect();
    let parent_of = |n: &str| rig.get(n).and_then(|r| r.parent).filter(|p| group_of.contains_key(p));
    let leads = |n: &str| rig.iter().any(|(c, r)| r.parent == Some(n) && group_of.contains_key(c));
    // Nothing moves it and nothing hangs on it.
    let stands = |n: &str| parent_of(n).is_none() && !leads(n) && rig.get(n).is_none_or(|r| r.joint.is_none());
    // A level of an asset stands beside its LOD0.
    let asset_level = |n: &SceneExportNode<'a>| -> Option<(&'a str, usize)> {
        let (stem, k) = level_of(n.name)?;
        let full = format!("{stem}_LOD0");
        (group_of.get(full.as_str()) == Some(&n.group) && stands(n.name) && stands(&full)).then_some((stem, k))
    };
    let mut users: HashMap<usize, usize> = HashMap::default();
    let key = |n: &SceneExportNode<'a>| Arc::as_ptr(n.mesh) as usize;
    nodes.iter().for_each(|n| *users.entry(key(n)).or_insert(0) += 1);

    let mut groups: BTreeMap<String, usize> = BTreeMap::new();
    let mut prim_of: BTreeMap<&str, usize> = BTreeMap::new();
    let mut assets: BTreeMap<(Option<&str>, &str), usize> = BTreeMap::new();
    let mut skeletons: Vec<(Option<&str>, usize)> = Vec::new();
    let mut prototype: HashMap<usize, usize> = HashMap::default();
    let mut moving_levels: Vec<(&str, usize, SceneExportNode<'a>)> = Vec::new();
    for n in &nodes {
        // The lower levels of a moving part hang on it: see `crate::rig`.
        if let Some(p) = parent_of(n.name).filter(|p| crate::rig::lower_level(n.name) == Some(*p) && !leads(n.name)) {
            moving_levels.push((p, level_of(n.name).map_or(1, |l| l.1), *n));
            continue;
        }
        let bones = crate::attributes::bones(n.mesh);
        let level = asset_level(n);
        let stem = level.map_or(n.name, |l| l.0);
        // Parts with the same bones in the same place hang on one skeleton, and so do their levels.
        let known = if !bones.is_empty() {
            skeletons.iter().find(|s| {
                let p = &t.prims[s.1];
                stands(n.name) && s.0 == n.group && p.world == n.trs && p.bones == Some(bones)
            }).map(|s| s.1)
        } else if level.is_some() {
            assets.get(&(n.group, stem)).copied()
        } else {
            None
        };
        let id = known.unwrap_or_else(|| {
            let within = if parent_of(n.name).is_some() { None } else { t.group(n.group, &mut groups) };
            // The group of an asset holds the levels itself.
            let own = within.filter(|&g| level.is_some() && bones.is_empty() && t.prims[g].name == stem && t.prims[g].levels.is_empty());
            let id = own.unwrap_or_else(|| {
                let id = t.push(stem, if level.is_some() && bones.is_empty() { Trs::IDENTITY } else { n.trs });
                if parent_of(n.name).is_none() {
                    t.hang(id, within);
                }
                id
            });
            if !bones.is_empty() {
                t.prims[id].bones = Some(bones);
                if stands(n.name) {
                    skeletons.push((n.group, id));
                }
            } else if level.is_some() {
                assets.insert((n.group, stem), id);
            }
            if let Some(j) = rig.get(n.name).and_then(|r| r.joint) {
                // A part of a game asset can hang on the asset's own prim, which is a group.
                t.prims[id].joint = Some((j, rig[n.name].parent.or_else(|| n.group.and_then(|g| g.rsplit('/').next()))));
            }
            id
        });
        if level.is_none() {
            prim_of.insert(n.name, id);
        }
        if users[&key(n)] > 1 && bones.is_empty() && level.is_none() && stands(n.name) && crate::shape_keys::live_keys(n.mesh).is_empty() {
            t.prims[id].copy_of = Some(*prototype.entry(key(n)).or_insert_with(|| {
                t.prototypes.push((n.name, &**n.mesh));
                t.prototypes.len() - 1
            }));
            continue;
        }
        let collider = n.name.strip_suffix("_collision").is_some_and(|s| crate::rig::has_full_level(s, group_of.iter().map(|(n, g)| (*n, *g))));
        let place = t.prims[id].world.inverse().and_then(|i| i.compose(&n.trs)).unwrap_or(Trs::IDENTITY);
        let body = Body { name: n.name, mesh: n.mesh, place, collider };
        match level {
            Some((_, k)) => t.prims[id].levels.push((k, body)),
            None => t.prims[id].meshes.push(body),
        }
    }
    for (p, k, n) in moving_levels {
        let q = &mut t.prims[prim_of[p]];
        if q.levels.is_empty() {
            q.levels.extend(std::mem::take(&mut q.meshes).into_iter().map(|b| (0, b)));
        }
        let place = q.world.inverse().and_then(|i| i.compose(&n.trs)).unwrap_or(Trs::IDENTITY);
        q.levels.push((k, Body { name: n.name, mesh: n.mesh, place, collider: false }));
    }
    // Children take their place relative to the parent, as in the `.glb`.
    for (n, id) in &prim_of {
        let Some(q) = parent_of(n).and_then(|p| prim_of.get(p).copied()) else {
            if parent_of(n).is_some() {
                t.hang(*id, None);
            }
            continue;
        };
        let local = t.prims[q].world.inverse().and_then(|i| i.compose(&t.prims[*id].world));
        if let Some(l) = local {
            t.prims[*id].local = l;
        }
        t.hang(*id, local.map(|_| q));
    }
    // Sockets are empty prims on their part or group; one on a bone stays where the bone rests.
    for s in sockets {
        let on = s.part.as_deref().and_then(|p| prim_of.get(p).copied().or_else(|| level_of(p).and_then(|(stem, _)| t.prims.iter().position(|q| q.name == stem && !q.levels.is_empty()))));
        let on = on.or_else(|| s.group.as_deref().and_then(|g| groups.get(&format!("/{g}")).copied()));
        let id = t.push(&s.name, s.place);
        t.prims[id].local = s.local(on.map(|q| t.prims[q].world), None);
        t.prims[id].socket = true;
        t.hang(id, on);
    }
    for p in &mut t.prims {
        p.levels.sort_by_key(|l| l.0);
        if p.bones.is_none() && p.meshes.iter().chain(p.levels.iter().map(|l| &l.1)).any(|b| !crate::shape_keys::live_keys(b.mesh).is_empty()) {
            (p.bones, p.still) = (Some(still_bone()), true);
        }
    }
    t
}

/// A material as it is written: `tinted` ones take their colour from the mesh's colour layer.
struct Written {
    key: String,
    name: String,
    mat: Material,
    tinted: bool,
}

struct Writer<'a> {
    clips: &'a [Clip],
    out: String,
    depth: usize,
    folder: &'a str,
    textures: Vec<(String, Arc<Texture>)>,
    files: BTreeSet<String>,
    materials: Vec<Written>,
    material_names: BTreeSet<String>,
}

const ROOT: &str = "/Root";

impl Writer<'_> {
    fn line(&mut self, text: &str) {
        for _ in 0..self.depth {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn close(&mut self) {
        self.depth -= 1;
        self.line("}");
    }

    /// `head (meta) {`, one level deeper.
    fn open(&mut self, head: &str, meta: &[String]) {
        if meta.is_empty() {
            self.line(head);
        } else {
            self.line(&format!("{head} ("));
            self.depth += 1;
            meta.iter().for_each(|m| self.line(m));
            self.depth -= 1;
            self.line(")");
        }
        self.line("{");
        self.depth += 1;
    }

    /// An array on one line, with its metadata.
    fn array<T: std::fmt::Display>(&mut self, name: &str, items: impl Iterator<Item = T>, meta: &[&str]) {
        for _ in 0..self.depth {
            self.out.push_str("    ");
        }
        self.out.push_str(name);
        self.out.push_str(" = [");
        for (i, x) in items.enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            // Writing to a string cannot fail.
            let _ = write!(self.out, "{x}");
        }
        self.out.push(']');
        if !meta.is_empty() {
            self.out.push_str(" (\n");
            self.depth += 1;
            meta.iter().for_each(|m| self.line(m));
            self.depth -= 1;
            for _ in 0..self.depth {
                self.out.push_str("    ");
            }
            self.out.push(')');
        }
        self.out.push('\n');
    }

    fn face_varying(&mut self, ty: &str, name: &str, v: &Indexed) {
        self.array(&format!("{ty}[] {name}"), v.values.iter(), &["interpolation = \"faceVarying\""]);
        self.array(&format!("int[] {name}:indices"), v.index.iter(), &[]);
    }

    /// Move, turn and scale of a prim, as far as it has them, then `extra` operations.
    fn place(&mut self, t: &Trs, extra: Option<&str>) {
        let mut order = Vec::new();
        if t.has_translation() {
            self.line(&format!("double3 xformOp:translate = {}", tuple(&t.translation, 9)));
            order.push("\"xformOp:translate\"");
        }
        if t.has_rotation() {
            let [x, y, z, w] = t.rotation;
            self.line(&format!("quatf xformOp:orient = {}", tuple(&[w, x, y, z], 9)));
            order.push("\"xformOp:orient\"");
        }
        if t.has_scale() {
            self.line(&format!("double3 xformOp:scale = {}", tuple(&t.scale, 9)));
            order.push("\"xformOp:scale\"");
        }
        order.extend(extra);
        if !order.is_empty() {
            self.line(&format!("uniform token[] xformOpOrder = [{}]", order.join(", ")));
        }
    }

    /// Path of the material prim for `mat`, which is written at the end.
    fn material(&mut self, mat: &Material, tinted: bool) -> String {
        let key = format!("{tinted}:{}", crate::export::gltf_material_dedup_key(mat));
        let i = self.materials.iter().position(|m| m.key == key).unwrap_or_else(|| {
            let name = unique(&mut self.material_names, &mat.name);
            let mut mat = mat.clone();
            if let Some((old, t)) = mat.maps.as_ref().and_then(|x| Some((x, x.colour_with_clear_places(mat.transmission)?))) {
                let maps = MaterialMaps { base_color: Some(Arc::new(t)), transmission_map: None, ..(**old).clone() };
                (mat.maps, mat.transmission) = (Some(Arc::new(maps)), 0.0);
            }
            self.materials.push(Written { key, name, mat, tinted });
            self.materials.len() - 1
        });
        format!("{ROOT}/Materials/{}", self.materials[i].name)
    }

    /// Asset path of an image, stored once.
    fn image(&mut self, t: &Arc<Texture>) -> String {
        let i = self.textures.iter().position(|x| x.1 == *t).unwrap_or_else(|| {
            let ext = if t.mime == "image/jpeg" { "jpg" } else { "png" };
            // Names that differ only in case would be one file on Windows and macOS.
            let name = unique(&mut self.files, &t.name.to_lowercase());
            self.textures.push((format!("{name}.{ext}"), Arc::clone(t)));
            self.textures.len() - 1
        });
        format!("@./{}/{}@", self.folder, self.textures[i].0)
    }

    /// `within` is the path of the prim above.
    fn mesh(&mut self, b: &Body<'_>, name: &str, within: &str, skeleton: Option<&str>) -> Result<(), String> {
        let (m, at) = (b.mesh, format!("{within}/{name}"));
        let poly = polygons(m).map_err(|e| format!("part '{}': {e}", b.name))?;
        let slot = |f: usize| (m.faces[f].mat_id as usize).min(m.materials.len().saturating_sub(1));
        let colors = crate::shape_keys::corner_colors(m).filter(|_| !b.collider);
        let mut used: BTreeSet<usize> = BTreeSet::new();
        if !m.materials.is_empty() && !b.collider {
            used.extend(poly.face.iter().map(|&f| slot(f)));
        }
        // The colour layer multiplies the material's colour, which a preview material can only
        // show for a plain colour: the product is stored on the mesh.
        let plain = |s: usize| m.materials[s].maps.as_ref().is_none_or(|x| x.base_color.is_none());
        let bound: Vec<(usize, String)> = used.iter().map(|&s| (s, self.material(&m.materials[s], colors.is_some() && plain(s)))).collect();

        let mut api = Vec::new();
        if !bound.is_empty() {
            api.push("\"MaterialBindingAPI\"");
        }
        if skeleton.is_some() {
            api.push("\"SkelBindingAPI\"");
        }
        if b.collider {
            api.extend(["\"PhysicsCollisionAPI\"", "\"PhysicsMeshCollisionAPI\""]);
        }
        let mut meta = Vec::new();
        if !api.is_empty() {
            meta.push(format!("prepend apiSchemas = [{}]", api.join(", ")));
        }
        if ident(b.name) != b.name {
            meta.push(format!("displayName = {}", quoted(b.name)));
        }
        self.open(&format!("def Mesh \"{name}\""), &meta);

        // Vertices no polygon uses are left out.
        let mut place = vec![usize::MAX; m.verts.len()];
        poly.corners.iter().for_each(|&(f, c)| place[m.faces[f].verts[c]] = 0);
        let mut kept = Vec::new();
        for (i, p) in place.iter_mut().enumerate().filter(|p| *p.1 == 0) {
            *p = kept.len();
            kept.push(i);
        }
        if used.iter().any(|&s| m.materials[s].double_sided) {
            self.line("uniform bool doubleSided = 1");
        }
        let points: Vec<[f32; 3]> = kept.iter().map(|&i| m.verts[i].to_f32_array().map(|c| c + 0.0)).collect();
        self.line(&extent(&points));
        self.array("int[] faceVertexCounts", poly.counts.iter(), &[]);
        self.array("int[] faceVertexIndices", poly.corners.iter().map(|&(f, c)| place[m.faces[f].verts[c]]), &[]);
        if let [(_, path)] = &bound[..] {
            self.line(&format!("rel material:binding = <{path}>"));
        }
        self.array("point3f[] points", points.iter().map(|p| point(*p)), &[]);
        if b.collider {
            // Loose hulls are taken one by one, a single hull as it is.
            let hulls = crate::invariants::MeshInvariants::compute(m).components;
            self.line(&format!("uniform token physics:approximation = \"{}\"", if hulls > 1 { "convexDecomposition" } else { "convexHull" }));
            self.line("uniform token purpose = \"guide\"");
        } else {
            self.shading(m, &poly, colors.as_deref(), &|f| slot(f), &plain);
        }
        self.line("uniform token subdivisionScheme = \"none\"");
        let shapes = if skeleton.is_some() { crate::shape_keys::key_shapes(m, &[]) } else { Vec::new() };
        let mut used = BTreeSet::new();
        let shape_prims: Vec<String> = shapes.iter().map(|k| unique(&mut used, &k.name)).collect();
        if let Some(s) = skeleton {
            // Shape keys alone hang on one still bone.
            let (joints, weights) = crate::armature::joints_weights(m).unwrap_or_else(|| (vec![[0; 4]; m.verts.len()], vec![[1.0, 0.0, 0.0, 0.0]; m.verts.len()]));
            self.line(&format!("rel skel:skeleton = <{s}>"));
            // The skeleton carries the mesh, whose own place then no longer counts.
            let o = b.place.apply_point(Vec3::ZERO);
            let side = |v: Vec3| row(b.place.apply_point(v) - o, 0.0);
            self.line(&format!("matrix4d primvars:skel:geomBindTransform = ({},{},{},{})", side(Vec3::X), side(Vec3::Y), side(Vec3::Z), row(o, 1.0)));
            if !shapes.is_empty() {
                self.array("uniform token[] skel:blendShapes", shapes.iter().map(|k| quoted(&k.name)), &[]);
                self.array("rel skel:blendShapeTargets", shape_prims.iter().map(|p| format!("<{at}/{p}>")), &[]);
            }
            // As many influences per vertex as the part needs.
            let wide = kept.iter().map(|&i| weights[i].iter().filter(|w| **w > 0.0).count()).max().unwrap_or(1).max(1);
            let size = format!("elementSize = {wide}");
            let meta = [size.as_str(), "interpolation = \"vertex\""];
            self.array("int[] primvars:skel:jointIndices", kept.iter().flat_map(|&i| joints[i][..wide].iter()), &meta);
            self.array("float[] primvars:skel:jointWeights", kept.iter().flat_map(|&i| weights[i][..wide].iter()).map(|w| num(*w as f64, 6)), &meta);
        }
        self.place(&b.place, None);
        for (k, prim) in shapes.iter().zip(&shape_prims) {
            let moved: Vec<(usize, Vec3)> = kept.iter().enumerate().map(|(i, &v)| (i, k.offsets[v])).filter(|x| x.1.len_sq() > 0.0).collect();
            self.open(&format!("def BlendShape \"{prim}\""), &[]);
            self.array("uniform vector3f[] offsets", moved.iter().map(|x| point(x.1.to_f32_array().map(|c| c + 0.0))), &[]);
            self.array("uniform int[] pointIndices", moved.iter().map(|x| x.0), &[]);
            self.close();
        }
        if bound.len() > 1 {
            self.line("uniform token subsetFamily:materialBind:familyType = \"partition\"");
            for (s, path) in &bound {
                let short = path.rsplit('/').next().unwrap_or("part");
                self.open(&format!("def GeomSubset \"{short}\""), &["prepend apiSchemas = [\"MaterialBindingAPI\"]".to_string()]);
                self.line("uniform token elementType = \"face\"");
                self.line("uniform token familyName = \"materialBind\"");
                self.array("int[] indices", poly.face.iter().enumerate().filter(|(_, f)| slot(**f) == *s).map(|(i, _)| i), &[]);
                self.line(&format!("rel material:binding = <{path}>"));
                self.close();
            }
        }
        self.close();
        Ok(())
    }

    /// Normals, UV maps and colours per corner.
    fn shading(&mut self, m: &PolyMesh, poly: &Polygons, colors: Option<&[[f32; 4]]>, slot: &dyn Fn(usize) -> usize, plain: &dyn Fn(usize) -> bool) {
        let corner = crate::attributes::corner_offsets(m);
        if let Some(c) = colors {
            let layer = |(f, k): (usize, usize)| {
                let mut v = srgb_rgba_to_linear(c[corner[f] + k]);
                if !m.materials.is_empty() && plain(slot(f)) {
                    let by = srgb_rgba_to_linear(m.materials[slot(f)].color);
                    (0..3).for_each(|i| v[i] *= by[i]);
                }
                v
            };
            let key = |v: [f32; 4]| v.map(|x| (x as f64 * 1e5).round() as i64);
            let v = Indexed::new(poly.corners.iter().map(|&c| layer(c)), |v| key([v[0], v[1], v[2], 1.0]), |v| tuple(&[v[0] as f64, v[1] as f64, v[2] as f64], 5));
            self.face_varying("color3f", "primvars:displayColor", &v);
            let a = Indexed::new(poly.corners.iter().map(|&c| layer(c)[3]), |a| (a as f64 * 1e5).round() as i64, |a| num(a as f64, 5));
            if a.values != ["1"] {
                self.face_varying("float", "primvars:displayOpacity", &a);
            }
        }
        let normals = m.compute_corner_normals();
        let normal = |(f, k): (usize, usize)| -> [i32; 3] {
            let n = normals[f].get(k).copied().unwrap_or(Vec3::ZERO);
            let n = if n.is_finite() && n.len_sq() > 1e-12 { n.normalized() } else { m.face_normal(f) };
            n.to_array().map(|x| (x * 1e5).round() as i32)
        };
        let v = Indexed::new(poly.corners.iter().map(|&c| normal(c)), |n| n, |n| tuple(&n.map(|x| x as f64 / 1e5), 5));
        self.face_varying("normal3f", "primvars:normals", &v);
        let layers = crate::marks::uv_layers_for_export(m);
        let textured = m.materials.iter().any(|m| m.has_textures());
        for (i, l) in layers.iter().enumerate() {
            let whole = |f: usize| l.get(f).filter(|u| !u.is_empty() && u.len() == m.faces[f].verts.len());
            if !textured && layers.len() == 1 && !poly.face.iter().any(|&f| whole(f).is_some()) {
                continue;
            }
            // A face the map leaves out is at (0, 0), as in the `.glb`.
            let uv = |(f, k): (usize, usize)| whole(f).map_or([0.0; 2], |u| u[k].map(|x| if x.is_finite() { x as f64 } else { 0.0 }));
            let v = Indexed::new(poly.corners.iter().map(|&c| uv(c)), |u| u.map(|x| (x * 1e6).round() as i64), |u| tuple(&u, 6));
            self.face_varying("texCoord2f", &format!("primvars:{}", uv_name(i)), &v);
        }
    }

    fn shader(&mut self, name: &str, id: &str, lines: &[String]) {
        self.open(&format!("def Shader \"{name}\""), &[]);
        self.line(&format!("uniform token info:id = \"{id}\""));
        lines.iter().for_each(|l| self.line(l));
        self.close();
    }

    fn write_material(&mut self, w: &Written) {
        let (at, m) = (format!("{ROOT}/Materials/{}", w.name), &w.mat);
        let none = MaterialMaps::default();
        let maps = m.maps.as_deref().unwrap_or(&none);
        let link = |ty: &str, input: &str, node: &str, out: &str| format!("{ty} inputs:{input}.connect = <{at}/{node}.outputs:{out}>");
        let mut surface: Vec<String> = Vec::new();
        // (name, image, sRGB, scale, bias, second UV map)
        type Image<'t> = (&'static str, &'t Arc<Texture>, bool, [f64; 4], [f64; 4], bool);
        let mut images: Vec<Image<'_>> = Vec::new();

        let c = srgb_rgba_to_linear(m.color).map(|x| x as f64);
        // Preview materials have no transmission: light that passes through is missing opacity.
        // Some viewers drop a surface with none at all, so a trace is left.
        let clear = (1.0 - m.transmission.clamp(0.0, 1.0) as f64).fmax(0.1);
        let alpha = match (m.maps.is_some(), maps.alpha) {
            (true, AlphaMode::Opaque) => None,
            (true, _) => Some(c[3]),
            (false, _) => m.is_alpha_blended().then_some(c[3]),
        };
        let mut holes = "BaseColor";
        if let Some(t) = &maps.base_color {
            let opacity = alpha.unwrap_or(1.0) * clear;
            // Blender reads the opacity of a tinted image from its colour, so it gets a node of its own.
            let apart = alpha.is_some() && c[..3] != [1.0; 3];
            images.push(("BaseColor", t, true, [c[0], c[1], c[2], if apart { 1.0 } else { opacity }], [0.0; 4], false));
            if apart {
                holes = "Opacity";
                images.push((holes, t, true, [1.0, 1.0, 1.0, opacity], [0.0; 4], false));
            }
            surface.push(link("color3f", "diffuseColor", "BaseColor", "rgb"));
        } else if w.tinted {
            surface.push(link("color3f", "diffuseColor", "Tint", "result"));
        } else {
            surface.push(format!("color3f inputs:diffuseColor = {}", tuple(&c[..3], 6)));
        }
        if m.has_emissive() {
            let e = m.emissive.map(|x| srgb_to_linear(x) as f64 * m.emissive_strength as f64);
            if let Some(t) = &maps.emissive {
                images.push(("Emissive", t, true, [e[0], e[1], e[2], 1.0], [0.0; 4], false));
                surface.push(link("color3f", "emissiveColor", "Emissive", "rgb"));
            } else {
                surface.push(format!("color3f inputs:emissiveColor = {}", tuple(&e, 6)));
            }
        }
        let (metal, rough) = (m.metallic.clamp(0.0, 1.0) as f64, m.roughness.clamp(0.0, 1.0) as f64);
        let shade = maps.ao_strength as f64;
        let mut occluded = false;
        if let Some(t) = &maps.metallic_roughness {
            // One image often holds occlusion, roughness and metallic.
            occluded = !maps.occlusion_uv2 && maps.occlusion.as_ref() == Some(t);
            let (s, b) = if occluded { (shade, 1.0 - shade) } else { (1.0, 0.0) };
            images.push(("Orm", t, false, [s, rough, metal, 1.0], [b, 0.0, 0.0, 0.0], false));
            surface.push(link("float", "metallic", "Orm", "b"));
            surface.push(link("float", "roughness", "Orm", "g"));
        } else {
            surface.push(format!("float inputs:metallic = {}", num(metal, 6)));
            surface.push(format!("float inputs:roughness = {}", num(rough, 6)));
        }
        if let Some(t) = &maps.occlusion {
            if !occluded {
                images.push(("Occlusion", t, false, [shade, shade, shade, 1.0], [1.0 - shade, 1.0 - shade, 1.0 - shade, 0.0], maps.occlusion_uv2));
            }
            surface.push(link("float", "occlusion", if occluded { "Orm" } else { "Occlusion" }, "r"));
        }
        if let Some(t) = &maps.normal {
            let s = maps.normal_strength as f64;
            images.push(("Normal", t, false, [2.0 * s, 2.0 * s, 2.0, 1.0], [-s, -s, -1.0, 0.0], false));
            surface.push(link("normal3f", "normal", "Normal", "rgb"));
        }
        if maps.clearcoat > 0.0 {
            if let Some(t) = &maps.clearcoat_map {
                let k = maps.clearcoat as f64;
                images.push(("Clearcoat", t, false, [k, k, k, 1.0], [0.0; 4], false));
                surface.push(link("float", "clearcoat", "Clearcoat", "r"));
            } else {
                surface.push(format!("float inputs:clearcoat = {}", num(maps.clearcoat as f64, 6)));
            }
            surface.push(format!("float inputs:clearcoatRoughness = {}", num(maps.clearcoat_roughness as f64, 6)));
        }
        if alpha.is_some() && maps.base_color.is_some() {
            surface.push(link("float", "opacity", holes, "a"));
        } else if alpha.is_some() || clear < 1.0 {
            surface.push(format!("float inputs:opacity = {}", num(alpha.unwrap_or(1.0) * clear, 6)));
        }
        if let AlphaMode::Mask(cutoff) = maps.alpha {
            surface.push(format!("float inputs:opacityThreshold = {}", num(cutoff as f64, 6)));
        }
        let ior = m.ior.clamp(1.0, 3.0) as f64;
        if (ior - 1.5).abs() > 1e-4 {
            surface.push(format!("float inputs:ior = {}", num(ior, 6)));
        }
        surface.push("token outputs:surface".into());

        let meta = if ident(&m.name) == m.name { Vec::new() } else { vec![format!("displayName = {}", quoted(&m.name))] };
        self.open(&format!("def Material \"{}\"", w.name), &meta);
        self.line(&format!("token outputs:surface.connect = <{at}/Surface.outputs:surface>"));
        self.shader("Surface", "UsdPreviewSurface", &surface);
        if w.tinted && maps.base_color.is_none() {
            self.shader("Tint", "UsdPrimvarReader_float3", &["string inputs:varname = \"displayColor\"".into(), "float3 outputs:result".into()]);
        }
        let placed = !maps.uv.is_identity();
        for (name, t, srgb, scale, bias, second) in &images {
            let file = self.image(t);
            let coords = if *second { "st1" } else if placed { "Placement" } else { "st" };
            let mut l = vec![
                format!("asset inputs:file = {file}"),
                format!("token inputs:sourceColorSpace = \"{}\"", if *srgb { "sRGB" } else { "raw" }),
                link("float2", "st", coords, "result"),
                "token inputs:wrapS = \"repeat\"".into(),
                "token inputs:wrapT = \"repeat\"".into(),
            ];
            if *scale != [1.0; 4] {
                l.push(format!("float4 inputs:scale = {}", tuple(scale, 6)));
            }
            if *bias != [0.0; 4] {
                l.push(format!("float4 inputs:bias = {}", tuple(bias, 6)));
            }
            l.extend(["float3 outputs:rgb", "float outputs:r", "float outputs:g", "float outputs:b", "float outputs:a"].map(String::from));
            self.shader(name, "UsdUVTexture", &l);
        }
        let reader = |name: &str| vec![format!("string inputs:varname = \"{name}\""), "float2 outputs:result".to_string()];
        if images.iter().any(|i| !i.5) {
            if placed {
                let l = [
                    link("float2", "in", "st", "result"),
                    format!("float inputs:rotation = {}", num(maps.uv.rotate_deg as f64, 6)),
                    format!("float2 inputs:scale = {}", tuple(&maps.uv.scale.map(|x| x as f64), 6)),
                    format!("float2 inputs:translation = {}", tuple(&maps.uv.offset.map(|x| x as f64), 6)),
                    "float2 outputs:result".to_string(),
                ];
                self.shader("Placement", "UsdTransform2d", &l);
            }
            self.shader("st", "UsdPrimvarReader_float2", &reader("st"));
        }
        if images.iter().any(|i| i.5) {
            self.shader("st1", "UsdPrimvarReader_float2", &reader("st1"));
        }
        self.close();
    }

    /// A part or group with everything below it. `path` is the parent's; `led` means that a prim
    /// above picks the level of detail.
    fn prim(&mut self, t: &Tree<'_>, id: usize, path: &str, name: &str, led: bool) -> Result<(), String> {
        let p = &t.prims[id];
        let at = format!("{path}/{name}");
        let mut meta = Vec::new();
        if ident(p.name) != p.name {
            meta.push(format!("displayName = {}", quoted(p.name)));
        }
        if let Some(k) = p.copy_of {
            meta.push("instanceable = true".into());
            meta.push(format!("prepend references = <{ROOT}/Prototypes/{}>", prototype_name(t, k)));
        }
        if let Some((k, _)) = p.levels.first() {
            if !led {
                meta.push(format!("variants = {{ string LOD = \"LOD{k}\" }}"));
            }
            meta.push("prepend variantSets = \"LOD\"".into());
        }
        self.open(&format!("def {} \"{name}\"", if p.bones.is_some() { "SkelRoot" } else { "Xform" }), &meta);
        if p.bones.is_some() {
            let all: Vec<[f32; 3]> = p.meshes.iter().chain(p.levels.iter().map(|l| &l.1)).flat_map(|b| b.mesh.verts.iter().map(|v| v.to_f32_array())).collect();
            self.line(&extent(&all));
        }
        // A clip moves the part by an operation of its own, whose value stands with the clip.
        let slides = p.joint.is_some_and(|j| j.0.kind == crate::rig::JointKind::Prismatic);
        let op = if slides { "\"xformOp:translate:joint\"" } else { "\"xformOp:orient:joint\"" };
        let moving = t.jointed(id, self.clips);
        if moving {
            self.line(if slides { "double3 xformOp:translate:joint" } else { "quatf xformOp:orient:joint" });
        }
        self.place(&p.local, moving.then_some(op));
        if let Some((j, parent)) = &p.joint {
            self.joint(j, *parent);
        }
        if p.socket {
            self.line("custom bool userProperties:marmor_socket = 1");
        }
        let names = t.names(id);
        let skeleton = p.bones.map(|b| {
            self.skeleton(b, &names.skeleton, &self.frames(b));
            format!("{at}/{}", names.skeleton)
        });
        for (b, n) in p.meshes.iter().zip(&names.meshes) {
            self.mesh(b, n, &at, skeleton.as_deref())?;
        }
        for (&c, n) in p.children.iter().zip(&names.children) {
            self.prim(t, c, &at, n, led || !p.levels.is_empty())?;
        }
        if !p.levels.is_empty() {
            self.line("variantSet \"LOD\" = {");
            self.depth += 1;
            let mut i = 0;
            while i < p.levels.len() {
                let k = p.levels[i].0;
                self.line(&format!("\"LOD{k}\" {{"));
                self.depth += 1;
                while let Some((_, b)) = p.levels.get(i).filter(|l| l.0 == k) {
                    self.mesh(b, &names.levels[i], &at, skeleton.as_deref())?;
                    i += 1;
                }
                if !led {
                    self.lead(t, id, k);
                }
                self.close();
            }
            self.close();
        }
        self.close();
        Ok(())
    }

    /// The axes of the bones at rest: Y runs from head to tail, turned by the roll. When a clip
    /// stretches a bone along one axis of the model, the bones keep the model's axes instead.
    fn frames(&self, bones: &[Bone]) -> Vec<[Vec3; 3]> {
        let stretch = |t: &Track| t.motion == Motion::Scale && t.keys.iter().any(|k| k.1[0] != k.1[1] || k.1[0] != k.1[2]);
        if self.clips.iter().flat_map(|c| &c.tracks).any(|t| stretch(t) && bones.iter().any(|b| b.name == t.target)) {
            return vec![[Vec3::X, Vec3::Y, Vec3::Z]; bones.len()];
        }
        bones.iter().map(|b| crate::armature_blender::vec_roll_to_mat3(b.tail - b.head, b.ext.roll).map(Vec3::from_array)).collect()
    }

    /// The clips as a variant set on the root prim, which picks one of them.
    fn write_clips(&mut self, t: &Tree<'_>, roots: &[String], clips: &[(String, &Clip)]) {
        self.line("variantSet \"Clip\" = {");
        self.depth += 1;
        for (name, clip) in clips {
            self.line(&format!("\"{name}\" {{"));
            self.depth += 1;
            for (&id, n) in t.roots.iter().zip(roots) {
                self.clip_of(t, id, ROOT, n, clip);
            }
            self.close();
        }
        self.close();
    }

    /// What a clip does to a prim and those below it. Anything that another clip moves is put
    /// back to its rest.
    fn clip_of(&mut self, t: &Tree<'_>, id: usize, path: &str, name: &str, clip: &Clip) {
        if !t.moves(id, self.clips) {
            return;
        }
        let (at, names) = (format!("{path}/{name}"), t.names(id));
        self.open(&format!("over \"{name}\""), &[]);
        if let Some((j, _)) = t.prims[id].joint.filter(|_| t.jointed(id, self.clips)) {
            let track = t.joint_track(id, clip);
            let curve = track.map(|k| Curve::new(clip, k));
            let value = |x: f64| curve.as_ref().map_or(0.0, |c| c.at(x)[0]);
            let times = moments(clip, track.as_slice());
            if j.kind == crate::rig::JointKind::Prismatic {
                self.samples("double3 xformOp:translate:joint", &times, |x| tuple(&(j.axis * value(x)).to_array(), 9));
            } else {
                let mut last = None;
                self.samples("quatf xformOp:orient:joint", &times, |x| {
                    let q = nearest_quat(last, axis_quat(j.axis, value(x)));
                    last = Some(q);
                    quat(q)
                });
            }
        }
        if t.boned(id, self.clips) || t.keyed(id, self.clips) {
            self.bone_motion(t, id, &at, &names, clip);
        }
        for (&c, n) in t.prims[id].children.iter().zip(&names.children) {
            self.clip_of(t, c, &at, n, clip);
        }
        self.close();
    }

    /// The bones of the skeleton under a prim during a clip, each relative to its parent.
    fn bone_motion(&mut self, t: &Tree<'_>, id: usize, at: &str, names: &Names, clip: &Clip) {
        let bones = t.prims[id].bones.unwrap_or(&[]);
        let tracks = BONE.map(|m| bones.iter().map(|b| t.bone_track(id, clip, b, m)).collect::<Vec<_>>());
        // What changes shares its times: Blender's importer reads all three at the times of one.
        let all = moments(clip, &tracks.iter().flatten().copied().flatten().collect::<Vec<_>>());
        let keys = t.key_tracks(id, clip);
        let shaped = moments(clip, &keys.iter().filter_map(|k| k.1).collect::<Vec<_>>());
        if all.is_empty() && shaped.is_empty() {
            return;
        }
        let [turns, places, sizes] = tracks.each_ref().map(|l| if l.iter().any(Option::is_some) { all.as_slice() } else { &[] });
        let curves = tracks.map(|l| l.into_iter().map(|k| k.map(|k| Curve::new(clip, k))).collect::<Vec<_>>());
        let value = |m: usize, b: usize, x: f64, rest: f64| curves[m][b].as_ref().map_or([rest; 3], |c| c.at(x));
        self.open(&format!("def SkelAnimation \"{}\"", names.motion), &[]);
        if !shaped.is_empty() {
            let curves: Vec<Option<Curve>> = keys.iter().map(|k| k.1.map(|t| Curve::new(clip, t))).collect();
            self.array("uniform token[] blendShapes", keys.iter().map(|k| quoted(&k.0)), &[]);
            self.samples("float[] blendShapeWeights", &shaped, |x| format!("[{}]", curves.iter().map(|c| num(c.as_ref().map_or(0.0, |c| c.at(x)[0]), 6)).collect::<Vec<_>>().join(",")));
        }
        if !all.is_empty() {
            self.bone_samples(bones, (turns, places, sizes), &value);
        }
        self.close();
        self.open(&format!("over \"{}\"", names.skeleton), &[]);
        self.line(&format!("rel skel:animationSource = <{at}/{}>", names.motion));
        self.close();
    }

    /// The samples of the bones: `value(kind, bone, time, rest)`, each kind with its times.
    fn bone_samples(&mut self, bones: &[Bone], (turns, places, sizes): (&[f64], &[f64], &[f64]), value: &dyn Fn(usize, usize, f64, f64) -> [f64; 3]) {
        let frames = self.frames(bones);
        let axes: Vec<[f64; 4]> = frames.iter().map(|f| mat3_to_quat(&std::array::from_fn(|i| f.map(|a| a.to_array()[i])))).collect();
        self.array("uniform token[] joints", joint_paths(bones).iter().map(|p| quoted(p)), &[]);
        let mut last: Vec<Option<[f64; 4]>> = vec![None; bones.len()];
        self.samples("quatf[] rotations", turns, |x| {
            let one = |(i, b): (usize, &Bone)| {
                let q = quat_mul(euler_quat(value(0, i, x, 0.0)), axes[i]);
                let q = b.parent.map_or(q, |p| quat_mul([-axes[p][0], -axes[p][1], -axes[p][2], axes[p][3]], q));
                let q = nearest_quat(last[i], q);
                last[i] = Some(q);
                quat(q)
            };
            format!("[{}]", bones.iter().enumerate().map(one).collect::<Vec<_>>().join(","))
        });
        self.samples("half3[] scales", sizes, |x| format!("[{}]", (0..bones.len()).map(|i| tuple(&value(2, i, x, 1.0), 4)).collect::<Vec<_>>().join(",")));
        self.samples("float3[] translations", places, |x| {
            let one = |(i, b): (usize, &Bone)| {
                let v = b.head - b.parent.map_or(Vec3::ZERO, |p| bones[p].head) + Vec3::from_array(value(1, i, x, 0.0));
                tuple(&b.parent.map_or(v, |p| Vec3::from_array(frames[p].map(|a| a.dot(v)))).to_array(), 7)
            };
            format!("[{}]", bones.iter().enumerate().map(one).collect::<Vec<_>>().join(","))
        });
    }

    /// An attribute with its value at every moment, or one value when it does not change.
    fn samples(&mut self, name: &str, times: &[f64], mut value: impl FnMut(f64) -> String) {
        if times.is_empty() {
            let v = value(0.0);
            return self.line(&format!("{name} = {v}"));
        }
        self.line(&format!("{name}.timeSamples = {{"));
        for &x in times {
            let v = value(x);
            let _ = writeln!(self.out, "{}: {v},", num(x * FRAMES, 5));
        }
        self.line("}");
    }

    /// Pick level `k` for the moving parts below a prim, so that one switch changes the whole asset.
    fn lead(&mut self, t: &Tree<'_>, id: usize, k: usize) {
        for (&c, n) in t.prims[id].children.iter().zip(&t.names(id).children) {
            if t.leveled(c) {
                let own = t.prims[c].levels.iter().rev().find(|l| l.0 <= k);
                let meta: Vec<String> = own.iter().map(|l| format!("variants = {{ string LOD = \"LOD{}\" }}", l.0)).collect();
                self.open(&format!("over \"{n}\""), &meta);
                self.lead(t, c, k);
                self.close();
            }
        }
    }

    /// The joint of a part, as Blender shows it: custom properties.
    fn joint(&mut self, j: &crate::rig::Joint, parent: Option<&str>) {
        self.line(&format!("custom string userProperties:marmor_joint_type = \"{}\"", j.kind.as_str()));
        if let Some(p) = parent {
            self.line(&format!("custom string userProperties:marmor_joint_parent = {}", quoted(p)));
        }
        if j.kind != crate::rig::JointKind::Fixed {
            self.line(&format!("custom double3 userProperties:marmor_joint_axis = {}", tuple(&j.axis.to_array(), 9)));
        }
        if let Some((lo, hi)) = j.limits {
            self.line(&format!("custom double2 userProperties:marmor_joint_limits = {}", tuple(&[lo, hi], 9)));
        }
    }

    /// The bones, each with its Y axis from head to tail as in Blender.
    fn skeleton(&mut self, bones: &[Bone], name: &str, frames: &[[Vec3; 3]]) {
        let matrix = |r: [Vec3; 3], t: Vec3| format!("({},{},{},{})", row(r[0], 0.0), row(r[1], 0.0), row(r[2], 0.0), row(t, 1.0));
        self.open(&format!("def Skeleton \"{name}\""), &["prepend apiSchemas = [\"SkelBindingAPI\"]".into()]);
        self.array("uniform matrix4d[] bindTransforms", bones.iter().zip(frames).map(|(b, f)| matrix(*f, b.head)), &[]);
        self.array("uniform token[] jointNames", bones.iter().map(|b| quoted(&b.name)), &[]);
        self.array("uniform token[] joints", joint_paths(bones).iter().map(|p| quoted(p)), &[]);
        let rest = bones.iter().zip(frames).map(|(b, f)| match b.parent {
            Some(p) => {
                let to = |v: Vec3| Vec3::new(v.dot(frames[p][0]), v.dot(frames[p][1]), v.dot(frames[p][2]));
                matrix(f.map(to), to(b.head - bones[p].head))
            }
            None => matrix(*f, b.head),
        });
        self.array("uniform matrix4d[] restTransforms", rest, &[]);
        self.close();
    }
}

fn row(v: Vec3, w: f64) -> String {
    tuple(&[v.x, v.y, v.z, w], 9)
}

/// USD writes the real part first.
fn quat(q: [f64; 4]) -> String {
    tuple(&[q[3], q[0], q[1], q[2]], 7)
}

/// Time codes per second.
const FRAMES: f64 = 24.0;

/// The seconds at which a layer needs the values of some tracks.
fn moments(clip: &Clip, tracks: &[&Track]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for t in tracks {
        let c = Curve::new(clip, t);
        let times = c.times(matches!(t.motion, Motion::Joint | Motion::Turn));
        if c.steps_only() {
            // USD goes straight from one sample to the next: a jump needs one just before it.
            out.extend(times.iter().skip(1).map(|x| x - crate::animation::MIN_STEP / 2.0));
        }
        out.extend(times);
    }
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    out
}

/// `hips/spine/neck` for every bone.
fn joint_paths(bones: &[Bone]) -> Vec<String> {
    let mut used = BTreeSet::new();
    let mut out: Vec<String> = Vec::new();
    for b in bones {
        let own = unique(&mut used, &b.name);
        out.push(match b.parent {
            Some(p) => format!("{}/{own}", out[p]),
            None => own,
        });
    }
    out
}

/// Primvar of the UV map `i`: `st`, `st1`, ...
fn uv_name(i: usize) -> String {
    if i == 0 { "st".into() } else { format!("st{i}") }
}

fn prototype_name(t: &Tree<'_>, k: usize) -> String {
    let mut used = BTreeSet::new();
    let names: Vec<String> = t.prototypes[..=k].iter().map(|p| unique(&mut used, p.0)).collect();
    names[k].clone()
}

fn extent(points: &[[f32; 3]]) -> String {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].fmin(p[k]);
            hi[k] = hi[k].fmax(p[k]);
        }
    }
    format!("float3[] extent = [{},{}]", point(lo), point(hi))
}

/// Write the parts as one USD layer. `folder` is where the images will be, relative to the layer.
pub fn write_scene(nodes: &[SceneExportNode<'_>], unit: Unit, rig: &BTreeMap<&str, NodeRig<'_>>, clips: &[Clip], sockets: &[crate::socket::Socket], folder: &str) -> Result<UsdFiles, String> {
    let t = tree(nodes, rig, sockets);
    if t.prims.is_empty() {
        return Err("the scene has no geometry to export to USD".into());
    }
    // Clips that move something in this file.
    let clips: Vec<Clip> = clips.iter().filter(|c| t.roots.iter().any(|&id| t.moves(id, std::slice::from_ref(c)))).cloned().collect();
    let mut w = Writer { clips: &clips, out: String::new(), depth: 0, folder, textures: Vec::new(), files: BTreeSet::new(), materials: Vec::new(), material_names: BTreeSet::new() };
    w.line("#usda 1.0");
    w.line("(");
    w.depth += 1;
    let mut clip_names = BTreeSet::new();
    let named: Vec<(String, &Clip)> = clips.iter().map(|c| (unique(&mut clip_names, &c.name), c)).collect();
    if named.is_empty() {
        w.line("customLayerData = { string creator = \"Marmor\" }");
    } else {
        w.line("customLayerData = {");
        w.depth += 1;
        w.line("string creator = \"Marmor\"");
        w.line("dictionary clips = {");
        w.depth += 1;
        for (n, c) in &named {
            w.line(&format!("dictionary {n} = {{ bool loop = {}; double seconds = {} }}", u8::from(c.looped), num(c.seconds(), 6)));
        }
        w.close();
        w.close();
    }
    w.line("defaultPrim = \"Root\"");
    if !clips.is_empty() {
        let end = clips.iter().fold(0.0, |a: f64, c| a.fmax(c.seconds()));
        w.line(&format!("endTimeCode = {}", num(end * FRAMES, 5)));
    }
    w.line(&format!("metersPerUnit = {}", unit.meters_per_unit()));
    if !clips.is_empty() {
        w.line("startTimeCode = 0");
        w.line(&format!("timeCodesPerSecond = {FRAMES}"));
    }
    w.line("upAxis = \"Z\"");
    w.depth -= 1;
    w.line(")");
    w.out.push('\n');
    let mut meta = vec!["kind = \"component\"".to_string()];
    if let Some((first, _)) = named.first() {
        meta.push(format!("variants = {{ string Clip = \"{first}\" }}"));
        meta.push("prepend variantSets = \"Clip\"".into());
    }
    w.open("def Xform \"Root\"", &meta);
    let mut used: BTreeSet<String> = ["Materials", "Prototypes"].map(String::from).into();
    let roots: Vec<String> = t.roots.iter().map(|&id| unique(&mut used, t.prims[id].name)).collect();
    for (&id, n) in t.roots.iter().zip(&roots) {
        w.prim(&t, id, ROOT, n, false)?;
    }
    if !t.prototypes.is_empty() {
        // Copies refer to these; a class is not shown itself.
        w.open("class \"Prototypes\"", &[]);
        for (k, (name, mesh)) in t.prototypes.iter().enumerate() {
            let n = prototype_name(&t, k);
            w.open(&format!("def Xform \"{n}\""), &[]);
            w.mesh(&Body { name, mesh, place: Trs::IDENTITY, collider: false }, &n, "", None)?;
            w.close();
        }
        w.close();
    }
    let materials = std::mem::take(&mut w.materials);
    if !materials.is_empty() {
        w.open("def Scope \"Materials\"", &[]);
        materials.iter().for_each(|m| w.write_material(m));
        w.close();
    }
    if !named.is_empty() {
        w.write_clips(&t, &roots, &named);
    }
    w.close();
    Ok(UsdFiles { layer: w.out, textures: w.textures })
}

/// One mesh as a layer of its own.
pub fn write_mesh(mesh: &PolyMesh, name: &str, unit: Unit, folder: &str) -> Result<UsdFiles, String> {
    let mesh = Arc::new(mesh.clone());
    let node = SceneExportNode { name, group: None, mesh: &mesh, trs: Trs::IDENTITY };
    write_scene(&[node], unit, &BTreeMap::new(), &[], &[], folder)
}

/// Folder of the images inside a `.usdz`.
const PACKED: &str = "textures";

/// A `.usdz`: a zip without compression, the layer first, every file at a multiple of 64 bytes.
pub fn package(name: &str, files: &UsdFiles) -> Vec<u8> {
    let layer = format!("{}.usda", ident(name));
    let mut list: Vec<(String, &[u8])> = vec![(layer, files.layer.as_bytes())];
    list.extend(files.textures.iter().map(|(n, t)| (format!("{PACKED}/{n}"), &t.bytes[..])));
    // 1 January 1980: a fixed date keeps the bytes the same.
    const DATE: u16 = (1 << 5) | 1;
    let (mut zip, mut central): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    let put16 = |v: &mut Vec<u8>, xs: &[u16]| xs.iter().for_each(|x| v.extend_from_slice(&x.to_le_bytes()));
    let put32 = |v: &mut Vec<u8>, xs: &[u32]| xs.iter().for_each(|x| v.extend_from_slice(&x.to_le_bytes()));
    for (name, data) in &list {
        let (at, crc, len) = (zip.len() as u32, crate::export::zip_crc32(data), data.len() as u32);
        // An extra field of at least 4 bytes fills up to the next multiple of 64.
        let bare = zip.len() + 30 + name.len();
        let pad = match (64 - bare % 64) % 64 {
            p @ 1..=3 => p + 64,
            p => p,
        };
        put32(&mut zip, &[0x0403_4B50]);
        put16(&mut zip, &[10, 0, 0, 0, DATE]);
        put32(&mut zip, &[crc, len, len]);
        put16(&mut zip, &[name.len() as u16, pad as u16]);
        zip.extend_from_slice(name.as_bytes());
        if pad > 0 {
            put16(&mut zip, &[0x1986, pad as u16 - 4]);
            zip.resize(zip.len() + pad - 4, 0);
        }
        zip.extend_from_slice(data);
        put32(&mut central, &[0x0201_4B50]);
        put16(&mut central, &[10, 10, 0, 0, 0, DATE]);
        put32(&mut central, &[crc, len, len]);
        put16(&mut central, &[name.len() as u16, 0, 0, 0, 0]);
        put32(&mut central, &[0, at]);
        central.extend_from_slice(name.as_bytes());
    }
    let start = zip.len() as u32;
    let count = list.len() as u16;
    zip.extend_from_slice(&central);
    put32(&mut zip, &[0x0605_4B50]);
    put16(&mut zip, &[0, 0, count, count]);
    put32(&mut zip, &[central.len() as u32, start]);
    put16(&mut zip, &[0]);
    zip
}

/// The bytes of a `.usda` or `.usdz`; `make` writes the layer for a folder of images.
pub fn to_bytes(ext: &str, name: &str, make: impl Fn(&str) -> Result<UsdFiles, String>) -> Result<Vec<u8>, String> {
    let files = make(PACKED)?;
    if ext == "usdz" {
        return Ok(package(name, &files));
    }
    if !files.textures.is_empty() {
        return Err("a .usda keeps its images in a folder beside it, which only the native program writes; use .usdz, which holds them".into());
    }
    Ok(files.layer.into_bytes())
}

/// Write a `.usdz`, or a `.usda` with its images in `<name>_textures` beside it. Returns the bytes written.
#[cfg(not(target_arch = "wasm32"))]
pub fn save(path: &Path, make: impl Fn(&str) -> Result<UsdFiles, String>) -> Result<usize, String> {
    let fail = |p: &Path, e: std::io::Error| format!("cannot write '{}': {e}", p.display());
    let stem = stem(path);
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("usdz")) {
        let bytes = package(&stem, &make(PACKED)?);
        std::fs::write(path, &bytes).map_err(|e| fail(path, e))?;
        return Ok(bytes.len());
    }
    let folder = format!("{}_textures", ident(&stem));
    let files = make(&folder)?;
    let dir = path.with_file_name(&folder);
    if !files.textures.is_empty() {
        std::fs::create_dir_all(&dir).map_err(|e| fail(&dir, e))?;
    }
    let mut size = files.layer.len();
    for (name, t) in &files.textures {
        let p = dir.join(name);
        std::fs::write(&p, &t.bytes).map_err(|e| fail(&p, e))?;
        size += t.bytes.len();
    }
    std::fs::write(path, &files.layer).map_err(|e| fail(path, e))?;
    Ok(size)
}

/// Name of the file without its extension.
pub fn stem(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string()
}

impl Scene {
    /// Every part and instance as a USD layer (see [`write_scene`]).
    pub fn usd_files(&self, folder: &str) -> Result<UsdFiles, String> {
        self.with_export_nodes(|nodes, rig| write_scene(nodes, self.unit, rig, &self.clips, &self.sockets, folder))
    }

    /// [`Self::usd_files`] as the bytes of a `.usda` or `.usdz`.
    pub fn export_usd_bytes(&self, ext: &str) -> Result<Vec<u8>, SceneError> {
        to_bytes(ext, "model", |f| self.usd_files(f)).map_err(SceneError::OpFailed)
    }
}
