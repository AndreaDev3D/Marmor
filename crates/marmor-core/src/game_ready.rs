//! `game_ready`: turn the scene's detailed parts into a game asset. Parts are simplified to a
//! triangle budget, share one texture set baked from the detailed originals, and get levels of
//! detail and a collision shape. The originals are only read.

use crate::bake::{self, ao, BakeOptions, MaskCache, UvMode};
use crate::cards;
use crate::decimate_collapse::{CollapseOpts, OtherShape};
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::render::{silhouette_mask, MeasuredCamera};
use crate::rig::JointKind;
use crate::scene::Scene;
use crate::timing;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collision {
    None,
    /// One convex hull of at most 64 corners.
    Convex,
    /// A hull per part.
    ConvexParts,
    Box,
}

impl Collision {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "convex" => Ok(Self::Convex),
            "convex_parts" | "parts" => Ok(Self::ConvexParts),
            "box" => Ok(Self::Box),
            o => Err(format!("unknown collision '{o}' (use \"convex\", \"convex_parts\", \"box\" or \"none\")")),
        }
    }
}

/// The engine an asset is for: it decides the names of the collision shapes, and what the usual
/// levels and shapes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    #[default]
    Any,
    Unity,
    Unreal,
    Godot,
    Three,
    Roblox,
}

impl Engine {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "any" => Ok(Self::Any),
            "unity" => Ok(Self::Unity),
            "unreal" | "ue" | "ue5" => Ok(Self::Unreal),
            "godot" => Ok(Self::Godot),
            "three" | "threejs" | "three.js" | "web" => Ok(Self::Three),
            "roblox" => Ok(Self::Roblox),
            o => Err(format!("unknown engine '{o}' (use \"unity\", \"unreal\", \"godot\", \"three\" or \"roblox\")")),
        }
    }

    /// Unreal (LOD groups, Nanite), Godot and Roblox make the lower levels themselves on import.
    pub fn usual_lods(self) -> Vec<f64> {
        match self {
            Self::Any | Self::Unity | Self::Three => vec![1.0, 0.5, 0.2],
            Self::Unreal | Self::Godot | Self::Roblox => vec![1.0],
        }
    }

    pub fn usual_collision(self) -> Collision {
        if self == Self::Roblox { Collision::None } else { Collision::Convex }
    }

    /// Does the engine want one mesh per hull, found by its name?
    fn names_hulls(self) -> bool {
        matches!(self, Self::Unreal | Self::Godot)
    }

    /// A part without the effects that the engine's importer leaves out and whose pictures would only
    /// take memory there: Unity's glTFast knows no sheen.
    fn dress(self, m: &Arc<PolyMesh>) -> Arc<PolyMesh> {
        let soft = |x: &crate::mesh::Material| x.maps.as_ref().is_some_and(|p| p.finish.has_sheen() || p.sheen_map.is_some());
        if self != Self::Unity || !m.materials.iter().any(soft) {
            return Arc::clone(m);
        }
        let mut out = PolyMesh::clone(m);
        for maps in out.materials.iter_mut().filter_map(|x| x.maps.as_mut()).map(Arc::make_mut) {
            (maps.finish.sheen, maps.finish.sheen_roughness, maps.sheen_map) = ([0.0; 3], 0.0, None);
        }
        Arc::new(out)
    }

    /// The name of hull `k` of `n`.
    fn hull_name(self, asset: &str, k: usize, n: usize) -> String {
        match self {
            Self::Unreal => format!("UCX_{asset}_LOD0_{:02}", k + 1),
            Self::Godot if n == 1 => format!("{asset}_convcolonly"),
            Self::Godot => format!("{asset}_{}_convcolonly", k + 1),
            _ => format!("{asset}_collision"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GameOptions {
    pub name: String,
    pub engine: Engine,
    pub target_tris: usize,
    /// Share of the budget per level; the first is LOD0.
    pub lods: Vec<f64>,
    pub collision: Collision,
    /// About the most triangles the collision shape may have (`None`: 60 for each part, 124 for one
    /// hull). Where there are too many parts for it, neighbours share a hull.
    pub collision_tris: Option<usize>,
    /// Leave out parts no ray from outside reaches.
    pub remove_hidden: bool,
    pub keep_source: bool,
    /// Parts on a `fixed` joint become one mesh with the part that carries them.
    pub join_fixed: bool,
    pub bake: BakeOptions,
    /// Surfaces on shared sheets get one occlusion map for the whole asset on a second UV set.
    pub ao_map: bool,
    /// Its side in pixels at full detail (`None`: from the size of the surface).
    pub ao_map_size: Option<usize>,
    pub ao_strength: f32,
    /// How many times more triangles the parts in `bake.focus` get than their size asks for (1: as
    /// the others). They keep it on every level.
    pub focus_tris: f64,
    /// Small parts that only the first `near_levels` levels show: thorns, screws, berries. `*` stands
    /// for any letters. Their triangles go to the other parts on the far levels.
    pub near_only: Vec<String>,
    pub near_levels: usize,
    /// Pieces with a mesh and textures of their own. Parts in none of them form the asset's main mesh.
    pub groups: Vec<Group>,
    /// `(part, calm part)`: the levels of the first are made from the second, which has the same
    /// shape without what belongs into the textures alone (cracks, grooves, pores).
    pub stand_ins: Vec<(String, String)>,
}

/// A piece of an asset that an engine can hide, swap or give another shader: a helmet, a head with
/// its shape keys. It hangs on the same skeleton as the rest.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    /// The names of its parts; `*` stands for any letters.
    pub parts: Vec<String>,
    /// Side of its textures (`None`: as the asset's).
    pub texture_size: Option<usize>,
    /// Its share of the triangles (`None`: by size and detail, as for parts without a group).
    pub share: Option<f64>,
}

impl Group {
    fn takes(&self, part: &str) -> bool {
        self.parts.iter().any(|p| fits(p, part))
    }
}

/// Does a name fit a pattern in which `*` stands for any letters?
pub fn fits(pattern: &str, name: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else { return pattern == name };
    let Some(mut left) = name.strip_prefix(first) else { return false };
    let mut rest = rest.split('*').peekable();
    while let Some(word) = rest.next() {
        if rest.peek().is_none() {
            return left.ends_with(word);
        }
        let Some(at) = left.find(word) else { return false };
        left = &left[at + word.len()..];
    }
    true
}

/// Does the part hang, over fixed joints only, on a part that does not move?
fn stands_still(scene: &Scene, part: &str) -> bool {
    let mut n = part.to_string();
    for _ in 0..scene.part_rigs().len() + 1 {
        let Some(rig) = scene.part_rig(&n) else { return true };
        let (Some(j), Some(p)) = (rig.joint, &rig.parent) else { return false };
        if j.kind != JointKind::Fixed || scene.get_part(p).is_err() {
            return false;
        }
        n.clone_from(p);
    }
    false
}

/// Each moving part that hangs on another one by fixed joints only, with the part that carries it.
/// Parts with bones and those of another group stay on their own.
fn carriers(scene: &Scene, o: &GameOptions, moving: &[Named]) -> Vec<(String, String)> {
    let mesh = |n: &str| moving.iter().find(|m| m.0 == n).map(|m| &m.1);
    let found = moving.iter().filter(|(_, m)| crate::attributes::bones(m).is_empty()).filter_map(|(n, _)| {
        let mut at = n.as_str();
        for _ in 0..moving.len() {
            let Some(rig) = scene.part_rig(at) else { break };
            let (Some(j), Some(p)) = (rig.joint, rig.parent.as_deref()) else { break };
            if j.kind != JointKind::Fixed || home(&o.groups, p) != home(&o.groups, n) || mesh(p).is_none_or(|m| !crate::attributes::bones(m).is_empty()) {
                break;
            }
            at = p;
        }
        (at != n).then(|| (n.clone(), at.to_string()))
    });
    found.collect()
}

/// One mesh out of a moving part and what is bolted to it.
fn bolted(parts: &[&PolyMesh]) -> Result<PolyMesh, String> {
    let mut all = PolyMesh::new();
    for m in parts {
        all.smooth_angle_deg = m.smooth_angle_deg;
        all.weighted_normals = m.weighted_normals;
        all.append_mesh(m);
    }
    ao::carry_second_set(&mut all, parts);
    crate::shape_keys::join(&mut all, parts)?;
    Ok(all)
}

/// One mesh per level of the asset: the main one, or that of a group.
struct Piece<'a> {
    /// The name of its meshes and textures, without the level.
    name: String,
    group: Option<&'a Group>,
    /// Its parts by index, those that stand still first.
    parts: Vec<usize>,
    still: usize,
    diag: f64,
    /// Side of its occlusion map, once made.
    ao_side: usize,
}

/// The number of the group a part belongs to: 0 for the main mesh, else one more than its place.
fn home(groups: &[Group], part: &str) -> usize {
    groups.iter().position(|g| g.takes(part)).map_or(0, |i| i + 1)
}

fn check_groups(o: &GameOptions, names: &[String], opaque: &[&str], cards: &[cards::Set]) -> Result<(), String> {
    let mut shares = 0.0;
    for (i, g) in o.groups.iter().enumerate() {
        let level = g.name.strip_prefix("LOD").is_some_and(|k| k.bytes().all(|b| b.is_ascii_digit()));
        if g.name.is_empty() || level || g.name == "collision" || !g.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(format!("groups: '{}' cannot name a group; use letters, digits and _, such as \"head\" (it becomes {}_head_LOD0)", g.name, o.name));
        }
        if o.groups[..i].iter().any(|h| h.name == g.name) {
            return Err(format!("groups: there are two groups '{}'; give one the parts of both", g.name));
        }
        if let Some(p) = g.parts.iter().find(|p| !names.iter().any(|n| fits(p, n))) {
            return Err(format!("groups: no part fits '{p}' of group '{}' (parts: {})", g.name, names.join(", ")));
        }
        if opaque.iter().any(|n| home(&o.groups, n) == i + 1) {
            shares += g.share.unwrap_or(0.0);
        } else if !cards.iter().any(|s| home(&o.groups, &s.parts[0]) == i + 1) {
            return Err(format!("groups: no part is left for '{}': a part goes to the first group it fits, and a see-through part that is no set of cards keeps a mesh of its own", g.name));
        }
    }
    let rest = opaque.iter().any(|n| home(&o.groups, n).checked_sub(1).is_none_or(|i| o.groups[i].share.is_none()));
    if shares > 1.0 + 1e-9 || (rest && shares > 1.0 - 1e-9) {
        return Err(format!("groups: the shares add up to {shares:.2}, which leaves nothing for the other parts"));
    }
    Ok(())
}

