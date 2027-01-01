//! Marmor-Pipe bindings for stored data layers (parity backlog F3): `attr`, `attr_remove`, the
//! attribute carry around every pipe op, and attribute reads in per-element expressions.
//! Engine code lives in `marmor_core::attributes`.

use marmor_core::fmath::Fmath;
use super::deform_ops::VertexExpr;
use super::{check_allowed_kwargs, check_positional_count, tokenize, Parser, Tok, Val};
use marmor_core::attributes::{self as at, AttrCarry, AttrType, Domain, Role};
use marmor_core::deformers::VertexCtx;
use marmor_core::math::Vec3;
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] = &[
    "attr", "attr_remove", "vgroup", "vgroup_remove", "vgroup_normalize", "vgroup_invert", "vgroup_smooth", "vgroup_levels",
    "vgroup_clean", "vgroup_quantize", "vgroup_mirror", "vgroup_limit", "crease", "bevel_weight", "mask", "vweight_edit",
    "vweight_mix", "vweight_proximity", "data_transfer", "vcolor", "face_set", "face_set_edit", "sculpt_mask", "mask_filter", "mask_from_cavity", "mask_from_boundary",
    "mask_by_color", "mask_init", "mask_extract", "face_set_extract", "mask_slice", "shape_key", "shape_mix", "armature", "pose",
    "bone", "pose_bone",
    "shape_blend", "shape_propagate", "shape_key_mirror", "shape_key_move", "vcolor_rotate", "vcolor_reverse", "vcolor_convert",
    "vgroup_lock", "vgroup_sort", "vgroup_copy",
];

/// Ops that take `vgroup=` / `invert_vgroup=` (Blender's deform modifiers with a vertex-group
/// field): their vertex moves are scaled per vertex by the group weight. (`corrective_smooth`
/// reads its group itself: Blender's weights scale the smoothing, not the move; `surface_deform`
/// reads it too, for Sparse Bind.)
pub(super) const VGROUP_DEFORMERS: &[&str] = &[
    "displace", "set_position", "inflate", "relax", "sharpen", "wave",
    "mesh_deform", "laplacian_deform", "cast", "deform", "shrinkwrap", "hook", "sculpt",
];

/// Keyword arguments each op accepts.
pub(super) fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "attr" => &["name", "value", "domain", "type", "sel", "expr", "path_to", "path_cost", "on"],
        "attr_remove" => &["name"],
        "vgroup" => &["name", "weight", "sel", "falloff", "falloff_type", "connected", "mode", "expr"],
        "vgroup_remove" => &["name"],
        "vgroup_normalize" => &["name", "lock"],
        "vgroup_invert" => &["name", "add", "remove"],
        "vgroup_smooth" => &["name", "factor", "repeat", "iterations", "expand"],
        "vgroup_levels" => &["name", "offset", "gain"],
        "vgroup_clean" => &["name", "limit", "keep_single"],
        "vgroup_quantize" => &["name", "steps"],
        "vgroup_mirror" => &["name", "axis", "flip_names", "all_groups"],
        "vgroup_limit" => &["limit"],
        "vgroup_lock" => &["name", "action"],
        "vgroup_sort" => &["by"],
        "vgroup_copy" => &["name"],
        "crease" | "bevel_weight" => &["edges", "verts", "w", "weight"],
        "mask" => &["vgroup", "sel", "invert", "threshold", "mode", "bones", "smooth"],
        "vweight_edit" => &[
            "name", "falloff_type", "invert_falloff", "default_weight", "add", "add_threshold", "remove", "remove_threshold", "normalize",
            "factor", "mask_vgroup", "invert_mask_vgroup", "sel", "seed",
        ],
        "vweight_mix" => &[
            "name", "b", "vgroup_b", "mix_mode", "mix_set", "default_a", "default_b", "invert_a", "invert_b", "factor", "mask_vgroup", "invert_mask_vgroup", "sel",
            "normalize",
        ],
        "vweight_proximity" => &[
            "name", "target", "mode", "proximity", "min", "max", "min_dist", "max_dist", "falloff_type", "invert_falloff", "factor",
            "mask_vgroup", "invert_mask_vgroup", "sel", "seed", "origin", "normalize",
        ],
        "data_transfer" => &["source", "data", "mapping", "vert_mapping", "edge_mapping", "loop_mapping", "corner_mapping", "face_mapping", "poly_mapping", "mix_mode", "mix_factor", "max_distance", "ray_radius", "vgroup", "invert_vgroup"],
        "vcolor" => &["name", "color", "value", "expr", "sel", "domain"],
        "face_set" => &["faces", "id", "by", "mode", "threshold", "masked"],
        "face_set_edit" => &["mode", "active_face_set", "id"],
        "mask_from_cavity" => &["mix_mode", "mix_factor", "factor", "blur_steps", "invert", "use_curve", "curve", "curve_extend"],
        "mask_from_boundary" => &["mix_mode", "mix_factor", "boundary_mode", "propagation_steps"],
        "mask_by_color" => &["vertex", "threshold", "contiguous", "invert", "preserve_previous_mask", "layer"],
        "mask_init" => &["mode", "seed"],
        "mask_extract" => &["threshold", "mask_threshold", "add_boundary_loop", "smooth_iterations", "apply_shrinkwrap", "add_solidify", "thickness", "offset"],
        "face_set_extract" => &["id", "active_face_set", "add_boundary_loop", "smooth_iterations", "apply_shrinkwrap", "add_solidify", "thickness", "offset"],
        "mask_slice" => &["threshold", "mask_threshold", "fill_holes", "side"],
        "sculpt_mask" => &["sel", "value", "falloff", "falloff_type", "connected"],
        "mask_filter" => &["type", "filter_type", "iterations", "auto_iteration_count"],
        "shape_key" => &[
            "name", "from", "expr", "offset", "sel", "relative_to", "frame", "vgroup", "slider_min", "slider_max", "mute", "interpolation", "mix", "key",
        ],
        "shape_mix" => &["values", "time", "interpolation"],
        "shape_blend" => &["name", "blend", "add", "sel", "into"],
        "shape_propagate" => &["from", "sel"],
        "shape_key_mirror" => &["name"],
        "shape_key_move" => &["name", "to"],
        "vcolor_rotate" => &["faces", "ccw", "name"],
        "vcolor_reverse" => &["faces", "name"],
        "vcolor_convert" => &["name", "domain", "type"],
        "armature" => &["bones", "weights", "falloff", "envelope", "radii", "share", "web", "keep"],
        "pose" => &["rot", "preserve_volume", "vertex_groups", "envelopes", "vgroup", "invert_vgroup", "contact"],
        "bone" => &[
            "roll", "connect", "deform", "envelope", "envelope_weight", "envelope_multiply", "segments", "mapping", "ease", "roll_in", "roll_out",
            "inherit_end_roll", "curve_in", "curve_out", "scale_in", "scale_out", "scale_easing", "handle_start", "handle_end", "handle_start_bone",
            "handle_end_bone", "handle_start_scale", "handle_end_scale", "handle_start_ease", "handle_end_ease",
        ],
        "pose_bone" => &["rot", "loc", "scale", "ease", "roll_in", "roll_out", "curve_in", "curve_out", "scale_in", "scale_out"],
        _ => return None,
    })
}

/// Most positional arguments each op reads.
pub(super) fn max_positional(op: &str) -> Option<usize> {
    Some(match op {
        "attr" => 2,
        "attr_remove" => 1,
        "vgroup" | "vgroup_clean" | "vgroup_quantize" | "vgroup_mirror" => 2,
        "vgroup_levels" => 3,
        "vgroup_smooth" => 4,
        "vgroup_remove" | "vgroup_normalize" | "vgroup_invert" | "vgroup_limit" | "vgroup_sort" | "vgroup_copy" => 1,
        "vgroup_lock" => 2,
        "crease" | "bevel_weight" | "vweight_mix" | "vweight_proximity" => 2,
        "mask" | "vweight_edit" | "data_transfer" => 1,
        "vcolor" | "face_set" | "sculpt_mask" | "shape_key" | "mask_filter" | "face_set_edit" => 2,
        "mask_from_cavity" | "mask_from_boundary" | "mask_extract" | "mask_slice" => 0,
        "mask_by_color" | "mask_init" | "face_set_extract" => 1,
        "shape_mix" | "pose" => 64,
        "shape_blend" | "shape_key_move" => 2,
        "shape_propagate" | "shape_key_mirror" | "vcolor_rotate" | "vcolor_reverse" => 1,
        "vcolor_convert" => 1,
        "armature" | "bone" | "pose_bone" => 1,
        _ => return None,
    })
}

/// One-line usage for error messages.
pub(super) fn usage(op: &str) -> Option<&'static str> {
    Some(match op {
        "attr" => "attr(\"name\", value | expr=\"x*0.5\", domain=\"point\"|\"edge\"|\"face\"|\"corner\", type=\"float\"|\"int\"|\"bool\"|\"vec3\"|\"color\", sel=\"selector\", on=\"face\", path_to=\"selector\", path_cost=\"hops\"|\"length\")",
        "attr_remove" => "attr_remove(\"name\")",
        "vgroup" => "vgroup(\"name\", weight=1, sel=\"selector\", falloff=r, falloff_type=, connected=, mode=\"replace\"|\"add\"|\"subtract\", expr=\"...\")",
        "vgroup_remove" => "vgroup_remove(\"name\") (no name = every group)",
        "vgroup_normalize" => "vgroup_normalize(\"name\", lock=\"group\") (largest weight -> 1; no name = Normalize All, weights of each vertex sum to 1, lock= keeps one group)",
        "vgroup_invert" => "vgroup_invert(\"name\", add=true, remove=true) (members w -> 1-w; add: non-members join; remove: weight 0 leaves)",
        "vgroup_smooth" => "vgroup_smooth(\"name\", factor=0.5, repeat=1, expand=0)",
        "vgroup_levels" => "vgroup_levels(\"name\", offset=0, gain=1)",
        "vgroup_clean" => "vgroup_clean(\"name\", limit=0, keep_single=false) (removes members with weight <= limit)",
        "vgroup_quantize" => "vgroup_quantize(\"name\", steps=4)",
        "vgroup_mirror" => "vgroup_mirror(\"name\", axis=\"x\", flip_names=true, all_groups=) (no name = every group)",
        "vgroup_limit" => "vgroup_limit(limit=4)",
        "vgroup_lock" => "vgroup_lock(\"name\" | [\"a\", \"b\"], action=\"lock\"|\"unlock\"|\"toggle\"|\"invert\") (no name = every group)",
        "vgroup_sort" => "vgroup_sort(by=\"name\"|\"bone\")",
        "vgroup_copy" => "vgroup_copy(\"name\") (a copy named name_copy)",
        "crease" => "crease(\"edge sel\", w=1) or crease(verts=\"sel\", w=1) (0..1, read by subsurf)",
        "bevel_weight" => "bevel_weight(\"edge sel\", w=1) or bevel_weight(verts=\"sel\", w=1) (read by bevel(limit=\"weight\"))",
        "mask" => "mask(\"group\" | sel=\"...\" | bones=[\"bone\", ...], invert=false, threshold=0, smooth=false)",
        "vweight_edit" => "vweight_edit(\"group\", falloff_type=\"linear\"|\"sharp\"|\"smooth\"|\"root\"|\"sphere\"|\"step\"|\"random\", invert_falloff=, default_weight=0, add=false, add_threshold=0.01, remove=false, remove_threshold=0.01, normalize=, factor=1, mask_vgroup=, sel=)",
        "vweight_mix" => "vweight_mix(\"a\", \"b\", mix_mode=\"set\"|\"add\"|\"sub\"|\"mul\"|\"div\"|\"diff\"|\"avg\"|\"min\"|\"max\", mix_set=\"and\"|\"all\"|\"a\"|\"b\"|\"or\", default_a=0, default_b=0, invert_a=, invert_b=, factor=1, mask_vgroup=, normalize=)",
        "vweight_proximity" => "vweight_proximity(\"group\", target=part | (x,y,z), mode=\"object\"|\"geometry\", proximity=[\"vertex\"]|[\"edge\"]|[\"face\"], min=0, max=1, falloff_type=, factor=, mask_vgroup=)",
        "vcolor" => "vcolor(\"name\", (r, g, b[, a]) | expr=\"(x, y, z)\", sel=\"selector\", domain=\"point\"|\"corner\")",
        "face_set" => "face_set(\"face sel\", id) or face_set(by=\"loose_parts\"|\"materials\"|\"normals\"|\"uv_seams\"|\"creases\"|\"sharp_edges\"|\"bevel_weight\"|\"face_set_boundaries\", threshold=0.5) (Init Face Sets) or face_set(masked=true) (Face Set from Masked)",
        "face_set_edit" => "face_set_edit(\"grow\"|\"shrink\"|\"delete_geometry\", active_face_set=1) (Face Set Edit)",
        "mask_from_cavity" => "mask_from_cavity(mix_mode=\"mix\"|\"multiply\"|\"divide\"|\"add\"|\"subtract\", mix_factor=1, factor=0.5, blur_steps=2, invert=false, use_curve=false, curve=[(x, y[, \"vector\"|\"auto_clamped\"]), ...], curve_extend=\"horizontal\"|\"extrapolated\")",
        "mask_from_boundary" => "mask_from_boundary(mix_mode=\"mix\"|\"multiply\"|\"divide\"|\"add\"|\"subtract\", mix_factor=1, boundary_mode=\"mesh\"|\"face_sets\", propagation_steps=1)",
        "mask_by_color" => "mask_by_color(vertex=(x, y, z) | index, threshold=0.35, contiguous=false, invert=false, preserve_previous_mask=false, layer=\"colour layer\") (Mask by Color)",
        "mask_init" => "mask_init(mode=\"random_per_vertex\"|\"random_per_face_set\"|\"random_per_loose_part\", seed=0) (Init Mask)",
        "mask_extract" => "mask_extract(threshold=0.5, add_boundary_loop=true, smooth_iterations=4, apply_shrinkwrap=true, add_solidify=true, thickness=0.01, offset=-1) -> the extracted part (Mask Extract)",
        "face_set_extract" => "face_set_extract(id, add_solidify=true, apply_shrinkwrap=true, thickness=0.01, offset=-1, add_boundary_loop=false, smooth_iterations=0) -> the extracted part (Face Set Extract)",
        "mask_slice" => "mask_slice(threshold=0.5, fill_holes=true, side=\"unmasked\"|\"masked\") (Mask Slice; side=\"masked\" is Slice to New Object's part)",
        "sculpt_mask" => "sculpt_mask(\"selector\", value=1, falloff=r)",
        "mask_filter" => "mask_filter(\"smooth\"|\"sharpen\"|\"grow\"|\"shrink\"|\"contrast_increase\"|\"contrast_decrease\", iterations=1, auto_iteration_count=true) (Blender's Mask Filter on the sculpt_mask layer; auto: vertices/50000 + 1 iterations, iterations= ignored)",
        "shape_key" => "shape_key(\"name\", from=part[, key=\"k\"] | expr=\"(x, y, z)\" | offset=\"(dx, dy, dz)\" | mix=[(\"k\", value), ...], sel=\"selector\", relative_to=\"key\", frame=f, vgroup=\"g\", slider_min=0, slider_max=1, mute=false, interpolation=\"linear\"|\"cardinal\"|\"catmull_rom\"|\"bspline\"); without a shape it changes an existing key's settings",
        "shape_mix" => "shape_mix(\"key\", value, \"key2\", value2, ...) or shape_mix([(\"key\", value), ...]) (relative keys); shape_mix(time=t, interpolation=\"linear\") (absolute keys)",
        "shape_blend" => "shape_blend(\"key\", blend=1, add=true, sel=\"selector\", into=\"key2\") (Blend from Shape into the basis or into=)",
        "shape_propagate" => "shape_propagate(from=\"key\", sel=\"selector\") (Propagate to Shapes: every key and the basis take the positions of from= (default the basis))",
        "shape_key_mirror" => "shape_key_mirror(\"key\") (Mirror Shape Key across x = 0)",
        "shape_key_move" => "shape_key_move(\"key\", \"top\"|\"up\"|\"down\"|\"bottom\"|index)",
        "vcolor_rotate" => "vcolor_rotate(\"face sel\", ccw=false, name=\"layer\") (Rotate Colors: corner colours turn one corner inside each face)",
        "vcolor_reverse" => "vcolor_reverse(\"face sel\", name=\"layer\") (Reverse Colors)",
        "vcolor_convert" => "vcolor_convert(\"layer\", domain=\"point\"|\"corner\", type=\"float\"|\"byte\") (Convert Color Attribute)",
        "armature" => "armature(bones=[(\"name\", (hx,hy,hz), (tx,ty,tz)[, \"parent\"][, roll]), ...] | \"joints\", weights=\"auto\"|\"heat\"|\"envelope\"|\"none\", falloff=2, envelope=(0.1, 0.05, 0.25)) or weights=\"capsules\", radii=r|[r, ...], share=0.33, web=0, keep=[\"group\", ...]",
        "pose" => "pose(\"bone\", (rx, ry, rz), \"bone2\", angle_z, ..., preserve_volume=false, vertex_groups=true, envelopes=false, vgroup=, invert_vgroup=, contact=false) or pose([(\"bone\", (rx, ry, rz)), ...]) (world-axis rotations on top of the pose_bone() channels; pose() alone applies those; contact=true lets skin touch skin)",
        "bone" => "bone(\"name\", roll=deg, connect=, deform=, envelope=(head_r, tail_r, dist), envelope_weight=1, envelope_multiply=, segments=1, mapping=\"straight\"|\"curved\", ease=(1, 1), roll_in=, roll_out=, inherit_end_roll=, curve_in=(x, z), curve_out=(x, z), scale_in=(x,y,z), scale_out=, scale_easing=, handle_start=\"auto\"|\"absolute\"|\"relative\"|\"tangent\", handle_start_bone=, handle_start_scale=(x,y,z), handle_start_ease=, handle_end..)",
        "pose_bone" => "pose_bone(\"name\", rot=(rx,ry,rz), loc=(x,y,z), scale=(x,y,z), ease=(in, out), roll_in=, roll_out=, curve_in=(x, z), curve_out=(x, z), scale_in=, scale_out=) (bone axes; pose() applies)",
        "data_transfer" => "data_transfer(source, data=[\"vgroups\", \"colors\", \"attrs\", \"crease\", \"bevel_weight\", \"sharp\", \"seam\", \"uvs\", \"normals\"], mapping=\"nearest\"|\"nearest_face_interpolated\"|\"topology\", vert_mapping=, edge_mapping=, loop_mapping=, face_mapping=, mix_mode=\"replace\"|\"above_threshold\"|\"below_threshold\"|\"mix\"|\"add\"|\"sub\"|\"mul\", mix_factor=1, max_distance=, ray_radius=0, vgroup=, invert_vgroup=)",
        _ => return None,
    })
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

