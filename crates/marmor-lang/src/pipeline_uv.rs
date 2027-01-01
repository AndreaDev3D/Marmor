//! Marmor-Pipe bindings for the UV and normals tools (parity backlog U1-U4, E9). Engine code lives
//! in `marmor_core::{marks, uv_unwrap, uv_pack, uv_project, normals}`.
//!
//! `dispatch` runs before the built-in op table. Plain `unwrap(angle, margin)` on a part without
//! stored seams keeps the original automatic unwrap; any new option, or stored seams, takes the
//! island unwrap.

use super::{whole_count, Parser, Val};
use marmor_core::marks::{self, EdgeMark};
use marmor_core::normals;
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::uv_pack::{MarginMethod, PackOptions, PackShape, PinMethod, RotateMethod};
use marmor_core::math::Vec3;
use marmor_core::uv_project::{
    self as up, Camera, CameraKind, FollowMode, Frame, PolarAlign, PolarDirection, Pole, ProjectOptions, Projection, Projector, ProjectorOptions, SmartOptions, WarpOptions, Xform,
};
use marmor_core::uv_unwrap::{self as uw, UnwrapMethod, UnwrapOptions};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Pipe ops added here (besides the extended `unwrap`).
pub(super) const OPS: &[&str] = &[
    "seam",
    "clear_seam",
    "seams_from_islands",
    "hide_seams",
    "pack_islands",
    "average_island_scale",
    "minimize_stretch",
    "uv_map",
    "uv_project",
    "uv_along",
    "detail_layer",
    "uv_warp",
    "lightmap_pack",
    "follow_active_quads",
    "uv_rectify",
    "smart_project",
    "uv_pin",
    "uv_reset",
    "uvs_rotate",
    "uvs_reverse",
    "uv_map_remove",
    "align_rotation",
    "uv_randomize",
    "uv_align",
    "uv_weld",
    "uv_merge",
    "uv_snap",
    "copy_mirrored_faces",
    "arrange_islands",
    "uv_stitch",
    "uv_transform",
    "uv_overlap",
    "uv_rip",
    "mark_sharp",
    "clear_sharp",
    "point_normals",
    "average_normals",
    "set_normals_from_faces",
    "merge_normals",
    "split_normals",
    "clear_custom_normals",
    "face_strength",
    "weighted_normal",
    "normal_edit",
    "normals_tools",
    "smooth_normals",
    "rotate_normals",
    "flip_normals",
];


/// Does the op make or change a UV layout, so that a bake should keep it?
pub(super) fn lays_out(op: &str) -> bool {
    matches!(
        op,
        "unwrap" | "uv" | "pack_islands" | "average_island_scale" | "minimize_stretch" | "uv_project" | "uv_warp" | "lightmap_pack" | "follow_active_quads" | "uv_rectify" | "uv_along" | "smart_project" | "uvs_rotate"
            | "align_rotation" | "uv_align" | "uv_weld" | "uv_merge" | "uv_snap" | "copy_mirrored_faces" | "arrange_islands" | "uv_stitch" | "uv_transform" | "uv_rip" | "uv_fit" | "uv_trim" | "uv_tile"
    )
}

/// Keyword arguments each op accepts.
pub(super) fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "unwrap" | "uv" => &[
            "angle", "margin", "method", "seams", "fill_holes", "aspect", "correct_aspect", "faces", "iterations", "rotate",
            "rotate_method", "shape", "margin_method", "no_flip", "weights", "weight_factor", "use_subsurf_data",
        ],
        "seam" | "clear_seam" => &["edges"],
        "seams_from_islands" => &["mark_seams", "mark_sharp"],
        "hide_seams" => &["toward", "expr"],
        "pack_islands" => &[
            "margin", "rotate", "rotate_method", "shape", "margin_method", "scale", "faces", "merge_overlap", "pin", "pin_method", "udim_source",
            "region",
        ],
        "average_island_scale" => &["faces", "scale_uv", "shear"],
        "minimize_stretch" => &["iterations", "faces", "fill_holes", "blend"],
        "uv_map" => &["name"],
        "uv_project" => &[
            "kind", "axis", "dir", "view", "center", "scale", "size", "radius", "pole", "scale_to_bounds", "clip_to_bounds", "aspect",
            "correct_aspect", "faces", "projectors", "fov", "direction", "align", "seam", "orthographic", "camera", "ortho_scale", "shift",
            "camera_bounds", "resolution",
        ],
        "uv_warp" => &["offset", "scale", "rotate", "center", "from", "to", "axis_u", "axis_v", "faces", "vgroup", "invert_vgroup"],
        "lightmap_pack" => &["margin", "quality", "map", "faces"],
        "follow_active_quads" => &["seed", "active", "mode", "faces"],
        "uv_rectify" => &["region", "up", "margin", "faces"],
        "uv_along" => &["limbs", "size", "map", "faces"],
        "detail_layer" => &["color", "normal", "surface", "over", "strength", "patch", "ragged", "lift", "material"],
        "smart_project" => &["angle", "margin", "area_weight", "aspect", "correct_aspect", "scale_to_bounds", "faces", "margin_method", "rotate_method"],
        "uv_pin" => &["faces", "verts", "clear", "invert"],
        "uv_reset" | "uvs_reverse" | "uv_weld" | "uv_overlap" => &["faces"],
        "uvs_rotate" => &["faces", "ccw"],
        "uv_map_remove" => &["name"],
        "align_rotation" => &["method", "axis", "edges", "correct_aspect", "aspect", "faces"],
        "uv_randomize" => &["seed", "loc", "rot", "scale", "scale_even", "faces"],
        "uv_align" => &["axis", "position", "faces"],
        "uv_merge" => &["threshold", "unselected", "shared_vertex", "faces"],
        "uv_snap" => &["pixels", "to", "offset_to", "adjacent", "faces"],
        "copy_mirrored_faces" => &["direction", "precision", "faces"],
        "arrange_islands" => &["axis", "align", "order", "margin", "start", "faces"],
        "uv_stitch" => &["mode", "snap_islands", "midpoint", "static_island", "limit", "clear_seams", "faces"],
        "uv_rip" => &["faces", "offset"],
        "uv_transform" => &["rotate", "mirror", "scale", "offset", "pivot", "faces"],
        "mark_sharp" => &["edges", "angle", "extend", "verts"],
        "clear_sharp" => &["edges", "verts"],
        "point_normals" => &["to", "verts", "invert", "align", "strength"],
        "average_normals" => &["mode", "weight", "threshold", "verts"],
        "set_normals_from_faces" => &["faces", "keep_sharp"],
        "merge_normals" | "split_normals" => &["verts"],
        "clear_custom_normals" => &[],
        "face_strength" => &["faces", "strength", "level"],
        "weighted_normal" => &["mode", "weight", "threshold", "keep_sharp", "face_influence", "vgroup", "invert_vgroup"],
        "normal_edit" => &["mode", "center", "offset", "target", "parallel", "size", "mix_mode", "mix_factor", "mix_limit", "faces", "vgroup", "invert_vgroup"],
        "normals_tools" => &["mode", "vector", "absolute", "verts", "faces"],
        "smooth_normals" => &["factor", "verts"],
        "rotate_normals" => &["angle", "axis", "verts"],
        "flip_normals" => &["only_clnors", "verts"],
        _ => return None,
    })
}

/// Most positional arguments each op reads.
pub(super) fn max_positional(op: &str) -> Option<usize> {
    Some(match op {
        "seam" | "clear_seam" | "minimize_stretch" | "uv_map" => 1,
        "seams_from_islands" | "average_island_scale" | "hide_seams" => 0,
        "pack_islands" | "uv_project" | "follow_active_quads" | "smart_project" | "uv_rectify" => 1,
        "uv_warp" | "lightmap_pack" | "clear_custom_normals" | "detail_layer" => 0,
        "uv_along" => 2,
        "uv_pin" => 1,
        "uv_map_remove" | "align_rotation" | "uv_align" | "uv_merge" => 1,
        "uv_reset" | "uvs_rotate" | "uvs_reverse" | "uv_weld" | "uv_overlap" | "uv_randomize" | "uv_snap" | "copy_mirrored_faces"
        | "arrange_islands" | "uv_stitch" | "uv_transform" => 0,
        "uv_rip" => 1,
        "mark_sharp" | "clear_sharp" | "point_normals" | "average_normals" | "set_normals_from_faces" | "merge_normals"
        | "split_normals" | "weighted_normal" | "normal_edit" | "normals_tools" | "smooth_normals" | "rotate_normals" => 1,
        "flip_normals" => 0,
        "face_strength" => 2,
        _ => return None,
    })
}

