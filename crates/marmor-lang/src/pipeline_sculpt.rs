//! Marmor-Pipe binding for scripted sculpting (parity S2): `sculpt(strokes, brush=, ...)`.
//! Engine code is in `marmor_core::sculpt`.

use super::super::{check_allowed_kwargs, check_positional_count, Parser, Val};
use marmor_core::math::Vec3;
use marmor_core::sculpt::{self as sc, Automask, Brush, DetailMode, Falloff, SculptOpts};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

pub(super) const OPS: &[&str] = &["sculpt", "detail_flood_fill", "sculpt_expand"];

const KW: &[&str] = &[
    "strokes", "stroke", "brush", "radius", "strength", "falloff", "direction", "symmetry", "spacing", "dyntopo", "sel", "angle", "plane_angle", "height",
    "detail", "refine", "automask", "cavity_factor", "color", "layer", "face_set", "deform", "origin", "ik_segments", "smooth_iterations", "offset",
    "anchored", "lock_rotation", "boundary_falloff", "force_falloff", "simulation_area", "sim_limit", "sim_falloff", "mass", "damping", "softbody",
    "pin_boundary", "pressure_strength", "pressure_size", "strength_curve", "size_curve", "strength_curve_extend", "size_curve_extend", "pressure_offset",
    "pressure_area_radius", "pressure_hardness", "inverse_smooth_pressure",
];

const USAGE: &str = "sculpt([(x,y,z), ...] | [[stroke], ...], brush=\"draw\", radius=0.25, strength=<Blender default>, falloff=\"smooth\", direction=\"add\"|\"subtract\", symmetry=\"x\", spacing=<Blender default> (0: a dab per point), dyntopo=detail, detail=\"constant\"|\"brush\"|\"relative\"|\"manual\", refine=\"subdivide_collapse\"|\"subdivide\"|\"collapse\", automask=\"topology+face_sets+boundary+face_sets_boundary+cavity\", sel=, height=0.05, color=(r,g,b), layer=, face_set=; brush=\"pose\": deform=\"rotate\"|\"twist\"|\"scale\"|\"translate\"|\"squash_stretch\", origin=\"topology\"|\"face_sets\"|\"face_sets_fk\", ik_segments=1, smooth_iterations=4, offset=0, anchored=true, lock_rotation=false, angle= (twist); brush=\"boundary\": deform=\"bend\"|\"expand\"|\"inflate\"|\"grab\"|\"twist\"|\"smooth\", boundary_falloff=\"constant\"|\"radius\"|\"loop\"|\"loop_invert\", offset=0; brush=\"cloth\": deform=\"drag\"|\"push\"|\"pinch_point\"|\"pinch_perpendicular\"|\"inflate\"|\"grab\"|\"expand\"|\"snake_hook\", force_falloff=\"radial\"|\"plane\", simulation_area=\"local\"|\"global\"|\"dynamic\", sim_limit=, sim_falloff=0.75, mass=1, damping=, softbody=, pin_boundary=false; pen pressure: points (x,y,z,pressure), pressure_strength=, pressure_size=, strength_curve=[(x,y[,\"vector\"|\"auto_clamped\"]), ...], size_curve=, strength_curve_extend=\"extrapolated\"|\"horizontal\", size_curve_extend=, pressure_offset=false, pressure_area_radius=false, pressure_hardness=false|true|\"invert\", inverse_smooth_pressure=)";

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn is_point(v: &Val) -> bool {
    matches!(v, Val::List(xs) if (xs.len() == 3 || xs.len() == 4) && xs.iter().all(|x| matches!(x, Val::Num(_))))
}

/// One stroke point: (x, y, z) or (x, y, z, pressure).
fn point(v: &Val, ctx: &str) -> Result<(Vec3, Option<f64>), String> {
    match v {
        Val::List(xs) if xs.len() == 4 => Ok((Val::List(xs[..3].to_vec()).as_vec3(ctx)?, Some(xs[3].as_num(ctx)?))),
        _ => Ok((v.as_vec3(ctx)?, None)),
    }
}

/// The strokes, and the pen pressure per point when any point carries one (1 where none is
/// given).
type Strokes = (Vec<Vec<Vec3>>, Option<Vec<Vec<f64>>>);