/// Pipe ops handled here. Returns `None` when `op` is not ours.
pub(super) fn dispatch(
    p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Option<Result<PolyMesh, String>> {
    // Subdivision of a part with layers or crease weights: carry them exactly.
    if matches!(op, "subsurf" | "subdiv") && at::valid(mesh) {
        return Some(subsurf(p, mesh, pos, kw, ctx, op_id));
    }
    let allowed = allowed_kwargs(op)?;
    let res = (|| {
        check_allowed_kwargs(kw, allowed, ctx)?;
        check_positional_count(pos.len(), max_positional(op), Some(allowed), ctx)?;
        match op {
            "attr" => attr(p, mesh, pos, kw, ctx),
            "attr_remove" => attr_remove(p, mesh, pos, kw, ctx),
            o if o.starts_with("vgroup") => vgroup_op(p, mesh, o, pos, kw, ctx),
            "crease" | "bevel_weight" => edge_data(p, mesh, op, pos, kw, ctx),
            "mask" => mask_op(p, mesh, pos, kw, ctx),
            "vweight_edit" | "vweight_mix" | "vweight_proximity" => vweight_op(p, mesh, op, pos, kw, ctx),
            "data_transfer" => data_transfer_op(p, mesh, pos, kw, ctx),
            "vcolor" => vcolor(p, mesh, pos, kw, ctx),
            "face_set" => face_set(p, mesh, pos, kw, ctx),
            "face_set_edit" => face_set_edit(p, mesh, pos, kw, ctx),
            "mask_from_cavity" | "mask_from_boundary" => mask_from_op(p, mesh, op, kw, ctx),
            "mask_by_color" => mask_by_color_op(p, mesh, pos, kw, ctx),
            "mask_init" => mask_init_op(p, mesh, pos, kw, ctx),
            "mask_extract" | "face_set_extract" | "mask_slice" => mask_geometry_op(p, mesh, op, kw, pos, ctx, op_id),
            "sculpt_mask" => sculpt_mask(p, mesh, pos, kw, ctx),
            "mask_filter" => mask_filter_op(p, mesh, pos, kw, ctx),
            "shape_key" => shape_key(p, mesh, pos, kw, ctx),
            "shape_mix" => shape_mix(p, mesh, pos, kw, ctx),
            "shape_blend" | "shape_propagate" | "shape_key_mirror" | "shape_key_move" => shape_tools(p, mesh, op, pos, kw, ctx),
            "vcolor_rotate" | "vcolor_reverse" | "vcolor_convert" => vcolor_tools(p, mesh, op, pos, kw, ctx),
            "armature" => armature_op(p, mesh, pos, kw, ctx),
            "pose" => pose_op(p, mesh, pos, kw, ctx),
            "bone" => bone_op(p, mesh, pos, kw, ctx),
            "pose_bone" => pose_bone_op(p, mesh, pos, kw, ctx),
            _ => Err(format!("{ctx}: unknown attribute op '{op}'")),
        }
    })();
    Some(res.map_err(|e| match usage(op) {
        Some(u) if !e.contains("usage:") => format!("{e} (usage: {u})"),
        _ => e,
    }))
}

// ---------------------------------------------------------------------------------------------
// The carry around every pipe op
// ---------------------------------------------------------------------------------------------

/// The ops that take one part or a list of parts as their operand.
fn is_boolean(op: &str) -> bool {
    matches!(op, "add" | "union" | "cut" | "sub" | "diff" | "intersect")
}

/// The meshes a boolean's operand holds: one part, or the parts of a list.
fn meshes_of(v: &mut Val) -> Vec<&mut PolyMesh> {
    match v {
        Val::Mesh(m) => vec![m],
        Val::List(items) => items.iter_mut().filter_map(|v| if let Val::Mesh(m) = v { Some(m) } else { None }).collect(),
        _ => Vec::new(),
    }
}

/// A boolean's operand: `other=` becomes the positional one, and for `add` a part that hovers over
/// the other by a rounding error goes on the face it is meant to lie on
/// (`marmor_core::boolean::close_hairline_gaps`), or its places `at=` do. A list whose parts need
/// moves of their own becomes a list of all of them in place: `Some(n)`, n in a row for each part.
pub(super) fn take_operand(mesh: &PolyMesh, pos: &mut Vec<Val>, kw: &mut HashMap<String, Val>, op: &str) -> Option<usize> {
    if !is_boolean(op) {
        return None;
    }
    if pos.is_empty() {
        pos.extend(kw.remove("other"));
    }
    if !matches!(op, "add" | "union") || kw.contains_key("blend") {
        return None;
    }
    let places = kw.get("at").map(|v| v.as_vec3_list("").unwrap_or_default());
    if let (Some(places), Some(Val::List(items))) = (&places, pos.first()) {
        // A wrong list, or one that is too long, goes on to the errors that say so.
        let tools: Vec<&PolyMesh> = items.iter().filter_map(|v| if let Val::Mesh(m) = v { Some(m) } else { None }).collect();
        if places.is_empty() || tools.len() != items.len() || tools.len() * places.len() > super::MAX_BATCH_POINTS {
            return None;
        }
        let mut placed: Vec<PolyMesh> = Vec::new();
        let mut moved = false;
        for t in tools {
            for &p in places {
                let mut inst = t.clone();
                inst.translate(p);
                let there: Vec<&PolyMesh> = std::iter::once(mesh).chain(&placed).collect();
                moved |= marmor_core::boolean::close_hairline_gaps(&there, &mut inst) > 0.0;
                placed.push(inst);
            }
        }
        if !moved {
            return None;
        }
        kw.remove("at");
        pos[0] = Val::List(placed.into_iter().map(Val::Mesh).collect());
        return Some(places.len());
    }
    let tools = pos.first_mut().map(meshes_of).unwrap_or_default();
    if let Some(places) = places {
        let moved: Vec<Vec3> = places
            .iter()
            .map(|&p| p + tools.iter().find_map(|t| marmor_core::boolean::hairline_shift(&[mesh], t, p)).unwrap_or(Vec3::ZERO))
            .collect();
        if moved != places {
            let point = |p: Vec3| Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)]);
            kw.insert("at".into(), Val::List(moved.into_iter().map(point).collect()));
        }
        return None;
    }
    // Each on the part and on what the list put there before it.
    let mut placed: Vec<&PolyMesh> = vec![mesh];
    for t in tools {
        marmor_core::boolean::close_hairline_gaps(&placed, t);
        placed.push(t);
    }
    None
}

/// Let both sides of a boolean keep their shading ([`marmor_core::normals::settle_shading`]): the
/// tool's creases to mark on the result. Empty for every other op.
pub(super) fn settle_shading(mesh: &mut PolyMesh, pos: &mut [Val], kw: &HashMap<String, Val>, op: &str) -> Vec<(Vec3, Vec3)> {
    if !is_boolean(op) {
        return Vec::new();
    }
    let places = kw.get("at").and_then(|v| v.as_vec3_list("").ok()).unwrap_or_default();
    let mut tools: Vec<(&mut PolyMesh, Vec<Vec3>)> = pos.first_mut().map(meshes_of).unwrap_or_default().into_iter().map(|m| (m, places.clone())).collect();
    if tools.is_empty() {
        return Vec::new();
    }
    marmor_core::normals::settle_shading(mesh, &mut tools)
}

/// Stamp the input and the mesh operands before `op` runs (see `marmor_core::attributes`).
/// `None` when no mesh involved has attributes (nothing is touched).
pub(super) fn prepare_carry(mesh: &mut PolyMesh, pos: &mut [Val], kw: &mut HashMap<String, Val>, op: &str) -> Option<AttrCarry> {
    // Placements of a boolean tool (`at=[...]`).
    let is_boolean = is_boolean(op);
    let offs: Vec<Vec3> = match kw.get("at") {
        Some(v) if is_boolean => v.as_vec3_list("").unwrap_or_default(),
        _ => Vec::new(),
    };
    // A boolean tool's own UVs go to the faces taken from it (the input's active map).
    let uv_layer = if is_boolean { marmor_core::marks_layers::active_uv_layer(mesh) } else { None };
    let mut operands: Vec<(&mut PolyMesh, Vec<Vec3>)> = Vec::new();
    for v in pos.iter_mut() {
        let meshes = match v {
            Val::Mesh(m) => vec![m],
            // `[a, b] | op` hands the parts of an open surface to `join` as one list.
            v if is_boolean || op == "join" => meshes_of(v),
            _ => Vec::new(),
        };
        for m in meshes {
            if let Some(name) = &uv_layer {
                marmor_core::marks_layers::inject_operand_uvs(m, name);
            }
            operands.push((m, offs.clone()));
        }
    }
    let mut keys: Vec<&String> = kw.keys().collect();
    keys.sort();
    let keys: Vec<String> = keys.into_iter().cloned().collect();
    let mut kw_meshes: Vec<(String, PolyMesh)> = Vec::new();
    for k in &keys {
        if let Some(Val::Mesh(m)) = kw.get(k) {
            kw_meshes.push((k.clone(), m.clone()));
        }
    }
    let mut kw_refs: Vec<&mut PolyMesh> = Vec::new();
    for (_, m) in kw_meshes.iter_mut() {
        if let Some(name) = &uv_layer {
            marmor_core::marks_layers::inject_operand_uvs(m, name);
        }
        kw_refs.push(m);
    }
    for m in kw_refs {
        operands.push((m, offs.clone()));
    }
    let mut carry = AttrCarry::prepare(mesh, &mut operands)?;
    carry.mirror_like = matches!(op, "mirror" | "symmetrize");
    if op == "symmetrize" {
        carry.mirror_back = symmetrize_plane(pos, kw);
    }
    for (k, m) in kw_meshes {
        kw.insert(k, Val::Mesh(m));
    }
    Some(carry)
}

/// The plane and kept side of `symmetrize(...)` as (point, unit normal pointing at the half
/// that is replaced): the carry reads that half's values at the mirror image, as Blender copies
/// the kept half's loops onto it. `None` for arguments the op itself rejects.
fn symmetrize_plane(pos: &[Val], kw: &HashMap<String, Val>) -> Option<(Vec3, Vec3)> {
    let point = match kw.get("point") {
        Some(v) => v.as_vec3("").ok()?,
        None => Vec3::ZERO,
    };
    let normal = match kw.get("normal") {
        Some(v) => v.as_vec3("").ok()?,
        None => {
            let a = match pos.first().or_else(|| kw.get("axis")) {
                Some(Val::Str(a)) => a.to_ascii_lowercase(),
                None => "x".to_string(),
                Some(_) => return None,
            };
            match a.as_str() {
                "x" => Vec3::X,
                "y" => Vec3::Y,
                "z" => Vec3::Z,
                _ => return None,
            }
        }
    };
    let len = normal.len();
    if len.is_nan() || len <= 1e-12 {
        return None;
    }
    let side = match pos.get(1).or_else(|| kw.get("side")) {
        None => -1.0,
        Some(Val::Num(n)) if *n != 0.0 => n.signum(),
        Some(Val::Str(s)) if s.starts_with('-') || s.starts_with("neg") => -1.0,
        Some(Val::Str(s)) if s.starts_with('+') || s.starts_with("pos") => 1.0,
        Some(_) => return None,
    };
    Some((point, normal * (-side / len)))
}

// ---------------------------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------------------------

fn layer_val(l: &at::Layer, vals: &[f32], i: usize) -> Val {
    let c = l.comps();
    let s = &vals[i * c..i * c + c];
    match l.ty {
        AttrType::Vec3 | AttrType::Color => Val::List(s.iter().map(|&x| Val::Num(x as f64)).collect()),
        _ => Val::Num(s[0] as f64),
    }
}

/// Bind every attribute the expression names to its values on `domain` (one per element).
pub(super) fn bind_attrs(ve: &mut VertexExpr, mesh: &PolyMesh, domain: Domain) {
    let names = ve.idents();
    for l in at::layers(mesh) {
        if names.contains(&l.name) && !["x", "y", "z", "nx", "ny", "nz", "index"].contains(&l.name.as_str()) {
            let vals = at::adapt(mesh, l, domain);
            let n = vals.len() / l.comps();
            ve.binds.push((l.name.clone(), (0..n).map(|i| layer_val(l, &vals, i)).collect()));
        }
    }
}

/// Built-in field inputs the expression names (`marmor_core::fields`: island index, neighbour
/// counts, edge angle, face area, ...) on `domain`. A stored attribute or a script variable of the
/// same name wins.
pub(super) fn bind_fields(p: &Parser, ve: &mut VertexExpr, mesh: &PolyMesh, domain: Domain, ctx: &str) -> Result<(), String> {
    let names = ve.idents();
    for name in marmor_core::fields::FIELD_NAMES {
        if !names.iter().any(|n| n == name) || ve.binds.iter().any(|(k, _)| k == name) || p.vars.contains_key(*name) {
            continue;
        }
        let vals = match marmor_core::fields::field(mesh, domain, name) {
            Some(v) => v,
            None => {
                // Evaluated on its own domain and carried over by Blender's implicit domain
                // interpolation (averages), as a Geometry Nodes field input is.
                let Some((src, v)) = [Domain::Point, Domain::Face, Domain::Edge, Domain::Corner]
                    .into_iter()
                    .find_map(|d| marmor_core::fields::field(mesh, d, name).map(|v| (d, v)))
                else {
                    return Err(format!("{ctx}: the field '{name}' is not defined for this part"));
                };
                let l = at::Layer { name: name.to_string(), domain: src, ty: AttrType::Float, role: Role::Generic, data: v.iter().map(|x| *x as f32).collect() };
                at::adapt(mesh, &l, domain).into_iter().map(f64::from).collect()
            }
        };
        ve.binds.push((name.to_string(), vals.into_iter().map(Val::Num).collect()));
    }
    Ok(())
}

/// Point-domain bindings for `displace(expr=)` / `set_position`; refused with `subdivs=`, whose
/// new vertices have no stored values yet.
pub(super) fn bind_point_attrs(ve: &mut VertexExpr, mesh: &PolyMesh, subdivs: usize, ctx: &str) -> Result<(), String> {
    bind_attrs(ve, mesh, Domain::Point);
    if subdivs > 0 && !ve.binds.is_empty() {
        return Err(format!(
            "{ctx}: the expression reads attribute '{}', which needs subdivs=0 (subdivide first: subdivide(n) | ...)",
            ve.binds[0].0
        ));
    }
    Ok(())
}

/// [`bind_fields`] on the point domain for `displace(expr=)` / `set_position`; refused with
/// `subdivs=` (the new vertices are not the mesh's).
pub(super) fn bind_point_fields(p: &Parser, ve: &mut VertexExpr, mesh: &PolyMesh, subdivs: usize, ctx: &str) -> Result<(), String> {
    let before = ve.binds.len();
    bind_fields(p, ve, mesh, Domain::Point, ctx)?;
    if subdivs > 0 && ve.binds.len() > before {
        return Err(format!("{ctx}: the expression reads the field '{}', which needs subdivs=0 (subdivide first: subdivide(n) | ...)", ve.binds[before].0));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// attr / attr_remove
// ---------------------------------------------------------------------------------------------

/// Value and its type from a script value.
fn value_of(v: &Val, ty: Option<AttrType>, ctx: &str) -> Result<([f32; 4], AttrType), String> {
    let (vals, inferred): (Vec<f64>, AttrType) = match v {
        Val::Num(n) => (vec![*n], AttrType::Float),
        Val::Bool(b) => (vec![if *b { 1.0 } else { 0.0 }], AttrType::Bool),
        Val::List(items) => {
            let xs = items.iter().map(|x| x.as_num(ctx)).collect::<Result<Vec<f64>, String>>()?;
            match xs.len() {
                3 => (xs, AttrType::Vec3),
                4 => (xs, AttrType::Color),
                n => return Err(format!("{ctx}: an attribute value is a number, a bool, (x, y, z) or (r, g, b, a); got {n} numbers")),
            }
        }
        _ => return Err(format!("{ctx}: an attribute value is a number, a bool, (x, y, z) or (r, g, b, a)")),
    };
    let ty = ty.unwrap_or(inferred);
    if vals.iter().any(|x| !x.is_finite()) {
        return Err(format!("{ctx}: attribute values must be finite"));
    }
    let mut out = [0f32; 4];
    match ty {
        AttrType::Float => {
            if vals.len() != 1 {
                return Err(format!("{ctx}: a float attribute takes one number"));
            }
            out[0] = vals[0] as f32;
        }
        AttrType::Int => {
            if vals.len() != 1 {
                return Err(format!("{ctx}: an int attribute takes one number"));
            }
            out[0] = vals[0].round() as f32;
        }
        AttrType::Bool => {
            if vals.len() != 1 {
                return Err(format!("{ctx}: a bool attribute takes true or false"));
            }
            out[0] = if vals[0] != 0.0 { 1.0 } else { 0.0 };
        }
        AttrType::Vec3 => {
            if vals.len() != 3 {
                return Err(format!("{ctx}: a vec3 attribute takes (x, y, z)"));
            }
            out[..3].copy_from_slice(&[vals[0] as f32, vals[1] as f32, vals[2] as f32]);
        }
        AttrType::Color => {
            if vals.len() != 3 && vals.len() != 4 {
                return Err(format!("{ctx}: a color attribute takes (r, g, b) or (r, g, b, a)"));
            }
            for (i, x) in vals.iter().enumerate() {
                out[i] = *x as f32;
            }
            if vals.len() == 3 {
                out[3] = 1.0;
            }
        }
    }
    Ok((out, ty))
}

/// Elements of `domain` picked by a selector string (all when `None`).
pub(super) fn domain_elems(mesh: &PolyMesh, domain: Domain, sel: Option<&Val>, ctx: &str) -> Result<Vec<usize>, String> {
    let Some(v) = sel else {
        return Ok((0..at::domain_len(mesh, domain)).collect());
    };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a selector string such as \"top\" or \"z>0.4\""))?;
    let out: Vec<usize> = match domain {
        Domain::Point => VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?.select(mesh),
        Domain::Edge => {
            let idx = at::edge_index(&at::mesh_edges(mesh));
            let mut v: Vec<usize> = EdgeSelector::parse_simple(s)
                .map_err(|e| format!("{ctx}: sel: {e}"))?
                .select(mesh)
                .into_iter()
                .filter_map(|(a, b)| idx.get(&marmor_core::mesh::edge_key(a, b)).copied())
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        }
        Domain::Face => FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?.select(mesh),
        Domain::Corner => {
            let off = at::corner_offsets(mesh);
            FaceSelector::parse_simple(s)
                .map_err(|e| format!("{ctx}: sel: {e}"))?
                .select(mesh)
                .into_iter()
                .flat_map(|f| off[f]..off[f + 1])
                .collect()
        }
    };
    if out.is_empty() {
        return Err(format!("{ctx}: sel=\"{s}\" matches no {}", if domain == Domain::Point { "vertex".into() } else { domain.name().to_string() }));
    }
    Ok(out)
}