/// One-line usage for error messages.
pub(super) fn usage(op: &str) -> Option<&'static str> {
    Some(match op {
        "seam" => "seam(\"edge selector\")",
        "clear_seam" => "clear_seam(\"edge selector\") or clear_seam() for all",
        "seams_from_islands" => "seams_from_islands(mark_seams=true, mark_sharp=false)",
        "hide_seams" => "hide_seams(toward=(x,y,z)) or hide_seams(expr=\"formula, 1 = nobody looks here\")",
        "pack_islands" => "pack_islands(margin=0.001, rotate=true, rotate_method=\"any\"|\"cardinal\"|\"axis_aligned\"|\"axis_aligned_x\"|\"axis_aligned_y\", shape=\"concave\"|\"convex\"|\"aabb\", margin_method=\"scaled\"|\"add\"|\"fraction\", scale=true, merge_overlap=false, pin=false, pin_method=\"locked\"|\"scale\"|\"rotation\"|\"rotation_scale\", udim_source=\"closest_udim\"|\"original_aabb\"|\"custom_region\", region=((u0,v0),(u1,v1)), faces=)",
        "average_island_scale" => "average_island_scale(scale_uv=false, shear=false, faces=)",
        "minimize_stretch" => "minimize_stretch(iterations=0, fill_holes=true, blend=0, faces=)",
        "uv_map" => "uv_map(\"name\")",
        "uv_along" => "uv_along(LIMBS, size=1, map=\"name\" (a second map; without it the active one), faces=\"all\")",
        "detail_layer" => "detail_layer(color=\"file\", normal=\"file\", surface=\"file\", over=\"all\"|\"green\"|\"not_green\", strength=1, patch=\"#RRGGBB\", ragged=0.2, lift=0.01, material=\"name\")",
        "uv_project" => "uv_project(\"cube\"|\"cylinder\"|\"sphere\"|\"view\", axis=|dir=|view=, center=, scale=|radius=, pole=\"pinch\"|\"fan\", direction=\"equator\"|\"poles\"|\"object\" (default equator from the front view; axis= means object), align=\"zx\"|\"zy\", seam=false, orthographic=false, camera=((pos),(rot)), fov=|ortho_scale=, shift=(x,y), camera_bounds=true, resolution=(1920,1080), scale_to_bounds=, clip_to_bounds=, aspect=, faces=) or uv_project(projectors=[\"top\", (x,y,z), ((pos), (rot)[, s]), ((pos), (rot), \"persp\", fov|\"ortho\", scale|\"pano\", scale[, (sx,sy)])], fov=, aspect=(x,y), scale=(u,v))",
        "uv_warp" => "uv_warp(offset=(u,v), scale=(u,v), rotate=deg, center=(0.5,0.5), from=((pos),(rot)), to=((pos),(rot)), axis_u=\"x\", axis_v=\"y\", faces=, vgroup=, invert_vgroup=false)",
        "lightmap_pack" => "lightmap_pack(margin=0.1, quality=12, map=\"name\", faces=)",
        "follow_active_quads" => "follow_active_quads(\"active face selector\", mode=\"length_average\"|\"length\"|\"even\", faces=)",
        "uv_rectify" => "uv_rectify(region=((u0,v0),(u1,v1)) | margin=0.004, up=\"z\"|(x,y,z), faces=)",
        "smart_project" => "smart_project(angle=66, margin=0, margin_method=\"scaled\"|\"add\"|\"fraction\", rotate_method=\"axis_aligned_y\"|\"axis_aligned_x\"|\"axis_aligned\"|\"any\", area_weight=0, aspect=1, scale_to_bounds=false, faces=)",
        "uv_pin" => "uv_pin(\"face sel\" | verts=\"vertex sel\", clear=false, invert=false)",
        "uv_reset" => "uv_reset(faces=)",
        "uvs_rotate" => "uvs_rotate(ccw=false, faces=)",
        "uvs_reverse" => "uvs_reverse(faces=)",
        "uv_map_remove" => "uv_map_remove(\"name\") or uv_map_remove() for the active map",
        "align_rotation" => "align_rotation(\"auto\"|\"edge\"|\"geometry\", axis=\"x\", edges=\"edge sel\", correct_aspect=false, aspect=1, faces=)",
        "uv_randomize" => "uv_randomize(seed=0, loc=(u,v), rot=deg, scale=(su,sv), scale_even=false, faces=)",
        "uv_align" => "uv_align(\"auto\"|\"x\"|\"y\"|\"straighten\"|\"straighten_x\"|\"straighten_y\", position=\"mean\"|\"min\"|\"max\", faces=)",
        "uv_weld" => "uv_weld(faces=)",
        "uv_merge" => "uv_merge(threshold=0.02, unselected=false, shared_vertex=false, faces=)",
        "uv_snap" => "uv_snap(pixels=(w,h) | to=(u,v) | offset_to=(u,v) | adjacent=true, faces=)",
        "copy_mirrored_faces" => "copy_mirrored_faces(direction=\"positive\"|\"negative\", precision=3, faces=)",
        "arrange_islands" => "arrange_islands(axis=\"y\", align=\"min\"|\"max\"|\"center\"|\"none\", order=\"large_to_small\"|\"small_to_large\"|\"fixed\", margin=0.05, start=\"bounds\"|\"tile\"|(u,v)|((u0,v0),(u1,v1)), faces=)",
        "uv_stitch" => "uv_stitch(mode=\"vertex\"|\"edge\", snap_islands=true, midpoint=false, static_island=0, limit=, clear_seams=true, faces=)",
        "uv_rip" => "uv_rip(\"face sel\", offset=(du,dv))",
        "uv_transform" => "uv_transform(rotate=deg, mirror=\"x\"|\"y\"|\"xy\", scale=(su,sv), offset=(du,dv), pivot=\"islands\"|\"bounds\"|\"median\"|(u,v), faces=)",
        "uv_overlap" => "uv_overlap(faces=)",
        "mark_sharp" => "mark_sharp(\"edge selector\") or mark_sharp(verts=\"sel\") or mark_sharp(angle=30, edges=, extend=false)",
        "clear_sharp" => "clear_sharp(\"edge selector\") or clear_sharp() for all",
        "point_normals" => "point_normals(to=(0,0,0), verts=\"sel\", invert=false, align=false, strength=1)",
        "average_normals" => "average_normals(mode=\"custom_normal\"|\"face_area\"|\"corner_angle\"|\"face_area_with_angle\", weight=50, threshold=0.01, verts=)",
        "set_normals_from_faces" => "set_normals_from_faces(\"face sel\", keep_sharp=false)",
        "merge_normals" => "merge_normals(\"vertex sel\")",
        "split_normals" => "split_normals(\"vertex sel\")",
        "clear_custom_normals" => "clear_custom_normals()",
        "face_strength" => "face_strength(\"face sel\" (default all), \"weak\"|\"medium\"|\"strong\" (default medium))",
        "weighted_normal" => "weighted_normal(mode=\"face_area\"|\"corner_angle\"|\"face_area_with_angle\", weight=50, threshold=0.01, keep_sharp=false, face_influence=false, vgroup=, invert_vgroup=false)",
        "normal_edit" => "normal_edit(\"radial\"|\"directional\", target=(x,y,z), center=<part origin>, offset=, parallel=false, size=, mix_mode=\"copy\", mix_factor=1, mix_limit=180, vgroup=, invert_vgroup=false, faces=)",
        "normals_tools" => "normals_tools(\"copy\"|\"paste\"|\"add\"|\"multiply\"|\"reset\", vector=(x,y,z), absolute=false, verts=, faces=)",
        "smooth_normals" => "smooth_normals(factor=0.5, verts=)",
        "rotate_normals" => "rotate_normals(angle, axis=\"z\"|(x,y,z), verts=)",
        "flip_normals" => "flip_normals(only_clnors=true, verts=)",
        _ => return None,
    })
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn kw_num(kw: &HashMap<String, Val>, key: &str, default: f64, ctx: &str) -> Result<f64, String> {
    kw.get(key).map(|v| v.as_num(ctx)).transpose().map(|v| v.unwrap_or(default))
}

fn kw_bool(kw: &HashMap<String, Val>, key: &str, default: bool, ctx: &str) -> Result<bool, String> {
    kw.get(key).map(|v| v.as_bool(ctx)).transpose().map(|v| v.unwrap_or(default))
}

fn face_sel(mesh: &PolyMesh, v: Option<&Val>, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    let Some(v) = v else { return Ok(None) };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: faces= must be a face selector string such as \"top\""))?;
    let f = FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?.select(mesh);
    if f.is_empty() {
        return Err(format!("{ctx}: faces=\"{s}\" matches no faces"));
    }
    Ok(Some(f))
}

fn edge_sel(mesh: &PolyMesh, v: &Val, ctx: &str) -> Result<Vec<(usize, usize)>, String> {
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: the edge selection must be a selector string such as \"top_rim\""))?;
    let e = EdgeSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?.select(mesh);
    if e.is_empty() {
        return Err(format!("{ctx}: \"{s}\" matches no edges"));
    }
    Ok(e)
}

fn pack_options(kw: &HashMap<String, Val>, margin_pos: Option<&Val>, d: &PackOptions, ctx: &str) -> Result<PackOptions, String> {
    let wrap = |e: String| format!("{ctx}: {e}");
    Ok(PackOptions {
        margin: match kw.get("margin").or(margin_pos) {
            Some(v) => v.as_num(ctx)?,
            None => d.margin,
        },
        margin_method: match kw.get("margin_method") {
            Some(v) => MarginMethod::parse(v.as_str(ctx)?).map_err(wrap)?,
            None => d.margin_method,
        },
        rotate: kw_bool(kw, "rotate", d.rotate, ctx)?,
        rotate_method: match kw.get("rotate_method") {
            Some(v) => RotateMethod::parse(v.as_str(ctx)?).map_err(wrap)?,
            None => d.rotate_method,
        },
        shape: match kw.get("shape") {
            Some(v) => PackShape::parse(v.as_str(ctx)?).map_err(wrap)?,
            None => d.shape,
        },
        scale: kw_bool(kw, "scale", d.scale, ctx)?,
        constraints: Vec::new(),
        aspect: 1.0,
    })
}

