//! Marmor-Pipe bindings for the Generate modifiers (parity backlog G1, G3, G4, G6, G8, G9, G11,
//! G12, G13): `merge`, the extended `mirror` / `array`, `symmetrize`, and the other modifier ops.
//! Engine code lives in `marmor_core::modifiers` and sibling modules.
//!
//! `dispatch` runs before the surface and built-in op tables; it handles a call only when it uses
//! an option the original op does not have, so existing scripts take the original code path.

use marmor_core::fmath::Fmath;
use super::{whole_count, Parser, Val};
use marmor_core::math::Vec3;
use marmor_core::modifiers::{self as md, MirrorPlane};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn opt_num(kw: &HashMap<String, Val>, key: &str, ctx: &str) -> Result<Option<f64>, String> {
    kw.get(key).map(|v| v.as_num(ctx)).transpose()
}

/// Pipe ops handled here. Returns `None` when `op` (with these arguments) is not ours.
pub(super) fn dispatch(
    p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Option<Result<PolyMesh, String>> {
    let res = match op {
        "merge" if merge_is_distance(pos, kw) => merge(p, mesh, pos, kw, ctx),
        "merge_by_distance" => match pos.first() {
            Some(Val::Str(_)) => Err(format!(
                "{ctx}: merge_by_distance(d) takes a distance; to merge a selection into one point use merge(\"sel\", at=\"center\")"
            )),
            _ => merge(p, mesh, pos, kw, ctx),
        },
        "mirror" => mirror(p, mesh, pos, kw, ctx, op_id),
        "symmetrize" => symmetrize(mesh, pos, kw, ctx, op_id),
        // Without a step, Blender's Array: Relative Offset (1, 0, 0), count 2.
        "pattern_linear" | "array" if array_is_extended(kw) || arg(pos, kw, 1, &["step"]).is_none() => array(p, mesh, pos, kw, ctx, op_id),
        "wireframe" => wireframe(p, mesh, pos, kw, ctx, op_id),
        // Blender's Solidify (Simple) unless the mitred shell is asked for (mitre=true, open_top=).
        "solidify" | "thicken" if !solidify_is_mitred(kw) => solidify(p, mesh, pos, kw, ctx, op_id),
        // Blender's Triangulate: Shortest Diagonal quads, Beauty n-gons.
        "triangulate" => triangulate(mesh, pos, kw, ctx),
        // Every subsurf goes through here: Blender's limit surface is the default.
        "subsurf" | "subdiv" => subsurf_limit(p, mesh, pos, kw, ctx, op_id),
        "poke" => poke(p, mesh, pos, kw, ctx, op_id),
        "build" => build(p, mesh, pos, kw, ctx),
        "vertex_random" | "randomize" => vertex_random(mesh, pos, kw, ctx),
        "tris_to_quads" => tris_to_quads(p, mesh, pos, kw, ctx),
        "beautify" => beautify(p, mesh, pos, kw, ctx),
        "edge_split" => edge_split(p, mesh, pos, kw, ctx),
        "decimate" | "lod" if decimate_is_extended(kw) => decimate(p, mesh, kw, ctx, op_id),
        "remesh" if remesh_is_extended(kw) => remesh(p, mesh, pos, kw, ctx, op_id),
        _ => return None,
    };
    Some(res)
}

// ---------------------------------------------------------------------------------------------
// wireframe (G13)
// ---------------------------------------------------------------------------------------------

/// `vgroup="g", invert_vgroup=, vgroup_factor=0` of Blender's Wireframe / Solidify: a per-vertex
/// thickness factor `factor + (1 - factor) * weight`.
fn vgroup_factor(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<Vec<f64>>, String> {
    let Some(v) = kw.get("vgroup") else {
        if kw.contains_key("invert_vgroup") || kw.contains_key("vgroup_factor") {
            return Err(format!("{ctx}: invert_vgroup= / vgroup_factor= need vgroup=\"name\""));
        }
        return Ok(None);
    };
    let name = v.as_str(ctx).map_err(|_| format!("{ctx}: vgroup= takes a vertex group name"))?.trim().to_string();
    marmor_core::vgroups::index(mesh, &name).map_err(|e| format!("{ctx}: {e}"))?;
    let invert = kw.get("invert_vgroup").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    let fac = kw.get("vgroup_factor").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    if !(0.0..=1.0).contains(&fac) {
        return Err(format!("{ctx}: vgroup_factor must be between 0 and 1"));
    }
    let w = marmor_core::attributes::point_weights(mesh, &name).unwrap_or_else(|| vec![0.0; mesh.verts.len()]);
    Ok(Some(
        w.into_iter()
            .map(|x| {
                let x = x.clamp(0.0, 1.0);
                let x = if invert { 1.0 - x } else { x };
                fac + (1.0 - fac) * x
            })
            .collect(),
    ))
}

/// `solidify(..., mitre=true)` or `open_top=`: Marmor's mitred shell (the default before Blender's
/// Simple mode became the default).
fn solidify_is_mitred(kw: &HashMap<String, Val>) -> bool {
    matches!(kw.get("mitre"), Some(Val::Bool(true))) || kw.contains_key("open_top")
}

/// `solidify(t, offset=-1, even=, quality_normals=, rim=, rim_only=, flip=, clamp=, angle_clamp=,
/// vgroup=, material_offset=, material_offset_rim=, crease_inner=, crease_outer=, crease_rim=,
/// bevel_convex=, shell_vgroup=, rim_vgroup=)` (Blender's Simple mode) or with `mode="complex",
/// thickness_mode=, boundary=, flat_faces=, merge_threshold=` (Complex mode, without even=,
/// quality_normals= and crease_*=). Creases, bevel weights and the shell / rim groups are written
/// after the attribute carry (`Parser::pending_solidify`).
fn solidify(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    if kw.contains_key("open_top") {
        return Err(format!("{ctx}: open_top= belongs to the mitred solidify; with Blender's options delete the top first (delete(\"top\"))"));
    }
    // Blender's Solidify: thickness 0.01.
    let t = arg(pos, kw, 0, &["t", "thickness"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.01);
    let flag = |k: &str, d: bool| kw.get(k).map(|v| v.as_bool(ctx)).transpose().map(|x| x.unwrap_or(d));
    let num = |k: &str| kw.get(k).map(|v| v.as_num(ctx)).transpose().map(|x| x.unwrap_or(0.0));
    let int = |k: &str| -> Result<i32, String> {
        match kw.get(k).map(|v| v.as_num(ctx)).transpose()? {
            None => Ok(0),
            Some(x) if x.fract() == 0.0 && x.abs() <= 32767.0 => Ok(x as i32),
            Some(x) => Err(format!("{ctx}: {k} must be a whole number (got {x})")),
        }
    };
    let name = |k: &str| -> Result<Option<String>, String> {
        let Some(v) = kw.get(k) else { return Ok(None) };
        let n = v.as_str(ctx)?.to_string();
        marmor_core::attributes::check_name(&n).map_err(|e| format!("{ctx}: {k}: {e}"))?;
        Ok(Some(n))
    };
    // mode="simple" (Blender's default) or "complex" (Blender's Complex mode, for non-manifold
    // input); each has options the other lacks.
    let complex = match kw.get("mode").map(|v| v.as_str(ctx)).transpose()?.map(str::to_ascii_lowercase).as_deref() {
        None | Some("simple") => false,
        Some("complex") => true,
        Some(m) => return Err(format!("{ctx}: mode must be \"simple\" or \"complex\" (got \"{m}\")")),
    };
    const COMPLEX_ONLY: [&str; 4] = ["thickness_mode", "boundary", "flat_faces", "merge_threshold"];
    const SIMPLE_ONLY: [&str; 5] = ["even", "quality_normals", "crease_inner", "crease_outer", "crease_rim"];
    if !complex {
        if let Some(k) = COMPLEX_ONLY.iter().find(|k| kw.contains_key(**k)) {
            return Err(format!("{ctx}: {k}= is a Complex-mode option; add mode=\"complex\""));
        }
    } else if let Some(k) = SIMPLE_ONLY.iter().find(|k| kw.contains_key(**k)) {
        let hint = if *k == "even" { " (use thickness_mode=\"even\")" } else { "" };
        return Err(format!("{ctx}: {k}= is a Simple-mode option; Blender's Complex mode has none{hint}"));
    }
    let opts = marmor_core::solidify_simple::SolidifyOpts {
        thickness: t,
        offset: arg(pos, kw, 1, &["offset"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(-1.0),
        even: flag("even", false)?,
        quality_normals: flag("quality_normals", false)?,
        rim: flag("rim", true)?,
        rim_only: flag("rim_only", false)?,
        flip: flag("flip", false)?,
        clamp: kw.get("clamp").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0),
        angle_clamp: flag("angle_clamp", false)?,
        vertex_factor: if complex { None } else { super::attr_ops::vgroup_factor_weights(mesh, kw, 0.0, ctx)? },
        material_offset: int("material_offset")?,
        material_offset_rim: int("material_offset_rim")?,
        crease_inner: num("crease_inner")?,
        crease_outer: num("crease_outer")?,
        crease_rim: num("crease_rim")?,
        bevel_convex: num("bevel_convex")?,
        shell_vgroup: name("shell_vgroup")?,
        rim_vgroup: name("rim_vgroup")?,
    };
    let (out, extras) = if complex {
        use marmor_core::solidify_complex::{BoundaryMode, ComplexOpts, ThicknessMode};
        let word = |k: &str| kw.get(k).map(|v| v.as_str(ctx).map(str::to_string)).transpose();
        let thickness_mode = match word("thickness_mode")? {
            None => ThicknessMode::Constraints,
            Some(s) => ThicknessMode::parse(&s).ok_or(format!("{ctx}: thickness_mode must be {} (got \"{s}\")", ThicknessMode::NAMES))?,
        };
        let boundary = match word("boundary")? {
            None => BoundaryMode::None,
            Some(s) => BoundaryMode::parse(&s).ok_or(format!("{ctx}: boundary must be {} (got \"{s}\")", BoundaryMode::NAMES))?,
        };
        let weights = super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?;
        let flat_faces = flag("flat_faces", false)?;
        if flat_faces && weights.is_none() {
            return Err(format!("{ctx}: flat_faces=true needs vgroup=\"name\" (each face takes the smallest weight of its vertices)"));
        }
        let vgroup_factor = num("vgroup_factor")?;
        if !(0.0..=1.0).contains(&vgroup_factor) {
            return Err(format!("{ctx}: vgroup_factor must be in 0..1"));
        }
        let merge_threshold = kw.get("merge_threshold").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1e-4);
        let c = ComplexOpts { thickness_mode, boundary, flat_faces, merge_threshold, weights, vgroup_factor };
        marmor_core::solidify_complex::solidify_complex(mesh, &opts, &c, op_id).map_err(|e| format!("{ctx}: {e}"))?
    } else {
        marmor_core::solidify_simple::solidify_ex(mesh, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?
    };
    p.pending_solidify = (!extras.is_empty()).then_some(extras);
    Ok(out)
}

/// `triangulate(min_verts=4, quad_method="shortest"|"beauty"|"fixed"|"fixed_alternate"|"longest")`.
fn triangulate(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let min_verts = arg(pos, kw, 0, &["min_verts"]).map(|v| v.as_num(ctx).and_then(|n| whole_count(n, ctx))).transpose()?.unwrap_or(4);
    let name = kw.get("quad_method").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("shortest");
    let method = marmor_core::tri_methods::QuadMethod::parse(name)
        .ok_or(format!("{ctx}: quad_method must be \"beauty\", \"fixed\", \"fixed_alternate\", \"shortest\" or \"longest\""))?;
    let ngon_name = kw.get("ngon_method").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("beauty");
    let ngon = marmor_core::tri_methods::NgonMethod::parse(ngon_name).ok_or(format!("{ctx}: ngon_method must be \"beauty\" or \"clip\""))?;
    marmor_core::tri_methods::triangulate_ex(mesh, min_verts, method, ngon).map_err(|e| format!("{ctx}: {e}"))
}

/// `build(fraction, reverse=false, random=false, seed=0)`: Blender's Build modifier at one moment:
/// the first `floor(fraction * faces)` faces in face order (in a seeded random order with
/// `random`; `reverse` plays it backwards, keeping `1 - fraction`); the result is an open surface.
fn build(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let frac = arg(pos, kw, 0, &["fraction", "f"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
    if !(0.0..=1.0).contains(&frac) {
        return Err(format!("{ctx}: fraction must be between 0 and 1 (Blender's frame / length)"));
    }
    let reverse = kw.get("reverse").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    let random = kw.get("random").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    // Blender's Seed: a whole number from 1 (its default) to 1048574.
    let seed = match kw.get("seed") {
        None => 1,
        Some(v) => {
            let s = v.as_num(ctx)?;
            if !(1.0..=1_048_574.0).contains(&s) || s.fract() != 0.0 {
                return Err(format!("{ctx}: seed must be a whole number from 1 to 1048574 (Blender's range)"));
            }
            s as u32
        }
    };
    let nf = mesh.faces.len();
    // Reverse plays the build backwards: at the same moment 1 - fraction of the faces remain.
    let frac = if reverse { 1.0 - frac } else { frac };
    let k = (frac * nf as f64).floor() as usize;
    if k >= nf {
        return Ok(mesh.clone());
    }
    if k == 0 {
        return Err(format!("{ctx}: fraction {frac} keeps no face"));
    }
    let mut order: Vec<usize> = (0..nf).collect();
    if random {
        blender_shuffle(&mut order, seed);
    }
    // The kept faces in build order (Blender's face order; the original order unless random).
    let mut out = mesh.clone();
    out.faces = order[..k].iter().map(|&f| mesh.faces[f].clone()).collect();
    out.compact_unused_verts();
    marmor_core::surface::mark_surface(&mut out);
    let inv = marmor_core::invariants::MeshInvariants::compute(&out);
    if !inv.is_valid_surface() {
        return Err(format!("{ctx}: the first {k} faces do not form a valid surface (they touch at single vertices: NMV={})", inv.non_manifold_verts));
    }
    p.scene.push_note(format!("build: {k} of {nf} faces"));
    Ok(out)
}

/// Blender's `BLI_array_randomize`: its 48-bit linear congruential generator seeded with `seed`,
/// swapping each element from the last down with a random one.
fn blender_shuffle(v: &mut [usize], seed: u32) {
    const MASK: u64 = 0xFFFF_FFFF_FFFF;
    let n = v.len() as u64;
    if n <= 1 {
        return;
    }
    let mut x = ((u64::from(seed) << 16) | 0x330E) & MASK;
    for i in (0..v.len()).rev() {
        x = (0x5_DEEC_E66D_u64.wrapping_mul(x).wrapping_add(0xB)) & MASK;
        let j = (((x >> 17) & 0xFFFF_FFFF) % n) as usize;
        v.swap(i, j);
    }
}

/// `subsurf(levels, crease, limit_surface=true)`: Blender's Subdivision Surface. By default the
/// vertices sit on the Catmull-Clark limit surface (Blender's "Use Limit Surface", on by default);
/// `limit_surface=false` gives the subdivided cage's own positions.
fn subsurf_limit(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let lv = arg(pos, kw, 0, &["levels", "level", "n"]).map(|v| v.as_num(ctx).and_then(|n| whole_count(n, ctx))).transpose()?.unwrap_or(1);
    let crease_deg = match arg(pos, kw, 1, &["crease"]) {
        None | Some(Val::Bool(false)) => None,
        Some(Val::Bool(true)) => Some(55.0),
        Some(Val::Num(d)) if d.is_finite() => (*d > 0.0).then_some(*d),
        _ => return Err(format!("{ctx}: invalid crease value (expected bool or finite angle in degrees)")),
    };
    let limit = kw.get("limit_surface").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    super::warn_if_clamped(p.scene, "subsurf", "levels", lv, 0, 4);
    let lv = lv.min(4);
    let max_faces = p.scene.max_faces_per_part;
    if max_faces > 0 && lv > 0 {
        let corners: usize = mesh.faces.iter().map(|f| f.verts.len()).sum();
        let est = corners.saturating_mul(4usize.saturating_pow((lv - 1) as u32));
        if est > max_faces {
            return Err(format!("{ctx}: subsurf({lv}) would produce ~{est} faces, exceeding max_faces_per_part ({max_faces})"));
        }
    }
    let simple = match kw.get("type") {
        None => false,
        Some(v) => match v.as_str(ctx)?.to_ascii_lowercase().as_str() {
            "simple" => true,
            "catmull_clark" | "catmull-clark" | "cc" => false,
            other => return Err(format!("{ctx}: type must be \"catmull_clark\" or \"simple\" (got \"{other}\")")),
        },
    };
    let preserve_corners = match kw.get("boundary") {
        None => false,
        Some(v) => match v.as_str(ctx)?.to_ascii_lowercase().as_str() {
            "all" | "smooth" => false,
            "keep_corners" | "preserve_corners" | "corners" => true,
            other => return Err(format!("{ctx}: boundary must be \"all\" or \"keep_corners\" (got \"{other}\")")),
        },
    };
    let use_creases = kw.get("use_creases").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    if simple && (kw.contains_key("limit_surface") || crease_deg.is_some()) {
        return Err(format!("{ctx}: type=\"simple\" does not smooth, so limit_surface= and crease= do not apply"));
    }
    let limit = limit && !simple;
    let quality = match opt_num(kw, "quality", ctx)? {
        None => 3,
        Some(q) if q.fract() == 0.0 && (1.0..=10.0).contains(&q) => whole_count(q, ctx)?,
        Some(q) => return Err(format!("{ctx}: quality must be a whole number from 1 to 10 (got {q})")),
    };
    let uv_smooth = match kw.get("uv_smooth") {
        None => marmor_core::subsurf_limit::UvSmooth::default(),
        Some(v) => marmor_core::subsurf_limit::UvSmooth::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
    };
    // Blender's Use Custom Normals (off by default: the result has no custom normals).
    let use_custom_normals = kw.get("use_custom_normals").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    let opts = marmor_core::subsurf_limit::SubsurfOpts { levels: lv, crease_deg, limit, simple, preserve_corners, use_creases, quality, uv_smooth };
    let out = marmor_core::subsurf_limit::subsurf_ex(mesh, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    if lv > 0 && !simple && has_concave_face(mesh) {
        subsurf_fold_check(mesh, &out, crease_deg.is_some(), ctx)?;
    }
    p.pending_drop_normals = lv > 0 && !use_custom_normals;
    Ok(out)
}

/// True when some face of 4 or more corners is concave in its own (Newell) plane.
fn has_concave_face(mesh: &PolyMesh) -> bool {
    mesh.faces.iter().any(|f| {
        let n = f.verts.len();
        if n < 4 || f.verts.iter().any(|&v| v >= mesh.verts.len()) {
            return false;
        }
        let p = |i: usize| mesh.verts[f.verts[i % n]];
        let nrm = (0..n).fold(Vec3::ZERO, |s, i| s + p(i).cross(p(i + 1)));
        if nrm.len_sq() <= 1e-24 {
            return false;
        }
        (0..n).any(|i| {
            let (a, b, c) = (p(i + n - 1), p(i), p(i + 1));
            let t = (b - a).cross(c - b);
            t.dot(nrm) < -1e-9 * t.len() * nrm.len()
        })
    })
}

/// Catmull-Clark puts the face point of a concave n-gon at its centroid, which can lie outside
/// the polygon: kept sharp (crease) or not shrunk enough, its fan of new quads folds over and the
/// part passes through itself. Blender's Subdivision Surface folds the same way, silently; Marmor
/// refuses the part anyway, so say here what caused it instead of a generic self-intersection.
fn subsurf_fold_check(before: &PolyMesh, out: &PolyMesh, creased: bool, ctx: &str) -> Result<(), String> {
    use marmor_core::boolean::{check_self_intersections, check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
    let (after, at) = check_self_intersections_with_witness(out, SELF_INTERSECTION_BUDGET);
    if after != OverlapCheck::Overlap || check_self_intersections(before, SELF_INTERSECTION_BUDGET) != OverlapCheck::Clear {
        return Ok(());
    }
    let near = at.filter(|p| p.is_finite()).map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
    let drop = if creased { " or subdivide without crease=" } else { "" };
    Err(format!(
        "{ctx}: subsurf: the result passes through itself{near}: the face point of a concave n-gon lies outside it, so its fan of new faces folds over (Blender's Subdivision Surface folds the same way). Split the concave n-gons into convex faces first (triangulate(min_verts=5)){drop}"
    ))
}

fn wireframe(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    // Blender's Wireframe: thickness 0.02, Boundary off.
    let t = arg(pos, kw, 0, &["thickness", "t"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.02);
    let offset = arg(pos, kw, 1, &["offset"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let replace = arg(pos, kw, 2, &["replace"]).map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    let flag = |k: &str, d: bool| kw.get(k).map(|v| v.as_bool(ctx)).transpose().map(|b| b.unwrap_or(d));
    let opts = marmor_core::wireframe::WireframeOpts {
        thickness: t,
        offset,
        replace,
        even: flag("even", true)?,
        relative: flag("relative", false)?,
        boundary: flag("boundary", false)?,
        vertex_factor: vgroup_factor(mesh, kw, ctx)?,
        crease: wire_crease(kw, ctx)?,
        material_offset: match opt_num(kw, "material_offset", ctx)? {
            None => 0,
            Some(m) if m.fract() == 0.0 && m.abs() < 32768.0 => {
                #[expect(clippy::cast_possible_truncation, reason = "checked whole number in i16 range")]
                let m = m as i32;
                m
            }
            Some(m) => return Err(format!("{ctx}: material_offset must be a whole number (got {m})")),
        },
    };
    let out = marmor_core::wireframe::wireframe_with(mesh, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("wireframe: {} struts, {} faces", marmor_core::wireframe::edge_count(mesh), out.faces.len()));
    Ok(out)
}

/// Wireframe Crease Edges: `crease=w` (or `true` = 1), Blender's `use_crease=true, crease_weight=w`.
fn wire_crease(kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<f64>, String> {
    let weight = opt_num(kw, "crease_weight", ctx)?;
    let on = match kw.get("crease").or_else(|| kw.get("use_crease")) {
        None => weight.is_some().then_some(weight.unwrap_or(1.0)),
        Some(Val::Bool(b)) => b.then_some(weight.unwrap_or(1.0)),
        Some(v) => Some(v.as_num(ctx)?),
    };
    match on {
        Some(w) if !(0.0..=1.0).contains(&w) => Err(format!("{ctx}: the crease weight must be between 0 and 1 (got {w})")),
        o => Ok(o),
    }
}

// ---------------------------------------------------------------------------------------------
// merge (G12)
// ---------------------------------------------------------------------------------------------

/// `merge(distance)` / `merge()` is Merge by Distance; `merge(sel, at=)` (a selection) is the
/// edit-mode Merge and is handled by the edit tools.
fn merge_is_distance(pos: &[Val], kw: &HashMap<String, Val>) -> bool {
    let sel_form = matches!(pos.first(), Some(Val::Str(_))) || ["faces", "edges", "verts", "at"].iter().any(|k| kw.contains_key(*k));
    !sel_form
}

fn merge(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    // Blender's Merge by Distance default (the Weld modifier's is 0.001).
    let d = arg(pos, kw, 0, &["distance", "dist", "d"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0001);
    let mode = match arg(pos, kw, 1, &["mode"]) {
        Some(v) => md::MergeMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => md::MergeMode::All,
    };
    // Blender's Weld vertex group: only vertices with weight > 0 merge; inverted, only those
    // with weight 0 (MOD_weld: `(weight > 0) != invert`). The helper returns 1 - w when inverted.
    let inv = matches!(kw.get("invert_vgroup"), Some(Val::Bool(true)));
    let only: Option<Vec<bool>> = super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?
        .map(|w| w.iter().map(|&x| if inv { x >= 1.0 } else { x > 0.0 }).collect());
    let (out, rep) = md::merge_by_distance_masked(mesh, d, mode, only.as_deref()).map_err(|e| format!("{ctx}: {e}"))?;
    let kind = if mesh.surface && !out.surface { "; no open edge left, the part is a solid" } else { "" };
    p.scene.push_note(format!(
        "merge: merged {} vertex(es), removed {} face(s){kind}",
        rep.merged_verts, rep.removed_faces
    ));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// mirror / symmetrize (G6)
// ---------------------------------------------------------------------------------------------

/// Blender's default Mirror merge distance.
const MIRROR_MERGE: f64 = 0.001;

fn axis_letters(s: &str, ctx: &str) -> Result<Vec<char>, String> {
    let mut out = Vec::new();
    for c in s.chars() {
        let c = c.to_ascii_lowercase();
        if !matches!(c, 'x'..='z') {
            return Err(format!("{ctx}: invalid mirror axis '{s}' (use x, y, z or a combination like \"xy\")"));
        }
        if !out.contains(&c) {
            out.push(c);
        }
    }
    if out.is_empty() {
        return Err(format!("{ctx}: empty mirror axis"));
    }
    Ok(out)
}

/// Every `mirror` call: Blender's Mirror modifier with Merge on (distance 0.001) by default.
fn mirror(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let mut axes: Vec<char> = Vec::new();
    let mut union: Option<bool> = None;
    for v in pos {
        match v {
            Val::Str(s) => {
                for c in axis_letters(s, ctx)? {
                    if !axes.contains(&c) {
                        axes.push(c);
                    }
                }
            }
            Val::Bool(b) => union = Some(*b),
            _ => return Err(format!("{ctx}: positional arguments are axes (x, y, z) and union (true/false)")),
        }
    }
    if let Some(v) = kw.get("axis") {
        for c in axis_letters(v.as_str(ctx)?, ctx)? {
            if !axes.contains(&c) {
                axes.push(c);
            }
        }
    }
    let union = match kw.get("union") {
        Some(v) => v.as_bool(ctx)?,
        None => union.unwrap_or(true),
    };
    let point = kw.get("point").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO);
    let planes = match kw.get("normal") {
        Some(v) => {
            if !axes.is_empty() {
                return Err(format!("{ctx}: give either axes or normal=, not both"));
            }
            vec![MirrorPlane::new(point, v.as_vec3(ctx)?).map_err(|e| format!("{ctx}: {e}"))?]
        }
        None => {
            if axes.is_empty() {
                // Blender's Mirror modifier default: the X axis.
                axes.push('x');
            }
            axes.iter().map(|&a| MirrorPlane::axis(a, point)).collect::<Result<Vec<_>, _>>().map_err(|e| format!("{ctx}: {e}"))?
        }
    };
    let mirror_groups = kw.get("mirror_vgroups").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    let planes_for_groups = planes.clone();
    let opts = md::MirrorOpts {
        planes,
        union,
        bisect: kw.get("bisect").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
        flip: kw.get("flip").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
        merge: Some(opt_num(kw, "merge", ctx)?.unwrap_or(MIRROR_MERGE)),
    };
    let (out, booleans) = md::mirror_report(mesh, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    // The swap runs after the attribute carry has put the groups on the result.
    p.pending_mirror_groups = mirror_groups.then(|| (mesh.clone(), planes_for_groups));
    if !opts.union {
        super::topo_ops::defer_shell_check(
            ctx,
            "mirror",
            "with union=false the reflection and the original",
            "drop union=false (the default welds the reflection on at the plane), bisect=true to cut a crossing part at the plane first, merge(d) afterwards, or move the part off the plane to leave a gap",
        );
    }
    if booleans > 0 {
        p.scene.push_note(format!(
            "mirror: the part crosses the mirror plane, so {} joined with a boolean union (bisect=true cuts it at the plane instead)",
            if booleans == 1 { "the copy was".to_string() } else { format!("{booleans} copies were") }
        ));
    }
    Ok(out)
}

/// Blender's Mirror Vertex Groups (on by default): on the mirrored copy, weights of a group
/// named `X.L` go to `X.R` and back (Blender's name flipping), for pairs the part has both of.
/// A copy is a vertex that is not an input vertex; it is mirrored across an odd number of planes
/// when its reflection through an odd subset of the planes is an input vertex.
pub(super) fn swap_mirrored_groups(out: &mut PolyMesh, input: &PolyMesh, planes: &[MirrorPlane]) {
    let names = marmor_core::attributes::vertex_groups(out);
    let pairs: Vec<(String, String)> = names
        .iter()
        .filter_map(|a| marmor_core::vgroups::flip_name(a).filter(|b| names.contains(b) && a < b).map(|b| (a.clone(), b)))
        .collect();
    if pairs.is_empty() {
        return;
    }
    let tol = 1e-6 * input.aabb().size().len().fmax(1e-9);
    let cell = tol * 4.0;
    let key = |p: Vec3| ((p.x / cell).round() as i64, (p.y / cell).round() as i64, (p.z / cell).round() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<Vec3>> = HashMap::default();
    for &p in &input.verts {
        grid.entry(key(p)).or_default().push(p);
    }
    let is_input = |q: Vec3| {
        let (x, y, z) = key(q);
        (-1..=1).any(|dx| (-1..=1).any(|dy| (-1..=1).any(|dz| grid.get(&(x + dx, y + dy, z + dz)).is_some_and(|c| c.iter().any(|&p| (p - q).len() <= tol)))))
    };
    let reflect = |p: Vec3, pl: &MirrorPlane| p - pl.normal * (2.0 * (p - pl.point).dot(pl.normal));
    let n = planes.len().min(8);
    let mut odd: Vec<usize> = Vec::new();
    for (v, &p) in out.verts.iter().enumerate() {
        if is_input(p) {
            continue;
        }
        let mut subsets: Vec<u32> = (1..(1u32 << n)).collect();
        subsets.sort_by_key(|s| s.count_ones());
        if let Some(s) = subsets.into_iter().find(|&s| {
            let mut q = p;
            for (k, pl) in planes.iter().enumerate().take(n) {
                if s & (1 << k) != 0 {
                    q = reflect(q, pl);
                }
            }
            is_input(q)
        }) {
            if s.count_ones() % 2 == 1 {
                odd.push(v);
            }
        }
    }
    for (a, b) in pairs {
        let (Ok(mut ga), Ok(mut gb)) = (marmor_core::vgroups::Group::read(out, &a), marmor_core::vgroups::Group::read(out, &b)) else {
            continue;
        };
        for &v in &odd {
            std::mem::swap(&mut ga.w[v], &mut gb.w[v]);
            std::mem::swap(&mut ga.member[v], &mut gb.member[v]);
        }
        ga.write(out);
        gb.write(out);
    }
}

fn symmetrize(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let point = kw.get("point").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO);
    let plane = match kw.get("normal") {
        Some(v) => {
            if arg(pos, kw, 0, &["axis"]).is_some() {
                return Err(format!("{ctx}: give either an axis or normal=, not both"));
            }
            MirrorPlane::new(point, v.as_vec3(ctx)?)
        }
        None => {
            let a = arg(pos, kw, 0, &["axis"]).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("x");
            let mut it = a.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => MirrorPlane::axis(c, point),
                _ => Err(format!("invalid symmetrize axis '{a}' (use x, y or z)")),
            }
        }
    }
    .map_err(|e| format!("{ctx}: {e}"))?;
    let side = match arg(pos, kw, 1, &["side"]) {
        None => -1.0,
        Some(Val::Num(n)) if *n != 0.0 => n.signum(),
        Some(Val::Str(s)) if matches!(s.as_str(), "-" | "neg" | "negative" | "-x" | "-y" | "-z") => -1.0,
        Some(Val::Str(s)) if matches!(s.as_str(), "+" | "pos" | "positive" | "+x" | "+y" | "+z") => 1.0,
        Some(_) => return Err(format!("{ctx}: side must be \"-\" (keep the negative half, default) or \"+\"")),
    };
    md::symmetrize(mesh, plane, side, op_id).map_err(|e| format!("{ctx}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// array (G1)
// ---------------------------------------------------------------------------------------------

fn array_is_extended(kw: &HashMap<String, Val>) -> bool {
    ["rot", "scale", "relative", "fit", "along", "merge", "start_cap", "end_cap", "uv_offset", "merge_first_last"].iter().any(|k| kw.contains_key(*k))
}

fn array(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let count = arg(pos, kw, 0, &["count", "n"]).map(|v| v.as_num(ctx).and_then(|n| whole_count(n, ctx))).transpose()?;
    // Blender's Fit Type Fixed Count with count 2, unless a fit length or curve is given.
    let count = match count {
        None if !kw.contains_key("fit") && !kw.contains_key("along") => Some(2),
        c => c,
    };
    let step = arg(pos, kw, 1, &["step"]).map(|v| v.as_vec3(ctx)).transpose()?;
    // Blender's Relative Offset (1, 0, 0) is on by default; a step alone is the Constant Offset
    // with Relative Offset off (Marmor's step).
    let relative = match kw.get("relative") {
        Some(v) => Some(v.as_vec3(ctx)?),
        None if step.is_none() => Some(Vec3::X),
        None => None,
    };
    let scale = match kw.get("scale") {
        None => Vec3::splat(1.0),
        Some(Val::Num(s)) => Vec3::splat(*s),
        Some(v) => v.as_vec3(ctx)?,
    };
    let along = kw.get("along").map(|v| v.as_vec3_list(ctx)).transpose()?;
    let fit_length = opt_num(kw, "fit", ctx)?;
    let cap = |k: &str| kw.get(k).map(|v| v.as_mesh(ctx)).transpose();
    let opts = md::ArrayOpts {
        count,
        step: step.unwrap_or(Vec3::ZERO),
        relative: relative.unwrap_or(Vec3::ZERO),
        rot_deg: kw.get("rot").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO),
        scale,
        fit_length,
        along,
        // merge=true is Blender's Merge with its default distance 0.01.
        merge: match kw.get("merge") {
            Some(Val::Bool(true)) => Some(0.01),
            Some(Val::Bool(false)) | None => None,
            Some(v) => Some(v.as_num(ctx)?),
        },
        union: arg(pos, kw, 2, &["union"]).map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true),
        start_cap: cap("start_cap")?,
        end_cap: cap("end_cap")?,
        max_faces: p.scene.max_faces_per_part,
        uv_offset: match kw.get("uv_offset") {
            None => (0.0, 0.0),
            Some(Val::List(c)) if c.len() == 2 => (c[0].as_num(ctx)?, c[1].as_num(ctx)?),
            Some(_) => return Err(format!("{ctx}: uv_offset takes (u, v)")),
        },
        merge_first_last: match kw.get("merge_first_last") {
            None => false,
            Some(_) if !kw.contains_key("merge") => return Err(format!("{ctx}: merge_first_last= is read with merge=")),
            Some(v) => v.as_bool(ctx)?,
        },
    };
    let (out, n) = md::array(mesh, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    if count.is_none() {
        p.scene.push_note(format!("array: {n} copies fit"));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// screw (G8) and skin (G9) constructors
// ---------------------------------------------------------------------------------------------

/// Points as 3D: `(x, z)` pairs lie in the XZ plane (like `revolve`), `(x, y, z)` as given.
fn points_3d(v: &Val, ctx: &str) -> Result<Vec<Vec3>, String> {
    let Val::List(items) = v else { return Err(format!("{ctx}: expected a list of points [(x, z), ...] or [(x, y, z), ...]")) };
    items
        .iter()
        .map(|it| match it {
            Val::List(c) if c.len() == 2 => Ok(Vec3::new(c[0].as_num(ctx)?, 0.0, c[1].as_num(ctx)?)),
            Val::List(c) if c.len() == 3 => it.as_vec3(ctx),
            _ => Err(format!("{ctx}: expected a list of points [(x, z), ...] or [(x, y, z), ...]")),
        })
        .collect()
}

fn axis_dir(v: &Val, ctx: &str) -> Result<Vec3, String> {
    match v {
        Val::Str(s) => match s.to_ascii_lowercase().as_str() {
            "x" => Ok(Vec3::X),
            "y" => Ok(Vec3::Y),
            "z" => Ok(Vec3::Z),
            _ => Err(format!("{ctx}: axis must be \"x\", \"y\", \"z\" or a direction (x, y, z)")),
        },
        _ => v.as_vec3(ctx),
    }
}

/// `screw(...)`, `skin(...)` and `polyhedron(...)`; placement (`rot=`, `at=`, `z0=`) is applied by the caller.
pub(super) fn primitive(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    match name {
        "screw" => {
            let prof = arg(pos, kw, 0, &["profile", "points", "pts"]).ok_or(format!("{ctx}: missing profile [(x, z), ...]"))?;
            let profile = points_3d(prof, ctx)?;
            let angle = opt_num(kw, "angle", ctx)?.unwrap_or(360.0);
            let steps = match kw.get("steps") {
                Some(v) => whole_count(v.as_num(ctx)?, ctx)?,
                // Blender's Screw: 16 steps over the whole angle.
                None => 16,
            };
            let iterations = match kw.get("iterations") {
                Some(v) => whole_count(v.as_num(ctx)?, ctx)?,
                None => 1,
            };
            let opts = marmor_core::screw::ScrewOpts {
                axis: kw.get("axis").map(|v| axis_dir(v, ctx)).transpose()?.unwrap_or(Vec3::Z),
                origin: kw.get("origin").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO),
                angle_deg: angle,
                screw: opt_num(kw, "screw", ctx)?.unwrap_or(0.0),
                steps,
                iterations,
                flip: kw.get("flip").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
                merge: opt_num(kw, "merge", ctx)?.unwrap_or(0.0),
                uvs: kw.get("calc_uvs").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true),
                stretch_u: kw.get("stretch_u").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
                stretch_v: kw.get("stretch_v").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
            };
            let mut m = marmor_core::screw::screw(&profile, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
            // Blender's Smooth Shading (on by default).
            if kw.get("smooth").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true) {
                m.smooth_angle_deg = Some(180.0);
            }
            if m.surface {
                p.scene.push_note("screw: open profile, the part is an open surface".to_string());
            }
            Ok(m)
        }
        "polyhedron" => {
            let missing = || format!("{ctx}: write polyhedron([(x, y, z), ...], [[0, 1, 2, 3], ...])");
            let index = |v: &Val| whole_count(v.as_num(ctx)?, ctx);
            let items = |v: &Val, what: &str| match v {
                Val::List(l) => Ok(l.clone()),
                _ => Err(format!("{ctx}: {what}")),
            };
            // A list of (name, [entries]) pairs, for tags= and weights=.
            let named = |k: &str, what: &str| -> Result<Vec<(String, Vec<Val>)>, String> {
                let Some(v) = kw.get(k) else { return Ok(Vec::new()) };
                items(v, what)?
                    .iter()
                    .map(|e| match e {
                        Val::List(l) if l.len() == 2 => Ok((l[0].as_str(ctx)?.trim().to_string(), items(&l[1], what)?)),
                        _ => Err(format!("{ctx}: {what}")),
                    })
                    .collect()
            };
            let faces = items(arg(pos, kw, 1, &["faces"]).ok_or_else(missing)?, "faces is a list of index lists, e.g. [[0, 1, 2, 3], ...]")?;
            let opts = marmor_core::polyhedron::Polyhedron {
                points: arg(pos, kw, 0, &["points", "pts", "verts"]).ok_or_else(missing)?.as_vec3_list(ctx)?,
                faces: faces.iter().map(|f| items(f, "each face is a list of point indices")?.iter().map(index).collect()).collect::<Result<_, _>>()?,
                tags: named("tags", "tags is a list of (\"name\", [face, ...])")?.into_iter().map(|(n, l)| Ok((n, l.iter().map(index).collect::<Result<_, String>>()?))).collect::<Result<_, String>>()?,
                weights: named("weights", "weights is a list of (\"bone\", [(point, weight), ...])")?
                    .into_iter()
                    .map(|(n, l)| {
                        let pairs = l.iter().map(|e| match e {
                            Val::List(p) if p.len() == 2 => Ok((index(&p[0])?, p[1].as_num(ctx)?)),
                            _ => Err(format!("{ctx}: a weight is a (point, weight) pair")),
                        });
                        Ok((n, pairs.collect::<Result<_, String>>()?))
                    })
                    .collect::<Result<_, String>>()?,
            };
            let (m, r) = marmor_core::polyhedron::polyhedron(&opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
            let kind = if r.open_edges > 0 { format!("open surface, {} open edges", r.open_edges) } else { "solid".to_string() };
            p.scene.push_note(format!("polyhedron: {} faces, {} quads, {kind}{}", m.faces.len(), r.quads, if r.turned { ", faces turned to look out" } else { "" }));
            Ok(m)
        }
        "skin" => {
            let pts_v = arg(pos, kw, 0, &["points", "pts"]).ok_or(format!("{ctx}: missing points [(x, y, z), ...]"))?;
            let points = pts_v.as_vec3_list(ctx)?;
            let edges = match arg(pos, kw, 1, &["edges"]) {
                Some(v) => v
                    .as_vec2_list(ctx)?
                    .into_iter()
                    .map(|(a, b)| Ok((whole_count(a, ctx)?, whole_count(b, ctx)?)))
                    .collect::<Result<Vec<_>, String>>()?,
                // No edges: a chain through the points in order.
                None => (1..points.len()).map(|i| (i - 1, i)).collect(),
            };
            let volume = match kw.get("method") {
                None => kw.contains_key("voxel"),
                Some(v) => match v.as_str(ctx)?.to_ascii_lowercase().as_str() {
                    "volume" | "sdf" => true,
                    "cage" | "blender" => false,
                    other => return Err(format!("{ctx}: method must be \"cage\" (Blender's Skin) or \"volume\" (got \"{other}\")")),
                },
            };
            if volume {
                for k in ["root", "loose", "branch_smoothing", "symmetry", "smooth"] {
                    if kw.contains_key(k) {
                        return Err(format!("{ctx}: {k}= belongs to Blender's cage (method=\"cage\"), not method=\"volume\""));
                    }
                }
                let radii = match arg(pos, kw, 2, &["radii", "radius", "r"]) {
                    None => vec![0.1; points.len()],
                    Some(Val::Num(r)) => vec![*r; points.len()],
                    Some(Val::List(items)) => items.iter().map(|v| v.as_num(ctx)).collect::<Result<Vec<_>, _>>()?,
                    Some(_) => return Err(format!("{ctx}: radius must be a number or a list with one radius per point")),
                };
                let opts = marmor_core::skin::SkinOpts { points, edges, radii, voxel: opt_num(kw, "voxel", ctx)? };
                let (m, rep) = marmor_core::skin::skin(&opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                p.scene.push_note(format!("skin (volume): voxel {:.4}, {} shell(s), {} faces", rep.voxel, rep.shells, m.faces.len()));
                return Ok(m);
            }
            let n = points.len();
            let pair = |v: &Val| -> Result<(f64, f64), String> {
                match v {
                    Val::Num(r) => Ok((*r, *r)),
                    Val::List(p) if p.len() == 2 => Ok((p[0].as_num(ctx)?, p[1].as_num(ctx)?)),
                    _ => Err(format!("{ctx}: a radius is a number or an (x, y) pair")),
                }
            };
            let radii: Vec<(f64, f64)> = match arg(pos, kw, 2, &["radii", "radius", "r"]) {
                None => vec![(0.25, 0.25); n],
                Some(Val::Num(r)) => vec![(*r, *r); n],
                Some(Val::List(items)) if items.len() == 2 && n != 2 && items.iter().all(|v| matches!(v, Val::Num(_))) => vec![pair(&Val::List(items.clone()))?; n],
                Some(Val::List(items)) => {
                    if items.len() != n {
                        return Err(format!("{ctx}: radius list has {} entries for {n} points (one radius or (x, y) pair per point, or one for all)", items.len()));
                    }
                    items.iter().map(pair).collect::<Result<Vec<_>, _>>()?
                }
                Some(_) => return Err(format!("{ctx}: radius must be a number, an (x, y) pair, or one per point")),
            };
            let index_list = |k: &str| -> Result<Vec<bool>, String> {
                let mut out = vec![false; n];
                let items: Vec<Val> = match kw.get(k) {
                    None => return Ok(out),
                    Some(Val::List(items)) => items.clone(),
                    Some(v) => vec![v.clone()],
                };
                for it in items {
                    let i = whole_count(it.as_num(ctx)?, ctx)?;
                    if i >= n {
                        return Err(format!("{ctx}: {k}= point {i} does not exist ({n} points)"));
                    }
                    out[i] = true;
                }
                Ok(out)
            };
            let roots = index_list("root")?;
            let loose = index_list("loose")?;
            let branch_smoothing = opt_num(kw, "branch_smoothing", ctx)?.unwrap_or(0.0);
            if !(0.0..=1.0).contains(&branch_smoothing) {
                return Err(format!("{ctx}: branch_smoothing must be in 0..1"));
            }
            let symmetry = match kw.get("symmetry") {
                None => [true, false, false],
                Some(Val::Bool(false)) => [false; 3],
                Some(v) => {
                    let s = v.as_str(ctx)?.to_ascii_lowercase();
                    if s == "none" {
                        [false; 3]
                    } else {
                        if s.is_empty() || !s.chars().all(|c| "xyz".contains(c)) {
                            return Err(format!("{ctx}: symmetry is a string of axes such as \"x\" or \"xz\", or \"none\""));
                        }
                        [s.contains('x'), s.contains('y'), s.contains('z')]
                    }
                }
            };
            let smooth_shade = kw.get("smooth").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
            let opts = marmor_core::skin_cage::SkinCageOpts { points, edges, radii, roots, loose, branch_smoothing, symmetry, smooth_shade };
            let (m, rep) = marmor_core::skin_cage::skin_cage(&opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
            let det = if rep.detached_frames > 0 { format!(", {} frame(s) inside a branch hull attached to it", rep.detached_frames) } else { String::new() };
            p.scene.push_note(format!("skin: Blender cage, {} branch point(s){det}, {} faces", rep.branch_points, m.faces.len()));
            Ok(m)
        }
        _ => Err(format!("{ctx}: unknown function '{name}'")),
    }
}

// ---------------------------------------------------------------------------------------------
// poke, tris_to_quads, beautify (G11), edge_split (G4), decimate modes (G3)
// ---------------------------------------------------------------------------------------------

fn face_sel(mesh: &PolyMesh, v: Option<&Val>, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    let Some(v) = v else { return Ok(None) };
    let s = v.as_str(ctx)?;
    let sel = marmor_core::selector::FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?;
    let f = sel.select(mesh);
    if f.is_empty() {
        return Err(format!("{ctx}: the selector \"{s}\" matched no faces"));
    }
    Ok(Some(f))
}

fn angle_arg(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, default: f64, ctx: &str) -> Result<f64, String> {
    Ok(arg(pos, kw, idx, &["angle"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(default))
}

fn poke(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let faces = face_sel(mesh, arg(pos, kw, 0, &["faces"]), ctx)?.unwrap_or_else(|| (0..mesh.faces.len()).collect());
    let offset = arg(pos, kw, 1, &["offset"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let (out, rep) = marmor_core::facetools::poke(mesh, &faces, offset, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(rep.summary("poke", "face(s) poked"));
    Ok(out)
}

fn tris_to_quads(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let angle = angle_arg(pos, kw, 0, 40.0, ctx)?;
    let shape = arg(pos, kw, 1, &["shape"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(40.0);
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let (out, rep) = marmor_core::facetools::tris_to_quads(mesh, angle, shape, faces.as_deref()).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(rep.summary("tris_to_quads", "triangle pair(s) joined"));
    Ok(out)
}

fn beautify(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let angle = angle_arg(pos, kw, 0, 180.0, ctx)?;
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let (out, rep) = marmor_core::facetools::beautify(mesh, angle, faces.as_deref()).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(rep.summary("beautify", "edge(s) flipped"));
    Ok(out)
}

fn edge_split(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut extra = match kw.get("edges") {
        Some(v) => {
            let s = v.as_str(ctx)?;
            let sel = marmor_core::selector::EdgeSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?;
            sel.select(mesh)
        }
        None => Vec::new(),
    };
    // Blender's Edge Angle and Sharp Edges toggles (both on by default): edges marked sharp
    // (`mark_sharp`) are split too.
    let by_angle = kw.get("by_angle").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    let by_sharp = kw.get("by_sharp").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    if by_sharp {
        let mut marked: Vec<(usize, usize)> = marmor_core::marks::edge_marks(mesh, marmor_core::marks::EdgeMark::Sharp).into_iter().collect();
        marked.sort_unstable();
        extra.extend(marked);
    }
    // With only edges= given, split just those; otherwise split by angle (default 30).
    let angle = match arg(pos, kw, 0, &["angle"]) {
        _ if !by_angle => None,
        Some(v) => Some(v.as_num(ctx)?),
        None if kw.contains_key("edges") => None,
        None => Some(30.0),
    };
    let (out, rep) = marmor_core::facetools::edge_split(mesh, angle, &extra).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(if rep.changed == 0 {
        "edge_split: no edge sharp enough to split; the part is unchanged".to_string()
    } else {
        format!("edge_split: split {} edge(s); the part is an open surface of {} faces", rep.changed, out.faces.len())
    });
    Ok(out)
}

fn decimate_is_extended(kw: &HashMap<String, Val>) -> bool {
    match kw.get("mode") {
        Some(Val::Str(s)) => s != "collapse",
        Some(_) => true,
        None => ["iterations", "angle", "delimit", "all_boundaries"].iter().any(|k| kw.contains_key(*k)),
    }
}

fn decimate(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let mode = match kw.get("mode") {
        Some(v) => v.as_str(ctx)?.to_string(),
        None if kw.contains_key("iterations") => "unsubdivide".to_string(),
        None => "planar".to_string(),
    };
    for (k, m) in [("ratio", "collapse"), ("faces", "collapse"), ("target_faces", "collapse"), ("iterations", "unsubdivide"), ("angle", "planar"),
        ("vgroup", "collapse"), ("invert_vgroup", "collapse"), ("vgroup_factor", "collapse"), ("symmetry", "collapse"), ("use_symmetry", "collapse"), ("symmetry_axis", "collapse"),
        ("triangulate", "collapse"), ("delimit", "planar"), ("all_boundaries", "planar")] {
        if kw.contains_key(k) && mode != m {
            return Err(format!("{ctx}: {k}= belongs to mode=\"{m}\", not mode=\"{mode}\""));
        }
    }
    match mode.as_str() {
        "unsubdivide" | "un-subdivide" => {
            // Blender's Iterations default 0: no change.
            let it = match kw.get("iterations") {
                Some(v) => whole_count(v.as_num(ctx)?, ctx)?,
                None => 0,
            };
            if it == 0 {
                p.scene.push_note("decimate unsubdivide: iterations=0 (Blender's default) leaves the part as it is".to_string());
                return Ok(mesh.clone());
            }
            let (out, rep) = marmor_core::facetools::unsubdivide(mesh, it).map_err(|e| format!("{ctx}: {e}"))?;
            p.scene.push_note(rep.summary("decimate unsubdivide", "level(s) removed"));
            Ok(out)
        }
        "planar" | "dissolve" => {
            let angle = opt_num(kw, "angle", ctx)?.unwrap_or(5.0);
            // Blender's Delimit (none by default) and All Boundaries.
            let mut delimit = marmor_core::dissolve::Delimit::default();
            let names: Vec<String> = match kw.get("delimit") {
                None => Vec::new(),
                Some(Val::Str(s)) => vec![s.clone()],
                Some(Val::List(l)) => l.iter().map(|x| x.as_str(ctx).map(str::to_string)).collect::<Result<_, _>>()?,
                Some(_) => return Err(format!("{ctx}: delimit= takes a name or a list of names (\"normal\", \"material\", \"seam\", \"sharp\", \"uv\", \"tags\")")),
            };
            for n in &names {
                match n.to_ascii_lowercase().as_str() {
                    // Blender's Normal: faces wound against each other; a Marmor part never has them.
                    "normal" => {}
                    "material" => delimit.material = true,
                    "seam" => delimit.seam = true,
                    "sharp" => delimit.sharp = true,
                    "uv" | "uvs" => delimit.uv = true,
                    "tags" => delimit.tags = true,
                    o => return Err(format!("{ctx}: unknown delimit \"{o}\" (use \"normal\", \"material\", \"seam\", \"sharp\", \"uv\" or \"tags\")")),
                }
            }
            let all = kw.get("all_boundaries").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
            let (out, st) = marmor_core::dissolve::decimate_planar(mesh, angle, delimit, all, op_id).map_err(|e| format!("{ctx}: {e}"))?;
            p.scene.push_note(format!("decimate planar: faces {} -> {}, verts {} -> {}", st.faces_before, st.faces_after, st.verts_before, st.verts_after));
            Ok(out)
        }
        _ => Err(format!("{ctx}: unknown decimate mode \"{mode}\" (use \"collapse\", \"unsubdivide\" or \"planar\")")),
    }
}

// ---------------------------------------------------------------------------------------------
// remesh modes (G7)
// ---------------------------------------------------------------------------------------------

fn remesh_is_extended(kw: &HashMap<String, Val>) -> bool {
    match kw.get("mode") {
        Some(Val::Str(s)) => s != "voxel",
        Some(_) => true,
        None => ["depth", "scale", "remove_disconnected", "sharpness"].iter().any(|k| kw.contains_key(*k)),
    }
}

fn remesh(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    use marmor_core::remesh_modes as rm;
    let mode = match kw.get("mode") {
        Some(v) => rm::RemeshMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => rm::RemeshMode::Smooth,
    };
    let voxel = arg(pos, kw, 0, &["voxel_size", "size"]).map(|v| v.as_num(ctx)).transpose()?;
    // Blender's octree modes (depth=, scale=): marmor_core::dualcon, a port of intern/dualcon.
    if !matches!(voxel, Some(v) if v > 0.0) {
        return remesh_octree(p, mesh, mode, kw, ctx, op_id);
    }
    let h = match voxel {
        Some(v) if v > 0.0 => {
            if kw.contains_key("depth") || kw.contains_key("scale") {
                return Err(format!("{ctx}: give either voxel_size or depth/scale, not both"));
            }
            v
        }
        _ => {
            let depth = match kw.get("depth") {
                Some(v) => whole_count(v.as_num(ctx)?, ctx)? as u32,
                None => 4,
            };
            let scale = opt_num(kw, "scale", ctx)?.unwrap_or(0.9);
            rm::cell_size(mesh, depth, scale).map_err(|e| format!("{ctx}: {e}"))?
        }
    };
    let sharpness = match opt_num(kw, "sharpness", ctx)? {
        Some(_) if mode != rm::RemeshMode::Sharp => return Err(format!("{ctx}: sharpness= belongs to mode=\"sharp\"")),
        // Blender's Sharpness: 1.
        s => s.unwrap_or(1.0),
    };
    let mut out = rm::remesh_mode_sharp(mesh, mode, h, sharpness, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    // Blender's Remove Disconnected (on by default for the octree modes): drop pieces with fewer
    // than `threshold` x the faces of the largest piece.
    if kw.get("remove_disconnected").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true) {
        let thr = opt_num(kw, "threshold", ctx)?.unwrap_or(1.0);
        if !(0.0..=1.0).contains(&thr) {
            return Err(format!("{ctx}: threshold must be between 0 and 1"));
        }
        let (shell, n) = marmor_core::shell_contact::shells(&out);
        let mut count = vec![0usize; n];
        for &s in &shell {
            count[s as usize] += 1;
        }
        let largest = count.iter().copied().max().unwrap_or(0) as f64;
        let keep: Vec<bool> = count.iter().map(|&c| c as f64 >= thr * largest).collect();
        let before = n;
        let faces = std::mem::take(&mut out.faces);
        out.faces = faces.into_iter().zip(shell).filter(|(_, s)| keep[*s as usize]).map(|(f, _)| f).collect();
        out.compact_unused_verts();
        let kept = keep.iter().filter(|&&k| k).count();
        if kept < before {
            p.scene.push_note(format!("remesh: removed {} disconnected piece(s)", before - kept));
        }
    }
    p.scene.push_note(format!("remesh {:?}: voxel {h:.4}, {} faces", mode, out.faces.len()).to_lowercase());
    Ok(out)
}

/// `remesh(mode="blocks"|"smooth"|"sharp", depth=4, scale=0.9, sharpness=1,
/// remove_disconnected=true, threshold=1)`: Blender's Remesh modifier octree modes, by
/// `marmor_core::dualcon` (a port of intern/dualcon: same vertices and quads as Blender).
fn remesh_octree(
    p: &mut Parser,
    mesh: &PolyMesh,
    mode: marmor_core::remesh_modes::RemeshMode,
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<PolyMesh, String> {
    use marmor_core::dualcon::{remesh_octree_report, DualconMode};
    use marmor_core::remesh_modes::RemeshMode;
    let dmode = match mode {
        RemeshMode::Blocks => DualconMode::Centroid,
        RemeshMode::Smooth => DualconMode::MassPoint,
        RemeshMode::Sharp => DualconMode::SharpFeatures,
    };
    let depth = match kw.get("depth") {
        Some(v) => whole_count(v.as_num(ctx)?, ctx)?,
        None => 4,
    };
    // Blender's Octree Depth is 1..24; dualcon's grid is 2^20 cells across.
    if !(1..=20).contains(&depth) {
        return Err(format!("{ctx}: depth must be 1..=20 (got {depth})"));
    }
    // Blender's Scale: 0..0.99, 0 refused ("Zero scale cannot be solved").
    let scale = opt_num(kw, "scale", ctx)?.unwrap_or(0.9);
    if !(scale > 0.0 && scale <= 0.99) {
        return Err(format!("{ctx}: scale must be in (0, 0.99] (got {scale})"));
    }
    let sharpness = match opt_num(kw, "sharpness", ctx)? {
        Some(_) if mode != RemeshMode::Sharp => return Err(format!("{ctx}: sharpness= belongs to mode=\"sharp\"")),
        Some(s) if !(s.is_finite() && s >= 0.0) => return Err(format!("{ctx}: sharpness must be >= 0 (got {s})")),
        s => s.unwrap_or(1.0),
    };
    let flood = kw.get("remove_disconnected").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    let threshold = opt_num(kw, "threshold", ctx)?.unwrap_or(1.0);
    if !(0.0..=1.0).contains(&threshold) {
        return Err(format!("{ctx}: threshold must be between 0 and 1"));
    }
    // A part filling its bounds gives about 6 x (2^depth x scale)^2 quads.
    let est = 6.0 * (f64::from(1u32 << depth) * scale).powi(2);
    if est > p.scene.max_faces_per_part as f64 {
        return Err(format!("{ctx}: depth {depth} would give up to ~{est:.0} faces, exceeding max_faces_per_part ({}); lower depth", p.scene.max_faces_per_part));
    }
    let r = remesh_octree_report(mesh, dmode, depth as i32, scale as f32, threshold as f32, sharpness as f32, flood, op_id)
        .map_err(|e| format!("{ctx}: {e}"))?;
    let mut note = format!("remesh {}: depth {depth}, {} vertices, {} faces", format!("{mode:?}").to_lowercase(), r.mesh.verts.len(), r.mesh.faces.len());
    if r.split_vertices > 0 {
        note.push_str(&format!("; {} vertices split where cells touch only along an edge or corner (Blender shares them)", r.split_vertices));
    }
    if r.smoothed_vertices > 0 {
        note.push_str(&format!("; {} vertices on Smooth placement (Blender's sharp placement passes through itself there)", r.smoothed_vertices));
    }
    p.scene.push_note(note);
    Ok(r.mesh)
}

// ---------------------------------------------------------------------------------------------
// cyl / cone cap fill (Blender's Cap Fill Type)
// ---------------------------------------------------------------------------------------------

/// `fill="ngon"|"fan"|"none"` of `cyl` / `cone` (Blender's Cap Fill Type N-Gon / Triangle Fan /
/// Nothing): `"fan"` replaces each cap by triangles around a centre vertex, `"none"` removes the
/// caps (an open surface).
pub(super) fn cap_fill(mut m: PolyMesh, fill: &Val, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let mode = fill.as_str(ctx)?.to_ascii_lowercase();
    let is_cap = |f: &marmor_core::mesh::Face| f.tags.iter().any(|t| t == "top" || t == "bottom");
    match mode.as_str() {
        "ngon" | "n-gon" => Ok(m),
        "fan" | "trifan" | "triangle_fan" => {
            let caps: Vec<marmor_core::mesh::Face> = m.faces.iter().filter(|f| is_cap(f)).cloned().collect();
            m.faces.retain(|f| !is_cap(f));
            for cap in caps {
                let n = cap.verts.len();
                let c = cap.verts.iter().fold(Vec3::ZERO, |acc, &v| acc + m.verts[v]) / n as f64;
                let ci = m.add_vert(c);
                let tag = cap.tags.first().cloned();
                for i in 0..n {
                    let fi = m.add_face(vec![ci, cap.verts[i], cap.verts[(i + 1) % n]], op_id, tag.as_deref());
                    m.faces[fi].mat_id = cap.mat_id;
                }
            }
            Ok(m)
        }
        "none" | "nothing" => {
            m.faces.retain(|f| !is_cap(f));
            m.compact_unused_verts();
            marmor_core::surface::mark_surface(&mut m);
            Ok(m)
        }
        other => Err(format!("{ctx}: fill must be \"ngon\", \"fan\" or \"none\" (got \"{other}\")")),
    }
}

// ---------------------------------------------------------------------------------------------
// vertex_random (Blender's Randomize Vertices)
// ---------------------------------------------------------------------------------------------

/// `vertex_random(offset, uniform=0, normal=0, seed=0, sel=)`: Blender's Randomize operator with
/// its own random numbers (the same seed gives Blender's positions).
fn vertex_random(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let offset = arg(pos, kw, 0, &["offset", "amount"]).ok_or_else(|| format!("{ctx}: missing offset (the largest distance a vertex moves)"))?.as_num(ctx)?;
    let unit = |k: &str| -> Result<f64, String> {
        let v = opt_num(kw, k, ctx)?.unwrap_or(0.0);
        if (0.0..=1.0).contains(&v) { Ok(v) } else { Err(format!("{ctx}: {k} must be between 0 and 1")) }
    };
    let seed = opt_num(kw, "seed", ctx)?.unwrap_or(0.0);
    if !(0.0..=f64::from(u32::MAX)).contains(&seed) || seed.fract() != 0.0 {
        return Err(format!("{ctx}: seed must be a whole number >= 0"));
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "checked whole number in u32 range")]
    let seed = seed as u32;
    let opts = marmor_core::vertex_random::VertexRandomOpts { offset, uniform: unit("uniform")?, normal: unit("normal")?, seed };
    let sel = super::attr_ops::vert_mask(mesh, kw, ctx)?;
    Ok(marmor_core::vertex_random::vertex_random(mesh, &opts, sel.as_deref()))
}