fn strokes_arg(v: &Val, ctx: &str) -> Result<Strokes, String> {
    let Val::List(items) = v else {
        return Err(format!("{ctx}: strokes must be a list of points or a list of strokes: {USAGE}"));
    };
    if items.is_empty() {
        return Err(format!("{ctx}: the stroke list is empty"));
    }
    let one = |ps: &[Val]| ps.iter().map(|p| point(p, ctx)).collect::<Result<Vec<_>, _>>();
    let raw: Vec<Vec<(Vec3, Option<f64>)>> = if is_point(&items[0]) {
        vec![one(items)?]
    } else {
        items
            .iter()
            .map(|s| match s {
                Val::List(ps) if !ps.is_empty() => one(ps),
                _ => Err(format!("{ctx}: every stroke must be a non-empty list of points (x, y, z) or (x, y, z, pressure)")),
            })
            .collect::<Result<_, _>>()?
    };
    let any = raw.iter().flatten().any(|(_, p)| p.is_some());
    let strokes = raw.iter().map(|s| s.iter().map(|(q, _)| *q).collect()).collect();
    let pressure = any.then(|| raw.iter().map(|s| s.iter().map(|(_, p)| p.unwrap_or(1.0)).collect()).collect());
    Ok((strokes, pressure))
}

/// A pressure curve: `[(x, y), (x, y, "vector"), ...]`.
pub(crate) fn curve_arg(v: &Val, extend: Option<&Val>, key: &str, ctx: &str) -> Result<marmor_core::sculpt_pressure::CurveMap, String> {
    use marmor_core::sculpt_pressure::{CurveMap, Handle};
    let usage = format!("{ctx}: {key}= takes points [(x, y), (x, y, \"vector\"|\"auto\"|\"auto_clamped\"), ...] with x and y in 0..1");
    let Val::List(items) = v else { return Err(usage) };
    let mut pts = Vec::with_capacity(items.len());
    for it in items {
        let Val::List(xs) = it else { return Err(usage) };
        if !(xs.len() == 2 || xs.len() == 3) {
            return Err(usage);
        }
        let h = match xs.get(2) {
            Some(h) => Handle::parse(h.as_str(ctx)?).map_err(|e| format!("{ctx}: {key}: {e}"))?,
            None => Handle::Auto,
        };
        pts.push((xs[0].as_num(ctx)?, xs[1].as_num(ctx)?, h));
    }
    let extrapolate = match extend {
        None => true,
        Some(e) => match e.as_str(ctx)? {
            "extrapolated" => true,
            "horizontal" => false,
            o => return Err(format!("{ctx}: {key}_extend= takes \"extrapolated\" or \"horizontal\" (got \"{o}\")")),
        },
    };
    CurveMap::new(&pts, extrapolate).map_err(|e| format!("{ctx}: {key}: {e}"))
}