/// `merge_overlap=`, `pin=`, `pin_method=`, `udim_source=`, `region=` of `pack_islands`.
fn pack_islands_options(kw: &HashMap<String, Val>, ctx: &str) -> Result<uw::PackIslandsOptions, String> {
    let wrap = |e: String| format!("{ctx}: {e}");
    let pin = if kw_bool(kw, "pin", false, ctx)? {
        Some(match kw.get("pin_method") {
            Some(v) => PinMethod::parse(v.as_str(ctx)?).map_err(wrap)?,
            None => PinMethod::Locked,
        })
    } else {
        None
    };
    let udim = match (kw.get("udim_source").map(|v| v.as_str(ctx)).transpose()?.map(|s| s.trim().to_ascii_lowercase()), kw.get("region")) {
        (Some(s), r) if s == "custom_region" || s == "region" => {
            let r = r.ok_or(format!("{ctx}: udim_source=\"custom_region\" needs region=((u0,v0),(u1,v1))"))?;
            let bad = || format!("{ctx}: region= must be ((u0,v0),(u1,v1))");
            let Val::List(l) = r else { return Err(bad()) };
            if l.len() != 2 {
                return Err(bad());
            }
            let (a, b) = (pair(&l[0], ctx, "region")?, pair(&l[1], ctx, "region")?);
            uw::UdimSource::Region([a.0, a.1], [b.0, b.1])
        }
        (None, Some(_)) => return Err(format!("{ctx}: region= needs udim_source=\"custom_region\"")),
        (Some(_), Some(_)) => return Err(format!("{ctx}: region= needs udim_source=\"custom_region\"")),
        (Some(s), None) => match s.as_str() {
            "closest_udim" | "closest" => uw::UdimSource::ClosestUdim,
            "original_aabb" | "original" => uw::UdimSource::OriginalAabb,
            "active_udim" => return Err(format!("{ctx}: udim_source=\"active_udim\" needs the image editor's active tile; use \"custom_region\" with region=")),
            o => return Err(format!("{ctx}: unknown udim_source '{o}' (use \"closest_udim\", \"original_aabb\" or \"custom_region\")")),
        },
        (None, None) => uw::UdimSource::ClosestUdim,
    };
    if pin.is_none() && kw.contains_key("pin_method") {
        return Err(format!("{ctx}: pin_method= needs pin=true"));
    }
    Ok(uw::PackIslandsOptions { merge_overlap: kw_bool(kw, "merge_overlap", false, ctx)?, pin, udim })
}

/// True when `unwrap` must take the island unwrap rather than the original automatic one:
/// any new option, stored seams, or pinned UVs.
fn unwrap_is_extended(mesh: &PolyMesh, kw: &HashMap<String, Val>) -> bool {
    kw.keys().any(|k| k != "angle" && k != "margin")
        || !marks::edge_marks(mesh, EdgeMark::Seam).is_empty()
        || marmor_core::uv_tools::pins(mesh).iter().flatten().any(|&b| b)
}

/// Pipe ops handled here. Returns `None` when `op` (with these arguments) is not ours.
pub(super) fn dispatch(
    p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    _op_id: u32,
) -> Option<Result<PolyMesh, String>> {
    let res = match op {
        "unwrap" | "uv" if unwrap_is_extended(mesh, kw) => unwrap(p, mesh, pos, kw, ctx),
        "seam" | "clear_seam" => seam(p, mesh, op, pos, kw, ctx),
        "seams_from_islands" => seams_from_islands(p, mesh, kw, ctx),
        "hide_seams" => hide_seams(p, mesh, kw, ctx),
        "pack_islands" => pack_islands(p, mesh, pos, kw, ctx),
        "average_island_scale" => average_island_scale(p, mesh, kw, ctx),
        "minimize_stretch" => minimize_stretch(p, mesh, pos, kw, ctx),
        "uv_map" => uv_map(p, mesh, pos, kw, ctx),
        "uv_project" => uv_project(p, mesh, pos, kw, ctx),
        "uv_along" => uv_along(p, mesh, pos, kw, ctx),
        "detail_layer" => detail_layer(p, mesh, kw, ctx),
        "uv_warp" => uv_warp(p, mesh, kw, ctx),
        "lightmap_pack" => lightmap_pack(p, mesh, kw, ctx),
        "follow_active_quads" => follow_active_quads(p, mesh, pos, kw, ctx),
        "uv_rectify" => uv_rectify(p, mesh, pos, kw, ctx),
        "smart_project" => smart_project(p, mesh, pos, kw, ctx),
        "uv_pin" => uv_pin(p, mesh, pos, kw, ctx),
        "uv_reset" | "uvs_rotate" | "uvs_reverse" | "uv_map_remove" | "align_rotation" | "uv_randomize" | "uv_align" | "uv_weld" | "uv_merge" | "uv_snap" | "copy_mirrored_faces" | "arrange_islands" | "uv_stitch" | "uv_transform" | "uv_overlap" | "uv_rip" => uv_tool(p, mesh, op, pos, kw, ctx),
        "mark_sharp" | "clear_sharp" => mark_sharp(p, mesh, op, pos, kw, ctx),
        "point_normals" | "average_normals" | "set_normals_from_faces" | "merge_normals" | "split_normals" | "weighted_normal"
        | "normal_edit" | "normals_tools" | "smooth_normals" | "rotate_normals" | "flip_normals" => custom_normals(p, mesh, op, pos, kw, ctx),
        "clear_custom_normals" => clear_custom_normals(p, mesh),
        "face_strength" => face_strength(p, mesh, pos, kw, ctx),
        _ => return None,
    };
    Some(res.map_err(|e| match usage(op) {
        Some(u) if !e.contains("usage:") => format!("{e} (usage: {u})"),
        _ => e,
    }))
}

fn unwrap(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let d = UnwrapOptions::default();
    let method = match kw.get("method") {
        Some(v) => UnwrapMethod::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => d.method,
    };
    let extra_seams = match kw.get("seams") {
        Some(v) => edge_sel(mesh, v, ctx)?,
        None => Vec::new(),
    };
    let angle = arg(pos, kw, 0, &["angle"]).map(|v| v.as_num(ctx)).transpose()?;
    if let Some(a) = angle {
        if !(a.is_finite() && a > 0.0 && a < 180.0) {
            return Err(format!("{ctx}: angle must be between 0 and 180 degrees"));
        }
    }
    let correct = kw_bool(kw, "correct_aspect", true, ctx)?;
    let aspect = if correct { kw_num(kw, "aspect", 1.0, ctx)? } else { 1.0 };
    let opts = UnwrapOptions {
        method,
        extra_seams,
        angle,
        faces: face_sel(mesh, kw.get("faces"), ctx)?,
        fill_holes: kw_bool(kw, "fill_holes", d.fill_holes, ctx)?,
        aspect,
        iterations: whole_count(kw_num(kw, "iterations", d.iterations as f64, ctx)?, ctx)?,
        pack: pack_options(kw, pos.get(1), &d.pack, ctx)?,
        weights: match kw.get("weights") {
            Some(v) => {
                let g = v.as_str(ctx)?;
                let w = marmor_core::attributes::point_weights(mesh, g).ok_or(format!("{ctx}: weights=\"{g}\": no such vertex group or point attribute"))?;
                Some((w, kw_num(kw, "weight_factor", 1.0, ctx)?))
            }
            None if kw.contains_key("weight_factor") => return Err(format!("{ctx}: weight_factor= needs weights=\"vertex group\"")),
            None => None,
        },
    };
    // Blender's no_flip only matters for SLIM with 3+ pinned vertices; Marmor's unwrap has no
    // pins, so it is accepted and changes nothing (Blender behaves the same without pins).
    kw_bool(kw, "no_flip", false, ctx)?;
    if kw_bool(kw, "use_subsurf_data", false, ctx)? {
        return Err(format!("{ctx}: use_subsurf_data=true needs a live Subdivision Surface modifier first in the stack; Marmor's subsurf is applied, so unwrap the subdivided part instead"));
    }
    let rep = uw::unwrap_islands(&mut out, &opts).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(rep.summary(&format!("unwrap[{}]", method.name())));
    for n in rep.uncut_notes("unwrap") {
        p.scene.push_note(n);
    }
    Ok(out)
}

fn seam(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let on = op == "seam";
    let sel = arg(pos, kw, 0, &["edges"]);
    let edges = match sel {
        Some(v) => Some(edge_sel(mesh, v, ctx)?),
        None if on => return Err(format!("{ctx}: missing edge selection, e.g. seam(\"top_rim\")")),
        None => None,
    };
    let (changed, total) = marks::set_edge_marks(&mut out, EdgeMark::Seam, edges.as_deref(), on);
    p.scene.push_note(format!("{op}: {} {changed} edge(s); {total} seam edge(s) in the part", if on { "marked" } else { "cleared" }));
    Ok(out)
}

fn seams_from_islands(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let s = kw_bool(kw, "mark_seams", true, ctx)?;
    let sh = kw_bool(kw, "mark_sharp", false, ctx)?;
    let n = marks::seams_from_islands(&mut out, s, sh).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("seams_from_islands: {n} island border edge(s) marked"));
    Ok(out)
}

/// Where a bake may cut the part open: on the side towards a point, or where a formula says 1.
fn hide_seams(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::formula::Point;
    let mut out = mesh.clone();
    match (kw.get("toward"), kw.get("expr")) {
        (Some(v), None) => {
            let at = v.as_vec3(ctx)?;
            marmor_core::seam_hide::mark(&mut out, &|q, n| 0.5 + 0.5 * n.dot((at - q).normalized()))
        }
        (None, Some(Val::Str(s))) => {
            let f = super::proc_ops::sdf_formula(p, s).map_err(|e| format!("{ctx}: expr: {e}"))?;
            marmor_core::seam_hide::mark(&mut out, &|q, n| f.eval(&Point { p: q, n, ..Default::default() }))
        }
        _ => return Err(format!("{ctx}: needs toward=(x,y,z), the point the seams face, or expr=\"...\"")),
    }
    .map_err(|e| format!("{ctx}: {e}"))?;
    Ok(out)
}

fn pack_islands(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let opts = pack_options(kw, pos.first(), &PackOptions::default(), ctx)?;
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let extra = pack_islands_options(kw, ctx)?;
    let rep = uw::pack_islands(&mut out, &opts, faces.as_deref(), &extra).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("pack_islands: islands={} util={:.1}% scale={:.4}", rep.islands, rep.utilization * 100.0, rep.scale));
    Ok(out)
}

fn average_island_scale(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let (scale_uv, shear) = (kw_bool(kw, "scale_uv", false, ctx)?, kw_bool(kw, "shear", false, ctx)?);
    let n = uw::average_island_scale(&mut out, faces.as_deref(), scale_uv, shear).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("average_island_scale: {n} island(s) rescaled"));
    Ok(out)
}