/// Position, normal of every element of a domain (for expressions).
pub(super) fn domain_ctx(mesh: &PolyMesh, domain: Domain) -> Vec<(Vec3, Vec3)> {
    match domain {
        Domain::Point => {
            let n = marmor_core::deformers::vertex_normals(mesh);
            mesh.verts.iter().zip(n).map(|(p, n)| (*p, n)).collect()
        }
        Domain::Face => (0..mesh.faces.len()).map(|f| (mesh.face_centroid(f), mesh.face_normal(f).normalized())).collect(),
        Domain::Edge => {
            let fns: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f).normalized()).collect();
            let mut acc: HashMap<(usize, usize), Vec3> = HashMap::default();
            for (fi, f) in mesh.faces.iter().enumerate() {
                let k = f.verts.len();
                for i in 0..k {
                    *acc.entry(marmor_core::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k])).or_insert(Vec3::ZERO) += fns[fi];
                }
            }
            at::mesh_edges(mesh)
                .into_iter()
                .map(|(a, b)| ((mesh.verts[a] + mesh.verts[b]) * 0.5, acc.get(&(a, b)).copied().unwrap_or(Vec3::ZERO).normalized()))
                .collect()
        }
        Domain::Corner => {
            let mut out = Vec::new();
            for (fi, f) in mesh.faces.iter().enumerate() {
                let n = mesh.face_normal(fi).normalized();
                for &v in &f.verts {
                    out.push((mesh.verts[v], n));
                }
            }
            out
        }
    }
}

/// Evaluate a per-element expression on `domain`; returns one script value per selected element.
pub(super) fn eval_expr(p: &mut Parser, mesh: &PolyMesh, domain: Domain, src: &str, elems: &[usize], ctx: &str) -> Result<Vec<Val>, String> {
    eval_expr_with(p, mesh, domain, src, elems, ctx, Vec::new())
}

/// Is it written in the formula language of `sdf_displace` and `paint`: steps separated by `;`, or
/// a function only that language has, or the name of a formula of the script? A macro of the script with the same name wins.
fn is_formula(p: &Parser, src: &str) -> bool {
    const ONLY_THERE: [&str; 16] = ["at", "facets", "facet_id", "near", "along", "side_u", "side_v", "strokes", "polygon", "table", "mix", "bump", "mottle", "folds", "cells", "cell_id"];
    if src.contains(';') {
        return true;
    }
    let Ok(toks) = tokenize(src) else { return super::proc_ops::sdf_formula(p, src).is_ok() };
    if toks.iter().any(|(t, _)| matches!(t, Tok::Ident(n) if matches!(p.vars.get(n), Some(Val::Str(_))))) {
        return true;
    }
    toks.windows(2).any(|w| match (&w[0].0, &w[1].0) {
        (Tok::Ident(n), Tok::LParen) => ONLY_THERE.contains(&n.as_str()) && !p.macros.contains_key(n),
        _ => false,
    })
}

/// [`eval_expr`] with extra per-element bindings (bound first).
fn eval_expr_with(p: &mut Parser, mesh: &PolyMesh, domain: Domain, src: &str, elems: &[usize], ctx: &str, extra: Vec<(String, Vec<Val>)>) -> Result<Vec<Val>, String> {
    if extra.is_empty() && is_formula(p, src) {
        let f = super::proc_ops::sdf_formula(p, src).map_err(|e| format!("{ctx}: expr: {e}"))?;
        let cx = domain_ctx(mesh, domain);
        return Ok(elems.iter().map(|&i| Val::Num(f.eval(&marmor_core::formula::Point { p: cx[i].0, n: cx[i].1, ..Default::default() }))).collect());
    }
    let mut ve = VertexExpr::compile(src, ctx)?;
    ve.binds = extra;
    bind_attrs(&mut ve, mesh, domain);
    bind_fields(p, &mut ve, mesh, domain, ctx)?;
    let cx = domain_ctx(mesh, domain);
    p.with_vertex_expr(&ve, ctx, |eval| {
        let mut out = Vec::with_capacity(elems.len());
        for &i in elems {
            let (pos, normal) = cx[i];
            out.push(eval(&VertexCtx { index: i, pos, normal })?);
        }
        Ok(out)
    })
}