/// Blender's Stroke > Pressure settings.
fn pressure_args(o: &mut SculptOpts, kw: &HashMap<String, Val>, ctx: &str) -> Result<(), String> {
    let b = o.brush;
    let grab = marmor_core::sculpt_pressure::is_grab_tool(b, b == Brush::Cloth && o.cloth.deform == marmor_core::sculpt_cloth::ClothDeform::Grab);
    let flag = |k: &str| kw.get(k).map(|v| v.as_bool(ctx)).transpose();
    let only = |k: &str, ok: bool, which: &str| -> Result<(), String> {
        if kw.contains_key(k) && !ok {
            return Err(format!("{ctx}: {k}= is an option of {which}"));
        }
        Ok(())
    };
    only("pressure_offset", matches!(b, Brush::Clay | Brush::ClayStrips | Brush::Flatten | Brush::Fill | Brush::Scrape), "the clay, clay_strips, flatten, fill and scrape brushes (their plane offset)")?;
    only("pressure_area_radius", matches!(b, Brush::Flatten | Brush::Fill | Brush::Scrape), "the flatten, fill and scrape brushes (their area radius)")?;
    only("inverse_smooth_pressure", b == Brush::Clay, "brush=\"clay\" (the only brush with auto-smooth)")?;
    let grab_msg = "the brushes that are not grab tools (grab, snake_hook, elastic_deform, pose, boundary, thumb, rotate and cloth grab keep the stroke-start size and hardness, as Blender)";
    only("pressure_size", !grab || matches!(kw.get("pressure_size"), Some(Val::Bool(false))), grab_msg)?;
    only("pressure_hardness", !grab || matches!(kw.get("pressure_hardness"), Some(Val::Bool(false))), grab_msg)?;
    let pr = &mut o.pressure;
    pr.strength = flag("pressure_strength")?;
    pr.size = flag("pressure_size")?;
    if let Some(v) = kw.get("strength_curve") {
        pr.strength_curve = Some(curve_arg(v, kw.get("strength_curve_extend"), "strength_curve", ctx)?);
    } else if kw.contains_key("strength_curve_extend") {
        return Err(format!("{ctx}: strength_curve_extend= goes with strength_curve="));
    }
    if let Some(v) = kw.get("size_curve") {
        pr.size_curve = Some(curve_arg(v, kw.get("size_curve_extend"), "size_curve", ctx)?);
    } else if kw.contains_key("size_curve_extend") {
        return Err(format!("{ctx}: size_curve_extend= goes with size_curve="));
    }
    pr.offset = flag("pressure_offset")?.unwrap_or(false);
    pr.area_radius = flag("pressure_area_radius")?.unwrap_or(false);
    match kw.get("pressure_hardness") {
        None | Some(Val::Bool(false)) => {}
        Some(Val::Bool(true)) => pr.hardness = true,
        Some(v) => match v.as_str(ctx)? {
            "invert" => (pr.hardness, pr.hardness_invert) = (true, true),
            o => return Err(format!("{ctx}: pressure_hardness= takes true, false or \"invert\" (got \"{o}\")")),
        },
    }
    pr.inverse_smooth = flag("inverse_smooth_pressure")?;
    Ok(())
}

