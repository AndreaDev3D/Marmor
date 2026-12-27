//! Marmor-Pipe bindings for open-surface parts (parity backlog F4): the `plane` / `circle` /
//! `grid` primitives, the `delete` / `fill` / `extrude_edges` / `bridge` ops, surface variants
//! of `mirror` / `array` / `radial`, and the guard that refuses solid-only ops on surfaces.
//! Engine code lives in `marmor_core::surface`.

use super::{whole_count, Parser, Val};
use marmor_core::math::Vec3;
use marmor_core::selector::FaceSelector;
use marmor_core::surface::{self as fs, EdgeExtrude, FillMode};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Ops whose input must be a closed solid.
fn base_needs_solid(op: &str) -> bool {
    matches!(
        op,
        "add" | "union" | "cut" | "sub" | "diff" | "intersect" | "bevel" | "fillet" | "shell" | "extrude" | "inset"
            | "weld" | "remesh" | "bisect"
    )
}

/// Ops whose operand (first positional or `other=`) must be a closed solid.
fn operand_needs_solid(op: &str) -> bool {
    matches!(op, "add" | "union" | "cut" | "sub" | "diff" | "intersect" | "weld")
}

/// Ops that decide the part kind themselves (they may open or close the part).
fn sets_kind(op: &str) -> bool {
    matches!(op, "solidify" | "thicken" | "fill" | "bridge" | "delete" | "extrude_edges" | "merge" | "merge_by_distance" | "wireframe" | "grid_fill" | "face_from" | "spin" | "mask_extract" | "face_set_extract" | "mask_slice")
}

/// What a solid-only op relies on that an open surface does not have (for the refusal).
fn solid_reason(op: &str) -> Option<&'static str> {
    Some(match op {
        "add" | "union" | "cut" | "sub" | "diff" | "intersect" => "a boolean decides what lies inside each part",
        "weld" => "the smooth union blends the volumes of both parts",
        "shell" => "it hollows out the enclosed volume; thicken(t) gives a surface its thickness",
        "remesh" => "it rebuilds the part from the volume it encloses",
        "bisect" => "it caps the cut with a face across the part's inside",
        _ => return None,
    })
}

/// Refuse a solid-only op on a surface part or with a surface operand, before it runs.
pub(super) fn guard(op: &str, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, line: usize) -> Result<(), String> {
    // remesh(mode="quad") keeps an open surface's boundary.
    let surface_mode = op == "remesh" && kw.get("mode").is_some_and(|m| matches!(m, Val::Str(s) if s == "quad"));
    if mesh.surface && base_needs_solid(op) && !surface_mode {
        let hint = if op == "extrude" { " (extrude_edges(d) extrudes its open edges)" } else { "" };
        let msg = match solid_reason(op) {
            Some(why) => format!("{op}() needs a closed solid ({why}), but this part is an open surface; {}", fs::MAKE_SOLID_HINT),
            None => fs::needs_solid_msg(&format!("{op}()")),
        };
        return Err(format!("line {line}: | {op}(): {msg}{hint}"));
    }
    if operand_needs_solid(op) {
        let open = |v: &Val| matches!(v, Val::Mesh(m) if m.surface);
        if let Some(v) = pos.first().or_else(|| kw.get("other")) {
            if open(v) || matches!(v, Val::List(items) if items.iter().any(open)) {
                return Err(format!(
                    "line {line}: | {op}(): the operand is an open surface and {op}() needs a closed solid; {}",
                    fs::MAKE_SOLID_HINT
                ));
            }
        }
    }
    Ok(())
}