fn attr(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let name = arg(pos, kw, 0, &["name"]).ok_or_else(|| format!("{ctx}: missing attribute name"))?.as_str(ctx)?.trim().to_string();
    at::check_name(&name).map_err(|e| format!("{ctx}: {e}"))?;
    let value = arg(pos, kw, 1, &["value"]);
    let expr = kw.get("expr").map(|v| v.as_str(ctx).map(str::to_string)).transpose()?;
    if value.is_some() == expr.is_some() {
        return Err(format!("{ctx}: give a value or expr=, one of them"));
    }
    let existing = at::layer(mesh, &name).map(|l| (l.domain, l.ty));
    let domain = match kw.get("domain") {
        Some(v) => Domain::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => existing.map(|e| e.0).unwrap_or(Domain::Point),
    };
    let ty_kw = kw.get("type").map(|v| v.as_str(ctx).and_then(|s| AttrType::parse(s).map_err(|e| format!("{ctx}: {e}")))).transpose()?;
    let ty_hint = ty_kw.or(existing.filter(|e| e.0 == domain).map(|e| e.1));
    let elems = domain_elems(mesh, domain, kw.get("sel"), ctx)?;
    let mut out = mesh.clone();
    let (values, ty): (Vec<[f32; 4]>, AttrType) = match (value, expr) {
        (Some(v), _) => {
            let (val, ty) = value_of(v, ty_hint, ctx)?;
            (vec![val; elems.len()], ty)
        }
        (None, Some(src)) if kw.contains_key("on") => {
            // Evaluate on Domain: the expression runs on the `on` domain and its values reach
            // `domain` by Blender's implicit interpolation.
            let on = Domain::parse(kw.get("on").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("point")).map_err(|e| format!("{ctx}: on: {e}"))?;
            let all: Vec<usize> = (0..at::domain_len(mesh, on)).collect();
            let extra = path_binds(mesh, on, kw, ctx)?;
            let vals = eval_expr_with(p, mesh, on, &src, &all, ctx, extra)?;
            let mut ty = ty_hint;
            let mut data = Vec::with_capacity(vals.len() * 4);
            for v in &vals {
                let (x, t) = value_of(v, ty, ctx).map_err(|e| format!("{e} (expr \"{src}\")"))?;
                ty = Some(t);
                data.extend_from_slice(&x[..t.comps()]);
            }
            let ty = ty.unwrap_or(AttrType::Float);
            let tmp = at::Layer { name: name.clone(), domain: on, ty, role: Role::Generic, data };
            let moved = at::adapt(mesh, &tmp, domain);
            let c = ty.comps();
            let outv = elems
                .iter()
                .map(|&e| {
                    let mut x = [0f32; 4];
                    x[..c].copy_from_slice(&moved[e * c..e * c + c]);
                    x
                })
                .collect();
            (outv, ty)
        }
        (None, Some(src)) => {
            let extra = path_binds(mesh, domain, kw, ctx)?;
            let vals = eval_expr_with(p, mesh, domain, &src, &elems, ctx, extra)?;
            let mut ty = ty_hint;
            let mut outv = Vec::with_capacity(vals.len());
            for v in &vals {
                let (x, t) = value_of(v, ty, ctx).map_err(|e| format!("{e} (expr \"{src}\")"))?;
                ty = Some(t);
                outv.push(x);
            }
            (outv, ty.unwrap_or(AttrType::Float))
        }
        _ => unreachable!(),
    };
    let li = at::ensure_layer(&mut out, &name, domain, ty, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
    let lookup: HashMap<usize, usize> = elems.iter().enumerate().map(|(k, &e)| (e, k)).collect();
    at::write(&mut out, li, &elems, |e| values[lookup[&e]]);
    let total = at::domain_len(&out, domain);
    p.scene.push_note(format!("attr: {name} ({} {}) set on {}/{} {}s", domain.name(), ty.name(), elems.len(), total, domain.name()));
    Ok(out)
}

/// `path_to="sel"` on `attr`: Blender's Shortest Edge Paths toward the selected vertices, bound
/// as `path_cost` (total cost) and `path_next` (next vertex index); `path_cost="length"` costs each
/// edge its length instead of Blender's default 1.
fn path_binds(mesh: &PolyMesh, domain: Domain, kw: &HashMap<String, Val>, ctx: &str) -> Result<Vec<(String, Vec<Val>)>, String> {
    let Some(sel) = kw.get("path_to") else {
        if kw.contains_key("path_cost") {
            return Err(format!("{ctx}: path_cost= goes with path_to=\"selector\""));
        }
        return Ok(Vec::new());
    };
    if domain != Domain::Point {
        return Err(format!("{ctx}: path_to= gives per-vertex values; use domain=\"point\""));
    }
    let s = sel.as_str(ctx).map_err(|_| format!("{ctx}: path_to= takes a vertex selector such as \"z>0.9\""))?;
    let vs = VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: path_to: {e}"))?;
    let mut ends = vec![false; mesh.verts.len()];
    for v in vs.select(mesh) {
        ends[v] = true;
    }
    if !ends.iter().any(|x| *x) {
        return Err(format!("{ctx}: path_to=\"{s}\" selects no vertices"));
    }
    let by_length = match kw.get("path_cost").map(|v| v.as_str(ctx)).transpose()? {
        None | Some("edge" | "edges" | "hops" | "1") => false,
        Some("length") => true,
        Some(o) => return Err(format!("{ctx}: path_cost= takes \"hops\" (1 per edge, Blender's default) or \"length\" (got \"{o}\")")),
    };
    let (cost, next) = marmor_core::fields::shortest_paths(mesh, &ends, |a, b| if by_length { (mesh.verts[a] - mesh.verts[b]).len() } else { 1.0 });
    Ok(vec![
        ("path_cost".to_string(), cost.into_iter().map(Val::Num).collect()),
        ("path_next".to_string(), next.into_iter().map(|v| Val::Num(v as f64)).collect()),
    ])
}

fn attr_remove(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let name = arg(pos, kw, 0, &["name"]).ok_or_else(|| format!("{ctx}: missing attribute name"))?.as_str(ctx)?.trim().to_string();
    let mut out = mesh.clone();
    if !at::remove(&mut out, &name) {
        let have: Vec<String> = at::layers(mesh).iter().filter(|l| l.role != at::Role::Internal).map(|l| l.name.clone()).collect();
        return Err(format!(
            "{ctx}: the part has no attribute '{name}'{}",
            if have.is_empty() { String::new() } else { format!(" (it has: {})", have.join(", ")) }
        ));
    }
    p.scene.push_note(format!("attr_remove: {name}"));
    Ok(out)
}

/// `subsurf(levels, crease=)` on a part with layers: same arguments and limits as the built-in
/// op; crease weights (`crease_edge`, `crease_vert`) are honoured and every layer is carried.
fn subsurf(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let lv = arg(pos, kw, 0, &["levels", "level", "n"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
    let lv = super::whole_count(lv, ctx)?;
    super::warn_if_clamped(p.scene, "subsurf", "levels", lv, 0, 4);
    let crease_deg = match kw.get("crease").or_else(|| pos.get(1)) {
        None | Some(Val::Bool(false)) => None,
        Some(Val::Bool(true)) => Some(55.0),
        Some(Val::Num(d)) if d.is_finite() && *d > 0.0 => Some(*d),
        Some(Val::Num(d)) if d.is_finite() => None,
        _ => return Err(format!("{ctx}: invalid crease value (expected bool or finite angle in degrees)")),
    };
    let eff = lv.min(4);
    if p.scene.max_faces_per_part > 0 && eff > 0 {
        let corners: usize = mesh.faces.iter().map(|f| f.verts.len()).sum();
        let est = corners.saturating_mul(4usize.saturating_pow((eff - 1) as u32));
        if est > p.scene.max_faces_per_part {
            return Err(format!("{ctx}: subsurf({lv}) would produce ~{est} faces, exceeding max_faces_per_part ({})", p.scene.max_faces_per_part));
        }
    }
    Ok(marmor_core::attr_tools::subsurf(mesh, lv, crease_deg, op_id))
}

// ---------------------------------------------------------------------------------------------
// Vertex groups
// ---------------------------------------------------------------------------------------------

fn opt_name(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<String>, String> {
    match arg(pos, kw, 0, &["name"]) {
        None => Ok(None),
        Some(v) => Ok(Some(v.as_str(ctx).map_err(|_| format!("{ctx}: the vertex group name must be a string"))?.trim().to_string())),
    }
}

fn num_arg(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, keys: &[&str], default: f64, ctx: &str) -> Result<f64, String> {
    let v = match arg(pos, kw, idx, keys) {
        None => default,
        Some(v) => v.as_num(ctx)?,
    };
    if !v.is_finite() {
        return Err(format!("{ctx}: {} must be finite", keys[0]));
    }
    Ok(v)
}

fn axis_index(v: Option<&Val>, ctx: &str) -> Result<usize, String> {
    match v {
        None => Ok(0),
        Some(v) => match v.as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
            "x" => Ok(0),
            "y" => Ok(1),
            "z" => Ok(2),
            o => Err(format!("{ctx}: axis must be \"x\", \"y\" or \"z\" (got '{o}')")),
        },
    }
}

fn vgroup_op(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::vgroups as vg;
    let mut out = mesh.clone();
    let wrap = |e: String| format!("{ctx}: {e}");
    let name = if matches!(op, "vgroup_limit" | "vgroup_lock" | "vgroup_sort") { None } else { opt_name(pos, kw, ctx)? };
    // Every group (no name) or the named one.
    let each = |m: &PolyMesh| -> Result<Vec<String>, String> {
        match &name {
            Some(n) => vg::index(m, n).map(|_| vec![n.clone()]).map_err(wrap),
            None => vg::targets(m, None).map(|ids| ids.into_iter().map(|i| m.attrs.layers[i].name.clone()).collect()).map_err(wrap),
        }
    };
    let note = match op {
        "vgroup" => {
            let name = name.ok_or_else(|| format!("{ctx}: missing vertex group name"))?;
            at::check_name(&name).map_err(wrap)?;
            if vg::is_locked(mesh, &name) {
                return Err(format!("{ctx}: the vertex group '{name}' is locked (Blender refuses to assign to or remove from a locked group); unlock it with vgroup_lock(\"{name}\", action=\"unlock\")"));
            }
            let weight = num_arg(pos, kw, 1, &["weight"], 1.0, ctx)?;
            let mode = match kw.get("mode") {
                None => vg::AssignMode::Replace,
                Some(v) => vg::AssignMode::parse(v.as_str(ctx)?).map_err(wrap)?,
            };
            let infl = super::deform_ops::influence_arg(kw, ctx)?;
            let iw = infl.weights(mesh, ctx)?;
            let elems: Vec<usize> = (0..mesh.verts.len()).filter(|&v| iw[v] > 0.0).collect();
            if elems.is_empty() {
                return Err(format!("{ctx}: the selection matches no vertex"));
            }
            let vals: Vec<f64> = match kw.get("expr") {
                None => vec![weight; elems.len()],
                Some(e) => {
                    let src = e.as_str(ctx)?.to_string();
                    eval_expr(p, mesh, Domain::Point, &src, &elems, ctx)?
                        .iter()
                        .map(|v| v.as_num(ctx).map(|x| x * weight))
                        .collect::<Result<Vec<f64>, String>>()
                        .map_err(|e| format!("{e} (expr \"{src}\" must give a number)"))?
                }
            };
            let pairs: Vec<(usize, f64)> = elems.iter().zip(&vals).map(|(&v, &w)| (v, w * iw[v])).collect();
            let n = vg::assign(&mut out, &name, &pairs, mode).map_err(wrap)?;
            format!("vgroup: {name} on {n}/{} vertices", mesh.verts.len())
        }
        "vgroup_remove" => {
            let names = each(&out)?;
            for n in &names {
                at::remove(&mut out, n);
            }
            format!("vgroup_remove: {}", names.join(", "))
        }
        "vgroup_normalize" => match &name {
            Some(n) => {
                let max = vg::normalize(&mut out, n).map_err(wrap)?;
                format!("vgroup_normalize: {n} (largest weight {max:.4} -> 1)")
            }
            None => {
                let lock = kw.get("lock").map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?;
                let c = vg::normalize_all(&mut out, lock.as_deref()).map_err(wrap)?;
                format!("vgroup_normalize: all groups; {c} vertices rescaled to sum 1")
            }
        },
        "vgroup_invert" => {
            let names = each(&out)?;
            for n in &names {
                vg::invert(&mut out, n, bool_kw(kw, "add", true, ctx)?, bool_kw(kw, "remove", true, ctx)?).map_err(wrap)?;
            }
            format!("vgroup_invert: {}", names.join(", "))
        }
        "vgroup_smooth" => {
            let factor = num_arg(pos, kw, 1, &["factor"], 0.5, ctx)?;
            let repeat = super::whole_count(num_arg(pos, kw, 2, &["repeat", "iterations"], 1.0, ctx)?, ctx)?;
            if !(0.0..=1.0).contains(&factor) || repeat > 200 {
                return Err(format!("{ctx}: factor must be in 0..1 and repeat at most 200"));
            }
            let expand = num_arg(pos, kw, 3, &["expand"], 0.0, ctx)?;
            if !(-1.0..=1.0).contains(&expand) {
                return Err(format!("{ctx}: expand must be in -1..1"));
            }
            // Locked groups are left as they are (Blender's Smooth skips them).
            let (names, locked): (Vec<String>, Vec<String>) = each(&out)?.into_iter().partition(|n| !vg::is_locked(mesh, n));
            for n in &names {
                vg::smooth(&mut out, n, factor, repeat, expand).map_err(wrap)?;
            }
            format!(
                "vgroup_smooth: {} (factor {factor}, {repeat} passes){}",
                names.join(", "),
                if locked.is_empty() { String::new() } else { format!("; locked, left as they are: {}", locked.join(", ")) }
            )
        }
        "vgroup_levels" => {
            let offset = num_arg(pos, kw, 1, &["offset"], 0.0, ctx)?;
            let gain = num_arg(pos, kw, 2, &["gain"], 1.0, ctx)?;
            let names = each(&out)?;
            for n in &names {
                vg::levels(&mut out, n, offset, gain).map_err(wrap)?;
            }
            format!("vgroup_levels: {} (offset {offset}, gain {gain})", names.join(", "))
        }
        "vgroup_clean" => {
            let limit = num_arg(pos, kw, 1, &["limit"], 0.0, ctx)?;
            let keep_single = bool_kw(kw, "keep_single", false, ctx)?;
            let names = each(&out)?;
            let mut c = 0;
            for n in &names {
                c += vg::clean(&mut out, n, limit, keep_single).map_err(wrap)?;
            }
            format!("vgroup_clean: {} ({c} vertices at or below {limit} left the group)", names.join(", "))
        }
        "vgroup_quantize" => {
            let steps = super::whole_count(num_arg(pos, kw, 1, &["steps"], 4.0, ctx)?, ctx)?;
            if !(1..=1000).contains(&steps) {
                return Err(format!("{ctx}: steps must be 1..1000"));
            }
            let names = each(&out)?;
            for n in &names {
                vg::quantize(&mut out, n, steps).map_err(wrap)?;
            }
            format!("vgroup_quantize: {} ({steps} steps)", names.join(", "))
        }
        "vgroup_mirror" => {
            let axis = axis_index(kw.get("axis").or_else(|| pos.get(1)), ctx)?;
            let flip = match kw.get("flip_names") {
                None => true,
                Some(Val::Bool(b)) => *b,
                Some(_) => return Err(format!("{ctx}: flip_names must be true or false")),
            };
            let all_groups = bool_kw(kw, "all_groups", name.is_none(), ctx)?;
            let names = each(&out)?;
            let found = if all_groups {
                vg::mirror(&mut out, &names[0], axis, flip, true).map_err(wrap)?
            } else {
                let mut f = 0;
                for n in &names {
                    f = vg::mirror(&mut out, n, axis, flip, false).map_err(wrap)?;
                }
                f
            };
            format!("vgroup_mirror: {} ({found} mirror vertex pairs)", names.join(", "))
        }
        "vgroup_limit" => {
            let limit = super::whole_count(arg(pos, kw, 0, &["limit"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(4.0), ctx)?;
            if limit == 0 {
                return Err(format!("{ctx}: limit must be at least 1"));
            }
            let c = vg::limit_total(&mut out, limit).map_err(wrap)?;
            format!("vgroup_limit: {c} weights removed (at most {limit} groups per vertex)")
        }
        "vgroup_lock" => {
            let action = match kw.get("action").or_else(|| pos.get(1)) {
                None => vg::LockAction::Lock,
                Some(v) => vg::LockAction::parse(v.as_str(ctx)?).map_err(wrap)?,
            };
            let names: Option<Vec<String>> = match arg(pos, kw, 0, &["name"]) {
                None => None,
                Some(Val::List(l)) => Some(l.iter().map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).collect::<Result<_, _>>()?),
                Some(v) => Some(vec![v.as_str(ctx)?.trim().to_string()]),
            };
            let locked = vg::set_lock(&mut out, names.as_deref(), action).map_err(wrap)?;
            format!("vgroup_lock: locked {}", if locked.is_empty() { "none".to_string() } else { locked.join(", ") })
        }
        "vgroup_sort" => {
            let by = match arg(pos, kw, 0, &["by"]) {
                None => "name".to_string(),
                Some(v) => v.as_str(ctx)?.trim().to_ascii_lowercase(),
            };
            let by_bone = match by.as_str() {
                "name" => false,
                "bone" | "bones" | "bone_hierarchy" => true,
                o => return Err(format!("{ctx}: by= is \"name\" or \"bone\", got '{o}'")),
            };
            let order = vg::sort(&mut out, by_bone).map_err(wrap)?;
            format!("vgroup_sort: {}", order.join(", "))
        }
        "vgroup_copy" => {
            let n = name.ok_or_else(|| format!("{ctx}: missing vertex group name"))?;
            let new = vg::copy(&mut out, &n).map_err(wrap)?;
            format!("vgroup_copy: {n} -> {new}")
        }
        _ => return Err(format!("{ctx}: unknown vertex group op '{op}'")),
    };
    p.scene.push_note(note);
    Ok(out)
}

/// `vgroup=` / `invert_vgroup=` on a deformer: taken out of the keywords before the op runs;
/// returns the per-vertex factors to blend its moves with. `None` when not given.
pub(super) fn take_vgroup(mesh: &PolyMesh, op: &str, _pos: &mut Vec<Val>, kw: &mut HashMap<String, Val>, line: usize) -> Result<Option<Vec<f64>>, String> {
    let ctx = format!("line {line}: | {op}()");
    if op == "bevel" {
        return Ok(None);
    }
    if !kw.contains_key("vgroup") && !kw.contains_key("invert_vgroup") {
        return Ok(None);
    }
    if !VGROUP_DEFORMERS.contains(&op) {
        return Ok(None);
    }
    let invert = match kw.remove("invert_vgroup") {
        None => false,
        Some(Val::Bool(b)) => b,
        Some(_) => return Err(format!("{ctx}: invert_vgroup must be true or false")),
    };
    let Some(v) = kw.remove("vgroup") else {
        return Err(format!("{ctx}: invert_vgroup= needs vgroup=\"name\""));
    };
    let name = v.as_str(&ctx).map_err(|_| format!("{ctx}: vgroup= takes a vertex group name"))?.trim().to_string();
    marmor_core::vgroups::index(mesh, &name).map_err(|e| format!("{ctx}: {e}"))?;
    if let Some(s) = kw.get("subdivs") {
        if s.as_num(&ctx).unwrap_or(0.0) > 0.0 {
            return Err(format!("{ctx}: vgroup= needs subdivs=0 (the new vertices have no weights yet; subdivide first: subdivide(n) | ...)"));
        }
    }
    let w = at::point_weights(mesh, &name).unwrap_or_default();
    Ok(Some(w.into_iter().map(|x| if invert { 1.0 - x.clamp(0.0, 1.0) } else { x.clamp(0.0, 1.0) }).collect()))
}

/// `vgroup=` / `invert_vgroup=` read (not taken) for ops with their own per-vertex use of the
/// weights (solidify thickness, decimate cost): the clamped weights, inverted when asked.
pub(super) fn vgroup_weights_kw(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<Vec<f64>>, String> {
    let invert = match kw.get("invert_vgroup") {
        None => false,
        Some(Val::Bool(b)) => *b,
        Some(_) => return Err(format!("{ctx}: invert_vgroup must be true or false")),
    };
    let Some(v) = kw.get("vgroup") else {
        if kw.contains_key("invert_vgroup") || kw.contains_key("vgroup_factor") {
            return Err(format!("{ctx}: invert_vgroup= / vgroup_factor= need vgroup=\"name\""));
        }
        return Ok(None);
    };
    let name = v.as_str(ctx).map_err(|_| format!("{ctx}: vgroup= takes a vertex group name"))?.trim().to_string();
    marmor_core::vgroups::index(mesh, &name).map_err(|e| format!("{ctx}: {e}"))?;
    let w = at::point_weights(mesh, &name).unwrap_or_default();
    Ok(Some(w.into_iter().map(|x| if invert { 1.0 - x.clamp(0.0, 1.0) } else { x.clamp(0.0, 1.0) }).collect()))
}

/// Blender's Solidify vertex-group factor per vertex: `factor + (1 - factor) * w`
/// (`vgroup_factor=`, Blender's "Factor", default `default`).
pub(super) fn vgroup_factor_weights(mesh: &PolyMesh, kw: &HashMap<String, Val>, default: f64, ctx: &str) -> Result<Option<Vec<f64>>, String> {
    let Some(w) = vgroup_weights_kw(mesh, kw, ctx)? else { return Ok(None) };
    let f = kw.get("vgroup_factor").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(default);
    if !(0.0..=1.0).contains(&f) {
        return Err(format!("{ctx}: vgroup_factor must be in 0..1"));
    }
    Ok(Some(w.into_iter().map(|x| f + (1.0 - f) * x).collect()))
}

// ---------------------------------------------------------------------------------------------
// Edge data: crease, bevel weight; bevel(limit=)
// ---------------------------------------------------------------------------------------------

/// `crease(sel, w)` / `bevel_weight(sel, w)`: edge values (or vertex values with `verts=`).
fn edge_data(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let (edge_name, vert_name) = if op == "crease" { (at::CREASE_EDGE, at::CREASE_VERT) } else { (at::BEVEL_WEIGHT_EDGE, at::BEVEL_WEIGHT_VERT) };
    let verts = kw.get("verts");
    let edges = kw.get("edges").or_else(|| if verts.is_none() { pos.first().filter(|v| matches!(v, Val::Str(_))) } else { None });
    if verts.is_some() && edges.is_some() {
        return Err(format!("{ctx}: give edges (first argument or edges=) or verts=, not both"));
    }
    // The weight: w= / weight=, or the number after the selector.
    let w_pos = pos.iter().find(|v| matches!(v, Val::Num(_)));
    let w = match kw.get("w").or_else(|| kw.get("weight")).or(w_pos) {
        None => 1.0,
        Some(v) => v.as_num(ctx)?,
    };
    if !(0.0..=1.0).contains(&w) {
        return Err(format!("{ctx}: the {} weight must be in 0..1 (got {w})", if op == "crease" { "crease" } else { "bevel" }));
    }
    let (name, domain, sel) = match verts {
        Some(v) => (vert_name, Domain::Point, Some(v)),
        None => (edge_name, Domain::Edge, edges),
    };
    let elems = domain_elems(mesh, domain, sel, ctx)?;
    let mut out = mesh.clone();
    let li = at::ensure_layer(&mut out, name, domain, AttrType::Float, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
    at::write(&mut out, li, &elems, |_| [w as f32, 0.0, 0.0, 0.0]);
    p.scene.push_note(format!("{op}: {name} = {w} on {} {}s", elems.len(), if domain == Domain::Point { "vertex" } else { "edge" }));
    Ok(out)
}

/// Per-edge and per-vertex bevel width factors from `bevel(limit=...)`
/// (`marmor_core::bevel::BevelOptions::edge_scale` / `vertex_scale`).
pub(super) type BevelScales = (Option<HashMap<(usize, usize), f64>>, Option<Vec<f64>>);

/// `bevel(..., limit="weight"|"vgroup"|"angle"|"none", vgroup=, invert_vgroup=)`: Blender's
/// Bevel modifier limit methods, taken out of the keywords before the built-in bevel runs.
/// Returns the width factors the bevel is to use (Blender 5.1's rules):
///
/// - `"weight"`: each edge's width is `w` × its bevel weight (`bevel_weight("edges", w)`), or
///   with `affect="vertices"` each vertex's (`bevel_weight(verts="sel", w)`); weight 0 or none:
///   not bevelled.
/// - `"vgroup"`: an edge is bevelled when both its vertices weigh at least 0.5 in the group
///   (inverted weights with `invert_vgroup=true`), at the full width; a vertex
///   (`affect="vertices"`) when it weighs at least 0.5 (inverted likewise), at `w` × its weight.
/// - `"angle"`: `angle=30` unless given. With `"weight"` / `"vgroup"` the weights alone choose
///   (`angle=0` unless given), as Blender's limit methods are exclusive.
pub(super) fn take_bevel_limit(mesh: &PolyMesh, pos: &mut Vec<Val>, kw: &mut HashMap<String, Val>, line: usize) -> Result<Option<BevelScales>, String> {
    let ctx = format!("line {line}: | bevel()");
    let ctx = ctx.as_str();
    let limit = kw.remove("limit");
    let vgroup = kw.remove("vgroup");
    let invert = kw.remove("invert_vgroup");
    // Blender's Edge Weight / Vertex Weight: the attributes `limit="weight"` reads.
    let edge_weight = kw.remove("edge_weight");
    let vertex_weight = kw.remove("vertex_weight");
    if limit.is_none() && vgroup.is_none() && invert.is_none() && edge_weight.is_none() && vertex_weight.is_none() {
        return Ok(None);
    }
    let method = match &limit {
        Some(v) => v.as_str(ctx)?.trim().to_ascii_lowercase(),
        None => "vgroup".to_string(),
    };
    let vertices = matches!(kw.get("affect"), Some(Val::Str(s)) if s == "vertices" || s == "verts");
    // `bevel(0.1, limit="weight")`: no selector given -> all edges.
    if !kw.contains_key("edges") && !matches!(pos.first(), Some(Val::Str(_))) {
        pos.insert(0, Val::Str("all".into()));
    }
    if method != "vgroup" && method != "vertex_group" && (vgroup.is_some() || invert.is_some()) {
        return Err(format!("{ctx}: vgroup= / invert_vgroup= go with limit=\"vgroup\""));
    }
    if method != "weight" && (edge_weight.is_some() || vertex_weight.is_some()) {
        return Err(format!("{ctx}: edge_weight= / vertex_weight= (the weight attributes) go with limit=\"weight\""));
    }
    let attr = |v: &Option<Val>, default: &str| -> Result<String, String> {
        match v {
            Some(v) => Ok(v.as_str(ctx)?.trim().to_string()),
            None => Ok(default.to_string()),
        }
    };
    let (ename, vname) = (attr(&edge_weight, at::BEVEL_WEIGHT_EDGE)?, attr(&vertex_weight, at::BEVEL_WEIGHT_VERT)?);
    match method.as_str() {
        "none" => Ok(None),
        "angle" => {
            kw.entry("angle".to_string()).or_insert(Val::Num(30.0));
            Ok(None)
        }
        "weight" => {
            kw.entry("angle".to_string()).or_insert(Val::Num(0.0));
            if vertices {
                let Some(w) = at::point_weights(mesh, &vname) else {
                    if vertex_weight.is_some() {
                        return Err(format!("{ctx}: limit=\"weight\": the part has no attribute \"{vname}\" (vertex_weight=)"));
                    }
                    return Err(format!("{ctx}: limit=\"weight\" with affect=\"vertices\" needs vertex bevel weights: bevel_weight(verts=\"sel\", w) first"));
                };
                if !w.iter().any(|&x| x > 0.0) {
                    return Err(format!("{ctx}: limit=\"weight\": no vertex has a bevel weight above 0"));
                }
                return Ok(Some((None, Some(w))));
            }
            let Some(vals) = at::edge_values(mesh, &ename) else {
                if edge_weight.is_some() {
                    return Err(format!("{ctx}: limit=\"weight\": the part has no attribute \"{ename}\" (edge_weight=)"));
                }
                return Err(format!("{ctx}: limit=\"weight\" needs edge bevel weights: bevel_weight(\"edge sel\", w) first"));
            };
            let m: HashMap<(usize, usize), f64> = vals.into_iter().filter(|&(_, w)| w > 0.0).collect();
            if m.is_empty() {
                return Err(format!("{ctx}: limit=\"weight\": no edge has a bevel weight above 0"));
            }
            Ok(Some((Some(m), None)))
        }
        "vgroup" | "vertex_group" => {
            let Some(g) = vgroup else {
                return Err(format!("{ctx}: limit=\"vgroup\" needs vgroup=\"name\""));
            };
            let g = g.as_str(ctx)?.trim().to_string();
            marmor_core::vgroups::index(mesh, &g).map_err(|e| format!("{ctx}: {e}"))?;
            let inv = match invert {
                None => false,
                Some(Val::Bool(b)) => b,
                Some(_) => return Err(format!("{ctx}: invert_vgroup must be true or false")),
            };
            kw.entry("angle".to_string()).or_insert(Val::Num(0.0));
            let w: Vec<f64> = at::point_weights(mesh, &g).unwrap_or_default().into_iter().map(|x| x.clamp(0.0, 1.0)).collect();
            let chosen = |v: usize| {
                let x = w.get(v).copied().unwrap_or(0.0);
                (if inv { 1.0 - x } else { x }) >= 0.5
            };
            if vertices {
                let f: Vec<f64> = (0..mesh.verts.len()).map(|v| if chosen(v) { w.get(v).copied().unwrap_or(0.0) } else { 0.0 }).collect();
                return Ok(Some((None, Some(f))));
            }
            let m: HashMap<(usize, usize), f64> = at::mesh_edges(mesh).into_iter().filter(|&(a, b)| chosen(a) && chosen(b)).map(|e| (e, 1.0)).collect();
            Ok(Some((Some(m), None)))
        }
        o => Err(format!("{ctx}: unknown limit '{o}' (use \"none\", \"angle\", \"weight\" or \"vgroup\")")),
    }
}

// ---------------------------------------------------------------------------------------------
// Mask, Vertex Weight Edit / Mix / Proximity, Data Transfer
// ---------------------------------------------------------------------------------------------

fn bool_kw(kw: &HashMap<String, Val>, k: &str, default: bool, ctx: &str) -> Result<bool, String> {
    match kw.get(k) {
        None => Ok(default),
        Some(Val::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{ctx}: {k} must be true or false")),
    }
}

fn group_weights(mesh: &PolyMesh, name: &Val, invert: bool, ctx: &str) -> Result<Vec<f64>, String> {
    let n = name.as_str(ctx)?.trim().to_string();
    marmor_core::vgroups::index(mesh, &n).map_err(|e| format!("{ctx}: {e}"))?;
    let w = at::point_weights(mesh, &n).unwrap_or_default();
    // Weights in 0..1, whatever float point layer they come from (a group or the sculpt mask).
    Ok(w.into_iter().map(|x| if invert { 1.0 - x.clamp(0.0, 1.0) } else { x.clamp(0.0, 1.0) }).collect())
}

pub(super) fn vert_mask(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<Vec<bool>>, String> {
    let Some(v) = kw.get("sel") else { return Ok(None) };
    let mut m = vec![false; mesh.verts.len()];
    for i in domain_elems(mesh, Domain::Point, Some(v), ctx)? {
        m[i] = true;
    }
    Ok(Some(m))
}

fn common_opts(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<marmor_core::weight_mods::WeightCommon, String> {
    use marmor_core::weight_mods::{WeightCommon, WeightFalloff};
    let seed = kw.get("seed").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0).fmax(0.0) as u64;
    let falloff = match kw.get("falloff_type") {
        None => WeightFalloff::Linear,
        Some(v) => WeightFalloff::parse(v.as_str(ctx)?, seed).map_err(|e| format!("{ctx}: {e}"))?,
    };
    let factor = kw.get("factor").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
    if !(0.0..=1.0).contains(&factor) {
        return Err(format!("{ctx}: factor must be in 0..1"));
    }
    let mask = match kw.get("mask_vgroup") {
        None => None,
        Some(v) => Some(group_weights(mesh, v, bool_kw(kw, "invert_mask_vgroup", false, ctx)?, ctx)?),
    };
    Ok(WeightCommon {
        falloff,
        invert_falloff: bool_kw(kw, "invert_falloff", false, ctx)?,
        factor,
        mask,
        only: vert_mask(mesh, kw, ctx)?,
        normalize: bool_kw(kw, "normalize", false, ctx)?,
    })
}

fn mask_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let invert = bool_kw(kw, "invert", false, ctx)?;
    let threshold = kw.get("threshold").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let bones_kw = kw.get("bones");
    if let Some(m) = kw.get("mode") {
        match m.as_str(ctx)? {
            "vertex_group" | "vgroup" => {}
            "armature" if bones_kw.is_some() => {}
            "armature" => return Err(format!("{ctx}: mode=\"armature\" needs bones=[\"bone\", ...] (the bones to keep)")),
            m => return Err(format!("{ctx}: mode must be \"vertex_group\" or \"armature\" (got \"{m}\")")),
        }
    }
    let group = kw.get("vgroup").or_else(|| pos.first());
    if bool_kw(kw, "smooth", false, ctx)? {
        // Blender's Smooth option (vertex group mode only): cut the border faces at the threshold.
        let g = match (group, kw.contains_key("sel"), bones_kw) {
            (Some(g), false, None) => g,
            _ => return Err(format!("{ctx}: smooth=true cuts along the vertex group's threshold; give a vertex group (not sel= or bones=)")),
        };
        let w = group_weights(mesh, g, false, ctx)?;
        let keep: Vec<bool> = w.iter().map(|&x| (x > threshold) != invert).collect();
        let (out, n) = marmor_core::weight_mods::mask_smooth(mesh, &keep, &w, threshold).map_err(|e| format!("{ctx}: {e}"))?;
        p.scene.push_note(format!(
            "mask: cut or removed {n} face(s), {} left{}",
            out.faces.len(),
            if out.surface && !mesh.surface { "; the part is an open surface" } else { "" }
        ));
        return Ok(out);
    }
    let keep: Vec<bool> = if let Some(b) = bones_kw {
        // Armature mode: keep vertices in the groups of the given bones.
        if group.is_some() || kw.contains_key("sel") {
            return Err(format!("{ctx}: give bones=, a vertex group or sel=, one of them"));
        }
        let names: Vec<String> = match b {
            Val::Str(s) => vec![s.clone()],
            Val::List(l) => l.iter().map(|x| x.as_str(ctx).map(str::to_string)).collect::<Result<_, _>>()?,
            _ => return Err(format!("{ctx}: bones= takes a bone name or a list of names")),
        };
        let have = at::bones(mesh);
        if have.is_empty() {
            return Err(format!("{ctx}: the part has no armature (armature(bones=...) first)"));
        }
        let mut keep = vec![false; mesh.verts.len()];
        for n in &names {
            if !have.iter().any(|b| &b.name == n) {
                let all: Vec<&str> = have.iter().map(|b| b.name.as_str()).collect();
                return Err(format!("{ctx}: no bone '{n}' (bones: {})", all.join(", ")));
            }
            if let Some(w) = at::point_weights(mesh, n) {
                for (k, x) in keep.iter_mut().zip(w) {
                    *k |= x > threshold;
                }
            }
        }
        keep.into_iter().map(|k| k != invert).collect()
    } else {
        match (group, kw.get("sel")) {
        (Some(g), None) => group_weights(mesh, g, false, ctx)?.into_iter().map(|w| (w > threshold) != invert).collect(),
        (None, Some(_)) => vert_mask(mesh, kw, ctx)?.unwrap_or_default().into_iter().map(|k| k != invert).collect(),
        (Some(_), Some(_)) => return Err(format!("{ctx}: give a vertex group or sel=, not both")),
        (None, None) => return Err(format!("{ctx}: missing vertex group (mask(\"group\") or mask(sel=\"...\"))")),
        }
    };
    let (out, n) = marmor_core::weight_mods::mask(mesh, &keep).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!(
        "mask: removed {n} face(s), {} left{}",
        out.faces.len(),
        if out.surface && !mesh.surface { "; the part is an open surface" } else { "" }
    ));
    Ok(out)
}

fn vweight_op(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::weight_mods as wm;
    let name = opt_name(pos, kw, ctx)?.ok_or_else(|| format!("{ctx}: missing vertex group name"))?;
    at::check_name(&name).map_err(|e| format!("{ctx}: {e}"))?;
    let num = |k: &str, d: f64| -> Result<f64, String> { kw.get(k).map(|v| v.as_num(ctx)).transpose().map(|x| x.unwrap_or(d)) };
    let mut out = mesh.clone();
    let note = match op {
        "vweight_edit" => {
            let thr = |flag: &str, key: &str| -> Result<Option<f64>, String> {
                Ok(if bool_kw(kw, flag, false, ctx)? { Some(num(key, 0.01)?) } else { None })
            };
            let o = wm::EditOpts {
                common: common_opts(mesh, kw, ctx)?,
                default_weight: num("default_weight", 0.0)?,
                add: thr("add", "add_threshold")?,
                remove: thr("remove", "remove_threshold")?,
            };
            let n = wm::weight_edit(&mut out, &name, &o).map_err(|e| format!("{ctx}: {e}"))?;
            format!("vweight_edit: {name}, {n} weights changed")
        }
        "vweight_mix" => {
            let b = arg(pos, kw, 1, &["b", "vgroup_b"]).map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?;
            let o = wm::MixOpts {
                mode: match kw.get("mix_mode") {
                    None => wm::MixMode::Set,
                    Some(v) => wm::MixMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                },
                set: match kw.get("mix_set") {
                    // Blender's Vertex Weight Mix default: vertices in both groups.
                    None => wm::MixSet::And,
                    Some(v) => wm::MixSet::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                },
                default_a: num("default_a", 0.0)?,
                default_b: num("default_b", 0.0)?,
                invert_a: bool_kw(kw, "invert_a", false, ctx)?,
                invert_b: bool_kw(kw, "invert_b", false, ctx)?,
                factor: num("factor", 1.0)?,
                mask: match kw.get("mask_vgroup") {
                    None => None,
                    Some(v) => Some(group_weights(mesh, v, bool_kw(kw, "invert_mask_vgroup", false, ctx)?, ctx)?),
                },
                only: vert_mask(mesh, kw, ctx)?,
                normalize: bool_kw(kw, "normalize", false, ctx)?,
            };
            let n = wm::weight_mix(&mut out, &name, b.as_deref(), &o).map_err(|e| format!("{ctx}: {e}"))?;
            format!("vweight_mix: {name} {:?} {} on {n} vertices", o.mode, b.as_deref().unwrap_or("(default_b)"))
        }
        "vweight_proximity" => {
            let target = kw.get("target").or_else(|| pos.get(1)).ok_or_else(|| format!("{ctx}: missing target= (a part or a point)"))?;
            // Blender's defaults: Object Distance; in Geometry Distance, the vertices only.
            let mode = kw.get("mode").map(|v| v.as_str(ctx).map(str::to_ascii_lowercase)).transpose()?;
            let t = match (target, mode.as_deref()) {
                (Val::Mesh(m), Some("geometry")) => {
                    let elems: Vec<String> = match kw.get("proximity") {
                        None => vec!["vertex".into()],
                        Some(Val::List(l)) => l.iter().map(|v| v.as_str(ctx).map(str::to_string)).collect::<Result<_, _>>()?,
                        Some(v) => vec![v.as_str(ctx)?.to_string()],
                    };
                    let has = |k: &str| elems.iter().any(|e| e.trim_end_matches('s') == k);
                    if elems.iter().any(|e| !["vertex", "vertices", "verts", "vert", "edge", "edges", "face", "faces"].contains(&e.as_str())) {
                        return Err(format!("{ctx}: proximity takes \"vertex\", \"edge\" and/or \"face\""));
                    }
                    wm::ProximityTarget::Geometry { mesh: Box::new(m.clone()), verts: has("vertex") || has("vert") || elems.iter().any(|e| e == "vertices"), edges: has("edge"), faces: has("face") }
                }
                // Object Distance: between the two parts' origins (Blender's object origins).
                (Val::Mesh(m), None | Some("object")) => wm::ProximityTarget::Object { origin: own_origin(mesh, kw, ctx)?, target: m.origin },
                (Val::List(_), None | Some("object")) => wm::ProximityTarget::Object { origin: own_origin(mesh, kw, ctx)?, target: target.as_vec3(ctx)? },
                (Val::List(_), Some("geometry")) => wm::ProximityTarget::Point(target.as_vec3(ctx)?),
                (_, Some(o)) if o != "geometry" && o != "object" => return Err(format!("{ctx}: mode must be \"geometry\" or \"object\"")),
                _ => return Err(format!("{ctx}: target must be a part (geometry distance) or a point (x, y, z)")),
            };
            let lo = num("min", num("min_dist", 0.0)?)?;
            let hi = num("max", num("max_dist", 1.0)?)?;
            let c = common_opts(mesh, kw, ctx)?;
            let (a, b) = wm::weight_proximity(&mut out, &name, &t, lo, hi, &c).map_err(|e| format!("{ctx}: {e}"))?;
            format!("vweight_proximity: {name} from distances {a:.4}..{b:.4} (min {lo} -> 0, max {hi} -> 1)")
        }
        _ => return Err(format!("{ctx}: unknown op '{op}'")),
    };
    p.scene.push_note(note);
    Ok(out)
}

/// `origin=(x, y, z)`: this part's origin for `mode="object"` (default the part origin,
/// [`PolyMesh::origin`]).
fn own_origin(mesh: &PolyMesh, kw: &HashMap<String, Val>, ctx: &str) -> Result<Vec3, String> {
    kw.get("origin").map(|v| v.as_vec3(ctx)).transpose().map(|o| o.unwrap_or(mesh.origin))
}

fn data_transfer_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::data_transfer as dt;
    let Some(Val::Mesh(src)) = kw.get("source").or_else(|| pos.first()) else {
        return Err(format!("{ctx}: the first argument (source=) must be a part"));
    };
    let data: Vec<String> = match kw.get("data") {
        None => vec!["vgroups".into()],
        Some(Val::List(l)) => l.iter().map(|v| v.as_str(ctx).map(|s| s.trim().to_ascii_lowercase())).collect::<Result<_, _>>()?,
        Some(v) => vec![v.as_str(ctx)?.trim().to_ascii_lowercase()],
    };
    let mut d = dt::DtData::default();
    for x in &data {
        match x.as_str() {
            "vgroups" | "vgroup" | "vertex_groups" | "weights" => d.vgroups = true,
            "colors" | "colours" | "color" | "vcol" => d.colors = true,
            // Every generic layer (colours, creases and bevel weights included).
            "attrs" | "attributes" => {
                d.attrs = true;
                d.colors = true;
                d.edge_data = true;
            }
            "crease" | "bevel_weight" | "edge_data" => d.edge_data = true,
            "sharp" | "sharp_edges" => d.sharp = true,
            "seam" | "seams" => d.seam = true,
            "uvs" | "uv" => d.uvs = true,
            "normals" | "custom_normals" => d.normals = true,
            o => return Err(format!("{ctx}: unknown data '{o}' (use \"vgroups\", \"colors\", \"attrs\", \"crease\", \"bevel_weight\", \"sharp\", \"seam\", \"uvs\", \"normals\")")),
        }
    }
    // `mapping=` sets every domain at once (the original shorthand); the per-domain keywords
    // take Blender's names.
    let mut o = dt::DtOptions::default();
    let base = kw.get("mapping").map(|v| v.as_str(ctx).map(|s| s.trim().to_ascii_lowercase())).transpose()?;
    match base.as_deref() {
        None | Some("nearest") => {
            o.vert = dt::VertMap::Nearest;
            o.edge = dt::EdgeMap::PolyNearest;
            o.corner = dt::LoopMap::NearestPoly;
            o.face = dt::FaceMap::Nearest;
        }
        Some("nearest_face_interpolated" | "interpolated" | "polyinterp_nearest") => {
            o.vert = dt::VertMap::PolyInterpNearest;
            o.edge = dt::EdgeMap::PolyNearest;
            o.corner = dt::LoopMap::PolyInterpNearest;
            o.face = dt::FaceMap::Nearest;
        }
        Some("topology") => {
            o.vert = dt::VertMap::Topology;
            o.edge = dt::EdgeMap::Topology;
            o.corner = dt::LoopMap::Topology;
            o.face = dt::FaceMap::Topology;
        }
        Some(m) => return Err(format!("{ctx}: unknown mapping '{m}' (use \"nearest\", \"nearest_face_interpolated\" or \"topology\", or vert_mapping= / edge_mapping= / loop_mapping= / face_mapping=)")),
    }
    let wrap = |e: String| format!("{ctx}: {e}");
    if let Some(v) = kw.get("vert_mapping") {
        o.vert = dt::VertMap::parse(v.as_str(ctx)?).map_err(wrap)?;
    }
    if let Some(v) = kw.get("edge_mapping") {
        o.edge = dt::EdgeMap::parse(v.as_str(ctx)?).map_err(wrap)?;
    }
    if let Some(v) = kw.get("loop_mapping").or_else(|| kw.get("corner_mapping")) {
        o.corner = dt::LoopMap::parse(v.as_str(ctx)?).map_err(wrap)?;
    }
    if let Some(v) = kw.get("face_mapping").or_else(|| kw.get("poly_mapping")) {
        o.face = dt::FaceMap::parse(v.as_str(ctx)?).map_err(wrap)?;
    }
    if let Some(v) = kw.get("mix_mode") {
        o.mix = dt::DtMix::parse(v.as_str(ctx)?).map_err(wrap)?;
    }
    if let Some(v) = kw.get("mix_factor") {
        o.factor = v.as_num(ctx)?;
    }
    if let Some(v) = kw.get("max_distance") {
        let m = v.as_num(ctx)?;
        if m < 0.0 {
            return Err(format!("{ctx}: max_distance must be >= 0"));
        }
        o.max_distance = Some(m);
    }
    if let Some(v) = kw.get("ray_radius") {
        o.ray_radius = v.as_num(ctx)?.fmax(0.0);
    }
    o.mask = vgroup_weights_kw(mesh, kw, ctx)?;
    let mut out = mesh.clone();
    let rep = dt::transfer(src, &mut out, &d, &o).map_err(wrap)?;
    let mut names: Vec<String> = rep.names.iter().filter(|n| !n.ends_with("!m")).cloned().collect();
    if names.is_empty() {
        return Err(format!("{ctx}: the source has none of the requested data ({})", data.join(", ")));
    }
    for (dom, n, of) in &rep.unmapped {
        if *n > 0 {
            names.push(format!("{n}/{of} {dom}s without a source"));
        }
    }
    p.scene.push_note(format!("data_transfer: {}", names.join(", ")));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Colour attributes, face sets, sculpt mask, shape keys
// ---------------------------------------------------------------------------------------------

/// `vcolor("name", color | expr=, sel=, domain="point"|"corner")`: a colour layer (display sRGB
/// 0..1); the first colour layer (or one named "active") is exported as `COLOR_0` and shown by
/// the preview renderer.
fn vcolor(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let name = arg(pos, kw, 0, &["name"]).ok_or_else(|| format!("{ctx}: missing colour layer name"))?.as_str(ctx)?.trim().to_string();
    at::check_name(&name).map_err(|e| format!("{ctx}: {e}"))?;
    let value = arg(pos, kw, 1, &["color", "value"]);
    let expr = kw.get("expr").map(|v| v.as_str(ctx).map(str::to_string)).transpose()?;
    if value.is_some() == expr.is_some() {
        return Err(format!("{ctx}: give a colour (r, g, b[, a]) or expr=, one of them"));
    }
    let existing = at::layer(mesh, &name).map(|l| l.domain);
    let domain = match kw.get("domain") {
        Some(v) => Domain::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => existing.unwrap_or(Domain::Point),
    };
    if !matches!(domain, Domain::Point | Domain::Corner) {
        return Err(format!("{ctx}: colour attributes live on \"point\" or \"corner\" (Blender's Vertex / Face Corner)"));
    }
    let elems = domain_elems(mesh, domain, kw.get("sel"), ctx)?;
    let vals: Vec<Val> = match (value, &expr) {
        (Some(v), _) => vec![v.clone(); elems.len()],
        (None, Some(src)) => eval_expr(p, mesh, domain, src, &elems, ctx)?,
        _ => unreachable!(),
    };
    let mut colors = Vec::with_capacity(vals.len());
    for v in &vals {
        let (c, _) = value_of(v, Some(AttrType::Color), ctx).map_err(|e| format!("{e} (a colour is (r, g, b) or (r, g, b, a) in 0..1)"))?;
        colors.push([c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), c[3].clamp(0.0, 1.0)]);
    }
    let mut out = mesh.clone();
    let li = at::ensure_layer(&mut out, &name, domain, AttrType::Color, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
    if existing.is_none() {
        // A new colour layer starts white (Blender's default fill), not black.
        let n = out.attrs.layers[li].len();
        let all: Vec<usize> = (0..n).collect();
        at::write(&mut out, li, &all, |_| [1.0, 1.0, 1.0, 1.0]);
    }
    let lookup: HashMap<usize, usize> = elems.iter().enumerate().map(|(k, &e)| (e, k)).collect();
    at::write(&mut out, li, &elems, |e| colors[lookup[&e]]);
    p.scene.push_note(format!("vcolor: {name} ({} color) on {}/{} {}s", domain.name(), elems.len(), at::domain_len(&out, domain), domain.name()));
    Ok(out)
}

/// `vcolor_rotate`, `vcolor_reverse`, `vcolor_convert` (Blender's Rotate / Reverse Colors and
/// Convert Color Attribute).
fn vcolor_tools(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::shape_keys as sk;
    if op == "vcolor_convert" {
        let name = arg(pos, kw, 0, &["name"]).map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?;
        let layer = name.as_deref().and_then(|n| at::layer(mesh, n)).or_else(|| sk::active_color(mesh));
        let cur = layer.map(|l| l.domain).ok_or_else(|| match &name {
            Some(n) => format!("{ctx}: the part has no colour layer '{n}'"),
            None => format!("{ctx}: the part has no colour layer"),
        })?;
        let domain = match kw.get("domain") {
            Some(v) => Domain::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            None => cur,
        };
        let byte = match kw.get("type").map(|v| v.as_str(ctx).map(|s| s.trim().to_ascii_lowercase())).transpose()? {
            None => false,
            Some(t) if t == "float" => false,
            Some(t) if t == "byte" => true,
            Some(t) => return Err(format!("{ctx}: type= is \"float\" or \"byte\", got '{t}'")),
        };
        let out = sk::convert_color(mesh, name.as_deref(), domain, byte).map_err(|e| format!("{ctx}: {e}"))?;
        p.scene.push_note(format!(
            "vcolor_convert: {} {} -> {}{}",
            layer.map(|l| l.name.as_str()).unwrap_or(""),
            cur.name(),
            domain.name(),
            if byte { ", 8-bit" } else { "" }
        ));
        return Ok(out);
    }
    let name = kw.get("name").map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?;
    let faces: Option<Vec<usize>> = match kw.get("faces").or_else(|| pos.first()) {
        Some(sel) => Some(domain_elems(mesh, Domain::Face, Some(sel), ctx)?),
        None => None,
    };
    let how = if op == "vcolor_reverse" {
        sk::ColorTurn::Reverse
    } else if kw.get("ccw").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false) {
        sk::ColorTurn::RotateCcw
    } else {
        sk::ColorTurn::Rotate
    };
    let (out, n) = sk::turn_colors(mesh, name.as_deref(), faces.as_deref(), how).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(if n == 0 {
        format!("{op}: nothing to turn (only face-corner colours turn, as in Blender)")
    } else {
        format!("{op}: {n} faces")
    });
    Ok(out)
}

/// `face_set("sel", id)` / `face_set(by="normals", threshold=0.5)`: the int face layer
/// `face_set`; `by=` is Blender's Init Face Sets (`marmor_core::face_sets::init`).
fn face_set(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::face_sets::{self as fs, InitMode};
    let mut out = mesh.clone();
    let li = at::ensure_layer(&mut out, marmor_core::shape_keys::FACE_SET, Domain::Face, AttrType::Int, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
    if kw.contains_key("by") && kw.contains_key("mode") {
        return Err(format!("{ctx}: by= and mode= are the same setting; give one"));
    }
    if let Some(v) = kw.get("masked") {
        if !v.as_bool(ctx)? {
            return Err(format!("{ctx}: masked= is true or left out"));
        }
        if !pos.is_empty() || ["faces", "id", "by", "mode", "threshold"].iter().any(|k| kw.contains_key(*k)) {
            return Err(format!("{ctx}: face_set(masked=true) takes no other argument (the new set is one above the largest)"));
        }
        let Some(mask) = read_mask(mesh) else {
            p.scene.push_note("face_set: masked: the part has no mask, nothing changed (Blender does nothing)".to_string());
            return Ok(mesh.clone());
        };
        let sets = fs::read(mesh);
        let (ids, n) = fs::create_masked(mesh, sets.as_deref(), &mask);
        out.attrs.layers[li].data = ids.iter().map(|&i| i as f32).collect();
        let next = ids.iter().copied().max().unwrap_or(0);
        let missing = if sets.is_none() { "; the part had no face sets, so the other faces are in set 1 (Blender's default)" } else { "" };
        p.scene.push_note(format!("face_set: {n} faces with a vertex masked above 0.5 -> set {next}{missing}"));
        return Ok(out);
    }
    if let Some(by) = kw.get("by").or_else(|| kw.get("mode")) {
        let mode = InitMode::parse(by.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
        let threshold = match kw.get("threshold") {
            Some(v) => {
                let t = v.as_num(ctx)?;
                if !(0.0..=1.0).contains(&t) {
                    return Err(format!("{ctx}: threshold is in 0..1 (Blender's range)"));
                }
                t as f32
            }
            None => 0.5,
        };
        if kw.contains_key("threshold") && !matches!(mode, InitMode::Normals | InitMode::Creases | InitMode::BevelWeight) {
            return Err(format!("{ctx}: threshold= is read by normals, creases and bevel_weight only"));
        }
        let ids = fs::init(mesh, mode, threshold);
        out.attrs.layers[li].data = ids.iter().map(|&i| i as f32).collect();
        let n = ids.iter().copied().max().unwrap_or(0);
        p.scene.push_note(format!("face_set: {n} sets by {}", mode.name()));
        return Ok(out);
    }
    if kw.contains_key("threshold") {
        return Err(format!("{ctx}: threshold= goes with by=\"normals\"|\"creases\"|\"bevel_weight\""));
    }
    let sel = kw.get("faces").or_else(|| pos.first());
    let id = match kw.get("id").or_else(|| pos.get(1)) {
        Some(v) => v.as_num(ctx)?,
        None => return Err(format!("{ctx}: missing face set id (face_set(\"sel\", 2))")),
    };
    if id.fract() != 0.0 || id < 0.0 {
        return Err(format!("{ctx}: a face set id is a whole number >= 0"));
    }
    let elems = domain_elems(mesh, Domain::Face, sel, ctx)?;
    at::write(&mut out, li, &elems, |_| [id as f32, 0.0, 0.0, 0.0]);
    p.scene.push_note(format!("face_set: {} faces -> set {id}", elems.len()));
    Ok(out)
}

/// `face_set_edit("grow"|"shrink"|"delete_geometry", active_face_set=1)`: Blender's Face Set
/// Edit (`marmor_core::face_sets`). Where Blender cancels (no face sets; delete with one face set
/// or none) the part is left as it is, with a note.
fn face_set_edit(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::face_sets as fs;
    let mode = match arg(pos, kw, 0, &["mode"]) {
        Some(v) => v.as_str(ctx)?.trim().to_ascii_lowercase(),
        None => "grow".to_string(),
    };
    if kw.contains_key("active_face_set") && kw.contains_key("id") {
        return Err(format!("{ctx}: active_face_set= and id= are the same setting; give one"));
    }
    let id = match arg(pos, kw, 1, &["active_face_set", "id"]) {
        Some(v) => {
            let n = v.as_num(ctx)?;
            if n.fract() != 0.0 || !(0.0..=i32::MAX as f64).contains(&n) {
                return Err(format!("{ctx}: active_face_set is a whole number >= 0"));
            }
            n as i32
        }
        None => 1,
    };
    let sets = fs::read(mesh);
    match mode.as_str() {
        "grow" | "shrink" => {
            let Some(sets) = sets else {
                p.scene.push_note(format!("face_set_edit: {mode}: the part has no face sets, nothing changed (Blender cancels)"));
                return Ok(mesh.clone());
            };
            let new = if mode == "grow" { fs::grow(mesh, &sets, id) } else { fs::shrink(mesh, &sets, id) };
            let changed = new.iter().zip(&sets).filter(|(a, b)| a != b).count();
            let mut out = mesh.clone();
            let li = at::ensure_layer(&mut out, marmor_core::shape_keys::FACE_SET, Domain::Face, AttrType::Int, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
            out.attrs.layers[li].data = new.iter().map(|&i| i as f32).collect();
            p.scene.push_note(format!("face_set_edit: {mode} set {id}: {changed} faces changed"));
            Ok(out)
        }
        "delete_geometry" | "delete" => {
            if fs::single_face_set(sets.as_deref()) {
                p.scene.push_note("face_set_edit: delete_geometry: the part has one face set or none, nothing deleted (Blender cancels so as not to delete the whole part)".to_string());
                return Ok(mesh.clone());
            }
            let sets = sets.unwrap_or_default();
            let (out, n) = fs::delete_geometry(mesh, &sets, id);
            p.scene.push_note(format!("face_set_edit: delete_geometry set {id}: {n} faces removed"));
            Ok(out)
        }
        "fair_positions" | "fair_tangency" => Err(format!("{ctx}: face_set_edit(\"{mode}\") is not available yet (grow, shrink, delete_geometry)")),
        o => Err(format!("{ctx}: face_set_edit mode is grow, shrink or delete_geometry (got '{o}')")),
    }
}

/// `mask_from_cavity(...)` / `mask_from_boundary(...)`: Blender's Mask From Cavity / Mask From
/// Boundary (`marmor_core::mask_from`) on the float point layer `sculpt_mask`.
fn mask_from_op(p: &mut Parser, mesh: &PolyMesh, op: &str, kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::mask_from::{self as mfm, BoundaryMode, BoundaryOpts, CavityOpts, MixMode};
    let num_in = |k: &str, lo: f64, hi: f64, def: f64| -> Result<f64, String> {
        match kw.get(k) {
            Some(v) => {
                let x = v.as_num(ctx)?;
                if !(lo..=hi).contains(&x) {
                    return Err(format!("{ctx}: {k} is in {lo}..{hi} (Blender's range)"));
                }
                Ok(x)
            }
            None => Ok(def),
        }
    };
    let int_in = |k: &str, lo: f64, hi: f64, def: f64| -> Result<usize, String> {
        let x = num_in(k, lo, hi, def)?;
        if x.fract() != 0.0 {
            return Err(format!("{ctx}: {k} is a whole number"));
        }
        Ok(x as usize)
    };
    let mix_mode = match kw.get("mix_mode") {
        Some(v) => MixMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => MixMode::Mix,
    };
    let mix_factor = num_in("mix_factor", 0.0, 5.0, 1.0)? as f32;
    let n = mesh.verts.len();
    let mut out = mesh.clone();
    let had = out.attrs.layers.iter().any(|l| l.name == marmor_core::shape_keys::SCULPT_MASK);
    let li = marmor_core::shape_keys::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
    let mut m = out.attrs.layers[li].data.clone();
    if m.len() != n {
        return Err(format!("{ctx}: the sculpt_mask layer has {} values for {n} vertices", m.len()));
    }
    let mut note = if op == "mask_from_cavity" {
        let factor = num_in("factor", 0.0, 5.0, 0.5)? as f32;
        let blur_steps = int_in("blur_steps", 0.0, 25.0, 2.0)?;
        let invert = match kw.get("invert") {
            Some(v) => v.as_bool(ctx)?,
            None => false,
        };
        let use_curve = match kw.get("use_curve") {
            Some(v) => v.as_bool(ctx)?,
            None => kw.contains_key("curve"),
        };
        if !use_curve && (kw.contains_key("curve") || kw.contains_key("curve_extend")) {
            return Err(format!("{ctx}: curve= and curve_extend= are read only with use_curve=true"));
        }
        let curve = if !use_curve {
            None
        } else if let Some(v) = kw.get("curve") {
            // Blender's operator curve extends horizontally unless set otherwise.
            let ext = kw.get("curve_extend").cloned().unwrap_or(Val::Str("horizontal".into()));
            Some(super::proc_ops::curve_arg(v, Some(&ext), "curve", ctx)?)
        } else {
            if kw.contains_key("curve_extend") {
                return Err(format!("{ctx}: curve_extend= goes with curve="));
            }
            use marmor_core::sculpt_pressure::{CurveMap, Handle};
            Some(CurveMap::new(&[(0.0, 0.0, Handle::Auto), (1.0, 1.0, Handle::Auto)], false).map_err(|e| format!("{ctx}: {e}"))?)
        };
        let o = CavityOpts { mix_mode, mix_factor, factor, blur_steps, invert, curve };
        mfm::mask_from_cavity(mesh, &mut m, &o);
        format!("mask_from_cavity: {} factor={factor} blur_steps={blur_steps}{}{}", mix_mode.name(), if invert { " inverted" } else { "" }, if use_curve { " curve" } else { "" })
    } else {
        let mode = match kw.get("boundary_mode") {
            Some(v) => BoundaryMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            None => BoundaryMode::Mesh,
        };
        let propagation_steps = int_in("propagation_steps", 1.0, 20.0, 1.0)?;
        let sets = marmor_core::face_sets::read(mesh);
        let o = BoundaryOpts { mix_mode, mix_factor, mode, propagation_steps };
        mfm::mask_from_boundary(mesh, &mut m, &o, sets.as_deref());
        let mut s = format!("mask_from_boundary: {} {} steps={propagation_steps}", mode.name(), mix_mode.name());
        if mode == BoundaryMode::FaceSets && sets.is_none() {
            s.push_str("; the part has no face sets, so no vertex is on a face set boundary");
        }
        s
    };
    out.attrs.layers[li].data = m;
    if !had {
        note.push_str("; the part had no mask, so it started at 0");
    }
    p.scene.push_note(note);
    Ok(out)
}

/// The `sculpt_mask` layer, one value per vertex (`None`: the part has no mask).
fn read_mask(mesh: &PolyMesh) -> Option<Vec<f32>> {
    let l = at::layer(mesh, marmor_core::shape_keys::SCULPT_MASK)?;
    (l.domain == Domain::Point && l.data.len() == mesh.verts.len()).then(|| l.data.clone())
}

/// A 0..1 setting that Blender also calls `mask_threshold`.
fn threshold_kw(kw: &HashMap<String, Val>, def: f64, ctx: &str) -> Result<f32, String> {
    if kw.contains_key("threshold") && kw.contains_key("mask_threshold") {
        return Err(format!("{ctx}: threshold= and mask_threshold= are the same setting; give one"));
    }
    match kw.get("threshold").or_else(|| kw.get("mask_threshold")) {
        Some(v) => {
            let t = v.as_num(ctx)?;
            if !(0.0..=1.0).contains(&t) {
                return Err(format!("{ctx}: threshold is in 0..1 (Blender's range)"));
            }
            Ok(t as f32)
        }
        None => Ok(def as f32),
    }
}

/// `mask_by_color(vertex=(x, y, z), threshold=0.35, contiguous=, invert=, preserve_previous_mask=)`:
/// Blender's Mask by Color from the active colour layer (or `layer=`), read in scene linear.
fn mask_by_color_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::mask_gen::{self as mg, ColorOpts};
    let n = mesh.verts.len();
    let v = match arg(pos, kw, 0, &["vertex"]) {
        Some(Val::Num(i)) => {
            if i.fract() != 0.0 || *i < 0.0 || *i as usize >= n {
                return Err(format!("{ctx}: vertex index {i} is not a vertex of the part (0..{})", n.saturating_sub(1)));
            }
            *i as usize
        }
        Some(x) => {
            let q = x.as_vec3(ctx)?;
            (0..n).min_by(|&a, &b| (mesh.verts[a] - q).len_sq().total_cmp(&(mesh.verts[b] - q).len_sq())).ok_or(format!("{ctx}: the part has no vertices"))?
        }
        None => return Err(format!("{ctx}: give the vertex whose colour is picked: vertex=(x, y, z) (the nearest vertex) or vertex=index")),
    };
    let o = ColorOpts {
        threshold: threshold_kw(kw, 0.35, ctx)?,
        contiguous: bool_kw(kw, "contiguous", false, ctx)?,
        invert: bool_kw(kw, "invert", false, ctx)?,
        preserve_previous_mask: bool_kw(kw, "preserve_previous_mask", false, ctx)?,
    };
    let layer = match kw.get("layer") {
        Some(name) => {
            let name = name.as_str(ctx)?;
            Some(at::layer(mesh, name).filter(|l| l.ty == AttrType::Color).ok_or(format!("{ctx}: the part has no colour layer '{name}'"))?)
        }
        None => marmor_core::shape_keys::active_color(mesh),
    };
    // Marmor stores display sRGB; Blender reads scene linear (converted once here).
    let (colors, from) = match layer {
        Some(l) => (mg::linear_point_colors(mesh, &l.data, l.domain == Domain::Corner), format!("'{}'", l.name)),
        None => (vec![[1.0f32; 3]; n], "no colour layer (Blender's new layer: white)".to_string()),
    };
    let mut out = mesh.clone();
    let had = read_mask(mesh).is_some();
    let li = marmor_core::shape_keys::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
    let mut m = out.attrs.layers[li].data.clone();
    mg::mask_by_color(mesh, &mut m, &colors, v, &o);
    out.attrs.layers[li].data = m;
    let mut note = format!("mask_by_color: vertex {v} of {from}, threshold {}{}{}{}", o.threshold, if o.contiguous { ", contiguous" } else { "" }, if o.invert { ", inverted" } else { "" }, if o.preserve_previous_mask { ", kept the previous mask" } else { "" });
    if !had {
        note.push_str("; the part had no mask, so it started at 0");
    }
    p.scene.push_note(note);
    Ok(out)
}

/// `mask_init(mode="random_per_vertex"|"random_per_face_set"|"random_per_loose_part", seed=0)`:
/// Blender's Init Mask. Blender seeds with its clock; here the seed is given.
fn mask_init_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::face_sets as fs;
    use marmor_core::mask_gen::{self as mg, InitMode};
    let mode = match arg(pos, kw, 0, &["mode"]) {
        Some(v) => InitMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => InitMode::RandomPerVertex,
    };
    let seed = match kw.get("seed") {
        Some(v) => {
            let s = v.as_num(ctx)?;
            if s.fract() != 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&s) {
                return Err(format!("{ctx}: seed is a whole number"));
            }
            s as i32
        }
        None => 0,
    };
    let sets = fs::read(mesh);
    let vals = mg::mask_init(mesh, mode, seed, sets.as_deref());
    let mut out = mesh.clone();
    let li = marmor_core::shape_keys::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
    out.attrs.layers[li].data = vals;
    let extra = if mode == InitMode::RandomPerFaceSet && sets.is_none() { "; the part has no face sets, so every face is in set 1 (Blender's default)" } else { "" };
    p.scene.push_note(format!("mask_init: {} seed {seed}{extra}", mode.name()));
    Ok(out)
}

/// Carry the layers of `src` (less `drop`) onto `out`, the result of a topology change built in
/// place of `src`, and stamp them, so the script carry keeps what is written here.
fn carry_onto(p: &mut Parser, src: &PolyMesh, mut out: PolyMesh, drop: &[&str]) -> PolyMesh {
    let mut s = src.clone();
    for name in drop {
        at::remove(&mut s, name);
    }
    match AttrCarry::prepare(&mut s, &mut []) {
        Some(c) => {
            if let Some(note) = c.finish(&mut out) {
                p.scene.push_note(note);
            }
        }
        None => out.attrs = Default::default(),
    }
    out.attrs.topo = marmor_core::marks::topo_hash(&out);
    out
}

/// `mask_extract(...)`, `face_set_extract(id, ...)`, `mask_slice(...)`: Blender's Mask Extract,
/// Face Set Extract and Mask Slice (`marmor_core::mask_extract`).
fn mask_geometry_op(p: &mut Parser, mesh: &PolyMesh, op: &str, kw: &HashMap<String, Val>, pos: &[Val], ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    use marmor_core::face_sets as fs;
    use marmor_core::mask_extract::{self as mx, ExtractOpts};
    use marmor_core::shape_keys::{FACE_SET, SCULPT_MASK};
    let no_mask = || format!("{ctx}: the part has no mask; paint one first (sculpt_mask(...), mask_init(...), mask_by_color(...)); Blender cancels too");
    if op == "mask_slice" {
        let th = threshold_kw(kw, 0.5, ctx)?;
        let fill = bool_kw(kw, "fill_holes", true, ctx)?;
        let masked = match kw.get("side") {
            None => false,
            Some(v) => match v.as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
                "unmasked" => false,
                "masked" => true,
                o => return Err(format!("{ctx}: side is \"unmasked\" (the part Blender keeps) or \"masked\" (Slice to New Object's part) (got '{o}')")),
            },
        };
        let mask = read_mask(mesh).ok_or_else(no_mask)?;
        let s = mx::mask_slice(mesh, &mask, th, fill, masked, op_id).map_err(|e| format!("{ctx}: {e}"))?;
        let fills = s.old_faces.iter().filter(|o| o.is_none()).count();
        let removed = mesh.faces.len() + fills - s.mesh.faces.len();
        let mut out = carry_onto(p, mesh, s.mesh, if masked { &[SCULPT_MASK] } else { &[] });
        if let Some(sets) = fs::read(mesh) {
            let mut vals: Vec<i32> = s.old_faces.iter().map(|o| o.map_or(0, |f| sets[f])).collect();
            if !masked {
                // Sculpt Mode gives the fill its own set (one above the largest left).
                let next = vals.iter().fold(1, |m, &v| m.max(v)) + 1;
                for (v, o) in vals.iter_mut().zip(&s.old_faces) {
                    if o.is_none() {
                        *v = next;
                    }
                }
            }
            let li = at::ensure_layer(&mut out, FACE_SET, Domain::Face, AttrType::Int, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
            out.attrs.layers[li].data = vals.iter().map(|&i| i as f32).collect();
        }
        if !masked {
            let li = marmor_core::shape_keys::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
            out.attrs.layers[li].data = s.old_verts.iter().map(|&v| mask[v]).collect();
        }
        p.scene.push_note(format!(
            "mask_slice: {} side, {removed} faces removed{}",
            if masked { "masked" } else { "unmasked" },
            if fill { format!(", {fills} fill triangles") } else { String::new() }
        ));
        return Ok(out);
    }
    let fs_mode = op == "face_set_extract";
    let num_kw = |k: &str, def: f64| -> Result<f64, String> { kw.get(k).map(|v| v.as_num(ctx)).transpose().map(|o| o.unwrap_or(def)) };
    let smooth = num_kw("smooth_iterations", if fs_mode { 0.0 } else { 4.0 })?;
    if smooth.fract() != 0.0 || !(0.0..=1000.0).contains(&smooth) {
        return Err(format!("{ctx}: smooth_iterations is a whole number >= 0"));
    }
    let o = ExtractOpts {
        add_boundary_loop: bool_kw(kw, "add_boundary_loop", !fs_mode, ctx)?,
        smooth_iterations: smooth as usize,
        apply_shrinkwrap: bool_kw(kw, "apply_shrinkwrap", true, ctx)?,
        add_solidify: bool_kw(kw, "add_solidify", true, ctx)?,
        thickness: num_kw("thickness", 0.01)?,
        offset: num_kw("offset", -1.0)?,
    };
    if !o.add_solidify && (kw.contains_key("thickness") || kw.contains_key("offset")) {
        return Err(format!("{ctx}: thickness= and offset= set the solidify; they need add_solidify=true"));
    }
    let res = if fs_mode {
        if kw.contains_key("id") && kw.contains_key("active_face_set") {
            return Err(format!("{ctx}: id= and active_face_set= are the same setting; give one"));
        }
        let id = match arg(pos, kw, 0, &["id", "active_face_set"]) {
            Some(v) => {
                let x = v.as_num(ctx)?;
                if x.fract() != 0.0 || !(1.0..=f64::from(i32::MAX)).contains(&x) {
                    return Err(format!("{ctx}: the face set id is a whole number >= 1 (0 is Blender's none)"));
                }
                x as i32
            }
            None => return Err(format!("{ctx}: give the face set to extract: face_set_extract(2)")),
        };
        let sets = fs::read(mesh).ok_or(format!("{ctx}: the part has no face sets; make them with face_set(...)"))?;
        mx::face_set_extract(mesh, &sets, id, &o, op_id)
    } else {
        let mask = read_mask(mesh).ok_or_else(no_mask)?;
        mx::mask_extract(mesh, &mask, threshold_kw(kw, 0.5, ctx)?, &o, op_id)
    }
    .map_err(|e| format!("{ctx}: {e}"))?;
    let (nv, nf) = (res.verts.len(), res.faces.len());
    let out = carry_onto(p, mesh, res, &[SCULPT_MASK, FACE_SET]);
    p.scene.push_note(format!(
        "{op}: {nv} vertices, {nf} faces{}",
        if o.add_solidify { format!(" (solidified: thickness {}, offset {})", o.thickness, o.offset) } else { " (open surface)".to_string() }
    ));
    Ok(out)
}

/// `sculpt_mask("sel", value=1, falloff=)`: the float point layer `sculpt_mask`.
fn sculpt_mask(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let mut kw2 = kw.clone();
    if let Some(s) = pos.first() {
        kw2.entry("sel".to_string()).or_insert(s.clone());
    }
    let value = match kw.get("value").or_else(|| pos.get(1)) {
        Some(v) => v.as_num(ctx)?,
        None => 1.0,
    };
    if !(0.0..=1.0).contains(&value) {
        return Err(format!("{ctx}: the mask value must be in 0..1"));
    }
    let infl = super::deform_ops::influence_arg(&kw2, ctx)?;
    let iw = infl.weights(mesh, ctx)?;
    let mut out = mesh.clone();
    let li = marmor_core::shape_keys::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
    let elems: Vec<usize> = (0..mesh.verts.len()).filter(|&v| iw[v] > 0.0).collect();
    let old = out.attrs.layers[li].data.clone();
    at::write(&mut out, li, &elems, |v| {
        let k = iw[v];
        [(old[v] as f64 * (1.0 - k) + value * k) as f32, 0.0, 0.0, 0.0]
    });
    p.scene.push_note(format!("sculpt_mask: {} vertices", elems.len()));
    Ok(out)
}

/// `mask_filter("smooth", iterations=1, auto_iteration_count=true)`: Blender's Mask Filter
/// (`marmor_core::mask_filter`) on the float point layer `sculpt_mask`.
fn mask_filter_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::mask_filter::{self as mf, MaskFilter};
    let kind = match arg(pos, kw, 0, &["type", "filter_type"]) {
        Some(v) => MaskFilter::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => MaskFilter::Smooth,
    };
    let iter_arg = match arg(pos, kw, 1, &["iterations"]) {
        Some(v) => {
            let n = v.as_num(ctx)?;
            if n.fract() != 0.0 || !(1.0..=100.0).contains(&n) {
                return Err(format!("{ctx}: iterations is a whole number in 1..100 (Blender's range)"));
            }
            Some(n as usize)
        }
        None => None,
    };
    let auto = match kw.get("auto_iteration_count") {
        Some(v) => v.as_bool(ctx)?,
        None => true,
    };
    let n = mesh.verts.len();
    let iterations = if auto { mf::auto_iterations(n) } else { iter_arg.unwrap_or(1) };
    let mut out = mesh.clone();
    let had = out.attrs.layers.iter().any(|l| l.name == marmor_core::shape_keys::SCULPT_MASK);
    let li = marmor_core::shape_keys::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
    let mut m = out.attrs.layers[li].data.clone();
    if m.len() != n {
        return Err(format!("{ctx}: the sculpt_mask layer has {} values for {n} vertices", m.len()));
    }
    mf::apply(mesh, &mut m, kind, iterations);
    out.attrs.layers[li].data = m;
    let mut note = format!("mask_filter: {} x{iterations}", kind.name());
    if auto {
        note.push_str(" (auto_iteration_count: vertices/50000 + 1");
        if let Some(k) = iter_arg.filter(|&k| k != iterations) {
            note.push_str(&format!("; iterations={k} ignored as in Blender, pass auto_iteration_count=false"));
        }
        note.push(')');
    }
    if !had {
        note.push_str("; the part had no mask, so it started at 0");
    }
    p.scene.push_note(note);
    Ok(out)
}

/// `shape_key("name", from=part | expr="(x, y, z)" | offset="(dx, dy, dz)", sel=)`.
fn shape_key(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let name = arg(pos, kw, 0, &["name"]).ok_or_else(|| format!("{ctx}: missing shape key name"))?.as_str(ctx)?.trim().to_string();
    at::check_name(&name).map_err(|e| format!("{ctx}: {e}"))?;
    let n = mesh.verts.len();
    let sources = [kw.get("from").or_else(|| pos.get(1)), kw.get("expr"), kw.get("offset")];
    // Relative To (Blender's per-key reference; "" or "basis" = the basis) and absolute frame.
    let rel: Option<Option<String>> = match kw.get("relative_to") {
        None => None,
        Some(v) => {
            let r = v.as_str(ctx).map_err(|_| format!("{ctx}: relative_to= takes a shape key name"))?.trim().to_string();
            Some(if r.is_empty() || r.eq_ignore_ascii_case("basis") { None } else { Some(r) })
        }
    };
    let frame = kw.get("frame").map(|v| v.as_num(ctx)).transpose()?;
    let opt_name = |k: &str| -> Result<Option<Option<String>>, String> {
        match kw.get(k) {
            None => Ok(None),
            Some(v) => {
                let g = v.as_str(ctx).map_err(|_| format!("{ctx}: {k}= takes a name"))?.trim().to_string();
                Ok(Some(if g.is_empty() { None } else { Some(g) }))
            }
        }
    };
    let edit = marmor_core::shape_keys::MetaEdit {
        relative_to: rel,
        frame,
        vgroup: opt_name("vgroup")?,
        slider_min: kw.get("slider_min").map(|v| v.as_num(ctx)).transpose()?,
        slider_max: kw.get("slider_max").map(|v| v.as_num(ctx)).transpose()?,
        mute: kw.get("mute").map(|v| v.as_bool(ctx)).transpose()?,
        interpolation: kw.get("interpolation").map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?,
    };
    let has_edit = edit.relative_to.is_some()
        || edit.frame.is_some()
        || edit.vgroup.is_some()
        || edit.slider_min.is_some()
        || edit.slider_max.is_some()
        || edit.mute.is_some()
        || edit.interpolation.is_some();
    let mix = kw.get("mix");
    if kw.contains_key("key") && sources[0].is_none() {
        return Err(format!("{ctx}: key= names the shape key of the from= part to copy"));
    }
    if sources.iter().all(|s| s.is_none()) && mix.is_none() && has_edit {
        if kw.contains_key("sel") {
            return Err(format!("{ctx}: sel= needs a new shape (from=, expr=, offset= or mix=)"));
        }
        let mut out = mesh.clone();
        marmor_core::shape_keys::edit_meta(&mut out, &name, &edit).map_err(|e| format!("{ctx}: {e}"))?;
        let m = marmor_core::shape_keys::meta(&out, &name);
        let (lo, hi) = marmor_core::shape_keys::range(&m);
        p.scene.push_note(format!(
            "shape_key: {name} relative to {}{}{}, range {lo}..{hi}{}{}",
            m.relative_to.as_deref().unwrap_or("the basis"),
            m.frame.map(|f| format!(", frame {f}")).unwrap_or_default(),
            m.vgroup.as_deref().map(|g| format!(", vertex group {g}")).unwrap_or_default(),
            if m.mute { ", muted" } else { "" },
            m.interpolation.as_deref().map(|i| format!(", {i}")).unwrap_or_default()
        ));
        return Ok(out);
    }
    if sources.iter().filter(|s| s.is_some()).count() + usize::from(mix.is_some()) != 1 {
        return Err(format!(
            "{ctx}: give exactly one of from=part, expr=\"(x, y, z)\" (new position), offset=\"(dx, dy, dz)\" or mix=[(\"key\", value), ...] (New Shape from Mix)"
        ));
    }
    let only: Option<Vec<bool>> = vert_mask(mesh, kw, ctx)?;
    let mut offs = vec![Vec3::ZERO; n];
    if let Some(m) = mix {
        // New Shape from Mix: the key is the current mix (clamped, muted keys left out).
        let pairs = named_values(&[], &[("mix".to_string(), m.clone())].into_iter().collect(), "mix", ctx)?;
        let vals: Vec<(String, f64)> = pairs.into_iter().map(|(n, v)| v.as_num(ctx).map(|x| (n, x))).collect::<Result<_, _>>()?;
        offs = marmor_core::shape_keys::mix_offsets(mesh, &vals).map_err(|e| format!("{ctx}: {e}"))?;
    } else if let Some(v) = sources[0] {
        let Val::Mesh(target) = v else { return Err(format!("{ctx}: from= must be a part")) };
        if target.verts.len() != n {
            return Err(format!(
                "{ctx}: from= needs a part with the same vertices ({} here, {} there); build it from this part with deformers only",
                n,
                target.verts.len()
            ));
        }
        if let Some(k) = kw.get("key") {
            // Transfer Shape Key (Offset mode): the other part's key offsets.
            let k = k.as_str(ctx)?.trim().to_string();
            let theirs = marmor_core::shape_keys::shape_keys(target);
            let Some((_, o)) = theirs.iter().find(|(nm, _)| *nm == k) else {
                let have: Vec<&str> = theirs.iter().map(|(nm, _)| nm.as_str()).collect();
                return Err(format!("{ctx}: key=: the from= part has no shape key '{k}' (it has: {})", if have.is_empty() { "none".to_string() } else { have.join(", ") }));
            };
            offs.clone_from(o);
        } else {
            for ((o, &t), &m) in offs.iter_mut().zip(&target.verts).zip(&mesh.verts) {
                *o = t - m;
            }
        }
    } else {
        let (src, absolute) = match (sources[1], sources[2]) {
            (Some(e), _) => (e.as_str(ctx)?.to_string(), true),
            (_, Some(e)) => (e.as_str(ctx)?.to_string(), false),
            _ => unreachable!(),
        };
        let all: Vec<usize> = (0..n).collect();
        let vals = eval_expr(p, mesh, Domain::Point, &src, &all, ctx)?;
        for (i, v) in vals.iter().enumerate() {
            let q = v.as_vec3(ctx).map_err(|_| format!("{ctx}: the expression \"{src}\" must give (x, y, z)"))?;
            offs[i] = if absolute { q - mesh.verts[i] } else { q };
        }
    }
    if let Some(o) = &only {
        for (i, d) in offs.iter_mut().enumerate() {
            if !o[i] {
                *d = Vec3::ZERO;
            }
        }
    }
    let mut out = mesh.clone();
    marmor_core::shape_keys::set_shape_key(&mut out, &name, &offs).map_err(|e| format!("{ctx}: {e}"))?;
    if has_edit {
        marmor_core::shape_keys::edit_meta(&mut out, &name, &edit).map_err(|e| format!("{ctx}: {e}"))?;
    }
    let max = offs.iter().fold(0.0f64, |m, o| m.fmax(o.len()));
    p.scene.push_note(format!("shape_key: {name} (largest offset {max:.4})"));
    Ok(out)
}

/// Name/value pairs: `("a", 0.5, "b", 1)` or `[("a", 0.5), ("b", 1)]`.
fn named_values(pos: &[Val], kw: &HashMap<String, Val>, key: &str, ctx: &str) -> Result<Vec<(String, Val)>, String> {
    let items: Vec<Val> = match kw.get(key) {
        Some(Val::List(l)) => l.clone(),
        Some(_) => return Err(format!("{ctx}: {key}= takes a list of (name, value) pairs")),
        None => match pos {
            [Val::List(l)] if l.iter().all(|x| matches!(x, Val::List(_))) => l.clone(),
            _ => {
                if pos.len() % 2 != 0 {
                    return Err(format!("{ctx}: give name, value pairs"));
                }
                pos.chunks(2).map(|c| Val::List(c.to_vec())).collect()
            }
        },
    };
    let mut out = Vec::new();
    for it in items {
        match it {
            Val::List(pair) if pair.len() == 2 => {
                let name = pair[0].as_str(ctx).map_err(|_| format!("{ctx}: each pair starts with a name"))?.to_string();
                out.push((name, pair[1].clone()));
            }
            _ => return Err(format!("{ctx}: each item is a (name, value) pair")),
        }
    }
    if out.is_empty() {
        return Err(format!("{ctx}: no (name, value) pairs given"));
    }
    Ok(out)
}

/// `shape_mix("smile", 0.5, "blink", 1)`: move the vertices to the mix of the shape keys.
fn shape_mix(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    if let Some(t) = kw.get("time") {
        if !pos.is_empty() || kw.contains_key("values") {
            return Err(format!("{ctx}: time= evaluates the absolute keys; give either time= or key values"));
        }
        let t = t.as_num(ctx)?;
        let interp = match kw.get("interpolation") {
            Some(v) => v.as_str(ctx)?.trim().to_ascii_lowercase(),
            None => "linear".to_string(),
        };
        let out = marmor_core::shape_keys::mix_absolute_with(mesh, t, &interp).map_err(|e| format!("{ctx}: {e}"))?;
        let out = marmor_core::deformers::finish(mesh, out, "shape_mix").map_err(|e| format!("{ctx}: {e}"))?;
        let fr = marmor_core::shape_keys::frames(mesh);
        p.scene.push_note(format!(
            "shape_mix: absolute keys at time {t} (frames {})",
            fr.iter().map(|(n, f)| format!("{}={f}", if n.is_empty() { "basis" } else { n })).collect::<Vec<_>>().join(", ")
        ));
        return Ok(out);
    }
    if kw.contains_key("interpolation") {
        return Err(format!("{ctx}: interpolation= belongs to the absolute keys (time=)"));
    }
    let pairs = named_values(pos, kw, "values", ctx)?;
    let vals: Vec<(String, f64)> = pairs.into_iter().map(|(n, v)| v.as_num(ctx).map(|x| (n, x))).collect::<Result<_, _>>()?;
    let out = marmor_core::shape_keys::mix(mesh, &vals).map_err(|e| format!("{ctx}: {e}"))?;
    let out = marmor_core::deformers::finish(mesh, out, "shape_mix").map_err(|e| format!("{ctx}: {e}"))?;
    // Name what Blender's sliders change: values clamped to the key's range, muted keys.
    let shown: Vec<String> = vals
        .iter()
        .map(|(n, v)| {
            let m = marmor_core::shape_keys::meta(mesh, n);
            let (lo, hi) = marmor_core::shape_keys::range(&m);
            if m.mute {
                format!("{n} muted")
            } else if *v < lo || *v > hi {
                format!("{n}={} (clamped from {v} to its range {lo}..{hi})", v.clamp(lo, hi))
            } else {
                format!("{n}={v}")
            }
        })
        .collect();
    p.scene.push_note(format!("shape_mix: {}", shown.join(", ")));
    Ok(out)
}

/// `shape_blend`, `shape_propagate`, `shape_key_mirror`, `shape_key_move` (Blender's shape key
/// specials and list buttons).
fn shape_tools(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::shape_keys as sk;
    let name = |i: usize, keys: &[&str]| -> Result<Option<String>, String> {
        arg(pos, kw, i, keys).map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()
    };
    let e = |x: String| format!("{ctx}: {x}");
    match op {
        "shape_blend" => {
            let key = name(0, &["name"])?.ok_or_else(|| format!("{ctx}: missing the shape key to blend from"))?;
            let blend = arg(pos, kw, 1, &["blend"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
            let add = kw.get("add").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
            let into = kw.get("into").map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?;
            let sel = vert_mask(mesh, kw, ctx)?;
            let out = sk::blend_from(mesh, &key, blend, add, sel.as_deref(), into.as_deref()).map_err(e)?;
            let out = marmor_core::deformers::finish(mesh, out, "shape_blend").map_err(|x| format!("{ctx}: {x}"))?;
            p.scene.push_note(format!(
                "shape_blend: {key} x {blend} {} {}",
                if add { "added to" } else { "blended into" },
                into.as_deref().unwrap_or("the basis")
            ));
            Ok(out)
        }
        "shape_propagate" => {
            let from = name(0, &["from"])?.filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("basis"));
            let sel = vert_mask(mesh, kw, ctx)?;
            let out = sk::propagate(mesh, from.as_deref(), sel.as_deref()).map_err(e)?;
            let out = marmor_core::deformers::finish(mesh, out, "shape_propagate").map_err(|x| format!("{ctx}: {x}"))?;
            p.scene.push_note(format!("shape_propagate: every key takes {}", from.as_deref().unwrap_or("the basis")));
            Ok(out)
        }
        "shape_key_mirror" => {
            let key = name(0, &["name"])?.ok_or_else(|| format!("{ctx}: missing the shape key to mirror"))?;
            let (out, unpaired) = sk::mirror_key(mesh, &key).map_err(e)?;
            p.scene.push_note(format!(
                "shape_key_mirror: {key} across x = 0{}",
                if unpaired > 0 { format!(" ({unpaired} vertices without a mirror kept their offsets)") } else { String::new() }
            ));
            Ok(out)
        }
        _ => {
            let key = name(0, &["name"])?.ok_or_else(|| format!("{ctx}: missing the shape key to move"))?;
            let keys = sk::shape_keys(mesh);
            let at = keys.iter().position(|(n, _)| *n == key);
            let to_v = arg(pos, kw, 1, &["to"]).ok_or_else(|| format!("{ctx}: give to=\"top\"|\"up\"|\"down\"|\"bottom\" or an index"))?;
            let last = keys.len().saturating_sub(1);
            let to = match to_v {
                Val::Str(s) => match (s.trim().to_ascii_lowercase().as_str(), at) {
                    ("top", _) => 0,
                    ("bottom", _) => last,
                    ("up", Some(i)) => i.saturating_sub(1),
                    ("down", Some(i)) => (i + 1).min(last),
                    (other, _) if !matches!(other, "up" | "down") => return Err(format!("{ctx}: to= is \"top\", \"up\", \"down\", \"bottom\" or an index, got '{s}'")),
                    _ => 0,
                },
                v => {
                    let x = v.as_num(ctx)?;
                    if x < 0.0 || x.fract() != 0.0 {
                        return Err(format!("{ctx}: to= index must be a whole number from 0"));
                    }
                    (x as usize).min(last)
                }
            };
            let out = sk::move_key(mesh, &key, to).map_err(e)?;
            let order: Vec<String> = sk::shape_keys(&out).into_iter().map(|(n, _)| n).collect();
            p.scene.push_note(format!("shape_key_move: {}", order.join(", ")));
            Ok(out)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Armature skinning
// ---------------------------------------------------------------------------------------------

/// Bones from `bones=[("name", head, tail[, "parent"]), ...]`.
fn bone_list(v: &Val, ctx: &str) -> Result<Vec<at::Bone>, String> {
    let Val::List(items) = v else {
        return Err(format!("{ctx}: bones= takes [(\"name\", (hx,hy,hz), (tx,ty,tz)[, \"parent\"]), ...]"))
    };
    let mut out: Vec<at::Bone> = Vec::new();
    for it in items {
        let Val::List(b) = it else { return Err(format!("{ctx}: each bone is (\"name\", head, tail[, \"parent\"])")) };
        if b.len() < 3 || b.len() > 5 {
            return Err(format!("{ctx}: each bone is (\"name\", head, tail[, \"parent\"][, roll])"));
        }
        let name = b[0].as_str(ctx)?.trim().to_string();
        let head = b[1].as_vec3(ctx)?;
        let tail = b[2].as_vec3(ctx)?;
        let (parent_v, roll_v) = match (b.get(3), b.get(4)) {
            (Some(Val::Num(r)), None) => (None, Some(*r)),
            (p, r) => (p, r.map(|r| r.as_num(ctx)).transpose()?),
        };
        let parent = match parent_v {
            None => None,
            Some(p) => {
                let pn = p.as_str(ctx)?.trim().to_string();
                Some(out.iter().position(|o| o.name == pn).ok_or_else(|| format!("{ctx}: bone '{name}': parent '{pn}' must be listed before it"))?)
            }
        };
        let ext = marmor_core::armature_blender::BoneExt { roll: roll_v.unwrap_or(0.0).to_radians(), ..Default::default() };
        out.push(at::Bone { name, head, tail, parent, ext });
    }
    mark_connected(&mut out);
    Ok(out)
}

/// Bones from the scene's `joint()` / `pivot()` rig: one bone per part with a pivot, head at the
/// pivot, tail at the mean pivot of its children (or a tenth of the part size up), parented
/// like the parts.
fn bones_from_rig(p: &Parser, mesh: &PolyMesh, ctx: &str) -> Result<Vec<at::Bone>, String> {
    let rigs = p.scene.part_rigs();
    let named: Vec<(&String, Vec3)> = rigs.iter().filter(|(n, _)| !p.scene.is_level_of_moving_part(n)).filter_map(|(n, r)| r.pivot.map(|pv| (n, pv))).collect();
    if named.is_empty() {
        return Err(format!("{ctx}: bones=\"joints\" needs parts with pivots (pivot()/joint()); none found"));
    }
    // Parents before children.
    let mut order: Vec<usize> = Vec::new();
    let mut placed = vec![false; named.len()];
    while order.len() < named.len() {
        let before = order.len();
        for (i, (n, _)) in named.iter().enumerate() {
            if placed[i] {
                continue;
            }
            let parent = rigs[*n].parent.as_ref();
            let ready = match parent {
                Some(pn) => !named.iter().any(|(m, _)| *m == pn) || named.iter().enumerate().any(|(j, (m, _))| *m == pn && placed[j]),
                None => true,
            };
            if ready {
                placed[i] = true;
                order.push(i);
            }
        }
        if order.len() == before {
            return Err(format!("{ctx}: the joint hierarchy has a cycle"));
        }
    }
    let size = mesh.aabb().size().len().fmax(1e-6);
    let mut bones: Vec<at::Bone> = Vec::new();
    for &i in &order {
        let (n, head) = (named[i].0, named[i].1);
        let kids: Vec<Vec3> = named.iter().filter(|(m, _)| rigs[*m].parent.as_ref() == Some(n)).map(|x| x.1).collect();
        let mut tail = if kids.is_empty() { head + Vec3::Z * (0.1 * size) } else { kids.iter().fold(Vec3::ZERO, |a, b| a + *b) * (1.0 / kids.len() as f64) };
        if (tail - head).len() < 1e-9 {
            tail = head + Vec3::Z * (0.1 * size);
        }
        let parent = rigs[n].parent.as_ref().and_then(|pn| bones.iter().position(|b| &b.name == pn));
        bones.push(at::Bone { name: n.clone(), head, tail, parent, ext: Default::default() });
    }
    mark_connected(&mut bones);
    Ok(bones)
}

/// `armature(bones=[...] | "joints", weights="auto"|"none", falloff=2)`.
fn armature_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let spec = kw.get("bones").or_else(|| pos.first()).ok_or_else(|| format!("{ctx}: missing bones=[(\"name\", head, tail[, \"parent\"]), ...] or bones=\"joints\""))?;
    let bones = match spec {
        Val::Str(s) if s == "joints" || s == "rig" => bones_from_rig(p, mesh, ctx)?,
        v => bone_list(v, ctx)?,
    };
    marmor_core::armature::check_bones(&bones).map_err(|e| format!("{ctx}: {e}"))?;
    let mode = kw.get("weights").map(|v| v.as_str(ctx).map(str::to_ascii_lowercase)).transpose()?.unwrap_or_else(|| "auto".into());
    let falloff = kw.get("falloff").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(2.0);
    if !(0.5..=8.0).contains(&falloff) {
        return Err(format!("{ctx}: falloff must be in 0.5..8"));
    }
    let mut out = mesh.clone();
    match mode.as_str() {
        "auto" | "automatic" | "distance" => marmor_core::armature::auto_weights(&mut out, &bones, falloff).map_err(|e| format!("{ctx}: {e}"))?,
        "heat" | "bone_heat" => {
            if let Some(w) = marmor_core::armature::heat_weights(&mut out, &bones).map_err(|e| format!("{ctx}: {e}"))? {
                p.scene.push_note(format!("armature: {w}"));
            }
        }
        "envelope" | "envelopes" => {
            let (rh, rt, d) = match kw.get("envelope") {
                None => (0.1, 0.05, 0.25),
                Some(v) => {
                    let e = v.as_vec3(ctx).map_err(|_| format!("{ctx}: envelope= takes (head_radius, tail_radius, distance)"))?;
                    (e.x, e.y, e.z)
                }
            };
            if rh < 0.0 || rt < 0.0 || d < 0.0 {
                return Err(format!("{ctx}: envelope radii and distance must be >= 0"));
            }
            marmor_core::armature::envelope_weights(&mut out, &bones, rh, rt, d).map_err(|e| format!("{ctx}: {e}"))?
        }
        "capsules" | "capsule" => {
            let radii = match kw.get("radii") {
                Some(Val::Num(r)) => vec![*r; bones.len()],
                Some(Val::List(l)) => l.iter().map(|r| r.as_num(ctx)).collect::<Result<Vec<_>, _>>()?,
                _ => return Err(format!("{ctx}: weights=\"capsules\" needs radii=: how thick the body is round the bones, one number or one a bone")),
            };
            if radii.len() != bones.len() || !radii.iter().all(|r| *r >= 0.0) {
                return Err(format!("{ctx}: radii= needs {} numbers, one a bone, 0 for a bone that holds nothing here (got {})", bones.len(), radii.len()));
            }
            let share = kw.get("share").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.33);
            if !(0.01..=4.0).contains(&share) {
                return Err(format!("{ctx}: share must be in 0.01..4"));
            }
            let web = kw.get("web").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
            if !(web.is_finite() && web >= 0.0) {
                return Err(format!("{ctx}: web must be a length >= 0"));
            }
            let keep = match kw.get("keep") {
                None => Vec::new(),
                Some(Val::Str(s)) => vec![s.clone()],
                Some(Val::List(l)) => l.iter().map(|k| k.as_str(ctx).map(str::to_string)).collect::<Result<Vec<_>, _>>()?,
                Some(_) => return Err(format!("{ctx}: keep= takes the names of vertex groups")),
            };
            marmor_core::armature::capsule_weights(&mut out, &bones, &radii, share, web, &keep).map_err(|e| format!("{ctx}: {e}"))?
        }
        "none" | "groups" => {
            for b in &bones {
                marmor_core::vgroups::ensure(&mut out, &b.name).map_err(|e| format!("{ctx}: {e}"))?;
            }
        }
        o => return Err(format!("{ctx}: weights must be \"auto\", \"heat\", \"envelope\", \"capsules\" or \"none\" (got '{o}')")),
    }
    let names: Vec<String> = bones.iter().map(|b| b.name.clone()).collect();
    at::set_bones(&mut out, bones);
    p.scene.push_note(format!("armature: {} bones ({}), weights {mode}", names.len(), names.join(", ")));
    Ok(out)
}

/// `pose("bone", (rx, ry, rz), ...)`, `pose([("bone", (rx, ry, rz)), ...])` or `pose()`: Blender's
/// Armature modifier with the bones' pose channels (`pose_bone`) plus world-axis rotations.
fn pose_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let pairs = if pos.is_empty() && !kw.contains_key("rot") { Vec::new() } else { named_values(pos, kw, "rot", ctx)? };
    let rot: Vec<(String, Vec3)> = pairs
        .into_iter()
        .map(|(n, v)| match v {
            Val::Num(a) => Ok((n, Vec3::new(0.0, 0.0, a))),
            v => v.as_vec3(ctx).map(|e| (n, e)),
        })
        .collect::<Result<_, _>>()?;
    let mask = kw.get("vgroup").map(|v| v.as_str(ctx).map(|s| s.trim().to_string())).transpose()?;
    let opts = marmor_core::armature_blender::ArmatureOptions {
        preserve_volume: bool_kw(kw, "preserve_volume", false, ctx)?,
        vertex_groups: bool_kw(kw, "vertex_groups", true, ctx)?,
        envelopes: bool_kw(kw, "envelopes", false, ctx)?,
        invert: bool_kw(kw, "invert_vgroup", false, ctx)?,
        mask,
        world_rot: rot.clone(),
    };
    let out = marmor_core::armature_blender::armature_deform(mesh, &opts).map_err(|e| format!("{ctx}: {e}"))?;
    let contact = bool_kw(kw, "contact", false, ctx)?;
    let hint = "bend it less, give the joint more rows, or say contact=true where skin may touch skin (a calf against the thigh)";
    let (mut out, touches) = match marmor_core::validity::finish_moved(mesh, out.clone(), "pose", hint) {
        Err(_) if contact && out.verts.iter().all(|v| v.is_finite()) => {
            let mut out = out;
            out.surface = mesh.surface;
            marmor_core::validity::split_invalid_polygons(mesh, &mut out);
            (out, true)
        }
        r => (r.map_err(|e| format!("{ctx}: {e}"))?, false),
    };
    out.attrs.touching = touches;
    let posed: Vec<String> = at::bones(mesh).iter().filter(|b| b.ext.pose != marmor_core::armature_blender::PoseChannel::default()).map(|b| b.name.clone()).collect();
    let mut note: Vec<String> = rot.iter().map(|(n, e)| format!("{n}=({}, {}, {})", e.x, e.y, e.z)).collect();
    if !posed.is_empty() {
        note.push(format!("pose channels of {}", posed.join(", ")));
    }
    let meets = if touches { "; the skin meets itself" } else { "" };
    p.scene.push_note(format!("pose: {}{meets}", if note.is_empty() { "rest pose".to_string() } else { note.join(", ") }));
    Ok(out)
}

/// Blender's connected flag for bones given by points: the head sits on the parent's tail.
fn mark_connected(bones: &mut [at::Bone]) {
    for k in 0..bones.len() {
        if let Some(p) = bones[k].parent {
            let tol = 1e-9 * (bones[p].tail - bones[p].head).len().fmax(1.0);
            bones[k].ext.connected = (bones[k].head - bones[p].tail).len() <= tol;
        }
    }
}

/// Parse `(a, b)` as two numbers.
fn pair_kw(kw: &HashMap<String, Val>, k: &str, ctx: &str) -> Result<Option<[f64; 2]>, String> {
    match kw.get(k) {
        None => Ok(None),
        Some(Val::List(l)) if l.len() == 2 => Ok(Some([l[0].as_num(ctx)?, l[1].as_num(ctx)?])),
        Some(_) => Err(format!("{ctx}: {k}= takes two numbers (a, b)")),
    }
}

fn num_kw(kw: &HashMap<String, Val>, k: &str, ctx: &str) -> Result<Option<f64>, String> {
    kw.get(k).map(|v| v.as_num(ctx)).transpose()
}

fn vec_kw(kw: &HashMap<String, Val>, k: &str, ctx: &str) -> Result<Option<[f64; 3]>, String> {
    kw.get(k).map(|v| v.as_vec3(ctx).map(|x| [x.x, x.y, x.z])).transpose()
}

/// The named bone of the part.
fn bone_index(mesh: &PolyMesh, pos: &[Val], ctx: &str) -> Result<usize, String> {
    let name = pos.first().ok_or_else(|| format!("{ctx}: give the bone name first"))?.as_str(ctx)?.trim().to_string();
    let bones = at::bones(mesh);
    if bones.is_empty() {
        return Err(format!("{ctx}: the part has no armature (armature(bones=...) first)"));
    }
    bones.iter().position(|b| b.name == name).ok_or_else(|| {
        let have: Vec<&str> = bones.iter().map(|b| b.name.as_str()).collect();
        format!("{ctx}: no bone '{name}' (bones: {})", have.join(", "))
    })
}

/// B-bone shape keywords shared by `bone` (rest) and `pose_bone` (pose). Rolls in degrees.
fn bbone_shape_kw(s: &mut marmor_core::armature_blender::BBoneShape, kw: &HashMap<String, Val>, ctx: &str) -> Result<(), String> {
    if let Some(e) = pair_kw(kw, "ease", ctx)? {
        s.ease = e;
    }
    if let Some(r) = num_kw(kw, "roll_in", ctx)? {
        s.roll[0] = r.to_radians();
    }
    if let Some(r) = num_kw(kw, "roll_out", ctx)? {
        s.roll[1] = r.to_radians();
    }
    if let Some(c) = pair_kw(kw, "curve_in", ctx)? {
        s.curve_in = c;
    }
    if let Some(c) = pair_kw(kw, "curve_out", ctx)? {
        s.curve_out = c;
    }
    if let Some(c) = vec_kw(kw, "scale_in", ctx)? {
        s.scale_in = c;
    }
    if let Some(c) = vec_kw(kw, "scale_out", ctx)? {
        s.scale_out = c;
    }
    Ok(())
}

/// `bone("name", roll=, segments=, ...)`: Blender's bone settings (B-bone, envelope, deform).
fn bone_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::armature_blender::HandleKind;
    let k = bone_index(mesh, pos, ctx)?;
    let mut bones = at::bones(mesh).to_vec();
    let find = |n: &str| -> Result<usize, String> { bones.iter().position(|b| b.name == n).ok_or_else(|| format!("{ctx}: no bone '{n}'")) };
    let mut e = bones[k].ext.clone();
    if let Some(r) = num_kw(kw, "roll", ctx)? {
        e.roll = r.to_radians();
    }
    if kw.contains_key("connect") {
        let c = bool_kw(kw, "connect", false, ctx)?;
        if c {
            let Some(pa) = bones[k].parent else { return Err(format!("{ctx}: connect=true needs a parent bone")) };
            if (bones[k].head - bones[pa].tail).len() > 1e-9 * (bones[pa].tail - bones[pa].head).len().fmax(1.0) {
                return Err(format!("{ctx}: connect=true needs the head on the parent's tail"));
            }
        }
        e.connected = c;
    }
    e.deform = bool_kw(kw, "deform", e.deform, ctx)?;
    if let Some(v) = kw.get("envelope") {
        let x = v.as_vec3(ctx).map_err(|_| format!("{ctx}: envelope= takes (head_radius, tail_radius, distance)"))?;
        (e.rad_head, e.rad_tail, e.dist) = (x.x, x.y, x.z);
    }
    if let Some(w) = num_kw(kw, "envelope_weight", ctx)? {
        e.weight = w;
    }
    e.env_multiply = bool_kw(kw, "envelope_multiply", e.env_multiply, ctx)?;
    if let Some(s) = num_kw(kw, "segments", ctx)? {
        e.segments = super::whole_count(s, ctx)?;
    }
    if let Some(m) = kw.get("mapping") {
        e.curved = match m.as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
            "straight" => false,
            "curved" => true,
            o => return Err(format!("{ctx}: mapping must be \"straight\" or \"curved\" (got \"{o}\")")),
        };
    }
    bbone_shape_kw(&mut e.bb, kw, ctx)?;
    e.end_roll_as_in = bool_kw(kw, "inherit_end_roll", e.end_roll_as_in, ctx)?;
    e.scale_easing = bool_kw(kw, "scale_easing", e.scale_easing, ctx)?;
    for (end, h) in [("start", &mut e.handle_start), ("end", &mut e.handle_end)] {
        if let Some(t) = kw.get(&format!("handle_{end}")) {
            h.kind = HandleKind::parse(t.as_str(ctx)?).map_err(|x| format!("{ctx}: handle_{end}: {x}"))?;
        }
        if let Some(b) = kw.get(&format!("handle_{end}_bone")) {
            h.bone = Some(find(b.as_str(ctx)?.trim())?);
        }
        if let Some(Val::List(l)) = kw.get(&format!("handle_{end}_scale")) {
            if l.len() != 3 {
                return Err(format!("{ctx}: handle_{end}_scale= takes (x, y, z) booleans"));
            }
            for (i, x) in l.iter().enumerate() {
                h.scale[i] = x.as_bool(ctx)?;
            }
        } else if kw.contains_key(&format!("handle_{end}_scale")) {
            return Err(format!("{ctx}: handle_{end}_scale= takes (x, y, z) booleans"));
        }
        h.ease = bool_kw(kw, &format!("handle_{end}_ease"), h.ease, ctx)?;
    }
    bones[k].ext = e;
    marmor_core::armature_blender::check_ext(&bones).map_err(|x| format!("{ctx}: {x}"))?;
    let name = bones[k].name.clone();
    let mut out = mesh.clone();
    at::set_bones(&mut out, bones);
    p.scene.push_note(format!("bone: {name} updated"));
    Ok(out)
}

/// `pose_bone("name", rot=, loc=, scale=, ...)`: set the bone's pose channel (bone axes, Euler XYZ
/// degrees) and B-bone pose values; `pose()` evaluates them.
fn pose_bone_op(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let k = bone_index(mesh, pos, ctx)?;
    let mut bones = at::bones(mesh).to_vec();
    let pc = &mut bones[k].ext.pose;
    if let Some(r) = vec_kw(kw, "rot", ctx)? {
        pc.rot = r;
    }
    if let Some(l) = vec_kw(kw, "loc", ctx)? {
        pc.loc = l;
    }
    if let Some(s) = vec_kw(kw, "scale", ctx)? {
        pc.scale = s;
    }
    bbone_shape_kw(&mut pc.bb, kw, ctx)?;
    marmor_core::armature_blender::check_ext(&bones).map_err(|x| format!("{ctx}: {x}"))?;
    let name = bones[k].name.clone();
    let mut out = mesh.clone();
    at::set_bones(&mut out, bones);
    p.scene.push_note(format!("pose_bone: {name} set (pose() applies it)"));
    Ok(out)
}