/// `part | sculpt(...)`; `None` = not ours.
pub(super) fn dispatch(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Option<Result<PolyMesh, String>> {
    if !OPS.contains(&op) {
        return None;
    }
    if op == "detail_flood_fill" {
        return Some(detail_flood_fill(p, mesh, pos, kw, ctx, op_id));
    }
    if op == "sculpt_expand" {
        return Some(sculpt_expand(p, mesh, pos, kw, ctx));
    }
    Some(sculpt(p, mesh, pos, kw, ctx, op_id))
}

const EXPAND_USAGE: &str = "sculpt_expand(from=(x,y,z), to=(x,y,z), target=\"mask\"|\"face_sets\", falloff_type=\"geodesic\"|\"topology\"|\"topology_diagonals\"|\"normals\"|\"spherical\"|\"boundary_topology\"|\"boundary_face_set\"|\"active_face_set\", invert=false, use_mask_preserve=false, use_falloff_gradient=false, use_modify_active=false, use_auto_mask=false, normal_falloff_smooth=2, symmetry=\"x\", face_set=id) (Blender's Expand from the vertex nearest from= to the vertex nearest to=; no to= enables everything, as Blender with the cursor off the mesh)";

/// Axes such as "x" or "xz" (`false`: none).
fn symmetry_arg(v: &Val, ctx: &str) -> Result<[bool; 3], String> {
    let mut sym = [false; 3];
    if matches!(v, Val::Bool(false)) {
        return Ok(sym);
    }
    let s = v.as_str(ctx)?;
    for ch in s.chars() {
        match ch {
            'x' => sym[0] = true,
            'y' => sym[1] = true,
            'z' => sym[2] = true,
            _ => return Err(format!("{ctx}: symmetry= takes axes such as \"x\", \"xy\" or \"xyz\" (got \"{s}\")")),
        }
    }
    Ok(sym)
}

/// `part | sculpt_expand(from=, to=, target=, falloff_type=, ...)`: Blender's Expand
/// (`sculpt.expand`) on the sculpt mask or the face sets.
fn sculpt_expand(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::attributes::{self as at, AttrType, Domain, Role};
    use marmor_core::sculpt_expand::{self as ex, Falloff as XFalloff, Opts, Target};
    use marmor_core::shape_keys as sk;
    let allowed = &[
        "from", "to", "target", "falloff_type", "invert", "use_mask_preserve", "use_falloff_gradient", "use_modify_active", "use_auto_mask",
        "normal_falloff_smooth", "symmetry", "face_set",
    ];
    let usage = |e: String| if e.contains("usage:") { e } else { format!("{e} (usage: {EXPAND_USAGE})") };
    check_allowed_kwargs(kw, allowed, ctx).map_err(usage)?;
    check_positional_count(pos.len(), Some(2), Some(allowed), ctx).map_err(usage)?;
    let from = match arg(pos, kw, 0, &["from"]) {
        Some(v) => v.as_vec3(ctx)?,
        None => return Err(usage(format!("{ctx}: from=(x, y, z) is where Expand starts (the vertex nearest it)"))),
    };
    let to = arg(pos, kw, 1, &["to"]).map(|v| v.as_vec3(ctx)).transpose()?;
    let mut o = Opts::default();
    if let Some(t) = kw.get("target") {
        o.target = match t.as_str(ctx)?.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "mask" => Target::Mask,
            "face_sets" | "face_set" => Target::FaceSets,
            other => return Err(usage(format!("{ctx}: target= is \"mask\" or \"face_sets\" (got \"{other}\")"))),
        };
    }
    if let Some(f) = kw.get("falloff_type") {
        o.falloff = XFalloff::parse(f.as_str(ctx)?).map_err(|e| usage(format!("{ctx}: {e}")))?;
    }
    let flag = |k: &str| -> Result<bool, String> { kw.get(k).map(|v| v.as_bool(ctx)).transpose().map(|b| b.unwrap_or(false)) };
    o.invert = flag("invert")?;
    o.preserve = flag("use_mask_preserve")?;
    o.gradient = flag("use_falloff_gradient")?;
    o.modify_active = flag("use_modify_active")?;
    o.auto_mask = flag("use_auto_mask")?;
    if let Some(v) = kw.get("normal_falloff_smooth") {
        let k = v.as_num(ctx)?;
        if k.fract() != 0.0 || !(0.0..=10.0).contains(&k) {
            return Err(format!("{ctx}: normal_falloff_smooth is a whole number in 0..10 (Blender's range)"));
        }
        o.normal_smooth = k as usize;
    }
    if let Some(v) = kw.get("symmetry") {
        o.symmetry = symmetry_arg(v, ctx)?;
    }
    let start = ex::nearest_vert(mesh, from).ok_or_else(|| format!("{ctx}: the part has no vertices"))?;
    let end = to.and_then(|q| ex::nearest_vert(mesh, q));
    let nf = mesh.faces.len();
    let mut sets: Vec<i32> = match at::layer(mesh, sk::FACE_SET) {
        Some(l) => at::adapt(mesh, l, Domain::Face).iter().step_by(l.comps()).map(|x| x.round() as i32).collect(),
        // Blender: a mesh without face sets is one set, 1.
        None => vec![1; nf],
    };
    if sets.len() != nf {
        return Err(format!("{ctx}: the face_set layer has {} values for {nf} faces", sets.len()));
    }
    let active_face = match kw.get("face_set") {
        Some(v) => {
            let id = v.as_num(ctx)?;
            match sets.iter().position(|&s| s as f64 == id) {
                Some(f) => Some(f),
                None => return Err(format!("{ctx}: no face is in face set {id}")),
            }
        }
        None => ex::face_at(mesh, from),
    };
    let had_mask = at::layer(mesh, sk::SCULPT_MASK).is_some();
    let mut mask: Vec<f32> = match at::point_weights(mesh, sk::SCULPT_MASK) {
        Some(w) => w.into_iter().map(|x| x as f32).collect(),
        None => vec![0.0; mesh.verts.len()],
    };
    let rep = ex::expand(mesh, &mut mask, &mut sets, start, end, active_face, &o).map_err(|e| format!("{ctx}: {e}"))?;
    let mut out = mesh.clone();
    let falloff = rep.falloff.map(|f| f.name()).unwrap_or("geodesic");
    let mut note = match end {
        Some(e) => format!("sculpt_expand: {falloff} from vertex {start} to vertex {e}"),
        None => format!("sculpt_expand: {falloff} from vertex {start}, no to= (everything enabled)"),
    };
    if rep.falloff != Some(o.falloff) {
        note.push_str(" (the start is on an open boundary, so boundary_topology, as Blender)");
    }
    match o.target {
        Target::Mask => {
            let li = sk::ensure_mask(&mut out).map_err(|e| format!("{ctx}: {e}"))?;
            out.attrs.layers[li].data = mask;
            note.push_str(&format!(": {} vertices enabled", rep.enabled));
            if o.preserve && !had_mask {
                note.push_str("; the part had no mask, so it started at 0");
            }
        }
        Target::FaceSets => {
            let li = at::ensure_layer(&mut out, sk::FACE_SET, Domain::Face, AttrType::Int, Role::Generic).map_err(|e| format!("{ctx}: {e}"))?;
            out.attrs.layers[li].data = sets.iter().map(|&s| s as f32).collect();
            note.push_str(&format!(": {} faces -> face set {}", rep.enabled, rep.face_set.unwrap_or(0)));
        }
    }
    p.scene.push_note(note);
    Ok(out)
}