/// After an op: a surface stays a surface through every op that does not set the kind itself
/// (ops that rebuild the mesh would otherwise drop the flag).
pub(super) fn settle(op: &str, was_surface: bool, mut out: PolyMesh) -> PolyMesh {
    if was_surface && !sets_kind(op) {
        fs::mark_surface(&mut out);
    } else if was_surface && !out.surface {
        // Closed into a solid (fill, bridge, thicken, merge ...): single-sided materials again.
        fs::close_materials(&mut out);
    }
    out
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn num(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, keys: &[&str], def: Option<f64>, ctx: &str) -> Result<f64, String> {
    match arg(pos, kw, idx, keys) {
        Some(v) => v.as_num(ctx),
        None => def.ok_or_else(|| format!("{ctx}: missing argument '{}' (pos {idx})", keys[0])),
    }
}

fn loops_arg(v: Option<&Val>, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    match v {
        None => Ok(None),
        Some(Val::List(items)) => items
            .iter()
            .map(|it| whole_count(it.as_num(ctx)?, ctx))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(other) => Ok(Some(vec![whole_count(other.as_num(ctx)?, ctx)?])),
    }
}

/// `plane(sx, sy)`, `circle(r, segs, fill)`, `grid(sx, sy, nx, ny)`.
pub(super) fn primitive(name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let r = match name {
        "plane" => {
            // Blender's Plane: size 2.
            let sx = num(pos, kw, 0, &["sx", "x", "w", "width", "size"], Some(2.0), ctx)?;
            let sy = num(pos, kw, 1, &["sy", "y", "d", "depth"], Some(sx), ctx)?;
            fs::make_plane(sx, sy, op_id)
        }
        "circle" => {
            let r = num(pos, kw, 0, &["r", "radius"], Some(1.0), ctx)?;
            let segs = whole_count(num(pos, kw, 1, &["segs", "segments", "sides"], Some(32.0), ctx)?, ctx)?;
            let fill = match arg(pos, kw, 2, &["fill"]) {
                Some(v) => FillMode::parse(v.as_str(ctx)?)?,
                None => FillMode::Ngon,
            };
            fs::make_circle(r, segs, fill, op_id)
        }
        _ => {
            // Blender's Grid: size 2, 10 x 10 faces.
            let sx = num(pos, kw, 0, &["sx", "x", "w", "width", "size"], Some(2.0), ctx)?;
            let sy = num(pos, kw, 1, &["sy", "y", "d", "depth"], Some(sx), ctx)?;
            let nx = whole_count(num(pos, kw, 2, &["nx"], Some(10.0), ctx)?, ctx)?;
            let ny = whole_count(num(pos, kw, 3, &["ny"], Some(nx as f64), ctx)?, ctx)?;
            fs::make_grid(sx, sy, nx, ny, op_id)
        }
    };
    let mut m = r.map_err(|e| format!("{ctx}: {e}"))?;
    if matches!(kw.get("calc_uvs"), Some(Val::Bool(false))) {
        for f in &mut m.faces {
            f.uvs.clear();
        }
    }
    Ok(m)
}

/// Surface-specific pipe ops. Returns `None` when `op` is not handled here.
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
        "delete" => delete(p, mesh, pos, kw, ctx),
        "fill" => fill(p, mesh, pos, kw, ctx, op_id),
        "extrude_edges" => extrude_edges(p, mesh, pos, kw, ctx, op_id),
        "bridge" => bridge(mesh, pos, kw, ctx, op_id),
        "mirror" if mesh.surface => mirror(mesh, pos, kw, ctx),
        "pattern_linear" | "array" if mesh.surface => array(p, mesh, pos, kw, ctx),
        "pattern_radial" | "radial" if mesh.surface => radial(p, mesh, pos, kw, ctx),
        _ => return None,
    };
    Some(res)
}

fn delete(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let sel_s = arg(pos, kw, 0, &["faces"])
        .ok_or(format!("{ctx}: missing faces selector (e.g. delete(top) or delete(\"z>0.4\"))"))?
        .as_str(ctx)?;
    let sel = FaceSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
    let (out, n) = fs::delete_faces(mesh, &sel).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("delete: removed {n} face(s){}", if out.surface { "; the part is an open surface" } else { "" }));
    Ok(out)
}