fn minimize_stretch(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    // Blender's defaults: 0 iterations (from a script nothing moves) and fill_holes on.
    let it = whole_count(arg(pos, kw, 0, &["iterations"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0), ctx)?;
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let (fill, blend) = (kw_bool(kw, "fill_holes", true, ctx)?, kw_num(kw, "blend", 0.0, ctx)?);
    let (n, before, after) = uw::minimize_stretch(&mut out, it, faces.as_deref(), fill, blend).map_err(|e| format!("{ctx}: {e}"))?;
    if it == 0 {
        p.scene.push_note(format!("minimize_stretch: 0 iterations (Blender's default), {n} island(s) unchanged; pass iterations=N to relax"));
    } else {
        p.scene.push_note(format!("minimize_stretch: {n} island(s), angle error {before:.2} -> {after:.2} deg"));
    }
    Ok(out)
}

fn uv_map(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let name = arg(pos, kw, 0, &["name"]).ok_or(format!("{ctx}: missing map name, e.g. uv_map(\"lightmap\")"))?.as_str(ctx)?.to_string();
    let (created, count, active) = marks::select_uv_map(&mut out, &name).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!(
        "uv_map: '{name}' {} (map {} of {count}, exported as TEXCOORD_{active})",
        if created { "added as a copy of the active map and made active" } else { "is active" },
        active + 1
    ));
    Ok(out)
}