/// Shading angle of the levels of a soft body (skin, bark, cloth): a limb of six sides is round.
const SOFT_DEG: f64 = 80.0;

/// A body without edges of its own: hardly any of its edges are sharper than it is shaded.
fn is_soft(m: &PolyMesh) -> bool {
    let Some(angle) = m.smooth_angle_deg else { return false };
    if m.faces.len() < 2000 {
        return false;
    }
    let sharp = angle.fmax(40.0).to_radians().fcos();
    let normal: Vec<Vec3> = (0..m.faces.len()).map(|f| m.face_normal(f)).collect();
    let (mut all, mut hard) = (0.0, 0.0);
    for (e, f, g, _) in crate::marks::edge_face_pairs(m) {
        let long = (m.verts[e.0] - m.verts[e.1]).len();
        all += long;
        if normal[f].dot(normal[g]) < sharp {
            hard += long;
        }
    }
    hard < 0.03 * all
}

/// Fewest triangles a part is reduced to.
const MIN_PART_TRIS: usize = 12;

fn tri_count(m: &PolyMesh) -> usize {
    m.faces.iter().map(|f| f.verts.len().saturating_sub(2)).sum()
}

/// Share `budget` triangles among parts: big and detailed parts get more, none more than it has.
fn share_budget(parts: &[(usize, f64)], budget: usize) -> Vec<usize> {
    let mut out: Vec<usize> = parts.iter().map(|p| p.0.min(MIN_PART_TRIS)).collect();
    let weight: Vec<f64> = parts.iter().map(|p| (p.0 as f64 * p.1).sqrt()).collect();
    // Parts that reach their full count leave the rest to the others.
    let mut open: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].0 > MIN_PART_TRIS).collect();
    loop {
        let used: usize = (0..parts.len()).filter(|i| !open.contains(i)).map(|i| out[i]).sum();
        let left = budget.saturating_sub(used) as f64;
        let total: f64 = open.iter().map(|&i| weight[i]).sum();
        let full: Vec<usize> = open.iter().copied().filter(|&i| left * weight[i] / total.fmax(1e-300) >= parts[i].0 as f64).collect();
        if full.is_empty() {
            for &i in &open {
                out[i] = ((left * weight[i] / total.fmax(1e-300)) as usize).max(MIN_PART_TRIS);
            }
            return out;
        }
        full.iter().for_each(|&i| out[i] = parts[i].0);
        open.retain(|i| !full.contains(i));
    }
}