const FLOOD_USAGE: &str = "detail_flood_fill(size | resolution=3, detail=\"constant\"|\"manual\") (Blender's Detail Flood Fill: every edge longer than size = 1/resolution is split, every edge shorter than 0.4 of it collapsed)";

/// `part | detail_flood_fill(size | resolution=, detail="constant")`: Blender's Detail Flood Fill.
fn detail_flood_fill(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let allowed = &["size", "resolution", "detail"];
    let usage = |e: String| if e.contains("usage:") { e } else { format!("{e} (usage: {FLOOD_USAGE})") };
    check_allowed_kwargs(kw, allowed, ctx).map_err(usage)?;
    check_positional_count(pos.len(), Some(1), Some(allowed), ctx).map_err(usage)?;
    if let Some(d) = kw.get("detail") {
        match d.as_str(ctx)?.to_ascii_lowercase().as_str() {
            "constant" | "const" | "manual" => {}
            "brush" | "relative" | "view" => {
                return Err(format!(
                    "{ctx}: Blender's Detail Flood Fill runs only with Constant or Manual detailing (its poll refuses Brush and Relative detail, which follow the brush radius or the view); give the edge length or resolution="
                ))
            }
            o => return Err(usage(format!("{ctx}: detail= is \"constant\" or \"manual\" (got \"{o}\")"))),
        }
    }
    let size = arg(pos, kw, 0, &["size"]).map(|v| v.as_num(ctx)).transpose()?;
    let res = kw.get("resolution").map(|v| v.as_num(ctx)).transpose()?;
    let (detail, how) = match (size, res) {
        (Some(_), Some(_)) => return Err(usage(format!("{ctx}: give the edge length or resolution=, not both"))),
        (Some(s), None) => (s, format!("detail size {s}")),
        (None, Some(r)) => {
            if !(r.is_finite() && r > 0.0) {
                return Err(format!("{ctx}: resolution must be > 0 (got {r})"));
            }
            (1.0 / r, format!("resolution {r} (detail size {:.4})", 1.0 / r))
        }
        // Blender's default Constant Detail resolution.
        (None, None) => (1.0 / 3.0, "resolution 3, Blender's default (detail size 0.3333)".to_string()),
    };
    let (out, rep) = sc::detail_flood_fill(mesh, detail, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    let mut note = format!("detail_flood_fill: {how}, faces {} -> {} in {} pass(es)", rep.faces_before, rep.faces_after, rep.passes);
    if rep.passes >= 64 && rep.edits > 0 {
        note.push_str(" (stopped after 64 passes)");
    }
    p.scene.push_note(note);
    Ok(out)
}

/// `sculpt(part, ...)`; `None` = not ours.
pub(super) fn call(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    if !OPS.contains(&name) {
        return None;
    }
    let m = match arg(pos, kw, 0, &["part"]) {
        Some(Val::Mesh(m)) => m.clone(),
        _ => return Some(Err(format!("{ctx}: needs a part first: {name}(part, ...) (or `part | {name}(...)`)"))),
    };
    let rest: Vec<Val> = if kw.contains_key("part") { pos.to_vec() } else { pos.iter().skip(1).cloned().collect() };
    let mut kw2 = kw.clone();
    kw2.remove("part");
    let op_id = p.scene.next_op();
    if name == "detail_flood_fill" {
        return Some(detail_flood_fill(p, &m, &rest, &kw2, ctx, op_id).map(Val::Mesh));
    }
    if name == "sculpt_expand" {
        return Some(sculpt_expand(p, &m, &rest, &kw2, ctx).map(Val::Mesh));
    }
    Some(sculpt(p, &m, &rest, &kw2, ctx, op_id).map(Val::Mesh))
}

/// Which brushes take each brush-specific option.
const BRUSH_KW: &[(&str, &[Brush])] = &[
    ("origin", &[Brush::Pose]),
    ("ik_segments", &[Brush::Pose]),
    ("smooth_iterations", &[Brush::Pose]),
    ("anchored", &[Brush::Pose]),
    ("lock_rotation", &[Brush::Pose]),
    ("deform", &[Brush::Pose, Brush::Boundary, Brush::Cloth]),
    ("offset", &[Brush::Pose, Brush::Boundary]),
    ("boundary_falloff", &[Brush::Boundary]),
    ("force_falloff", &[Brush::Cloth]),
    ("simulation_area", &[Brush::Cloth]),
    ("sim_limit", &[Brush::Cloth]),
    ("sim_falloff", &[Brush::Cloth]),
    ("mass", &[Brush::Cloth]),
    ("damping", &[Brush::Cloth]),
    ("softbody", &[Brush::Cloth]),
    ("pin_boundary", &[Brush::Cloth]),
];

/// The cloth brush's options (Blender's Cloth brush panel).
fn cloth_args(o: &mut SculptOpts, kw: &HashMap<String, Val>, ctx: &str) -> Result<(), String> {
    use marmor_core::sculpt_cloth as scl;
    let co = &mut o.cloth;
    if let Some(d) = kw.get("deform") {
        co.deform = scl::ClothDeform::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(d) = kw.get("force_falloff") {
        co.force_falloff = Some(scl::ClothForceFalloff::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?);
    }
    if let Some(d) = kw.get("simulation_area") {
        co.area = Some(scl::ClothArea::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?);
    }
    let num = |k: &str| kw.get(k).map(|v| v.as_num(ctx)).transpose();
    co.sim_limit = num("sim_limit")?.or(co.sim_limit);
    co.sim_falloff = num("sim_falloff")?.or(co.sim_falloff);
    co.mass = num("mass")?.or(co.mass);
    co.damping = num("damping")?.or(co.damping);
    co.softbody = num("softbody")?.or(co.softbody);
    if let Some(v) = kw.get("pin_boundary") {
        co.pin_boundary = v.as_bool(ctx)?;
    }
    Ok(())
}

/// The pose, boundary and cloth brushes' options (Blender's brush panels).
fn pose_args(o: &mut SculptOpts, kw: &HashMap<String, Val>, ctx: &str) -> Result<(), String> {
    for (k, brushes) in BRUSH_KW {
        if kw.contains_key(*k) && !brushes.contains(&o.brush) {
            let of: Vec<String> = brushes.iter().map(|b| format!("brush=\"{}\"", b.name())).collect();
            return Err(format!("{ctx}: {k}= is an option of {}", of.join(" and ")));
        }
    }
    if o.brush == Brush::Cloth {
        return cloth_args(o, kw, ctx);
    }
    if o.brush != Brush::Pose {
        if o.brush != Brush::Boundary {
            return Ok(());
        }
        let bo = &mut o.boundary;
        if let Some(d) = kw.get("deform") {
            bo.deform = marmor_core::sculpt_boundary::BoundaryDeform::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
        }
        if let Some(d) = kw.get("boundary_falloff") {
            bo.falloff = marmor_core::sculpt_boundary::BoundaryFalloff::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
        }
        if let Some(v) = kw.get("offset") {
            bo.offset = v.as_num(ctx)?;
        }
        return Ok(());
    }
    let po = &mut o.pose;
    if let Some(d) = kw.get("deform") {
        po.deform = marmor_core::sculpt_pose::PoseDeform::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(d) = kw.get("origin") {
        po.origin = marmor_core::sculpt_pose::PoseOrigin::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    let whole = |k: &str, lo: f64, hi: f64| -> Result<Option<usize>, String> {
        let Some(v) = kw.get(k) else { return Ok(None) };
        let x = v.as_num(ctx)?;
        if x.fract() != 0.0 || x < lo || x > hi {
            return Err(format!("{ctx}: {k} must be a whole number in {lo}..{hi}"));
        }
        Ok(Some(x as usize))
    };
    if let Some(n) = whole("ik_segments", 1.0, 20.0)? {
        po.segments = n;
    }
    if let Some(n) = whole("smooth_iterations", 0.0, 100.0)? {
        po.smooth_iterations = n;
    }
    if let Some(v) = kw.get("offset") {
        po.offset = v.as_num(ctx)?;
    }
    if let Some(v) = kw.get("anchored") {
        po.anchored = v.as_bool(ctx)?;
    }
    if let Some(v) = kw.get("lock_rotation") {
        po.lock_rotation = v.as_bool(ctx)?;
    }
    Ok(())
}

fn sculpt(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    check_allowed_kwargs(kw, KW, ctx)?;
    check_positional_count(pos.len(), Some(1), Some(KW), ctx)?;
    let Some(sv) = arg(pos, kw, 0, &["strokes", "stroke"]) else {
        return Err(format!("{ctx}: needs strokes: {USAGE}"));
    };
    let (strokes, pressure) = strokes_arg(sv, ctx)?;
    let num = |k: &str| kw.get(k).map(|v| v.as_num(ctx)).transpose();
    let mut o = SculptOpts::default();
    if let Some(b) = kw.get("brush") {
        o.brush = Brush::parse(b.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(r) = num("radius")? {
        o.radius = r;
    }
    o.strength = num("strength")?;
    o.spacing = num("spacing")?;
    o.height = num("height")?;
    o.angle = num("angle")?;
    if let Some(a) = num("plane_angle")? {
        if !(a > 0.0 && a < 180.0) {
            return Err(format!("{ctx}: plane_angle must be between 0 and 180 degrees"));
        }
        o.plane_angle = a;
    }
    o.dyntopo = num("dyntopo")?;
    if let Some(d) = kw.get("detail") {
        o.detail_mode = DetailMode::parse(d.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
        if o.dyntopo.is_none() && o.detail_mode != DetailMode::Manual {
            return Err(format!("{ctx}: detail= sets how dyntopo= is measured; give dyntopo= too"));
        }
        if o.detail_mode == DetailMode::Manual {
            p.scene.push_note(format!(
                "{ctx}: detail=\"manual\": the strokes keep the topology, as Blender's Manual Detail (refine with detail_flood_fill)"
            ));
        }
    }
    if let Some(r) = kw.get("refine") {
        if o.dyntopo.is_none() && o.brush != Brush::Simplify {
            return Err(format!("{ctx}: refine= is how dyntopo= edits the mesh; give dyntopo= too"));
        }
        o.refine = sc::Refine::parse(r.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(a) = kw.get("automask") {
        let names: Vec<String> = match a {
            Val::List(xs) => xs.iter().map(|x| x.as_str(ctx).map(str::to_string)).collect::<Result<_, _>>()?,
            Val::Bool(false) => Vec::new(),
            _ => a.as_str(ctx)?.split(['+', ',', ' ']).map(str::to_string).collect(),
        };
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        o.automask = Automask::parse(&refs).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(c) = num("cavity_factor")? {
        if o.automask.cavity.is_none() {
            return Err(format!("{ctx}: cavity_factor= goes with automask=\"cavity\""));
        }
        o.automask.cavity_factor = c;
    }
    if let Some(c) = kw.get("color") {
        if !matches!(o.brush, Brush::Paint) {
            return Err(format!("{ctx}: color= is for brush=\"paint\""));
        }
        let Val::List(xs) = c else {
            return Err(format!("{ctx}: color= takes (r, g, b) or (r, g, b, a) in 0..1"));
        };
        if !(xs.len() == 3 || xs.len() == 4) {
            return Err(format!("{ctx}: color= takes (r, g, b) or (r, g, b, a) in 0..1"));
        }
        for (i, x) in xs.iter().enumerate() {
            o.color[i] = x.as_num(ctx)?;
        }
    }
    if let Some(l) = kw.get("layer") {
        if !matches!(o.brush, Brush::Paint | Brush::Smear) {
            return Err(format!("{ctx}: layer= names the colour layer of brush=\"paint\" or \"smear\""));
        }
        o.layer = Some(l.as_str(ctx)?.trim().to_string());
    }
    if let Some(f) = num("face_set")? {
        if o.brush != Brush::DrawFaceSets {
            return Err(format!("{ctx}: face_set= is for brush=\"draw_face_sets\""));
        }
        if f.fract() != 0.0 || f < 0.0 || f > i32::MAX as f64 {
            return Err(format!("{ctx}: face_set must be a whole number >= 0"));
        }
        o.face_set = Some(f as i32);
    }
    pose_args(&mut o, kw, ctx)?;
    pressure_args(&mut o, kw, ctx)?;
    if let Some(p) = pressure {
        o.pressure.values = p;
    }
    if let Some(f) = kw.get("falloff") {
        o.falloff = Some(Falloff::parse(f.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?);
    }
    if let Some(d) = kw.get("direction") {
        o.add = match d.as_str(ctx)? {
            "add" | "+" => true,
            "subtract" | "sub" | "-" => false,
            other => return Err(format!("{ctx}: direction= takes \"add\" or \"subtract\" (got \"{other}\")")),
        };
    }
    if let Some(s) = kw.get("symmetry") {
        match s {
            Val::Bool(false) => {}
            _ => {
                let s = s.as_str(ctx)?;
                for ch in s.chars() {
                    match ch {
                        'x' => o.symmetry[0] = true,
                        'y' => o.symmetry[1] = true,
                        'z' => o.symmetry[2] = true,
                        _ => return Err(format!("{ctx}: symmetry= takes axes such as \"x\", \"xy\" or \"xyz\" (got \"{s}\")")),
                    }
                }
            }
        }
    }
    if let Some(v) = kw.get("sel") {
        let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a vertex selector string such as \"z>0\""))?;
        let sel = marmor_core::selection::VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?;
        let mut mask = vec![0.0; mesh.verts.len()];
        for v in sel.select(mesh) {
            mask[v] = 1.0;
        }
        if !mask.iter().any(|x| *x > 0.0) {
            return Err(format!("{ctx}: sel=\"{s}\" selects no vertices"));
        }
        o.mask = Some(mask);
    }
    let stack = super::multires_ops::stack_of(p, mesh).filter(|st| st.matches(mesh));
    let smooth = stack.as_ref().map(|st| st.smooth_shown());
    let (mut out, rep) = sc::sculpt(mesh, &strokes, &o, smooth.as_deref(), op_id).map_err(|e| format!("{ctx}: {e}"))?;
    // A sculpted multires level stays part of its stack (the edit is folded in by the next
    // multires operation).
    if rep.faces_after == rep.faces_before && out.verts.len() == mesh.verts.len() {
        if let Some(st) = stack {
            out.multires = Some(st);
        }
    }
    p.scene.push_note(if o.brush.writes_layer() {
        let what = match o.brush {
            Brush::Mask => "sculpt_mask: vertices".to_string(),
            Brush::DrawFaceSets => "face_set: faces".to_string(),
            _ => format!("colour layer {}: elements", sc::paint_layer_name(mesh, o.layer.as_deref())),
        };
        format!("sculpt {}: {} dab(s), {what} changed {}", o.brush.name(), rep.dabs, rep.painted)
    } else if o.dyntopo.is_some() || o.brush == Brush::Simplify {
        format!("sculpt {}: {} dab(s), dyntopo: faces {} -> {}", o.brush.name(), rep.dabs, rep.faces_before, rep.faces_after)
    } else {
        format!("sculpt {}: {} dab(s), {} vertices moved, max {:.4}", o.brush.name(), rep.dabs, rep.moved, rep.max_move)
    });
    Ok(out)
}