fn fill(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let mode = match arg(pos, kw, 0, &["mode"]) {
        Some(v) => FillMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => FillMode::Ngon,
    };
    let sides = whole_count(num(pos, kw, 1, &["sides"], Some(0.0), ctx)?, ctx)?;
    let loops = loops_arg(kw.get("loops"), ctx)?;
    let (out, rep) = fs::fill_holes(mesh, mode, sides, loops.as_deref(), op_id).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(if rep.open_loops == 0 {
        format!("fill: closed {} loop(s); no boundary left, the part is a solid again", rep.filled)
    } else {
        format!("fill: closed {} loop(s); {} open loop(s) left, the part stays a surface", rep.filled, rep.open_loops)
    });
    Ok(out)
}

fn extrude_edges(
    p: &mut Parser,
    mesh: &PolyMesh,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let how = match arg(pos, kw, 0, &["d", "dist", "offset"]) {
        Some(Val::Num(d)) => EdgeExtrude::Outward(*d),
        Some(v @ Val::List(_)) => EdgeExtrude::Offset(v.as_vec3(ctx)?),
        Some(_) => return Err(format!("{ctx}: d must be a distance (outward in the surface) or an offset (dx,dy,dz)")),
        None => return Err(format!("{ctx}: missing d: a distance (outward in the surface) or an offset (dx,dy,dz)")),
    };
    let loops = loops_arg(kw.get("loops"), ctx)?;
    let (out, n) = fs::extrude_edges(mesh, how, loops.as_deref(), op_id).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("extrude_edges: extruded {n} boundary loop(s)"));
    Ok(out)
}

fn bridge(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let other = match arg(pos, kw, 0, &["other"]) {
        Some(v) => Some(v.as_mesh(ctx)?),
        None => None,
    };
    let pick = match kw.get("loops") {
        None => None,
        Some(v) => match loops_arg(Some(v), ctx)?.as_deref() {
            Some([i, j]) => Some((*i, *j)),
            _ => return Err(format!("{ctx}: loops must be a pair of loop indices, e.g. loops=(0, 2)")),
        },
    };
    let cuts = whole_count(num(&[], kw, 0, &["cuts"], Some(0.0), ctx)?, ctx)?;
    fs::bridge_loops(mesh, other.as_ref(), pick, cuts, op_id).map_err(|e| format!("{ctx}: {e}"))
}

fn axis_arg(v: Option<&Val>, def: char, ctx: &str) -> Result<char, String> {
    match v {
        Some(v) => Ok(v.as_str(ctx)?.chars().next().unwrap_or(def)),
        None => Ok(def),
    }
}

fn mirror(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let ax = axis_arg(Some(arg(pos, kw, 0, &["axis"]).ok_or(format!("{ctx}: missing axis"))?), 'x', ctx)?;
    let merge = arg(pos, kw, 1, &["union"]).map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    fs::mirror_surface(mesh, ax, merge).map_err(|e| format!("{ctx}: {e}"))
}

fn array(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let cnt = whole_count(num(pos, kw, 0, &["count", "n"], None, ctx)?, ctx)?;
    let step: Vec3 = arg(pos, kw, 1, &["step"]).ok_or(format!("{ctx}: missing step (dx,dy,dz)"))?.as_vec3(ctx)?;
    let merge = arg(pos, kw, 2, &["union"]).map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    fs::array_linear_surface(mesh, cnt, step, merge, p.scene.max_faces_per_part).map_err(|e| format!("{ctx}: {e}"))
}

fn radial(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let cnt = whole_count(num(pos, kw, 0, &["count", "n"], None, ctx)?, ctx)?;
    let (pos_r, pos_u) = match pos.get(1) {
        Some(Val::Bool(_)) => (None, pos.get(1)),
        Some(_) => (pos.get(1), pos.get(2)),
        None => (None, None),
    };
    let radius = kw.get("r").or_else(|| kw.get("radius")).or(pos_r).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let axis = axis_arg(kw.get("axis"), 'z', ctx)?;
    let merge = kw.get("union").or(pos_u).map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    fs::array_radial_surface(mesh, cnt, radius, axis, merge, p.scene.max_faces_per_part).map_err(|e| format!("{ctx}: {e}"))
}