/// `uv_along(LIMBS, size=, map=, faces=)`: U round each limb in whole repeats, V along it.
fn uv_along(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let bad = || format!("{ctx}: needs the list of limbs, rows of (x0,y0,z0, x1,y1,z1[, r0,r1[, way0,way1]]), e.g. uv_along(LIMBS, size=2, map=\"detail\")");
    let Some(Val::List(l)) = arg(pos, kw, 0, &["limbs"]) else { return Err(bad()) };
    let list = l.iter().map(super::proc_ops::sdf_numbers).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
    let rows = marmor_core::formula::Rows::new(&list).map_err(|e| format!("{ctx}: {e}"))?;
    let size = arg(pos, kw, 1, &["size"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
    let wrap = rows.limb_wrap(size).map_err(|e| format!("{ctx}: {e}"))?;
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let mut out = mesh.clone();
    let second = kw.get("map").map(|v| v.as_str(ctx)).transpose()?;
    if second.is_some() && marks::uv_map_names(mesh).1 != 0 {
        return Err(format!("{ctx}: map= writes the second UV map, so the first one must be active"));
    }
    let mut uvs: Vec<Vec<[f32; 2]>> = if second.is_some() {
        marks::second_uvs(mesh).map_or_else(|| mesh.faces.iter().map(|f| vec![[0.0; 2]; f.verts.len()]).collect(), <[_]>::to_vec)
    } else {
        mesh.faces.iter().map(|f| f.uvs.clone()).collect()
    };
    for fi in faces.unwrap_or_else(|| (0..mesh.faces.len()).collect()) {
        let corners: Vec<Vec3> = mesh.faces[fi].verts.iter().map(|&v| mesh.verts[v]).collect();
        uvs[fi] = wrap.face(&corners);
    }
    match second {
        Some(name) => marks::set_second_uvs(&mut out, name, uvs),
        None => out.faces.iter_mut().zip(uvs).for_each(|(f, uv)| f.uvs = uv),
    }
    p.scene.push_note(format!("uv_along: a repeat is {size} long on {}", second.map_or("the active UV map".to_string(), |n| format!("the second UV map '{n}', exported as TEXCOORD_1"))));
    Ok(out)
}

/// `detail_layer(...)`: small repeating textures on the second UV map, over the baked ones.
fn detail_layer(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::texture::{Detail, Over, Patch};
    if marks::second_uvs(mesh).is_none() {
        return Err(format!("{ctx}: the part has no second UV map; lay one first, e.g. uv_along(LIMBS, size=2, map=\"detail\")"));
    }
    let mut image = |key: &str| kw.get(key).map(|v| p.scene.load_texture(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {key}: {e}"))).transpose();
    let layer = Detail {
        color: image("color")?,
        normal: image("normal")?,
        surface: image("surface")?,
        over: match kw.get("over").map(|v| v.as_str(ctx)).transpose()? {
            None | Some("all") => Over::All,
            Some("green") => Over::Green,
            Some("not_green") => Over::NotGreen,
            Some(o) => return Err(format!("{ctx}: over=\"{o}\" is not \"all\", \"green\" or \"not_green\"")),
        },
        strength: kw.get("strength").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0).clamp(0.0, 2.0) as f32,
        patch: match kw.get("patch") {
            None => None,
            Some(_) => Some(Patch {
                color: super::paint_ops::color(kw, "patch", ctx)?.unwrap_or([1.0; 3]),
                ragged: kw_num(kw, "ragged", 0.2, ctx)?.clamp(0.0, 2.0) as f32,
                lift: kw_num(kw, "lift", 0.01, ctx)?.clamp(0.0, 0.2) as f32,
            }),
        },
    };
    if let Some(k) = ["ragged", "lift"].iter().find(|k| layer.patch.is_none() && kw.contains_key(**k)) {
        return Err(format!("{ctx}: {k}= belongs to patch=\"#RRGGBB\", the colour of a layer that lies on top with a sharp edge"));
    }
    if layer.color.is_none() && layer.normal.is_none() && layer.surface.is_none() {
        return Err(format!("{ctx}: give at least one of color=, normal= and surface="));
    }
    let only = kw.get("material").map(|v| v.as_str(ctx)).transpose()?;
    let mut out = mesh.clone();
    let mut worn = 0;
    for m in out.materials.iter_mut().filter(|m| only.is_none_or(|n| m.name == n)) {
        if let Some(maps) = &mut m.maps {
            std::sync::Arc::make_mut(maps).detail.push(layer.clone());
            worn += 1;
        }
    }
    if worn == 0 {
        return Err(format!("{ctx}: no material with textures{} to lay it over; bake or load the part first", only.map_or(String::new(), |n| format!(" named \"{n}\""))));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// U2 projections, U4 lightmap / follow quads / smart project
// ---------------------------------------------------------------------------------------------

fn dir_val(v: &Val, ctx: &str) -> Result<Vec3, String> {
    match v {
        Val::Str(s) => Frame::named(s).map(|f| f.dir).map_err(|e| format!("{ctx}: {e}")),
        _ => v.as_vec3(ctx),
    }
}

fn pair(v: &Val, ctx: &str, what: &str) -> Result<(f64, f64), String> {
    match v {
        Val::Num(n) => Ok((*n, *n)),
        Val::List(l) if l.len() == 2 => Ok((l[0].as_num(ctx)?, l[1].as_num(ctx)?)),
        _ => Err(format!("{ctx}: {what} must be a number or a (u, v) pair")),
    }
}

fn aspect_of(kw: &HashMap<String, Val>, ctx: &str) -> Result<f64, String> {
    if kw_bool(kw, "correct_aspect", true, ctx)? { kw_num(kw, "aspect", 1.0, ctx) } else { Ok(1.0) }
}

/// A transform written `(pos, rot)` or `(pos, rot, scale)`.
fn xform(v: &Val, ctx: &str, what: &str) -> Result<Xform, String> {
    let bad = || format!("{ctx}: {what} must be ((x,y,z), (rx,ry,rz)) or ((x,y,z), (rx,ry,rz), scale)");
    match v {
        Val::List(l) if (2..=3).contains(&l.len()) && matches!(l[0], Val::List(_)) => Ok(Xform {
            pos: l[0].as_vec3(ctx).map_err(|_| bad())?,
            rot_deg: l[1].as_vec3(ctx).map_err(|_| bad())?,
            scale: match l.get(2) {
                Some(s) => s.as_num(ctx)?,
                None => 1.0,
            },
        }),
        Val::List(l) if l.len() == 3 && matches!(l[0], Val::Num(_)) => Ok(Xform { pos: v.as_vec3(ctx)?, rot_deg: Vec3::ZERO, scale: 1.0 }),
        _ => Err(bad()),
    }
}

fn axis_index(v: Option<&Val>, default: usize, ctx: &str) -> Result<usize, String> {
    match v {
        None => Ok(default),
        Some(v) => match v.as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
            "x" => Ok(0),
            "y" => Ok(1),
            "z" => Ok(2),
            o => Err(format!("{ctx}: unknown axis '{o}' (use \"x\", \"y\" or \"z\")")),
        },
    }
}

fn uv_project(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    if let Some(list) = kw.get("projectors") {
        // UV Project modifier.
        let Val::List(items) = list else { return Err(format!("{ctx}: projectors= must be a list")) };
        let one = |it: &Val| -> Result<Projector, String> {
            match it {
                Val::Str(_) => Ok(Projector::Direction(dir_val(it, ctx)?)),
                Val::List(l) if l.len() == 3 && matches!(l[0], Val::Num(_)) => Ok(Projector::Direction(it.as_vec3(ctx)?)),
                // A camera: ((x,y,z), (rx,ry,rz), "persp", fov | "ortho", scale | "pano", scale[, (shift_x, shift_y)]).
                Val::List(l) if (4..=5).contains(&l.len()) && matches!(l[2], Val::Str(_)) => {
                    let bad = || format!("{ctx}: a camera projector is ((x,y,z), (rx,ry,rz), \"persp\", fov | \"ortho\", scale | \"pano\", scale[, (shift_x, shift_y)])");
                    let (pos, rot_deg) = (l[0].as_vec3(ctx).map_err(|_| bad())?, l[1].as_vec3(ctx).map_err(|_| bad())?);
                    let n = l[3].as_num(ctx).map_err(|_| bad())?;
                    let kind = match l[2].as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
                        "persp" | "perspective" => CameraKind::Persp { fov_deg: n },
                        "ortho" | "orthographic" => CameraKind::Ortho { scale: n },
                        "pano" | "panoramic" => CameraKind::Pano { scale: n },
                        _ => return Err(bad()),
                    };
                    let shift = l.get(4).map(|v| pair(v, ctx, "a camera shift")).transpose()?.unwrap_or((0.0, 0.0));
                    Ok(Projector::Camera { pos, rot_deg, kind, shift })
                }
                _ => {
                    let x = xform(it, ctx, "a projector")?;
                    Ok(Projector::Transform { pos: x.pos, rot_deg: x.rot_deg, scale: x.scale })
                }
            }
        };
        // A single direction given as projectors=(x,y,z).
        let projectors = if items.len() == 3 && matches!(items[0], Val::Num(_)) {
            vec![one(list)?]
        } else {
            items.iter().map(one).collect::<Result<Vec<_>, _>>()?
        };
        let o = ProjectorOptions {
            projectors,
            fov_deg: kw.get("fov").map(|v| v.as_num(ctx)).transpose()?,
            aspect: kw.get("aspect").map(|v| pair(v, ctx, "aspect")).transpose()?.unwrap_or((1.0, 1.0)),
            scale: kw.get("scale").map(|v| pair(v, ctx, "scale")).transpose()?.unwrap_or((1.0, 1.0)),
            // Blender's unscaled empty spans 2 units across the UV square; size="extent" fits the part.
            size: match kw.get("size") {
                None => Some(2.0),
                Some(Val::Str(t)) if t.trim().eq_ignore_ascii_case("extent") => None,
                Some(v) => Some(v.as_num(ctx)?),
            },
            faces,
        };
        let counts = up::project_modifier(&mut out, &o).map_err(|e| format!("{ctx}: {e}"))?;
        let list: Vec<String> = counts.iter().map(|c| c.to_string()).collect();
        p.scene.push_note(format!("uv_project[projectors]: faces per projector {}", list.join("/")));
        return Ok(out);
    }
    let kind_s = arg(pos, kw, 0, &["kind"]).ok_or(format!("{ctx}: missing projection, e.g. uv_project(\"cube\")"))?.as_str(ctx)?;
    let kind = Projection::parse(kind_s).map_err(|e| format!("{ctx}: {e}"))?;
    // Blender's default is View on Equator; an explicit pole axis (axis= / dir=) means Align to
    // Object around that axis.
    let direction = match kw.get("direction") {
        Some(v) => PolarDirection::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None if kw.contains_key("axis") || kw.contains_key("dir") => PolarDirection::Object,
        None => PolarDirection::Equator,
    };
    let align = match kw.get("align") {
        Some(v) => PolarAlign::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => PolarAlign::Zx,
    };
    let polar_view = kind != Projection::View && direction != PolarDirection::Object;
    let view_frame = |v: Option<&Val>| -> Result<Frame, String> {
        match v {
            Some(Val::Str(s)) => Frame::named(s).map_err(|e| format!("{ctx}: {e}")),
            Some(v) => Frame::facing(v.as_vec3(ctx)?).map_err(|e| format!("{ctx}: {e}")),
            // No view given: Blender's Front view (numpad 1), looking along +Y with +X right
            // and +Z up.
            None => Ok(Frame { right: Vec3::X, up: Vec3::Z, dir: Vec3::new(0.0, -1.0, 0.0) }),
        }
    };
    let frame = match (kind, kw.get("view").or(kw.get("dir")).or(kw.get("axis"))) {
        (Projection::View, v) => view_frame(v)?,
        (_, v) if polar_view => view_frame(v)?,
        (_, Some(v)) => Frame::polar(dir_val(v, ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        (_, None) => Frame::polar(Vec3::Z)?,
    };
    if kind != Projection::Cylinder && kind != Projection::Sphere {
        for k in ["direction", "align", "seam", "pole"] {
            if kw.contains_key(k) {
                return Err(format!("{ctx}: {k}= applies to the cylinder and sphere projections"));
            }
        }
    }
    let camera = match kw.get("camera") {
        Some(v) => {
            if kind != Projection::View {
                return Err(format!("{ctx}: camera= applies to uv_project(\"view\")"));
            }
            let x = xform(v, ctx, "camera=")?;
            let ortho_scale = kw.get("ortho_scale").map(|v| v.as_num(ctx)).transpose()?;
            Some(Camera {
                pos: x.pos,
                rot_deg: x.rot_deg,
                fov_deg: kw.get("fov").map(|v| v.as_num(ctx)).transpose()?,
                ortho_scale,
                shift: kw.get("shift").map(|v| pair(v, ctx, "shift")).transpose()?.unwrap_or((0.0, 0.0)),
            })
        }
        None => {
            for k in ["fov", "ortho_scale", "shift", "camera_bounds", "resolution"] {
                if kw.contains_key(k) {
                    return Err(format!("{ctx}: {k}= needs camera=((x,y,z), (rx,ry,rz))"));
                }
            }
            None
        }
    };
    // Blender's invoke: camera_bounds defaults on with a camera; correct_aspect off with one.
    let camera_bounds = match (&camera, kw_bool(kw, "camera_bounds", true, ctx)?) {
        (Some(_), true) => Some(kw.get("resolution").map(|v| pair(v, ctx, "resolution")).transpose()?.unwrap_or((1920.0, 1080.0))),
        _ => None,
    };
    let aspect = if camera.is_some() && !kw.contains_key("correct_aspect") { 1.0 } else { aspect_of(kw, ctx)? };
    let pole = match kw.get("pole") {
        Some(v) => match v.as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
            "pinch" => Pole::Pinch,
            "fan" => Pole::Fan,
            o => return Err(format!("{ctx}: unknown pole '{o}' (use \"pinch\" or \"fan\")")),
        },
        None => Pole::Pinch,
    };
    let o = ProjectOptions {
        kind,
        frame,
        direction,
        align,
        seams: kw_bool(kw, "seam", false, ctx)?,
        orthographic: kw_bool(kw, "orthographic", false, ctx)?,
        camera,
        camera_bounds,
        center: kw.get("center").map(|v| v.as_vec3(ctx)).transpose()?,
        scale: kw.get("scale").or(kw.get("size")).or(kw.get("radius")).map(|v| v.as_num(ctx)).transpose()?,
        pole,
        scale_to_bounds: kw_bool(kw, "scale_to_bounds", false, ctx)?,
        clip_to_bounds: kw_bool(kw, "clip_to_bounds", false, ctx)?,
        aspect,
        faces,
    };
    let n = up::project(&mut out, &o).map_err(|e| format!("{ctx}: {e}"))?;
    let (ang, _, flipped) = uw::Distortion::report(&out, &o.faces.clone().unwrap_or_else(|| (0..out.faces.len()).collect()));
    let kind_l = kind_s.trim().to_ascii_lowercase();
    // Cube projection maps opposite sides with the same axes, so one of each pair is mirrored.
    let why = if kind_l == "cube" && flipped > 0 { " (mirrored; Blender's cube projection mirrors the same faces)" } else { "" };
    p.scene.push_note(format!("uv_project[{kind_l}]: {n} face(s) projected, angle_err={ang:.2}deg flipped={flipped} face(s){why}"));
    Ok(out)
}

fn uv_warp(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let from_to = match (kw.get("from"), kw.get("to")) {
        (Some(a), Some(b)) => Some((xform(a, ctx, "from=")?, xform(b, ctx, "to=")?)),
        (None, None) => None,
        _ => return Err(format!("{ctx}: give both from= and to=")),
    };
    let o = WarpOptions {
        offset: kw.get("offset").map(|v| pair(v, ctx, "offset")).transpose()?.unwrap_or((0.0, 0.0)),
        scale: kw.get("scale").map(|v| pair(v, ctx, "scale")).transpose()?.unwrap_or((1.0, 1.0)),
        rotate_deg: kw_num(kw, "rotate", 0.0, ctx)?,
        center: kw.get("center").map(|v| pair(v, ctx, "center")).transpose()?.unwrap_or((0.5, 0.5)),
        from_to,
        axis_u: axis_index(kw.get("axis_u"), 0, ctx)?,
        axis_v: axis_index(kw.get("axis_v"), 1, ctx)?,
        faces: face_sel(mesh, kw.get("faces"), ctx)?,
        weights: super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?,
    };
    let n = up::uv_warp(&mut out, &o).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("uv_warp: {n} face(s) warped"));
    Ok(out)
}

fn lightmap_pack(p: &mut Parser, mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    if let Some(v) = kw.get("map") {
        marks::select_uv_map(&mut out, v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    let q = whole_count(kw_num(kw, "quality", 12.0, ctx)?, ctx)?;
    if !(1..=48).contains(&q) {
        return Err(format!("{ctx}: quality must be 1..48"));
    }
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    // Blender's Margin (default 0.1, range 0.001..1): each face is inset by 1 / MARGIN_DIV of
    // the UV square, MARGIN_DIV = int(1 / (margin / 100)) with the single-precision property
    // value (0.1 -> 999).
    let m = kw_num(kw, "margin", 0.1, ctx)?;
    if !(m.is_finite() && (0.001..=1.0).contains(&m)) {
        return Err(format!("{ctx}: margin must be between 0.001 and 1 (Blender's lightmap margin; 0.1 = 1/999 of the UV square per side)"));
    }
    let (n, util) = up::lightmap_pack(&mut out, 1.0 / (1.0 / (f64::from(m as f32) / 100.0)).trunc(), q, faces).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("lightmap_pack: {n} face(s), util={:.1}%", util * 100.0));
    Ok(out)
}

fn follow_active_quads(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let seed_sel = face_sel(mesh, arg(pos, kw, 0, &["seed", "active"]), ctx)?
        .ok_or(format!("{ctx}: missing active face, e.g. follow_active_quads(\"nearest((0,0,1))\")"))?;
    let seed = *seed_sel.iter().find(|&&f| mesh.faces[f].verts.len() == 4).ok_or(format!("{ctx}: the active face selection has no quad"))?;
    let mode = match kw.get("mode") {
        Some(v) => FollowMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => FollowMode::LengthAverage,
    };
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let n = up::follow_active_quads(&mut out, seed, mode, faces).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("follow_active_quads: {n} quad(s) laid out from face {seed}"));
    Ok(out)
}

fn uv_rectify(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let region = match arg(pos, kw, 0, &["region"]) {
        Some(Val::List(l)) if l.len() == 2 => {
            let (a, b) = (pair(&l[0], ctx, "region")?, pair(&l[1], ctx, "region")?);
            Some([[a.0, a.1], [b.0, b.1]])
        }
        Some(_) => return Err(format!("{ctx}: region= must be ((u0,v0),(u1,v1))")),
        None => None,
    };
    if region.is_some() && kw.contains_key("margin") {
        return Err(format!("{ctx}: margin= is the gap between packed pieces; with region= the piece fills the region"));
    }
    let up = match kw.get("up") {
        Some(Val::Str(s)) => {
            let (sign, axis) = s.trim().strip_prefix('-').map_or((1.0, s.trim()), |a| (-1.0, a));
            match axis.to_ascii_lowercase().as_str() {
                "x" => Vec3::X * sign,
                "y" => Vec3::Y * sign,
                "z" => Vec3::Z * sign,
                _ => return Err(format!("{ctx}: up= takes \"x\", \"-x\", \"y\", \"-y\", \"z\", \"-z\" or a vector (got \"{s}\")")),
            }
        }
        Some(v) => v.as_vec3(ctx)?,
        None => Vec3::Z,
    };
    if up.len_sq() <= 1e-18 {
        return Err(format!("{ctx}: up= must not be zero"));
    }
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let r = marmor_core::uv_rectify::uv_rectify(&mut out, faces.as_deref(), region, up, kw_num(kw, "margin", 0.004, ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    let how = match r.stretch {
        Some(s) => format!("filling the region (u stretched {s:.2} times as much as v)"),
        None => "packed at one scale".to_string(),
    };
    p.scene.push_note(format!("uv_rectify: {} piece(s) of {} quads as rectangles, {how}; an edge differs from the mean of its row by up to {:.2} times", r.pieces, r.quads, r.uneven));
    Ok(out)
}

fn uv_pin(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let faces = face_sel(mesh, arg(pos, kw, 0, &["faces"]), ctx)?;
    let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
    if faces.is_some() && verts.is_some() {
        return Err(format!("{ctx}: give faces or verts=, not both"));
    }
    let (clear, invert) = (kw_bool(kw, "clear", false, ctx)?, kw_bool(kw, "invert", false, ctx)?);
    let n = marmor_core::uv_tools::pin(&mut out, faces.as_deref(), verts.as_deref(), clear, invert).map_err(|e| format!("{ctx}: {e}"))?;
    let total = marmor_core::uv_tools::pins(&out).iter().flatten().filter(|&&b| b).count();
    let what = if invert { "toggled" } else if clear { "unpinned" } else { "pinned" };
    p.scene.push_note(format!("uv_pin: {what} {n} UV corner(s); {total} pinned in the part"));
    Ok(out)
}

fn smart_project(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let d = SmartOptions::default();
    let o = SmartOptions {
        angle_deg: arg(pos, kw, 0, &["angle"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(d.angle_deg),
        margin: kw_num(kw, "margin", d.margin, ctx)?,
        area_weight: kw_num(kw, "area_weight", d.area_weight, ctx)?,
        aspect: aspect_of(kw, ctx)?,
        scale_to_bounds: kw_bool(kw, "scale_to_bounds", d.scale_to_bounds, ctx)?,
        faces: face_sel(mesh, kw.get("faces"), ctx)?,
        margin_method: match kw.get("margin_method") {
            Some(v) => MarginMethod::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            None => d.margin_method,
        },
        rotate_method: match kw.get("rotate_method") {
            Some(v) => match RotateMethod::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))? {
                RotateMethod::Cardinal => return Err(format!("{ctx}: smart_project's rotate_method is \"any\", \"axis_aligned\", \"axis_aligned_x\" or \"axis_aligned_y\"")),
                r => r,
            },
            None => d.rotate_method,
        },
    };
    let (dirs, islands, ang, util) = up::smart_project(&mut out, &o).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("smart_project: {dirs} direction(s), {islands} island(s), util={:.1}% angle_err={ang:.2}deg", util * 100.0));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// E9 normals
// ---------------------------------------------------------------------------------------------

fn vert_sel(mesh: &PolyMesh, v: Option<&Val>, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    let Some(v) = v else { return Ok(None) };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: the vertex selection must be a selector string such as \"top\" or \"z>0.5\""))?;
    let sel = VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?.select(mesh);
    if sel.is_empty() {
        return Err(format!("{ctx}: \"{s}\" matches no vertices"));
    }
    Ok(Some(sel))
}

fn mark_sharp(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let on = op == "mark_sharp";
    if kw.contains_key("extend") && !(on && kw.contains_key("angle")) {
        return Err(format!("{ctx}: extend= goes with angle= (keep sharp edges flatter than the angle)"));
    }
    let edges = if let (true, Some(a)) = (on, kw.get("angle")) {
        let a = a.as_num(ctx)?;
        if !(a.is_finite() && (0.0..=180.0).contains(&a)) {
            return Err(format!("{ctx}: angle must be between 0 and 180 degrees"));
        }
        // Blender's Set Sharpness by Angle: only the given edges (all by default); without
        // extend, the flatter ones among them lose their sharp mark.
        let within: Option<marmor_core::hash::HashSet<(usize, usize)>> = match arg(pos, kw, 0, &["edges"]) {
            Some(v) => Some(edge_sel(mesh, v, ctx)?.into_iter().collect()),
            None => None,
        };
        let keep = |e: &(usize, usize)| within.as_ref().is_none_or(|w| w.contains(e));
        let (sharp, smooth) = normals::edges_by_angle(mesh, a);
        if !kw_bool(kw, "extend", false, ctx)? {
            let smooth: Vec<_> = smooth.into_iter().filter(|e| keep(e)).collect();
            marks::set_edge_marks(&mut out, EdgeMark::Sharp, Some(&smooth), false);
        }
        Some(sharp.into_iter().filter(|e| keep(e)).collect::<Vec<_>>())
    } else {
        match (arg(pos, kw, 0, &["edges"]), kw.get("verts")) {
            (Some(_), Some(_)) => return Err(format!("{ctx}: give an edge selection or verts=, not both")),
            // Blender's Use Vertices: every edge touching a selected vertex.
            (None, Some(_)) => {
                let vs = vert_sel(mesh, kw.get("verts"), ctx)?.unwrap_or_default();
                let mut on_v = vec![false; mesh.verts.len()];
                vs.iter().for_each(|&v| on_v[v] = true);
                let mut es: Vec<(usize, usize)> = Vec::new();
                for f in &mesh.faces {
                    for (i, &a) in f.verts.iter().enumerate() {
                        let b = f.verts[(i + 1) % f.verts.len()];
                        if on_v[a] || on_v[b] {
                            es.push(marmor_core::mesh::edge_key(a, b));
                        }
                    }
                }
                es.sort_unstable();
                es.dedup();
                Some(es)
            }
            (Some(v), None) => Some(edge_sel(mesh, v, ctx)?),
            (None, None) if on => return Err(format!("{ctx}: missing edge selection, e.g. mark_sharp(\"top_rim\") or mark_sharp(angle=30)")),
            (None, None) => None,
        }
    };
    let (changed, total) = marks::set_edge_marks(&mut out, EdgeMark::Sharp, edges.as_deref(), on);
    p.scene.push_note(format!("{op}: {} {changed} edge(s); {total} sharp edge(s) in the part", if on { "marked" } else { "cleared" }));
    Ok(out)
}

fn custom_normals(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let wrap = |e: String| format!("{ctx}: {e}");
    let rep = match op {
        "point_normals" => {
            // Blender's Point Normals to Target defaults to the location (0, 0, 0).
            let to = kw.get("to").or(pos.first()).map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO);
            let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
            normals::point_normals(
                &mut out,
                to,
                verts.as_deref(),
                kw_bool(kw, "invert", false, ctx)?,
                kw_bool(kw, "align", false, ctx)?,
                kw_num(kw, "strength", 1.0, ctx)?,
            )
            .map_err(wrap)?
        }
        "average_normals" => {
            let mode = match arg(pos, kw, 0, &["mode"]) {
                Some(v) => normals::AverageMode::parse(v.as_str(ctx)?).map_err(wrap)?,
                None => normals::AverageMode::CustomNormal,
            };
            let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
            normals::average_normals(&mut out, mode, kw_num(kw, "weight", 50.0, ctx)?, kw_num(kw, "threshold", 0.01, ctx)?, verts.as_deref())
                .map_err(wrap)?
        }
        "merge_normals" | "split_normals" => {
            let verts = vert_sel(mesh, arg(pos, kw, 0, &["verts"]), ctx)?;
            if op == "merge_normals" {
                normals::merge_normals(&mut out, verts.as_deref()).map_err(wrap)?
            } else {
                normals::split_normals(&mut out, verts.as_deref()).map_err(wrap)?
            }
        }
        "set_normals_from_faces" => {
            let faces = face_sel(mesh, arg(pos, kw, 0, &["faces"]), ctx)?.unwrap_or_else(|| (0..mesh.faces.len()).collect());
            normals::set_normals_from_faces(&mut out, &faces, kw_bool(kw, "keep_sharp", false, ctx)?).map_err(wrap)?
        }
        "weighted_normal" => {
            let o = normals::WeightedOptions {
                mode: match arg(pos, kw, 0, &["mode"]) {
                    Some(v) => normals::AverageMode::parse(v.as_str(ctx)?).map_err(wrap)?,
                    None => normals::AverageMode::FaceArea,
                },
                weight: kw_num(kw, "weight", 50.0, ctx)?,
                threshold: kw_num(kw, "threshold", 0.01, ctx)?,
                keep_sharp: kw_bool(kw, "keep_sharp", false, ctx)?,
                face_influence: kw_bool(kw, "face_influence", false, ctx)?,
                only: weighted_normal_members(mesh, kw, ctx)?,
            };
            normals::weighted_normal(&mut out, &o).map_err(wrap)?
        }
        "normal_edit" => {
            let mode = match arg(pos, kw, 0, &["mode"]).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("radial").trim().to_ascii_lowercase().as_str() {
                "radial" => normals::EditMode::Radial,
                "directional" => normals::EditMode::Directional,
                o => return Err(format!("{ctx}: unknown mode '{o}' (use \"radial\" or \"directional\")")),
            };
            let o = normals::NormalEditOptions {
                mode,
                center: kw.get("center").map(|v| v.as_vec3(ctx)).transpose()?,
                offset: kw.get("offset").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO),
                target: kw.get("target").map(|v| v.as_vec3(ctx)).transpose()?,
                parallel: kw_bool(kw, "parallel", false, ctx)?,
                mix_mode: match kw.get("mix_mode") {
                    Some(v) => normals::MixMode::parse(v.as_str(ctx)?).map_err(wrap)?,
                    None => normals::MixMode::Copy,
                },
                mix_factor: kw_num(kw, "mix_factor", 1.0, ctx)?,
                mix_limit_deg: kw_num(kw, "mix_limit", 180.0, ctx)?,
                faces: face_sel(mesh, kw.get("faces"), ctx)?,
                size: kw.get("size").map(|v| v.as_vec3(ctx)).transpose()?,
                weights: match kw.get("vgroup") {
                    None if kw.contains_key("invert_vgroup") => return Err(format!("{ctx}: invert_vgroup= needs vgroup=\"name\"")),
                    None => None,
                    Some(v) => {
                        let name = v.as_str(ctx)?.trim().to_string();
                        marmor_core::vgroups::index(mesh, &name).map_err(wrap)?;
                        let invert = kw_bool(kw, "invert_vgroup", false, ctx)?;
                        // Blender: weight of the group (0 outside it), or 1 - weight when inverted.
                        let w = marmor_core::attributes::point_weights(mesh, &name).unwrap_or_default();
                        Some(w.into_iter().map(|x| if invert { 1.0 - x.clamp(0.0, 1.0) } else { x.clamp(0.0, 1.0) }).collect())
                    }
                },
            };
            normals::normal_edit(&mut out, &o).map_err(wrap)?
        }
        "normals_tools" => {
            let mode = match arg(pos, kw, 0, &["mode"]) {
                Some(v) => normals::ToolsMode::parse(v.as_str(ctx)?).map_err(wrap)?,
                None => normals::ToolsMode::Copy,
            };
            let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
            if mode == normals::ToolsMode::Copy {
                let faces = face_sel(mesh, kw.get("faces"), ctx)?;
                let n = normals::copy_normal(mesh, faces.as_deref(), verts.as_deref()).map_err(wrap)?;
                p.scene.push_note(format!("normals_tools: copied ({:.6}, {:.6}, {:.6}); paste it with vector=", n.x, n.y, n.z));
                return Ok(out);
            }
            let vector = match kw.get("vector") {
                Some(v) => v.as_vec3(ctx)?,
                None if mode == normals::ToolsMode::Reset => Vec3::ZERO,
                None => return Err(format!("{ctx}: this mode needs vector=(x,y,z) (Blender's normal clipboard)")),
            };
            normals::normals_tools(&mut out, mode, vector, kw_bool(kw, "absolute", false, ctx)?, verts.as_deref()).map_err(wrap)?
        }
        "smooth_normals" => {
            let f = arg(pos, kw, 0, &["factor"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.5);
            let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
            normals::smooth_normals(&mut out, f, verts.as_deref()).map_err(wrap)?
        }
        "rotate_normals" => {
            let angle = arg(pos, kw, 0, &["angle"]).ok_or(format!("{ctx}: missing angle (degrees), e.g. rotate_normals(30, axis=\"z\")"))?.as_num(ctx)?;
            let axis = match kw.get("axis") {
                None => Vec3::Z,
                Some(Val::Str(s)) => match s.trim().to_ascii_lowercase().as_str() {
                    "x" => Vec3::X,
                    "y" => Vec3::Y,
                    "z" => Vec3::Z,
                    o => return Err(format!("{ctx}: unknown axis '{o}' (use \"x\", \"y\", \"z\" or (x,y,z))")),
                },
                Some(v) => v.as_vec3(ctx)?,
            };
            let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
            normals::rotate_normals(&mut out, angle, axis, verts.as_deref()).map_err(wrap)?
        }
        "flip_normals" => {
            if !kw_bool(kw, "only_clnors", true, ctx)? {
                return Err(format!(
                    "{ctx}: a solid cannot be turned inside out; flip_normals(only_clnors=true) reverses the custom normals only (flip_faces turns the faces of an open surface)"
                ));
            }
            let verts = vert_sel(mesh, kw.get("verts"), ctx)?;
            normals::flip_custom_normals(&mut out, verts.as_deref()).map_err(wrap)?
        }
        _ => unreachable!("custom normal op {op}"),
    };
    p.scene.push_note(rep.summary(op));
    Ok(out)
}

fn clear_custom_normals(p: &mut Parser, mesh: &PolyMesh) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    let had = marks::custom_normals_world(&out).is_some();
    out.marks.custom_normals.clear();
    p.scene.push_note(format!("clear_custom_normals: {}", if had { "custom normals removed" } else { "the part had none" }));
    Ok(out)
}

fn face_strength(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = mesh.clone();
    // No selection: every face (as Blender with the whole mesh selected).
    let faces = face_sel(mesh, arg(pos, kw, 0, &["faces"]), ctx)?.unwrap_or_else(|| (0..mesh.faces.len()).collect());
    // Blender's Face Strength (mesh.mod_weighted_strength) defaults to Medium.
    let level = arg(pos, kw, 1, &["strength", "level"]).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("medium");
    let s = marks::FaceStrength::parse(level).map_err(|e| format!("{ctx}: {e}"))?;
    marks::set_face_strength(&mut out, &faces, s);
    p.scene.push_note(format!("face_strength: {} face(s) set to {}", faces.len(), level.trim().to_ascii_lowercase()));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// UV editor tools (marmor_core::uv_tools)
// ---------------------------------------------------------------------------------------------

fn uv_pair(v: &Val, ctx: &str, what: &str) -> Result<[f64; 2], String> {
    pair(v, ctx, what).map(|(a, b)| [a, b])
}

fn uv_tool(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::uv_tools as ut;
    let mut out = mesh.clone();
    let e = |s: String| format!("{ctx}: {s}");
    let faces = face_sel(mesh, kw.get("faces"), ctx)?;
    let fs = faces.as_deref();
    let note = match op {
        "uv_reset" => {
            let n = ut::reset(&mut out, fs);
            format!("uv_reset: {n} face(s) reset")
        }
        "uvs_rotate" => {
            let ccw = kw_bool(kw, "ccw", false, ctx)?;
            let n = ut::rotate_corners(&mut out, fs, ccw).map_err(e)?;
            format!("uvs_rotate: {n} face(s) {}", if ccw { "counter-clockwise" } else { "clockwise" })
        }
        "uvs_reverse" => {
            let n = ut::reverse_corners(&mut out, fs).map_err(e)?;
            format!("uvs_reverse: {n} face(s)")
        }
        "uv_map_remove" => {
            let name = arg(pos, kw, 0, &["name"]).map(|v| v.as_str(ctx)).transpose()?;
            let left = ut::remove_map(&mut out, name).map_err(e)?;
            let (names, active) = marks::uv_map_names(&out);
            if left == 0 {
                "uv_map_remove: the part has no UV map left".to_string()
            } else {
                format!("uv_map_remove: {left} map(s) left, active '{}'", names[active])
            }
        }
        "align_rotation" => {
            let method = match arg(pos, kw, 0, &["method"]) {
                Some(v) => ut::AlignRotation::parse(v.as_str(ctx)?).map_err(e)?,
                None => ut::AlignRotation::Auto,
            };
            let axis = axis_index(kw.get("axis"), 0, ctx)?;
            let edges: Option<marmor_core::hash::HashSet<(usize, usize)>> = match kw.get("edges") {
                Some(v) => Some(edge_sel(mesh, v, ctx)?.into_iter().map(|(a, b)| (a.min(b), a.max(b))).collect()),
                None => None,
            };
            if edges.is_some() != (method == ut::AlignRotation::Edge) {
                return Err(format!("{ctx}: edges= goes with method=\"edge\" (and it needs them)"));
            }
            let aspect = if kw_bool(kw, "correct_aspect", false, ctx)? { kw_num(kw, "aspect", 1.0, ctx)? } else { 1.0 };
            let n = ut::align_rotation(&mut out, method, axis, fs, edges.as_ref(), aspect).map_err(e)?;
            format!("align_rotation: {n} island(s) turned")
        }
        "uv_randomize" => {
            let seed = kw_num(kw, "seed", 0.0, ctx)?;
            if !(seed.fract() == 0.0 && (0.0..=1e15).contains(&seed)) {
                return Err(format!("{ctx}: seed must be a whole number >= 0"));
            }
            let o = ut::RandomizeOptions {
                seed: seed as u64,
                loc: kw.get("loc").map(|v| pair(v, ctx, "loc")).transpose()?,
                rot: kw.get("rot").map(|v| v.as_num(ctx).map(f64::to_radians)).transpose()?,
                scale: kw.get("scale").map(|v| pair(v, ctx, "scale")).transpose()?,
                scale_even: kw_bool(kw, "scale_even", false, ctx)?,
            };
            if o.loc.is_none() && o.rot.is_none() && o.scale.is_none() {
                return Err(format!("{ctx}: give at least one of loc=, rot=, scale="));
            }
            let n = ut::randomize(&mut out, &o, fs).map_err(e)?;
            format!("uv_randomize: {n} island(s)")
        }
        "uv_align" => {
            let axis = match arg(pos, kw, 0, &["axis"]) {
                Some(v) => ut::AlignAxis::parse(v.as_str(ctx)?).map_err(e)?,
                None => ut::AlignAxis::Auto,
            };
            let position = match kw.get("position") {
                Some(v) => ut::AlignPosition::parse(v.as_str(ctx)?).map_err(e)?,
                None => ut::AlignPosition::Mean,
            };
            let n = ut::align(&mut out, axis, position, fs).map_err(e)?;
            format!("uv_align: {n} UV corner(s)")
        }
        "uv_weld" => {
            let n = ut::weld(&mut out, fs).map_err(e)?;
            format!("uv_weld: {n} UV corner(s) welded")
        }
        "uv_merge" => {
            let t = match arg(pos, kw, 0, &["threshold"]) {
                Some(v) => v.as_num(ctx)?,
                None => 0.02,
            };
            if !(t.is_finite() && t >= 0.0) {
                return Err(format!("{ctx}: threshold must be >= 0"));
            }
            let n = ut::merge_by_distance(&mut out, t, fs, kw_bool(kw, "unselected", false, ctx)?, kw_bool(kw, "shared_vertex", false, ctx)?).map_err(e)?;
            format!("uv_merge: {n} UV corner(s) merged")
        }
        "uv_snap" => {
            let target = match (kw.get("pixels"), kw.get("to"), kw.get("offset_to"), kw_bool(kw, "adjacent", false, ctx)?) {
                (Some(v), None, None, false) => ut::SnapTarget::Pixels(uv_pair(v, ctx, "pixels")?),
                (None, Some(v), None, false) => ut::SnapTarget::Point(uv_pair(v, ctx, "to")?),
                (None, None, Some(v), false) => ut::SnapTarget::Offset(uv_pair(v, ctx, "offset_to")?),
                (None, None, None, true) => ut::SnapTarget::AdjacentUnselected,
                _ => return Err(format!("{ctx}: give one of pixels=(w,h), to=(u,v), offset_to=(u,v) or adjacent=true")),
            };
            let n = ut::snap(&mut out, target, fs).map_err(e)?;
            format!("uv_snap: {n} UV corner(s) snapped")
        }
        "copy_mirrored_faces" => {
            let positive = match kw.get("direction").map(|v| v.as_str(ctx)).transpose()?.map(|s| s.trim().to_ascii_lowercase()) {
                None => true,
                Some(s) if s == "positive" || s == "+x" => true,
                Some(s) if s == "negative" || s == "-x" => false,
                Some(o) => return Err(format!("{ctx}: unknown direction '{o}' (use \"positive\" or \"negative\")")),
            };
            let prec = whole_count(kw_num(kw, "precision", 3.0, ctx)?, ctx)?;
            if !(1..=16).contains(&prec) {
                return Err(format!("{ctx}: precision must be 1..16"));
            }
            let n = ut::copy_mirrored(&mut out, positive, u32::try_from(prec).unwrap_or(3), fs).map_err(e)?;
            format!("copy_mirrored_faces: {n} face(s) copied from their mirror")
        }
        "arrange_islands" => {
            let axis = axis_index(kw.get("axis"), 1, ctx)?;
            if axis > 1 {
                return Err(format!("{ctx}: axis must be \"x\" or \"y\""));
            }
            let s = |k: &str| kw.get(k).map(|v| v.as_str(ctx).map(|s| s.trim().to_ascii_lowercase())).transpose();
            let align = match s("align")?.as_deref() {
                None | Some("min") => ut::ArrangeAlign::Min,
                Some("max") => ut::ArrangeAlign::Max,
                Some("center" | "centre") => ut::ArrangeAlign::Center,
                Some("none") => ut::ArrangeAlign::None,
                Some(o) => return Err(format!("{ctx}: unknown align '{o}' (use \"min\", \"max\", \"center\" or \"none\")")),
            };
            let order = match s("order")?.as_deref() {
                None | Some("large_to_small") => ut::ArrangeOrder::LargeToSmall,
                Some("small_to_large") => ut::ArrangeOrder::SmallToLarge,
                Some("fixed") => ut::ArrangeOrder::Fixed,
                Some(o) => return Err(format!("{ctx}: unknown order '{o}' (use \"large_to_small\", \"small_to_large\" or \"fixed\")")),
            };
            let start = match kw.get("start") {
                None => None,
                Some(Val::Str(s)) if s.trim().eq_ignore_ascii_case("bounds") => None,
                Some(Val::Str(s)) if s.trim().eq_ignore_ascii_case("tile") => Some(([0.0, 0.0], [1.0, 1.0])),
                Some(Val::List(l)) if l.len() == 2 && matches!(l[0], Val::List(_)) => Some((uv_pair(&l[0], ctx, "start")?, uv_pair(&l[1], ctx, "start")?)),
                Some(v) => {
                    let q = uv_pair(v, ctx, "start")?;
                    Some((q, q))
                }
            };
            let o = ut::ArrangeOptions { axis, align, order, margin: kw_num(kw, "margin", 0.05, ctx)?, start };
            let n = ut::arrange_islands(&mut out, &o, fs).map_err(e)?;
            format!("arrange_islands: {n} island(s) arranged")
        }
        "uv_stitch" => {
            let lim = kw.get("limit").map(|v| v.as_num(ctx)).transpose()?;
            let st = kw_num(kw, "static_island", 0.0, ctx)?;
            let o = ut::StitchOptions {
                mode: match kw.get("mode").map(|v| v.as_str(ctx)).transpose()?.map(|s| s.trim().to_ascii_lowercase()) {
                    None => ut::StitchMode::Vertex,
                    Some(m) if m == "vertex" => ut::StitchMode::Vertex,
                    Some(m) if m == "edge" => ut::StitchMode::Edge,
                    Some(o) => return Err(format!("{ctx}: unknown mode '{o}' (use \"vertex\" or \"edge\")")),
                },
                snap_islands: kw_bool(kw, "snap_islands", true, ctx)?,
                midpoint: kw_bool(kw, "midpoint", false, ctx)?,
                static_island: whole_count(st, ctx)?,
                limit: lim,
                clear_seams: kw_bool(kw, "clear_seams", true, ctx)?,
            };
            let n = ut::stitch(&mut out, &o, fs).map_err(e)?;
            format!("uv_stitch: {n} vertex(es) stitched")
        }
        "uv_transform" => {
            let mirror = match kw.get("mirror").map(|v| v.as_str(ctx)).transpose()?.map(|s| s.trim().to_ascii_lowercase()) {
                None => [false, false],
                Some(s) if s == "x" || s == "u" => [true, false],
                Some(s) if s == "y" || s == "v" => [false, true],
                Some(s) if s == "xy" || s == "uv" => [true, true],
                Some(o) => return Err(format!("{ctx}: unknown mirror '{o}' (use \"x\", \"y\" or \"xy\")")),
            };
            let pivot = match kw.get("pivot") {
                None => ut::Pivot::Islands,
                Some(Val::Str(s)) => match s.trim().to_ascii_lowercase().as_str() {
                    "islands" | "individual" | "individual_origins" => ut::Pivot::Islands,
                    "bounds" | "bounding_box" | "center" => ut::Pivot::Bounds,
                    "median" | "median_point" => ut::Pivot::Median,
                    o => return Err(format!("{ctx}: unknown pivot '{o}' (use \"islands\", \"bounds\", \"median\" or (u,v))")),
                },
                Some(v) => ut::Pivot::Point(uv_pair(v, ctx, "pivot")?),
            };
            let scale = kw.get("scale").map(|v| uv_pair(v, ctx, "scale")).transpose()?.unwrap_or([1.0, 1.0]);
            let offset = kw.get("offset").map(|v| uv_pair(v, ctx, "offset")).transpose()?.unwrap_or([0.0, 0.0]);
            let n = ut::transform_islands(&mut out, kw_num(kw, "rotate", 0.0, ctx)?, mirror, scale, offset, pivot, fs).map_err(e)?;
            format!("uv_transform: {n} island(s)")
        }
        "uv_rip" => {
            let sel = face_sel(mesh, arg(pos, kw, 0, &["faces"]), ctx)?.ok_or(format!("{ctx}: uv_rip needs the faces to tear off, e.g. uv_rip(\"top\", offset=(0.1, 0))"))?;
            let off = match kw.get("offset") {
                Some(v) => uv_pair(v, ctx, "offset")?,
                None => return Err(format!("{ctx}: uv_rip needs offset=(du,dv): Blender's Rip moves the torn UVs with the mouse")),
            };
            let (n, torn) = ut::rip(&mut out, &sel, off).map_err(e)?;
            format!("uv_rip: {n} face(s) moved, torn at {torn} vertex(es)")
        }
        "uv_overlap" => {
            let (fs_hit, pairs) = ut::overlaps(&out, fs);
            if fs_hit.is_empty() {
                "uv_overlap: no overlapping UVs".to_string()
            } else {
                let shown: Vec<String> = pairs.iter().take(12).map(|(a, b)| format!("{a}-{b}")).collect();
                let more = if pairs.len() > 12 { format!(" (+{} more)", pairs.len() - 12) } else { String::new() };
                format!(
                    "uv_overlap: {} face(s) overlap; {} island pair(s){}{}{}",
                    fs_hit.len(),
                    pairs.len(),
                    if pairs.is_empty() { "" } else { ": " },
                    shown.join(", "),
                    more
                )
            }
        }
        _ => return Err(format!("{ctx}: unknown UV tool {op}")),
    };
    p.scene.push_note(note);
    Ok(out)
}

/// Weighted Normal's `vgroup=`: Blender changes only the group's members (any weight, even 0);
/// `invert_vgroup=true` changes only the vertices outside it.
fn weighted_normal_members(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<Vec<bool>>, String> {
    let invert = kw_bool(kw, "invert_vgroup", false, ctx)?;
    let Some(v) = kw.get("vgroup") else {
        if kw.contains_key("invert_vgroup") {
            return Err(format!("{ctx}: invert_vgroup= needs vgroup=\"name\""));
        }
        return Ok(None);
    };
    let name = v.as_str(ctx).map_err(|_| format!("{ctx}: vgroup= takes a vertex group name"))?.trim().to_string();
    marmor_core::vgroups::index(mesh, &name).map_err(|e| format!("{ctx}: {e}"))?;
    let members = marmor_core::vgroups::members(mesh, &name).unwrap_or_else(|| vec![false; mesh.verts.len()]);
    Ok(Some(members.into_iter().map(|m| m != invert).collect()))
}
