//! `game_ready`: turn the scene's detailed parts into a game asset. Parts are simplified to a
//! triangle budget, share one texture set baked from the detailed originals, and get levels of
//! detail and a collision shape. The originals are only read.

use crate::bake::{self, BakeOptions, MaskCache, UvMode};
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::render::{silhouette_mask, MeasuredCamera};
use crate::scene::Scene;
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

#[derive(Debug, Clone)]
pub struct GameOptions {
    pub name: String,
    pub target_tris: usize,
    /// Share of the budget per level; the first is LOD0.
    pub lods: Vec<f64>,
    pub collision: Collision,
    /// Leave out parts no ray from outside reaches.
    pub remove_hidden: bool,
    pub keep_source: bool,
    pub bake: BakeOptions,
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

/// Simplify to about `target` triangles; a collapse that would open the part is tried again with
/// more triangles, and the original is kept when none works.
fn simplify(m: &PolyMesh, target: usize, op: u32) -> PolyMesh {
    let tri = m.triangulated();
    let n = tri.faces.len();
    if target >= n {
        return tri;
    }
    let mut want = target.max(4);
    while want < n {
        if let Ok(out) = crate::decimate_qem::decimate(&tri, (want as f64 / n as f64).fmax(0.05), Some(want), None, None, op) {
            let sound = {
                let i = crate::invariants::MeshInvariants::compute(&out);
                i.nan_verts == 0 && i.non_manifold_edges == 0 && (m.surface || (i.watertight && i.signed_volume > 0.0))
            };
            if sound && out.faces.len() >= 4 {
                return out;
            }
        }
        want = want * 3 / 2 + 2;
    }
    tri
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
    let names: Vec<String> = if names.is_empty() { scene.part_names() } else { names.to_vec() };
    // Glass keeps its own mesh and material; parts on a joint stay separate so they can move.
    let (mut fixed, mut moving, mut clear) = (Vec::new(), Vec::new(), Vec::new());
    for n in &names {
        let m = Arc::clone(scene.get_part(n).map_err(|e| e.to_string())?);
        let see = m.materials.iter().any(bake::is_see_through) && m.faces.iter().all(|f| m.materials.get(f.mat_id as usize).is_some_and(bake::is_see_through));
        if see {
            clear.push(n.clone());
        } else if scene.part_rig(n).is_some() {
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
    let diag = whole.aabb().size().len();
    let bvh = crate::bvh::TriBvh::build(&whole);
    let hidden: Vec<String> = fixed.iter().filter(|(_, m)| !visible(m, &bvh, diag)).map(|p| p.0.clone()).collect();
    if o.remove_hidden {
        fixed.retain(|p| !hidden.contains(&p.0));
    }
    if !fixed.is_empty() && !o.keep_source && o.lods.len() > 1 && moving.iter().any(|(n, _)| *n == o.name) {
        return Err(format!("the moving part '{0}' has the asset's name, so both would have a '{0}_LOD1'; pass another name=", o.name));
    }
    let parts: Vec<&(String, Arc<PolyMesh>)> = fixed.iter().chain(&moving).collect();
    let source: Vec<&PolyMesh> = parts.iter().map(|p| &*p.1).collect();
    let names_of_parts: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
    let sizes: Vec<(usize, f64)> = source.iter().map(|m| (tri_count(m), (0..m.faces.len()).map(|f| m.face_area(f)).sum::<f64>())).collect();
    let before: usize = sizes.iter().map(|s| s.0).sum();
    let op = scene.next_op();

    let mut lines = Vec::new();
    let mut made: Vec<(String, PolyMesh)> = Vec::new();
    // The lower levels of moving parts, each with the part it follows.
    let mut levels: Vec<(String, String)> = Vec::new();
    let mut shape = PolyMesh::new();
    let mut lod0_tris = 0;
    let mut texture_bytes = 0.0;
    for (li, share) in o.lods.iter().enumerate() {
        // A model already under the budget still gets lighter levels: shares of what it has.
        let full = if li == 0 { o.target_tris } else { o.target_tris.min(before) };
        let budget = share_budget(&sizes, (full as f64 * share).round() as usize);
        let low: Vec<PolyMesh> = bake::parallel(parts.len(), |i| {
            let mut m = simplify(source[i], budget[i], op);
            m.attrs = Default::default();
            m.marks = Default::default();
            // Smooth shading over the simplified shape; the normal map restores the hard detail.
            m.smooth_angle_deg = Some(m.smooth_angle_deg.unwrap_or(40.0).fmax(40.0));
            m
        });
        let mut b = o.bake.clone();
        b.name = if li == 0 { o.name.clone() } else { format!("{}_LOD{li}", o.name) };
        b.resolution = (o.bake.resolution >> li).max(o.bake.resolution.min(256));
        b.uv = UvMode::Unwrap;
        b.paired = true;
        // A coarser level strays further from the original.
        b.cage = Some(o.bake.cage.map_or(diag * 0.015, |c| (c * 3f64.powi(li as i32)).fmin(diag * 0.05).fmax(c)));
        if li > 0 {
            b.maps.clear();
        }
        b.focus_on(&names_of_parts)?;
        let refs: Vec<&PolyMesh> = low.iter().collect();
        let out = bake::bake(&refs, Some(&source), &[], &b, &mut MaskCache::default())?;
        let images = out.material.maps.as_ref().map_or(0, |m| m.textures().map(|t| t.key()).collect::<std::collections::BTreeSet<_>>().len());
        texture_bytes += (b.resolution * b.resolution * 4 * images) as f64 * 4.0 / 3.0;
        let mut joined = PolyMesh::new();
        for m in out.meshes.iter().take(fixed.len()) {
            joined.smooth_angle_deg = m.smooth_angle_deg;
            joined.append_mesh(m);
        }
        let tris: usize = out.meshes.iter().map(tri_count).sum();
        if li == 0 {
            lod0_tris = tris;
            out.meshes.iter().for_each(|m| shape.append_mesh(m));
        }
        // A moving part keeps its name for the full level; the lower ones hang on it and follow.
        for ((n, _), m) in moving.iter().zip(&out.meshes[fixed.len()..]) {
            let own = if o.keep_source { format!("{}_{n}", o.name) } else { n.clone() };
            if li == 0 {
                made.push((own, m.clone()));
            } else {
                levels.push((format!("{own}_LOD{li}"), own));
                made.push((format!("{}_LOD{li}", levels[levels.len() - 1].1), m.clone()));
            }
        }
        if !joined.faces.is_empty() {
            made.push((format!("{}_LOD{li}", o.name), joined));
        }
        lines.push(format!(
            "LOD{li} {tris} tris, {0}x{0} px, {1} islands covering {2:.0} %{3}",
            b.resolution,
            out.report.islands,
            out.report.coverage * 100.0,
            if out.report.misses > 0 { format!(", {:.1} % of texels found no source", out.report.misses as f64 * 100.0 / (out.report.misses + out.report.texels) as f64) } else { String::new() }
        ));
    }
    // What moves needs a collider of its own (a wheel, a door): the shape covers what stands still.
    let still: Vec<&PolyMesh> = if fixed.is_empty() { source.clone() } else { source[..fixed.len()].to_vec() };
    let points = |ms: &mut dyn Iterator<Item = &PolyMesh>| -> Vec<Vec3> { ms.flat_map(|m| m.verts.iter().copied()).collect() };
    match o.collision {
        Collision::None => {}
        Collision::Box => {
            let mut b = Aabb::empty();
            points(&mut still.iter().copied()).into_iter().for_each(|p| b.include(p));
            made.push((format!("{}_collision", o.name), box_mesh(&b, op)?));
        }
        Collision::Convex => made.push((format!("{}_collision", o.name), small_hull(&points(&mut still.iter().copied()), 64, op)?)),
        Collision::ConvexParts => {
            let mut all = PolyMesh::new();
            for m in &still {
                all.append_mesh(&small_hull(&m.verts, 32, op)?);
            }
            made.push((format!("{}_collision", o.name), all));
        }
    }
    let agree = silhouette_match(&whole, &shape)?;

    // Put the asset in the scene.
    for n in &hidden {
        if o.remove_hidden && !o.keep_source {
            scene.remove_part(n).map_err(|e| e.to_string())?;
        }
    }
    if !o.keep_source {
        for (n, _) in &fixed {
            scene.remove_part(n).map_err(|e| e.to_string())?;
        }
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
    // One node holds the levels, the collision shape, the glass and every moving part, so the
    // asset moves as a whole and a level can be switched off without taking the wheels with it.
    if !o.keep_source {
        let merged: Vec<&str> = fixed.iter().map(|p| p.0.as_str()).collect();
        scene.gather_under(&o.name, out_names.iter().chain(&clear), &merged)?;
    }
    let draws = moving.len() + usize::from(!fixed.is_empty());
    let collision = out_names.iter().find(|n| n.ends_with("_collision")).and_then(|n| scene.get_part(n).ok()).map_or(String::new(), |m| format!(", collision {} tris", tri_count(m)));
    let mut report = format!(
        "game_ready '{}': {before} -> {lod0_tris} tris, {} draw call(s){collision}, textures {:.1} MB uncompressed, silhouette match {:.1} % (worst of front/right/top/iso)",
        o.name,
        draws + clear.len(),
        texture_bytes / 1_048_576.0,
        agree * 100.0
    );
    for l in lines {
        report.push_str("; ");
        report.push_str(&l);
    }
    if lod0_tris > o.target_tris + o.target_tris / 20 {
        report.push_str(&format!("; over the budget of {}: some parts cannot be simplified further without breaking", o.target_tris));
    }
    if !clear.is_empty() {
        report.push_str(&format!("; see-through part(s) kept as they are: {}", clear.join(", ")));
    }
    if !moving.is_empty() {
        let with = if o.lods.len() > 1 { ", each with its own lower levels" } else { "" };
        report.push_str(&format!("; {} moving part(s) kept separate{with}", moving.len()));
    }
    if !hidden.is_empty() {
        let list = if hidden.len() > 6 { format!("{} and {} more", hidden[..6].join(", "), hidden.len() - 6) } else { hidden.join(", ") };
        report.push_str(&if o.remove_hidden { format!("; removed {} hidden part(s): {list}", hidden.len()) } else { format!("; {} part(s) cannot be seen from outside (remove_hidden=true drops them): {list}", hidden.len()) });
    }
    Ok((out_names, report))
}