/// [`share_budget`] with the groups that ask for a share of their own served first.
fn budgets(sizes: &[(usize, f64)], pieces: &[Piece<'_>], budget: usize) -> Vec<usize> {
    let mut out = vec![0; sizes.len()];
    let mut left = budget;
    let mut serve = |ids: &[usize], budget: usize| -> usize {
        let of: Vec<(usize, f64)> = ids.iter().map(|&i| sizes[i]).collect();
        let got = share_budget(&of, budget);
        ids.iter().zip(&got).for_each(|(&i, n)| out[i] = *n);
        got.iter().sum()
    };
    let mut open: Vec<usize> = Vec::new();
    for p in pieces {
        match p.group.and_then(|g| g.share) {
            Some(s) => left = left.saturating_sub(serve(&p.parts, (budget as f64 * s).round() as usize)),
            None => open.extend(&p.parts),
        }
    }
    open.sort_unstable();
    serve(&open, left);
    out
}

/// Is a simplified part still the same thing? A wall of a few triangles has nothing to spare: one
/// more collapse folds it into a wedge, which the outline of the whole model can hide.
fn keeps_shape(volume: f64, new_volume: f64, m: &PolyMesh, out: &PolyMesh) -> bool {
    let (a, b) = (m.aabb(), out.aabb());
    let room = a.size().len() * 0.05;
    (new_volume - volume).abs() <= volume.abs() * 0.2 && (a.min - b.min).len() <= room && (a.max - b.max).len() <= room
}

/// Simplify to about `target` triangles; a collapse that would open the part or lose its shape is
/// tried again with more triangles, and the original is kept when none works. One that makes the part
/// pass through itself is tried again up to two and a half times the target, on a `far` level only
/// up to a quarter more, then taken as it is (second answer: true).
/// `poses`: the other shapes it takes, which it must hold up in too. A part with
/// [`PolyMesh::own_uvs`] keeps its UVs, and its seams where they are; where those hold more
/// triangles than the budget, the mark is gone and the UVs with it.
fn simplify(m: &PolyMesh, target: usize, poses: &[OtherShape], far: bool, op: u32) -> (PolyMesh, bool) {
    let tri = m.triangulated();
    let n = tri.faces.len();
    if target >= n {
        return (tri, false);
    }
    let mut want = target.max(4);
    let volume = tri.signed_volume();
    let mut crossing: Option<PolyMesh> = None;
    let mut keep_uvs = m.own_uvs;
    // `attr("detail", expr=)`: how many times smaller than elsewhere the triangles stay.
    let detail = crate::attributes::point_weights(m, "detail").filter(|d| d.len() == tri.verts.len());
    let most = if far { target * 5 / 4 } else { target * 5 / 2 };
    while want < n && (crossing.is_none() || want <= most) {
        let ratio = (want as f64 / n as f64).clamp(0.05, 1.0);
        let how = CollapseOpts { ratio, target_faces: Some(want), weights: None, symmetry: None, triangulate: true, edges: None, poses, keep_uvs, detail: detail.as_deref() };
        if let Ok(mut out) = crate::decimate_qem::decimate_blender(&tri, &how, op) {
            if keep_uvs && out.faces.len() > want * 5 / 4 {
                // The seams leave too little to take away. The budget comes first: read the UVs off
                // the original afterwards, as well as that goes.
                keep_uvs = false;
                continue;
            }
            out.surface = m.surface;
            let sound = {
                let i = crate::invariants::MeshInvariants::compute(&out);
                i.nan_verts == 0 && i.non_manifold_edges == 0 && (m.surface || (i.watertight && i.signed_volume > 0.0 && keeps_shape(volume, i.signed_volume, m, &out)))
            };
            if sound && out.faces.len() >= 4 {
                let clean = |p: &PolyMesh| !crate::boolean::has_self_intersections(p);
                if m.surface || clean(&out) || (crossing.is_none() && !clean(&tri)) {
                    return (out, false);
                }
                crossing.get_or_insert(out);
            }
        }
        want = want * 6 / 5 + 2;
    }
    crossing.map_or((tri, false), |c| (c, true))
}

/// The calm shapes that stand in for the parts `names` when their levels are made.
fn stand_ins(scene: &Scene, o: &GameOptions, names: &[&str], source: &[&PolyMesh], shapes: &[Vec<OtherShape>]) -> Result<Vec<Option<PolyMesh>>, String> {
    let mut out = vec![None; names.len()];
    for (part, calm) in &o.stand_ins {
        let Some(i) = names.iter().position(|n| n == part) else {
            return Err(format!("stand_in: '{part}' is not one of the baked parts ({})", names.join(", ")));
        };
        if out[i].is_some() {
            return Err(format!("stand_in: '{part}' has two stand-ins; give it one"));
        }
        let mut m = PolyMesh::clone(scene.get_part(calm).map_err(|e| format!("stand_in: {e}"))?);
        if !shapes[i].is_empty() {
            return Err(format!("stand_in: '{part}' has bones, shape keys or a clip that changes its shape, and '{calm}' does not follow them; leave it out"));
        }
        if m.surface != source[i].surface {
            return Err(format!("stand_in: '{part}' and '{calm}' must both be closed or both be open"));
        }
        let (a, b) = (source[i].aabb(), m.aabb());
        let room = a.size().len() * 0.1;
        if (a.min - b.min).len() > room || (a.max - b.max).len() > room {
            return Err(format!("stand_in: '{calm}' must lie where '{part}' lies and be about as large; their bounds differ by more than a tenth"));
        }
        // It wears what the part wears: the bake reads the textures off the part.
        m.materials.clone_from(&source[i].materials);
        let last = m.materials.len().saturating_sub(1);
        m.faces.iter_mut().filter(|f| f.mat_id as usize > last).for_each(|f| f.mat_id = 0);
        m.own_uvs = false;
        out[i] = Some(m);
    }
    Ok(out)
}

/// The part with every joint bent by 45 degrees, once each way across the bone, turning to and fro
/// along a limb: a simplified elbow must keep the edges it bends at, whoever animates it later.
fn bends(m: &PolyMesh) -> Vec<OtherShape> {
    let bones = crate::attributes::bones(m);
    let mut sign = vec![1.0; bones.len()];
    for (i, b) in bones.iter().enumerate() {
        sign[i] = b.parent.map_or(1.0, |p| -sign[p]);
    }
    let bent = |way: usize| {
        let turns: Vec<(String, Vec3)> = bones
            .iter()
            .zip(&sign)
            .filter(|(b, _)| b.parent.is_some())
            .map(|(b, s)| {
                let d = b.tail - b.head;
                let mut across = [(d.x.abs(), Vec3::X), (d.y.abs(), Vec3::Y), (d.z.abs(), Vec3::Z)];
                across.sort_by(|a, b| a.0.total_cmp(&b.0));
                (b.name.clone(), across[way].1 * (45.0 * s))
            })
            .collect();
        crate::armature::pose(m, &turns).ok()
    };
    if bones.len() < 2 {
        return Vec::new();
    }
    [0, 1].into_iter().filter_map(bent).filter(|p| p.verts.len() == m.verts.len()).map(|p| OtherShape { by: way_there(m, &p), firm: false }).collect()
}

fn way_there(m: &PolyMesh, there: &PolyMesh) -> Vec<Vec3> {
    there.verts.iter().zip(&m.verts).map(|(a, b)| *a - *b).collect()
}

/// The shapes each part takes: its shape keys at full, and when it has bones its bent joints and
/// some moments of the clips.
fn shapes_taken(scene: &Scene, names: &[&str], parts: &[&PolyMesh]) -> Vec<Vec<OtherShape>> {
    let firm = |by| OtherShape { by, firm: true };
    let mut out: Vec<Vec<OtherShape>> = parts.iter().map(|m| crate::shape_keys::full_shapes(m).into_iter().map(firm).chain(bends(m)).collect()).collect();
    if parts.iter().any(|m| !crate::attributes::bones(m).is_empty()) {
        let moments: Vec<_> = scene.clips.iter().flat_map(|c| [0.25, 0.5, 0.75].map(|k| (c, c.seconds() * k))).collect();
        for (c, t) in moments.iter().step_by(moments.len().div_ceil(8).max(1)) {
            let there = scene.posed(c, *t);
            for ((name, m), out) in names.iter().zip(parts).zip(&mut out) {
                let Ok(p) = there.get_part(name) else { continue };
                if !crate::attributes::bones(m).is_empty() && p.verts != m.verts {
                    out.push(firm(way_there(m, p)));
                }
            }
        }
    }
    out
}

/// Can any of the part be seen from outside? Rays start on the surface and must leave the scene.
fn visible(m: &PolyMesh, all: &crate::bvh::TriBvh, diag: f64) -> bool {
    let tris = m.triangulated();
    let step = (tris.faces.len() / 400).max(1);
    let found = bake::parallel(tris.faces.len().div_ceil(step), |i| {
        let f = &tris.faces[i * step];
        let c = (tris.verts[f.verts[0]] + tris.verts[f.verts[1]] + tris.verts[f.verts[2]]) * (1.0 / 3.0);
        let n = tris.face_normal(i * step);
        crate::geomask::occlusion(all, c, n, diag * 1000.0, 48, 0.37) < 0.999
    });
    found.contains(&true)
}

/// A convex hull with at most `corners` corners: the outermost points along even directions.
fn small_hull(points: &[Vec3], corners: usize, op: u32) -> Result<PolyMesh, String> {
    let mut picked: Vec<usize> = Vec::new();
    for i in 0..corners {
        // Fibonacci sphere, plus the axes so flat boxes keep their faces.
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / corners as f64;
        let r = (1.0 - z * z).fmax(0.0).sqrt();
        let (s, c) = (i as f64 * 2.399_963_229_728_653).fsin_cos();
        let d = Vec3::new(r * c, r * s, z);
        let best = (0..points.len()).fold(0, |b, k| if points[k].dot(d) > points[b].dot(d) + 1e-12 { k } else { b });
        if !picked.contains(&best) {
            picked.push(best);
        }
    }
    let pts: Vec<Vec3> = picked.iter().map(|&i| points[i]).collect();
    crate::hull::convex_hull_points(&pts, op).or_else(|_| crate::hull::convex_hull_points(points, op)).map(|m| m.triangulated())
}

/// Join the hulls whose common hull adds the least room, until `most` are left.
fn fewer_hulls(hulls: Vec<PolyMesh>, most: usize, op: u32) -> Result<Vec<PolyMesh>, String> {
    // With many parts the first joins go by their boxes, which is quick.
    const FEW: usize = 80;
    let most = most.max(1);
    let mut sets: Vec<Vec<Vec3>> = hulls.into_iter().map(|h| h.verts).collect();
    let both = |sets: &[Vec<Vec3>], i: usize, j: usize| [&sets[i][..], &sets[j][..]].concat();
    let joined = |sets: &[Vec<Vec3>], i: usize, j: usize| small_hull(&both(sets, i, j), 32, op).map_or_else(|_| both(sets, i, j), |h| h.verts);
    // Of each set the cheapest one before it: `cost(i, j)` for `j < i`, and `j`.
    let cheapest = |left: &[usize], i: usize, cost: &dyn Fn(usize, usize) -> f64| left.iter().take_while(|&&j| j < i).map(|&j| (cost(i, j), j)).min_by(|a, b| a.0.total_cmp(&b.0));
    let first = |left: &[usize], best: &[Option<(f64, usize)>]| left.iter().filter_map(|&i| best[i].map(|b| (b.0, i, b.1))).min_by(|a, b| a.0.total_cmp(&b.0));
    if sets.len() > most.max(FEW) {
        let boxed = |p: &[Vec3]| p.iter().fold(Aabb::empty(), |mut b, v| { b.include(*v); b });
        let room = |b: &Aabb| { let s = b.size(); s.x * s.y * s.z };
        let mut boxes: Vec<Aabb> = sets.iter().map(|p| boxed(p)).collect();
        let cost = |boxes: &[Aabb], i: usize, j: usize| {
            let (a, b) = (&boxes[i], &boxes[j]);
            let mut c = *a;
            c.include(b.min);
            c.include(b.max);
            room(&c) - room(a) - room(b)
        };
        let mut left: Vec<usize> = (0..sets.len()).collect();
        let mut best: Vec<Option<(f64, usize)>> = left.iter().map(|&i| cheapest(&left, i, &|i, j| cost(&boxes, i, j))).collect();
        while left.len() > most.max(FEW) {
            let Some((_, i, j)) = first(&left, &best) else { break };
            sets[j] = joined(&sets, i, j);
            boxes[j] = boxed(&sets[j]);
            left.retain(|&k| k != i);
            for &k in left.iter().filter(|&&k| k >= j) {
                let old = best[k];
                let new = if k == j { None } else { Some((cost(&boxes, k, j), j)) };
                best[k] = match (old, new) {
                    // The one it had is another now, or gone.
                    (Some((_, w)), Some(_)) if w == i || w == j => cheapest(&left, k, &|i, j| cost(&boxes, i, j)),
                    (Some(o), Some(n)) => Some(if n.0.total_cmp(&o.0).then(n.1.cmp(&o.1)).is_lt() { n } else { o }),
                    _ => cheapest(&left, k, &|i, j| cost(&boxes, i, j)),
                };
            }
        }
        sets = left.into_iter().map(|i| std::mem::take(&mut sets[i])).collect();
    }
    if sets.len() > most {
        let room = |p: &[Vec3]| small_hull(p, 32, op).map_or(0.0, |h| h.signed_volume().abs());
        let n = sets.len();
        let mut own: Vec<f64> = bake::parallel(n, |i| room(&sets[i]));
        let mut more: Vec<Vec<f64>> = bake::parallel(n, |i| (0..i).map(|j| room(&both(&sets, i, j)) - own[i] - own[j]).collect());
        let mut left: Vec<usize> = (0..n).collect();
        while left.len() > most {
            let best: Vec<Option<(f64, usize)>> = (0..n).map(|i| cheapest(&left, i, &|i, j| more[i][j])).collect();
            let Some((_, i, j)) = first(&left, &best) else { break };
            sets[j] = joined(&sets, i, j);
            own[j] = room(&sets[j]);
            left.retain(|&k| k != i);
            let new = bake::parallel(left.len(), |k| if left[k] == j { 0.0 } else { room(&both(&sets, left[k], j)) - own[left[k]] - own[j] });
            for (&k, new) in left.iter().zip(new).filter(|x| *x.0 != j) {
                more[k.max(j)][k.min(j)] = new;
            }
        }
        sets = left.into_iter().map(|i| std::mem::take(&mut sets[i])).collect();
    }
    sets.iter().map(|p| small_hull(p, 32, op)).collect()
}

fn box_mesh(b: &Aabb, op: u32) -> Result<PolyMesh, String> {
    let c: Vec<Vec3> = (0..8).map(|i| Vec3::new(if i & 1 == 0 { b.min.x } else { b.max.x }, if i & 2 == 0 { b.min.y } else { b.max.y }, if i & 4 == 0 { b.min.z } else { b.max.z })).collect();
    crate::hull::convex_hull_points(&c, op).map(|m| m.triangulated())
}

/// Smallest silhouette agreement (IoU) between two models over front, side, top and iso.
fn silhouette_match(a: &PolyMesh, b: &PolyMesh) -> Result<f64, String> {
    let bb = a.aabb();
    let px = 256.0;
    let scale = px * 0.9 / bb.size().len().fmax(1e-12);
    let mut worst = 1.0f64;
    for view in ["front", "right", "top", "iso"] {
        // "iso" is a preview angle, not a measured view: look from the front right, slightly above.
        let (right, up) = if view == "iso" {
            let right = Vec3::new(1.0, 1.0, 0.0).normalized();
            (right, (Vec3::Z - Vec3::new(1.0, -1.0, 0.0) * 0.5).normalized())
        } else {
            crate::render::view_axes(view)?
        };
        let c = bb.center();
        let cam = MeasuredCamera { right, up, origin_px: [px * 0.5 - c.dot(right) * scale, px * 0.5 + c.dot(up) * scale], px_per_unit: [scale, scale], width: px as usize, height: px as usize };
        let (x, y) = (silhouette_mask(a, &cam), silhouette_mask(b, &cam));
        let both = x.iter().zip(&y).filter(|(p, q)| **p != 0 && **q != 0).count();
        let any = x.iter().zip(&y).filter(|(p, q)| **p != 0 || **q != 0).count();
        worst = worst.fmin(both as f64 / any.max(1) as f64);
    }
    Ok(worst)
}

/// Materials in use, each of which an engine draws on its own.
fn materials_used(m: &PolyMesh) -> usize {
    m.faces.iter().map(|f| f.mat_id).collect::<std::collections::BTreeSet<_>>().len()
}

type Named = (String, Arc<PolyMesh>);

/// A part as it stands in a pose; `None` at rest.
fn stands(pose: &Option<Scene>, name: &str) -> Option<Arc<PolyMesh>> {
    pose.as_ref()?.get_part(name).ok().map(Arc::clone)
}

/// Paint on glass becomes a picture before the levels are made, for each group its own. Returns a
/// line for the log and the size of the images.
fn paint_on_glass(scene: &mut Scene, names: &[String], o: &GameOptions, diag: f64, poses: &[Option<Scene>], fixed: &mut [Named], moving: &mut [Named]) -> Result<(String, f64), String> {
    let (mut said, mut images) = (Vec::new(), std::collections::BTreeMap::new());
    for g in 0..=o.groups.len() {
        let of = |g: usize| -> Vec<Named> { names.iter().filter(|n| home(&o.groups, n) == g).filter_map(|n| Some((n.clone(), o.engine.dress(scene.get_part(n).ok()?)))).collect() };
        let own = of(g);
        let painted: Vec<bool> = own.iter().map(|(_, m)| bake::has_painted_glass(m)).collect();
        if !painted.contains(&true) {
            continue;
        }
        // As for the opaque parts: the main mesh shades the groups, and they shade only themselves.
        let beside = if g == 0 { Vec::new() } else { of(0) };
        let group = g.checked_sub(1).map(|i| &o.groups[i]);
        let mut b = o.bake.clone();
        b.name = group.map_or_else(|| o.name.clone(), |g| format!("{}_{}", o.name, g.name));
        if let Some(s) = group.and_then(|g| g.texture_size) {
            (b.resolution, b.grow) = if b.grow > 0 { (s.min(bake::DRAFT_SIDE), s) } else { (s, 0) };
        }
        let list: Vec<&str> = own.iter().map(|p| p.0.as_str()).collect();
        b.focus.retain(|f| list.iter().any(|n| fits(f, n)));
        b.focus_on(&list)?;
        if !b.ao_alone.is_empty() {
            b.circles = own.iter().chain(&beside).map(|p| b.circle(&p.0)).collect();
        }
        if !o.groups.is_empty() {
            b.ao_distance.get_or_insert(diag * 0.2);
        }
        let posed: Vec<Vec<Arc<PolyMesh>>> = poses.iter().map(|s| own.iter().chain(&beside).filter_map(|p| stands(s, &p.0)).collect()).collect();
        let posed: Vec<Vec<&PolyMesh>> = posed.iter().map(|p| p.iter().map(|m| &**m).collect()).collect();
        let refs = |v: &[Named]| -> Vec<Arc<PolyMesh>> { v.iter().map(|p| Arc::clone(&p.1)).collect() };
        let (targets, context) = (refs(&own), refs(&beside));
        let out = bake::glass(&targets.iter().map(|m| &**m).collect::<Vec<_>>(), &context.iter().map(|m| &**m).collect::<Vec<_>>(), &posed, &b, &mut MaskCache::default())?;
        let Some(out) = out else { continue };
        let on: Vec<&str> = list.iter().zip(&painted).filter(|p| *p.1).map(|p| *p.0).collect();
        said.push(format!("{} px for {}", out.report.glass.iter().map(|g| format!("{0}x{0}", g.0)).collect::<Vec<_>>().join(" and "), on.join(", ")));
        for (((n, _), m), _) in own.iter().zip(out.meshes).zip(&painted).filter(|p| *p.1) {
            for t in m.materials.iter().filter(|x| bake::is_see_through(x)).filter_map(|x| x.maps.as_ref()).flat_map(|x| x.textures()) {
                images.insert(t.key(), t.size().map_or(0, |s| s.0 * s.1 * 4));
            }
            match fixed.iter_mut().chain(moving.iter_mut()).find(|p| p.0 == *n) {
                Some(p) => p.1 = Arc::new(m),
                None => scene.redress_part(n, m).map_err(|e| e.to_string())?,
            }
        }
    }
    let line = if said.is_empty() { String::new() } else { format!("; paint on see-through parts, with its opacity: {}", said.join("; ")) };
    Ok((line, images.values().sum::<usize>() as f64 * 4.0 / 3.0))
}

/// Build the asset in `scene`. Returns the names of the new parts and a short report.
pub fn game_ready(scene: &mut Scene, names: &[String], o: &GameOptions) -> Result<(Vec<String>, String), String> {
    if !(50..=2_000_000).contains(&o.target_tris) {
        return Err(format!("target_tris must be between 50 and 2000000 (got {})", o.target_tris));
    }
    if o.lods.is_empty() || o.lods.len() > 6 || o.lods.iter().any(|l| !(*l > 0.0 && *l <= 1.0)) || o.lods.windows(2).any(|w| w[1] >= w[0]) {
        return Err("lods must be 1 to 6 falling shares of the budget, e.g. [1.0, 0.5, 0.2]".into());
    }
    if scene.total_instance_count() > 0 {
        return Err("instances (inst) are not supported yet; use array(..., union=false) or separate parts".into());
    }
    let mut names: Vec<String> = if names.is_empty() { scene.part_names() } else { names.to_vec() };
    // A stand-in lends its shape only.
    names.retain(|n| !o.stand_ins.iter().any(|s| s.1 == *n));
    if o.join_fixed && o.keep_source {
        return Err("join_fixed=true makes one mesh of parts that keep_source=true wants to keep; use one of them".into());
    }
    // Glass keeps its own mesh and material; parts on a joint stay separate so they can move.
    let (mut fixed, mut moving, mut clear) = (Vec::new(), Vec::new(), Vec::new());
    for n in &names {
        let own = Arc::clone(scene.get_part(n).map_err(|e| e.to_string())?);
        let m = o.engine.dress(&own);
        let see = m.materials.iter().any(bake::is_see_through) && m.faces.iter().all(|f| m.materials.get(f.mat_id as usize).is_some_and(bake::is_see_through));
        if see {
            if !o.keep_source && !Arc::ptr_eq(&own, &m) {
                scene.redress_part(n, PolyMesh::clone(&m)).map_err(|e| e.to_string())?;
            }
            clear.push(n.clone());
        } else if scene.part_rig(n).is_some() && !(o.join_fixed && stands_still(scene, n)) {
            moving.push((n.clone(), m));
        } else {
            fixed.push((n.clone(), m));
        }
    }
    let mut whole = PolyMesh::new();
    fixed.iter().chain(&moving).for_each(|(_, m)| whole.append_mesh(m));
    if whole.faces.is_empty() {
        return Err("there is no opaque part to build an asset from".into());
    }
    o.bake.check_alone(&names.iter().map(String::as_str).collect::<Vec<_>>())?;
    let diag = whole.aabb().size().len();
    let poses = scene.in_poses(&o.bake.ao_pose)?;
    let (glass_line, glass_bytes) = paint_on_glass(scene, &names, o, diag, &poses, &mut fixed, &mut moving)?;
    // Hair and leaves of one piece: a mesh for each level instead of one for each part.
    let mut sets: Vec<cards::Set> = Vec::new();
    let glass: Vec<(String, Arc<PolyMesh>)> = clear.iter().filter(|n| scene.part_rig(n).is_none()).filter_map(|n| Some((n.clone(), o.engine.dress(scene.get_part(n).ok()?)))).collect();
    let mut taken: Vec<String> = std::iter::once(o.name.clone()).chain(o.groups.iter().map(|g| format!("{}_{}", o.name, g.name))).chain(names.iter().cloned()).collect();
    for (g, group) in std::iter::once(None).chain(o.groups.iter().map(Some)).enumerate().take(if o.groups.is_empty() { 0 } else { usize::MAX }) {
        let own: Vec<(&str, &PolyMesh)> = glass.iter().filter(|p| home(&o.groups, &p.0) == g).map(|(n, m)| (n.as_str(), &**m)).collect();
        let alone = group.is_some() && !fixed.iter().chain(&moving).any(|p| home(&o.groups, &p.0) == g);
        let (piece, word) = group.map_or_else(|| (o.name.clone(), ""), |g| (format!("{}_{}", o.name, g.name), g.name.as_str()));
        sets.extend(cards::sets(&own, &piece, word, alone, &mut taken));
    }
    let of_sets: Vec<Vec<(&str, &PolyMesh)>> = sets.iter().map(|s| s.parts.iter().filter_map(|n| glass.iter().find(|p| p.0 == *n)).map(|(n, m)| (n.as_str(), &**m)).collect()).collect();
    clear.retain(|n| !sets.iter().any(|s| s.parts.contains(n)));
    check_groups(o, &names, &fixed.iter().chain(&moving).map(|p| p.0.as_str()).collect::<Vec<_>>(), &sets)?;
    let timed = timing::stage("game_ready: find hidden parts");
    // A group can be taken off: only the main mesh and the group itself cover its parts.
    let around = |meshes: &[(&str, Arc<PolyMesh>)]| -> Vec<crate::bvh::TriBvh> {
        (0..=o.groups.len())
            .map(|g| {
                let mut all = PolyMesh::new();
                meshes.iter().filter(|(n, _)| [0, g].contains(&home(&o.groups, n))).for_each(|(_, m)| all.append_mesh(m));
                crate::bvh::TriBvh::build(&all)
            })
            .collect()
    };
    let solid: Vec<(&str, Arc<PolyMesh>)> = fixed.iter().chain(&moving).map(|(n, m)| (n.as_str(), Arc::clone(m))).collect();
    let bvhs = around(&solid);
    let mut hidden: Vec<String> = fixed.iter().filter(|(n, m)| !visible(m, &bvhs[home(&o.groups, n)], diag)).map(|p| p.0.clone()).collect();
    // Teeth behind closed lips are there to be seen when the mouth opens.
    for pose in poses.iter().filter(|p| p.is_some()) {
        if hidden.is_empty() {
            break;
        }
        let bvhs = around(&solid.iter().filter_map(|(n, _)| Some((*n, stands(pose, n)?))).collect::<Vec<_>>());
        hidden.retain(|n| !stands(pose, n).is_some_and(|m| visible(&m, &bvhs[home(&o.groups, n)], diag)));
    }
    drop(timed);
    if o.remove_hidden {
        fixed.retain(|p| !hidden.contains(&p.0));
    }
    let parts: Vec<&(String, Arc<PolyMesh>)> = fixed.iter().chain(&moving).collect();
    // The main mesh first, then the groups. One without parts (all of them hidden) is not made.
    let mut pieces: Vec<Piece<'_>> = Vec::new();
    for (g, group) in std::iter::once(None).chain(o.groups.iter().map(Some)).enumerate() {
        let own: Vec<usize> = (0..parts.len()).filter(|&i| home(&o.groups, &parts[i].0) == g).collect();
        if own.is_empty() {
            continue;
        }
        let mut size = Aabb::empty();
        own.iter().flat_map(|&i| &parts[i].1.verts).for_each(|v| size.include(*v));
        pieces.push(Piece {
            name: group.map_or_else(|| o.name.clone(), |g| format!("{}_{}", o.name, g.name)),
            group,
            still: own.iter().filter(|&&i| i < fixed.len()).count(),
            parts: own,
            // Without groups it is the whole model, with what was hidden in it.
            diag: if o.groups.is_empty() { diag } else { size.size().len() },
            ao_side: 0,
        });
    }
    for p in pieces.iter().filter(|p| p.still > 0 && !o.keep_source && o.lods.len() > 1) {
        if moving.iter().any(|(n, _)| *n == p.name) {
            let (what, cure) = p.group.map_or(("the asset's name", "pass another name="), |_| ("the name of a group's mesh", "name the group differently"));
            return Err(format!("the moving part '{0}' has {what}, so both would have a '{0}_LOD1'; {cure}", p.name));
        }
    }
    let source: Vec<&PolyMesh> = parts.iter().map(|p| &*p.1).collect();
    let names_of_parts: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
    if let Some(f) = o.bake.focus.iter().find(|f| !names_of_parts.iter().any(|n| fits(f, n))) {
        return Err(format!("focus: '{f}' is not one of the baked parts ({})", names_of_parts.join(", ")));
    }
    // Which parts bring a UV layout that can stay. The others are unwrapped, and the log says why.
    let stood_for = |i: usize| o.stand_ins.iter().any(|s| s.0 == names_of_parts[i]);
    let layouts: Vec<Option<Result<(), String>>> = bake::parallel(parts.len(), |i| if o.bake.uv == UvMode::Unwrap || stood_for(i) { None } else { bake::own_layout(source[i]) });
    // What is bolted to a moving part, and the part that carries it.
    let carried = if o.join_fixed { carriers(scene, o, &moving) } else { Vec::new() };
    let carrier = |n: &str| carried.iter().find(|c| c.0 == n).map(|c| c.1.as_str());
    // The texture that all levels of a piece wear when every part of it keeps its layout.
    let mut skins: Vec<Option<crate::mesh::Material>> = vec![None; pieces.len()];
    let posed: Vec<Vec<Option<Arc<PolyMesh>>>> = poses.iter().map(|s| names_of_parts.iter().map(|n| stands(s, n)).collect()).collect();
    // One skeleton for all pieces: each gets every bone, in the same order.
    let still: Vec<(&str, &PolyMesh)> = fixed.iter().map(|(n, m)| (n.as_str(), &**m)).chain(of_sets.iter().flatten().copied()).collect();
    let (bones, loose) = crate::armature::shared_bones(&still)?;
    let shapes = shapes_taken(scene, &names_of_parts, &source);
    let calm = stand_ins(scene, o, &names_of_parts, &source, &shapes)?;
    let soft = crate::bake::parallel(source.len(), |i| is_soft(source[i]));
    // A share grows with the root of the area, so a part that counts for `focus_tris` times as many
    // triangles counts as that much bigger, squared.
    let counts_for = |i: usize| if o.bake.focus.iter().any(|f| fits(f, names_of_parts[i])) { o.focus_tris * o.focus_tris } else { 1.0 };
    let sizes: Vec<(usize, f64)> = source.iter().enumerate().map(|(i, m)| (tri_count(m), counts_for(i) * (0..m.faces.len()).map(|f| m.face_area(f)).sum::<f64>())).collect();
    let before: usize = sizes.iter().map(|s| s.0).sum();
    let near = |n: &str| o.near_only.iter().any(|f| fits(f, n));
    if let Some(f) = o.near_only.iter().find(|f| !names_of_parts.iter().any(|n| fits(f, n))) {
        return Err(format!("near_only: '{f}' is not one of the baked parts ({})", names_of_parts.join(", ")));
    }
    if !o.near_only.is_empty() && names_of_parts.iter().all(|n| near(n)) {
        return Err("near_only names every baked part, so the far levels would be empty".into());
    }
    // What is bolted to a part that goes, goes with it.
    let small: Vec<bool> = names_of_parts.iter().map(|n| near(n) || carrier(n).is_some_and(near)).collect();
    let op = scene.next_op();

    let mut lines = Vec::new();
    let mut made: Vec<(String, PolyMesh)> = Vec::new();
    // The lower levels of moving parts, each with the part it follows.
    let mut levels: Vec<(String, String)> = Vec::new();
    let mut shape = PolyMesh::new();
    let metres = scene.unit.meters_per_unit();
    let mut folded = ao::Folded::default();
    let mut ao_line = String::new();
    let (mut key_line, mut groups_line) = (String::new(), Vec::new());
    let rig_line = bones.first().map_or(String::new(), |b| {
        let follow = if loose.is_empty() { String::new() } else { format!(" (without bones of their own, so they follow '{}': {})", b.name, loose.join(", ")) };
        format!("; skeleton of {} bones, shared by all levels{follow}", bones.len())
    });
    let mut lod0_tris = 0;
    let mut cards_line: Vec<String> = sets.iter().map(|s| format!("{} ({} part(s))", s.name, s.parts.len())).collect();
    let mut texture_bytes = glass_bytes;
    let mut draws = 0;
    for (li, share) in o.lods.iter().enumerate() {
        // A model already under the budget still gets lighter levels: shares of what it has.
        let full = if li == 0 { o.target_tris } else { o.target_tris.min(before) };
        let gone = |i: usize| li >= o.near_levels && small[i];
        let sizes: Vec<(usize, f64)> = sizes.iter().enumerate().map(|(i, &s)| if gone(i) { (0, 0.0) } else { s }).collect();
        let budget = budgets(&sizes, &pieces, (full as f64 * share).round() as usize);
        let timed = timing::stage("game_ready: simplify the parts");
        let (low, crossing): (Vec<PolyMesh>, Vec<bool>) = bake::parallel(parts.len(), |i| {
            if gone(i) {
                return (PolyMesh::new(), false);
            }
            let keeps = matches!(layouts[i], Some(Ok(())));
            let (mut m, crosses) = if let Some(calm) = &calm[i] {
                simplify(calm, budget[i], &shapes[i], li > 0, op)
            } else if keeps || !source[i].own_uvs {
                simplify(source[i], budget[i], &shapes[i], li > 0, op)
            } else {
                let mut plain = source[i].clone();
                plain.own_uvs = false;
                simplify(&plain, budget[i], &shapes[i], li > 0, op)
            };
            // A lattice holds more triangles than a far level may have: its smallest openings close.
            if li > 0 && !m.surface && !m.own_uvs && shapes[i].is_empty() && tri_count(&m) > budget[i] * 13 / 10 {
                m = crate::small_holes::close(&m, budget[i], (0.03 / share.sqrt()).fmin(0.1), op);
                // Thin stems and many small pieces: grown a little thicker, the smallest left out.
                if tri_count(&m) > budget[i] * 13 / 10 {
                    m = crate::thin_parts::lighten(&m, budget[i], op).unwrap_or(m);
                }
            }
            // Without its layout the part is unwrapped and baked again: UVs read off the original
            // would run across its seams, into what the image shows beside them.
            m.own_uvs = keeps && m.own_uvs;
            if calm[i].is_none() && m.faces.len() < sizes[i].0 && !m.own_uvs {
                crate::sheet::carry_uvs(&mut m, source[i], false);
            }
            let hidden = calm[i].is_none().then(|| crate::seam_hide::carried(&m, source[i])).flatten();
            m.attrs = Default::default();
            m.marks = Default::default();
            if let Some(w) = hidden {
                crate::seam_hide::set(&mut m, &w);
            }
            // Smooth shading over the simplified shape; the normal map restores the hard detail.
            let least = if soft[i] { SOFT_DEG } else { 40.0 };
            m.smooth_angle_deg = Some(m.smooth_angle_deg.unwrap_or(least).fmax(least));
            // Large faces lead, so a plate stays flat beside its small bevel instead of leaning into it.
            m.weighted_normals = true;
            (m, crosses)
        })
        .into_iter()
        .unzip();
        drop(timed);
        let mut low: Vec<Option<PolyMesh>> = low.into_iter().map(Some).collect();
        let (mut tris_here, mut about) = (0, Vec::new());
        for pi in 0..pieces.len() {
            let piece = &pieces[pi];
            let here: Vec<usize> = piece.parts.iter().copied().filter(|&i| !gone(i)).collect();
            if here.is_empty() {
                continue;
            }
            let still = piece.parts[..piece.still].iter().filter(|&&i| !gone(i)).count();
            let low: Vec<PolyMesh> = here.iter().filter_map(|&i| low[i].take()).collect();
            let of: Vec<&PolyMesh> = here.iter().map(|&i| source[i]).collect();
            let named: Vec<&str> = here.iter().map(|&i| names_of_parts[i]).collect();
            // The main mesh is always there and shades the groups. They leave no shade on it or on
            // each other, or a dark stain would stay where a helmet was taken off.
            let beside: Vec<usize> = if piece.group.is_some() { pieces.iter().filter(|p| p.group.is_none()).flat_map(|p| p.parts.iter().copied()).filter(|&i| !gone(i)).collect() } else { Vec::new() };
            let context: Vec<&PolyMesh> = beside.iter().map(|&i| source[i]).collect();
            let posed: Vec<Vec<&PolyMesh>> = posed.iter().map(|s| here.iter().chain(&beside).filter_map(|&i| s[i].as_deref()).collect()).collect();
            let mut b = o.bake.clone();
            if let Some(s) = piece.group.and_then(|g| g.texture_size) {
                // A trial build may grow to the size that was asked for.
                (b.resolution, b.grow) = if b.grow > 0 { (s.min(bake::DRAFT_SIDE), s) } else { (s, 0) };
            }
            b.name = if li == 0 { piece.name.clone() } else { format!("{}_LOD{li}", piece.name) };
            b.resolution = (b.resolution >> li).max(b.resolution.min(256));
            b.uv = UvMode::Own;
            b.paired = true;
            // A coarser level strays further from the original.
            b.cage = Some(o.bake.cage.map_or(piece.diag * 0.015, |c| (c * 3f64.powi(li as i32)).fmin(diag * 0.05).fmax(c)));
            if li > 0 {
                b.maps.clear();
            }
            b.focus.retain(|f| named.iter().any(|n| fits(f, n)));
            b.focus_on(&named)?;
            if !b.ao_alone.is_empty() {
                b.circles = here.iter().chain(&beside).map(|&i| b.circle(names_of_parts[i])).collect();
            }
            // What wears a shared sheet keeps it; the rest gets a texture of its own.
            let own = low.iter().any(|m| m.faces.iter().any(|f| !m.materials.get(f.mat_id as usize).is_some_and(bake::is_kept)));
            let sheets = o.ao_map && low.iter().any(|m| m.faces.iter().any(|f| m.materials.get(f.mat_id as usize).is_some_and(bake::wears_sheet)));
            if sheets {
                // Props and walls stand side by side: their shadows reach equally far.
                b.ao_distance.get_or_insert_with(|| ao::reach(diag, metres));
            }
            if !o.groups.is_empty() {
                // Shade reaches as far on a small piece as on the whole model.
                b.ao_distance.get_or_insert(diag * 0.2);
            }
            let mut worn = String::new();
            // Parts that had to give up their layout at this level.
            let bare: Vec<usize> = (0..low.len()).filter(|&k| !low[k].own_uvs && matches!(layouts[here[k]], Some(Ok(())))).collect();
            let (mut meshes, baked) = if let Some(skin) = skins[pi].as_ref().filter(|_| bare.is_empty()) {
                worn = ", own UVs and the textures of LOD0".into();
                (low.iter().map(|m| bake::dress_like(m, skin)).collect(), None)
            } else if own {
                let refs: Vec<&PolyMesh> = low.iter().collect();
                let out = bake::bake(&refs, Some(&of), &context, &posed, &b, &mut MaskCache::default())?;
                let images = out.material.maps.as_ref().map_or(0, |m| m.textures().map(|t| t.key()).collect::<std::collections::BTreeSet<_>>().len());
                texture_bytes += (out.report.resolution * out.report.resolution * 4 * images) as f64 * 4.0 / 3.0;
                let mut report = out.report;
                let unfit = here.iter().enumerate().filter_map(|(k, &i)| Some((k, layouts[i].clone()?.err()?)));
                let bare = bare.iter().map(|&k| (k, "its seams hold more triangles than this level allows".to_string()));
                report.own.again = unfit.chain(bare).chain(report.own.again).collect();
                worn = report.own.note(&named);
                if !report.unwrapped {
                    skins[pi] = Some(out.material);
                }
                (out.meshes, Some(report))
            } else {
                (low, None)
            };
            if sheets {
                let before = piece.ao_side;
                let a = ao::AoOptions {
                    name: format!("{}_AO", b.name),
                    resolution: o.ao_map_size.map(|s| (s >> li).max(s.min(256))),
                    wanted: ao::TEXELS_PER_METRE,
                    largest: if li == 0 { 2048 } else { (before >> li).max(256) },
                    growth: if li == 0 { o.ao_map_size.unwrap_or(2048) } else { before },
                    metres,
                    distance: b.ao_distance,
                    // Smoothing pools the rays of neighbouring texels, so each needs fewer than in the atlas.
                    rays: b.rays.div_ceil(3),
                    strength: o.ao_strength,
                };
                let _timed = timing::stage("game_ready: occlusion map");
                // Each part on a joint moves by itself.
                let sets: Vec<usize> = named.iter().enumerate().map(|(k, n)| if k < still { b.circle(n) } else { b.ao_alone.len() + 1 + k - still }).collect();
                // What moves on the main mesh shades only itself, there and here.
                let around: Vec<(&PolyMesh, usize)> = if piece.group.is_some() { pieces.iter().filter(|p| p.group.is_none()).flat_map(|p| &p.parts[..p.still]).filter(|&&i| !gone(i)).map(|&i| (source[i], b.circle(names_of_parts[i]))).collect() } else { Vec::new() };
                if let Some(r) = ao::bake(&mut meshes, &sets, &around, &a, &mut folded)? {
                    if li == 0 {
                        let whose = if o.groups.is_empty() { String::new() } else { format!(" of {}", piece.name) };
                        ao_line.push_str(&format!("; ambient occlusion map{whose} on the second UV set: {0}x{0} px, {1:.0} px per m, {3} pieces covering {4:.0} %, shadows reach {2:.1} m", r.resolution, r.density / metres, r.distance * metres, r.islands, r.coverage * 100.0));
                        pieces[pi].ao_side = r.resolution;
                    }
                    texture_bytes += (r.resolution * r.resolution * 4) as f64 * 4.0 / 3.0;
                }
            }
            let piece = &pieces[pi];
            let timed = timing::stage("game_ready: join the parts");
            // Bones and shape keys survive the simplification: every level bends like the original.
            for (m, src) in meshes.iter_mut().zip(&of) {
                crate::armature::carry_rig(m, src)?;
                crate::shape_keys::carry(m, src)?;
            }
            let mut joined = PolyMesh::new();
            for m in meshes.iter().take(still) {
                joined.smooth_angle_deg = m.smooth_angle_deg;
                joined.weighted_normals = m.weighted_normals;
                joined.append_mesh(m);
            }
            let refs: Vec<&PolyMesh> = meshes[..still].iter().collect();
            ao::carry_second_set(&mut joined, &refs);
            if still > 0 {
                crate::armature::join_rigs(&mut joined, &refs, &bones)?;
            }
            let keys = crate::shape_keys::join(&mut joined, &refs)?;
            drop(timed);
            let tris: usize = meshes.iter().map(tri_count).sum();
            tris_here += tris;
            if li == 0 {
                meshes.iter().for_each(|m| shape.append_mesh(m));
                draws += if still == 0 { 0 } else { materials_used(&joined) } + named[still..].iter().zip(&meshes[still..]).filter(|(n, _)| carrier(n).is_none()).map(|(_, m)| materials_used(m)).sum::<usize>();
                if o.groups.is_empty() && keys > 0 {
                    key_line = format!("; {keys} shape key(s) on all levels");
                }
                let keys = if keys > 0 { format!(", {keys} shape key(s)") } else { String::new() };
                groups_line.push(format!("{} ({} part(s){keys})", piece.name, piece.parts.len()));
            }
            // A moving part keeps its name for the full level; the lower ones hang on it and follow.
            for (n, m) in named[still..].iter().zip(&meshes[still..]) {
                if carrier(n).is_some() {
                    continue;
                }
                let with: Vec<&PolyMesh> = std::iter::once(m).chain(named[still..].iter().zip(&meshes[still..]).filter(|(k, _)| carrier(k) == Some(*n)).map(|(_, m)| m)).collect();
                let whole = if with.len() > 1 { bolted(&with)? } else { m.clone() };
                let own = if o.keep_source { format!("{}_{n}", o.name) } else { n.to_string() };
                if li == 0 {
                    made.push((own, whole));
                } else {
                    levels.push((format!("{own}_LOD{li}"), own));
                    made.push((format!("{}_LOD{li}", levels[levels.len() - 1].1), whole));
                }
            }
            if !joined.faces.is_empty() {
                made.push((format!("{}_LOD{li}", piece.name), joined));
            }
            let image = match baked {
                Some(r) => format!(
                    ", {0}x{0} px, {1} islands covering {2:.0} %{worn}{3}{4}",
                    r.resolution,
                    r.islands,
                    r.coverage * 100.0,
                    if r.misses > 0 { format!(", {:.1} % of texels found no source", r.misses as f64 * 100.0 / (r.misses + r.texels) as f64) } else { String::new() },
                    r.height_note(metres)
                ),
                None if worn.is_empty() => ", all on shared sheets".into(),
                None => worn,
            };
            about.push(if o.groups.is_empty() { image } else { format!("{} {tris} tris{image}", piece.name) });
        }
        if li == 0 {
            lod0_tris = tris_here;
        }
        for ((set, parts), line) in sets.iter().zip(&of_sets).zip(&mut cards_line) {
            let m = cards::level(set, &parts.iter().map(|p| p.1).collect::<Vec<_>>(), share / o.lods[0], &bones)?;
            line.push_str(&format!("{}{}", if li == 0 { " " } else { "/" }, tri_count(&m)));
            made.push((format!("{}_LOD{li}", set.name), m));
        }
        let mut line = format!("LOD{li} {tris_here} tris{}{}", if o.groups.is_empty() { "" } else { ": " }, about.join(" | "));
        let crossed: Vec<&str> = names_of_parts.iter().zip(&crossing).filter(|(_, c)| **c).map(|(n, _)| *n).collect();
        let left: Vec<&str> = names_of_parts.iter().enumerate().filter(|(i, _)| gone(*i)).map(|(_, n)| *n).collect();
        if !left.is_empty() {
            line.push_str(&format!(", without {}", left.join(", ")));
        }
        if !crossed.is_empty() {
            line.push_str(&format!(", passes through itself in places ({}): fine from far away, else give this level a larger share", crossed.join(", ")));
        }
        lines.push(line);
    }
    let mut at = timing::stage("game_ready: collision shape");
    // What moves needs a collider of its own (a wheel, a door): the shape covers what stands still.
    let still: Vec<&PolyMesh> = if fixed.is_empty() { source.clone() } else { source[..fixed.len()].to_vec() };
    let points = |ms: &mut dyn Iterator<Item = &PolyMesh>| -> Vec<Vec3> { ms.flat_map(|m| m.verts.iter().copied()).collect() };
    let mut flat: Vec<&str> = Vec::new();
    let mut hulls: Vec<PolyMesh> = Vec::new();
    match o.collision {
        Collision::None => {}
        Collision::Box => {
            let mut b = Aabb::empty();
            points(&mut still.iter().copied()).into_iter().for_each(|p| b.include(p));
            hulls.push(box_mesh(&b, op)?);
        }
        // A hull of n corners has at most 2n - 4 triangles; engines take up to 255 corners.
        Collision::Convex => hulls.push(small_hull(&points(&mut still.iter().copied()), o.collision_tris.map_or(64, |t| (t / 2 + 2).clamp(4, 255)), op)?),
        Collision::ConvexParts => {
            for (m, n) in still.iter().zip(&names_of_parts) {
                match small_hull(&m.verts, 32, op) {
                    Ok(h) => hulls.push(h),
                    // Floor markings and signs without thickness: nothing to bump into.
                    Err(_) if m.surface => flat.push(*n),
                    Err(e) => return Err(format!("part '{n}': {e}")),
                }
            }
            if hulls.is_empty() {
                return Err("collision=\"convex_parts\": every part is flat, so there is no solid to collide with; use collision=\"none\"".into());
            }
            if let Some(most) = o.collision_tris {
                // Fewer than 28 triangles make a poor hull: then rather fewer hulls.
                hulls = fewer_hulls(hulls, most / 28, op)?;
                let corners = (most / hulls.len() / 2 + 2).clamp(4, 32);
                hulls = hulls.iter().map(|h| small_hull(&h.verts, corners, op)).collect::<Result<_, _>>()?;
            }
            if !o.engine.names_hulls() {
                let mut all = PolyMesh::new();
                hulls.iter().for_each(|h| all.append_mesh(h));
                hulls = vec![all];
            }
        }
    }
    let (hull_count, hull_tris) = (hulls.len(), hulls.iter().map(tri_count).sum::<usize>());
    let first_hull = made.len();
    made.extend(hulls.into_iter().enumerate().map(|(k, h)| (o.engine.hull_name(&o.name, k, hull_count), h)));
    let hull_name = made.get(first_hull).map(|m| m.0.clone());
    at.next("game_ready: compare the outlines");
    let agree = silhouette_match(&whole, &shape)?;
    drop(at);
    let mut shared = std::collections::BTreeMap::new();
    let mut sheets = std::collections::BTreeSet::new();
    for m in shape.materials.iter().filter(|m| bake::wears_sheet(m)) {
        sheets.insert(m.name.clone());
        // The occlusion map was counted with its level.
        m.maps.iter().flat_map(|x| x.textures().filter(|t| !x.occlusion_uv2 || x.occlusion.as_ref().is_none_or(|a| a.key() != t.key()))).for_each(|t| { shared.insert(t.key(), t.size().map_or(0, |s| s.0 * s.1 * 4)); });
    }
    texture_bytes += shared.values().sum::<usize>() as f64 * 4.0 / 3.0;
    let density = crate::texel::measure([(&shape, None)], o.bake.resolution);

    // Put the asset in the scene.
    for n in &hidden {
        if o.remove_hidden && !o.keep_source {
            scene.remove_part(n).map_err(|e| e.to_string())?;
        }
    }
    if !o.keep_source {
        for (_, n) in &o.stand_ins {
            if scene.get_part(n).is_ok() {
                scene.remove_part(n).map_err(|e| e.to_string())?;
            }
        }
        for n in fixed.iter().map(|p| &p.0).chain(sets.iter().flat_map(|s| &s.parts)) {
            scene.remove_part(n).map_err(|e| e.to_string())?;
        }
    }
    for (n, on) in &carried {
        scene.hand_over(n, on);
        scene.remove_part(n).map_err(|e| e.to_string())?;
    }
    let mut out_names = Vec::new();
    for (n, m) in made {
        scene.insert_asset_part(&n, m);
        out_names.push(n);
    }
    if o.keep_source {
        // The copies move like the originals, on each other instead of on the originals.
        let own: Vec<(&str, String)> = moving.iter().map(|(n, _)| (n.as_str(), format!("{}_{n}", o.name))).collect();
        scene.copy_rigs(&own);
    }
    scene.follow(&levels);
    // Bones of the merged parts are on the levels now, and copies move like the originals.
    let level = |n: &str| -> Option<String> {
        let g = home(&o.groups, n);
        let own = pieces.iter().find(|p| p.still > 0 && p.group == g.checked_sub(1).map(|i| &o.groups[i]));
        own.or_else(|| pieces.iter().find(|p| p.still > 0)).map(|p| format!("{}_LOD0", p.name))
    };
    let of_cards: Vec<(&str, Option<String>)> = sets.iter().flat_map(|s| s.parts.iter().map(|n| (n.as_str(), Some(format!("{}_LOD0", s.name))))).collect();
    let copies: Vec<(String, String)> = moving.iter().filter(|_| o.keep_source).map(|(n, _)| (n.clone(), format!("{}_{n}", o.name))).collect();
    let mut renamed: Vec<(String, String)> = fixed.iter().map(|p| (p.0.as_str(), level(&p.0))).chain(of_cards.iter().cloned()).filter_map(|(n, l)| Some((n.to_string(), l?))).collect();
    renamed.extend(copies.iter().chain(&carried).cloned());
    scene.carry_clips(&renamed, o.keep_source);
    // Sockets go where the asset goes: engines hide levels of detail, so not on one of those,
    // except for Unreal, which reads the sockets of a mesh from the nodes below it.
    let merged: Vec<(&str, Option<String>)> = fixed.iter().map(|p| p.0.as_str()).chain(hidden.iter().map(String::as_str)).map(|n| (n, level(n))).chain(of_cards).collect();
    let copies: Vec<(String, String)> = copies.into_iter().chain(carried.iter().cloned()).collect();
    scene.carry_sockets(&merged, &copies, (&o.name, level("")), o.keep_source || o.engine == Engine::Unreal, if o.engine == Engine::Unreal { "SOCKET_" } else { "" });
    // One node holds the levels, the collision shape, the glass and every moving part, so the
    // asset moves as a whole and a level can be switched off without taking the wheels with it.
    if !o.keep_source {
        let merged: Vec<&str> = fixed.iter().map(|p| &p.0).chain(sets.iter().flat_map(|s| &s.parts)).map(String::as_str).collect();
        scene.gather_under(&o.name, out_names.iter().chain(&clear), &merged)?;
    } else if !o.groups.is_empty() {
        // The node says that `hero_head_LOD0` is a group of `hero`.
        scene.gather_under(&o.name, out_names.iter(), &[])?;
    }
    let collision = hull_name.map_or(String::new(), |n| {
        let named = if o.engine.names_hulls() { format!(" in {hull_count} hull(s) named {n}{}", if hull_count > 1 { " and so on" } else { "" }) } else { String::new() };
        format!(", collision {hull_tris} tris{named}")
    });
    let mut report = format!(
        "game_ready '{}': {before} -> {lod0_tris} tris, {} draw call(s){collision}, textures {:.1} MB uncompressed, silhouette match {:.1} % (worst of front/right/top/iso)",
        o.name,
        draws + sets.len() + clear.len(),
        texture_bytes / 1_048_576.0,
        agree * 100.0
    );
    if let Some(d) = density {
        report.push_str(&format!("; texture {}", crate::texel::describe(&d, scene.unit.meters_per_unit())));
    }
    if !sheets.is_empty() {
        report.push_str(&format!("; shared sheets kept: {}", sheets.into_iter().collect::<Vec<_>>().join(", ")));
    }
    if !o.groups.is_empty() {
        report.push_str(&format!("; {} meshes with textures of their own: {}", groups_line.len(), groups_line.join(", ")));
    }
    report.push_str(&glass_line);
    report.push_str(&ao_line);
    report.push_str(&rig_line);
    report.push_str(&key_line);
    for l in lines {
        report.push_str("; ");
        report.push_str(&l);
    }
    if lod0_tris > o.target_tris + o.target_tris / 20 {
        report.push_str(&format!("; over the budget of {}: some parts cannot be simplified further without breaking", o.target_tris));
    }
    if !o.groups.is_empty() && sets.len() + clear.len() > 0 {
        report.push_str(&format!("; {} see-through draw call(s) among them", sets.len() + clear.len()));
    }
    if !sets.is_empty() {
        report.push_str(&format!("; cards that share a material became one mesh per level: {} tris", cards_line.join(", ")));
    }
    if !clear.is_empty() {
        report.push_str(&format!("; see-through part(s) kept as they are: {}", clear.join(", ")));
    }
    if !flat.is_empty() {
        report.push_str(&format!("; flat part(s) left out of the collision shape: {}", flat.join(", ")));
    }
    if !moving.is_empty() {
        let with = if o.lods.len() > 1 { ", each with its own lower levels" } else { "" };
        report.push_str(&format!("; {} moving part(s) kept separate{with}", moving.len() - carried.len()));
        if !carried.is_empty() {
            report.push_str(&format!("; {} part(s) on a fixed joint joined to the part that carries them", carried.len()));
        }
        let loose = if o.join_fixed { 0 } else { carriers(scene, o, &moving).len() };
        if loose > 0 {
            report.push_str(&format!("; {loose} of them only hang on another one with a fixed joint, each with a draw call of its own (join_fixed=true makes them one mesh with it)"));
        }
    }
    if !hidden.is_empty() {
        let list = if hidden.len() > 6 { format!("{} and {} more", hidden[..6].join(", "), hidden.len() - 6) } else { hidden.join(", ") };
        report.push_str(&if o.remove_hidden { format!("; removed {} hidden part(s): {list}", hidden.len()) } else { format!("; {} part(s) cannot be seen from outside (remove_hidden=true drops them): {list}", hidden.len()) });
    }
    Ok((out_names, report))
}

#[cfg(test)]
mod tests {
    use super::{fewer_hulls, fits};
    use crate::math::Vec3;
    use crate::mesh::PolyMesh;

    /// Three heaps of forty boxes become three hulls, one round each heap.
    #[test]
    fn hulls_join_with_their_neighbours() {
        let boxes: Vec<PolyMesh> = (0..120)
            .map(|i| {
                let k = f64::from(i / 3);
                let mut m = crate::primitives::make_box(0.5, 0.5, 0.5, 1);
                let to = Vec3::new(f64::from(i % 3) * 20.0 + k % 4.0, (k / 4.0).floor() % 4.0, (k / 16.0).floor());
                m.verts.iter_mut().for_each(|v| *v += to);
                m
            })
            .collect();
        for most in [3, 100] {
            let hulls = fewer_hulls(boxes.clone(), most, 1).expect("hulls");
            assert!(hulls.len() == most && hulls.iter().all(|h| h.aabb().size().x < 5.0), "{most}");
            assert!(boxes.iter().flat_map(|b| &b.verts).all(|v| hulls.iter().any(|h| { let b = h.aabb(); let e = Vec3::new(1e-9, 1e-9, 1e-9); (*v - b.min + e).x >= 0.0 && (b.max - *v + e).x >= 0.0 })));
        }
    }

    #[test]
    fn a_star_stands_for_any_letters() {
        for (pattern, yes, no) in [
            ("head", &["head"][..], &["head_a", "ahead"][..]),
            ("head_*", &["head_", "head_eye"], &["head", "a_head_b"]),
            ("*_L", &["arm_L", "_L"], &["arm_L2"]),
            ("a*b*a", &["aba", "axbxa", "abba"], &["ab", "aa"]),
            ("*", &["", "x"], &[]),
        ] {
            assert!(yes.iter().all(|n| fits(pattern, n)) && !no.iter().any(|n| fits(pattern, n)), "{pattern}");
        }
    }
}
