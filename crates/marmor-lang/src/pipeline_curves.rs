//! Marmor-Pipe bindings for curves (parity backlog C1-C7): Bezier splines with handles, curve
//! primitives and path operations, several splines per curve, and paths piped through
//! `move` / `rot` / `scale`. Engine code lives in `marmor_core::path`.
//!
//! A path is a list of points, `(x, y, z)` or `(x, y)`; a 2D path stays 2D through every path
//! function, so it can go straight into `extrude2d` or a `sweep` profile. A closed path repeats
//! its first point at the end. A list of paths is a curve with several splines.

use marmor_core::fmath::Fmath;
use super::{whole_count, ArgNames, Parser, Val};
use marmor_core::boolean::BoolOp;
use marmor_core::curve_geom::{self as cg, Along, CurveShape, TubeFill};
use marmor_core::math::Vec3;
use marmor_core::mesh_curve;
use marmor_core::nurbs;
use marmor_core::font;
use marmor_core::metaball;
use marmor_core::path::{self as fp, BezierKnot, HandleType};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Script functions defined here.
pub(super) const CALLS: &[&str] = &[
    "spline", "circle_path", "arc_path", "spiral_path", "star_path", "rect_path", "resample", "trim", "reverse",
    "subdivide_path", "smooth_path", "fillet_path", "offset_path", "join_paths", "path_length", "pick", "ribbon", "boundary_paths", "section_path", "edge_path", "nurbs_circle", "nurbs_sphere", "nurbs_torus",
    "nurbs_cylinder", "metaball", "text_path", "surface_trim",
];

/// Path operations that also work as pipe ops on a path (`circle_path(1) | fillet_path(0.2)`),
/// together with `move`, `rot` and `scale`.
pub(super) const PATH_PIPE_OPS: &[&str] =
    &["resample", "trim", "reverse", "subdivide_path", "smooth_path", "fillet_path", "offset_path"];

pub(super) fn max_positional(name: &str) -> Option<usize> {
    Some(match name {
        "spline" => 3,
        "circle_path" => 2,
        "arc_path" => 4,
        "spiral_path" => 5,
        "star_path" => 3,
        "rect_path" => 4,
        "resample" => 2,
        "trim" => 3,
        "reverse" | "path_length" => 1,
        "subdivide_path" => 2,
        "smooth_path" => 3,
        "fillet_path" => 3,
        "offset_path" => 2,
        "join_paths" => 64,
        "pick" => 2,
        "ribbon" => 2,
        "surface_trim" => 3,
        "boundary_paths" => 1,
        "metaball" => 3,
        "text_path" => 2,
        "nurbs_circle" | "nurbs_sphere" => 2,
        "nurbs_torus" | "nurbs_cylinder" => 3,
        "section_path" | "edge_path" => 2,
        _ => return None,
    })
}

pub(super) fn allowed_kwargs(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "spline" => &["knots", "points", "pts", "cyclic", "closed", "segs", "segments", "resolution"],
        "circle_path" => &["r", "radius", "segs", "segments"],
        "arc_path" => &["r", "radius", "start", "end", "segs", "segments"],
        "spiral_path" => &["r0", "r1", "turns", "h", "height", "segs", "segments"],
        "star_path" => &["n", "points", "r_out", "r1", "r_in", "r2"],
        "rect_path" => &["sx", "w", "width", "sy", "d", "depth", "r", "radius", "segs", "segments"],
        "resample" => &["path", "n", "count", "length"],
        "trim" => &["path", "start", "end"],
        "reverse" => &["path"],
        "subdivide_path" => &["path", "n", "cuts"],
        "smooth_path" => &["path", "factor", "iterations", "repeat"],
        "fillet_path" => &["path", "r", "radius", "segs", "segments"],
        "offset_path" => &["path", "d", "dist", "offset"],
        "join_paths" => &["paths"],
        "path_length" => &["path"],
        "pick" => &["list", "i", "index"],
        "boundary_paths" => &["part"],
        "surface_trim" => &["host", "path", "profile", "dir", "limit", "tolerance", "step", "max_triangles", "closed", "sections"],
        "metaball" => &["elements", "elems", "balls", "threshold", "resolution", "res", "cell", "rot", "rotate", "at", "center", "z0"],
        "text_path" => &[
            "text", "size", "h", "height", "font", "spacing", "align", "line_spacing", "kerning", "resolution", "word_spacing", "align_y",
            "offset_x", "offset_y", "shear", "box", "boxes", "overflow", "underline", "underline_position", "underline_height",
            "small_caps", "small_caps_scale", "bold", "italic", "bold_font", "italic_font", "bold_italic_font", "path",
        ],
        "nurbs_circle" => &["r", "radius", "segs", "segments"],
        "nurbs_sphere" => &["r", "radius", "segs", "segments", "rot", "rotate", "at", "center", "z0"],
        "nurbs_torus" => &["R", "major", "r1", "r", "minor", "r2", "segs", "segments", "rot", "rotate", "at", "center", "z0"],
        "nurbs_cylinder" => &["r", "radius", "h", "height", "segs", "segments", "rot", "rotate", "at", "center", "z0"],
        "section_path" => &["part", "z", "offset", "normal"],
        "edge_path" => &["part", "edges", "sel"],
        "ribbon" => &[
            "path", "points", "pts", "w", "width", "profile", "r", "radius", "taper", "tilt", "twist", "closed", "corners", "rot",
            "rotate", "at", "center", "z0", "calc_uvs",
        ],
        _ => return None,
    })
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

fn flag(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, keys: &[&str], ctx: &str) -> Result<bool, String> {
    arg(pos, kw, idx, keys).map(|v| v.as_bool(ctx)).transpose().map(|b| b.unwrap_or(false))
}

// ---------------------------------------------------------------------------------------------
// Path values
// ---------------------------------------------------------------------------------------------

/// A point `(x, y, z)` or `(x, y)`; the flag says whether it was 2D.
fn point(v: &Val, ctx: &str) -> Result<(Vec3, bool), String> {
    match v {
        Val::List(c) if c.len() == 3 && c.iter().all(|x| matches!(x, Val::Num(_))) => {
            Ok((Vec3::new(c[0].as_num(ctx)?, c[1].as_num(ctx)?, c[2].as_num(ctx)?), false))
        }
        Val::List(c) if c.len() == 2 && c.iter().all(|x| matches!(x, Val::Num(_))) => {
            Ok((Vec3::new(c[0].as_num(ctx)?, c[1].as_num(ctx)?, 0.0), true))
        }
        _ => Err(format!("{ctx}: expected a point (x, y, z) or (x, y)")),
    }
}

fn is_point(v: &Val) -> bool {
    matches!(v, Val::List(c) if (c.len() == 2 || c.len() == 3) && c.iter().all(|x| matches!(x, Val::Num(_))))
}

/// True for a list of paths (a list whose items are lists of points).
pub(super) fn is_path_list(v: &Val) -> bool {
    match v {
        Val::List(items) => !items.is_empty() && items.iter().all(|it| matches!(it, Val::List(ps) if !ps.is_empty() && ps.iter().all(is_point))),
        _ => false,
    }
}

/// A path (list of points); 2D when every point is 2D.
pub(super) fn path(v: &Val, ctx: &str) -> Result<(Vec<Vec3>, bool), String> {
    match v {
        Val::List(items) if !items.is_empty() && items.iter().all(is_point) => {
            let mut pts = Vec::with_capacity(items.len());
            let mut all2d = true;
            for it in items {
                let (p, d2) = point(it, ctx)?;
                all2d &= d2;
                pts.push(p);
            }
            Ok((pts, all2d))
        }
        _ => Err(format!("{ctx}: expected a path: a list of points [(x,y,z), ...] or [(x,y), ...]")),
    }
}

pub(super) fn path_val(pts: &[Vec3], d2: bool) -> Val {
    Val::List(
        pts.iter()
            .map(|p| {
                if d2 {
                    Val::List(vec![Val::Num(p.x), Val::Num(p.y)])
                } else {
                    Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)])
                }
            })
            .collect(),
    )
}

// ---------------------------------------------------------------------------------------------
// C1: spline()
// ---------------------------------------------------------------------------------------------

/// One knot: `p` (automatic handles), `(p, "type")`, `(p, left, right)` (free handles) or
/// `(p, left, right, "type")` / `(p, left, right, "left type", "right type")`.
fn knot(v: &Val, i: usize, ctx: &str) -> Result<(BezierKnot, bool), String> {
    if is_point(v) {
        let (p, d2) = point(v, ctx)?;
        return Ok((BezierKnot::auto(p), d2));
    }
    let bad = || {
        format!(
            "{ctx}: knot {i} must be a point, (p, \"auto\"|\"vector\"), (p, left, right) or (p, left, right, \"aligned\"|\"free\"|\"auto\"|\"vector\")"
        )
    };
    let Val::List(items) = v else { return Err(bad()) };
    let Some(first) = items.first() else { return Err(bad()) };
    let (p, mut d2) = point(first, ctx).map_err(|_| bad())?;
    let rest = &items[1..];
    let types = |vals: &[Val]| -> Result<Option<(HandleType, HandleType)>, String> {
        match vals {
            [] => Ok(None),
            [Val::Str(a)] => {
                let t = HandleType::parse(a).map_err(|e| format!("{ctx}: knot {i}: {e}"))?;
                Ok(Some((t, t)))
            }
            [Val::Str(a), Val::Str(b)] => Ok(Some((
                HandleType::parse(a).map_err(|e| format!("{ctx}: knot {i}: {e}"))?,
                HandleType::parse(b).map_err(|e| format!("{ctx}: knot {i}: {e}"))?,
            ))),
            _ => Err(bad()),
        }
    };
    if matches!(rest.first(), Some(Val::Str(_))) {
        let (lt, rt) = types(rest)?.ok_or_else(bad)?;
        return Ok((BezierKnot { p, left: None, right: None, left_type: lt, right_type: rt }, d2));
    }
    if rest.len() < 2 {
        return Err(bad());
    }
    let (l, l2) = point(&rest[0], ctx).map_err(|_| bad())?;
    let (r, r2) = point(&rest[1], ctx).map_err(|_| bad())?;
    d2 &= l2 && r2;
    let (lt, rt) = types(&rest[2..])?.unwrap_or((HandleType::Free, HandleType::Free));
    Ok((BezierKnot { p, left: Some(l), right: Some(r), left_type: lt, right_type: rt }, d2))
}

fn spline(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let knots_v = arg(pos, kw, 0, &["knots", "points", "pts"]).ok_or(format!("{ctx}: missing knots [p0, p1, ...]"))?;
    let Val::List(items) = knots_v else {
        return Err(format!("{ctx}: knots must be a list [p0, (p1, left, right), ...]"));
    };
    if items.len() > 4096 {
        return Err(format!("{ctx}: too many knots ({} > 4096)", items.len()));
    }
    let mut knots = Vec::with_capacity(items.len());
    let mut all2d = true;
    for (i, it) in items.iter().enumerate() {
        let (k, d2) = knot(it, i, ctx)?;
        all2d &= d2;
        knots.push(k);
    }
    let cyclic = flag(pos, kw, 1, &["cyclic", "closed"], ctx)?;
    let res = whole_count(num(pos, kw, 2, &["segs", "segments", "resolution"], Some(12.0), ctx)?, ctx)?;
    super::warn_if_clamped(p.scene, "spline", "segs", res, 1, 1024);
    let pts = fp::eval_bezier_spline(&knots, cyclic, res).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(path_val(&pts, all2d))
}

// ---------------------------------------------------------------------------------------------
// Several splines in one curve: tube / sweep over a list of paths
// ---------------------------------------------------------------------------------------------

/// Combine the solids made from each spline: disjoint ones are kept side by side, touching or
/// overlapping ones are joined with a union.
fn combine(parts: Vec<PolyMesh>, op_id: u32, ctx: &str) -> Result<PolyMesh, String> {
    let mut out = PolyMesh::new();
    let mut boxes = Vec::new();
    for m in parts {
        let bb = m.aabb();
        if out.faces.is_empty() {
            out = m;
        } else if m.surface || !boxes.iter().any(|b: &marmor_core::math::Aabb| b.overlaps(&bb, 1e-9)) {
            out.append_mesh(&m);
        } else {
            out = marmor_core::gen_uvs::boolean_keep_uvs(&out, &m, BoolOp::Union, op_id).map_err(|e| format!("{ctx}: {e}"))?;
        }
        boxes.push(bb);
    }
    Ok(out)
}

/// `tube(paths)` / `sweep(profile, paths)` with a list of paths: one solid per spline, combined.
/// A 2D path is lifted to z = 0. Returns `None` when the call is not a multi-spline call.
fn multi_spline(
    p: &mut Parser,
    name: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    names: &ArgNames,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    let (slot_kw, slot_pos): (&[&str], usize) = match name {
        "tube" => (&["points", "pts"], 0),
        "sweep" => (&["path"], 1),
        _ => return None,
    };
    let key = slot_kw.iter().find(|k| kw.contains_key(**k)).copied();
    let v = match key {
        Some(k) => kw.get(k)?,
        None => pos.get(slot_pos)?,
    };
    let lift = |v: &Val| -> Result<Val, String> {
        let (pts, _) = path(v, ctx)?;
        Ok(path_val(&pts, false))
    };
    let with_path = |pv: Val| {
        let (mut pos2, mut kw2) = (pos.to_vec(), kw.clone());
        match key {
            Some(k) => {
                kw2.insert(k.to_string(), pv);
            }
            None => pos2[slot_pos] = pv,
        }
        (pos2, kw2)
    };
    if is_path_list(v) {
        let Val::List(paths) = v else { return None };
        let mut run = || -> Result<Val, String> {
            let mut parts = Vec::with_capacity(paths.len());
            for pv in paths {
                let (pos2, kw2) = with_path(lift(pv)?);
                match p.eval_call_inner(name, pos2, kw2, names, line)? {
                    Val::Mesh(m) => parts.push(m),
                    _ => return Err(format!("{ctx}: expected a solid per spline")),
                }
            }
            let op_id = p.scene.next_op();
            combine(parts, op_id, ctx).map(Val::Mesh)
        };
        return Some(run());
    }
    let Ok((pts, d2)) = path(v, ctx) else { return None };
    // A sweep along a path that ends on its start point is a closed sweep.
    if name == "sweep" && fp::is_closed(&pts) {
        let (pos2, mut kw2) = with_path(path_val(&pts[..pts.len() - 1], false));
        kw2.entry("closed".into()).or_insert(Val::Bool(true));
        return Some(p.eval_call_inner(name, pos2, kw2, names, line));
    }
    // A 2D path: lift to z = 0 and run the normal call.
    if d2 {
        let (pos2, kw2) = with_path(path_val(&pts, false));
        return Some(p.eval_call_inner(name, pos2, kw2, names, line));
    }
    None
}

/// A closed outline in the XY plane: z dropped, the repeated closing point removed.
fn loop_xy(pts: &[Vec3]) -> Vec<(f64, f64)> {
    let n = if fp::is_closed(pts) { pts.len() - 1 } else { pts.len() };
    pts[..n].iter().map(|p| (p.x, p.y)).collect()
}

fn xy_val(pts: &[(f64, f64)]) -> Val {
    Val::List(pts.iter().map(|&(x, y)| Val::List(vec![Val::Num(x), Val::Num(y)])).collect())
}

fn inside(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let n = poly.len();
    let mut c = false;
    let mut j = n - 1;
    for i in 0..n {
        let ((xi, yi), (xj, yj)) = (poly[i], poly[j]);
        if (yi > p.1) != (yj > p.1) && p.0 < (xj - xi) * (p.1 - yi) / (yj - yi) + xi {
            c = !c;
        }
        j = i;
    }
    c
}

/// `extrude2d(paths, z0, z1)` with several closed splines fills them like a Blender 2D curve:
/// loops nested an odd number of times are holes of the loop around them. A single path may be
/// 3D (z dropped) or end on its start point (the repeated point is dropped). `None` = a plain
/// 2D outline, handled by the normal call.
fn extrude2d(
    p: &mut Parser,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    names: &ArgNames,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    let key = ["points", "pts"].into_iter().find(|k| kw.contains_key(*k));
    let v = match key {
        Some(k) => kw.get(k)?,
        None => pos.first()?,
    };
    let rest_pos: Vec<Val> = if key.is_some() { pos.to_vec() } else { pos.get(1..).unwrap_or(&[]).to_vec() };
    let mut kw_rest = kw.clone();
    if let Some(k) = key {
        kw_rest.remove(k);
    }
    let call = |p: &mut Parser, outer: &[(f64, f64)], holes: Option<Val>| -> Result<PolyMesh, String> {
        let mut pos2 = vec![xy_val(outer)];
        pos2.extend(rest_pos.iter().cloned());
        let mut kw2 = kw_rest.clone();
        if let Some(h) = holes {
            kw2.insert("holes".into(), h);
        }
        p.eval_call_inner("extrude2d", pos2, kw2, names, line)?.as_mesh(ctx)
    };
    if is_path_list(v) {
        let Val::List(items) = v else { return None };
        let run = |p: &mut Parser| -> Result<Val, String> {
            if kw.contains_key("holes") {
                return Err(format!("{ctx}: give either a list of loops (holes found by nesting) or holes=, not both"));
            }
            let mut loops = Vec::with_capacity(items.len());
            for it in items {
                let l = loop_xy(&path(it, ctx)?.0);
                if l.len() < 3 {
                    return Err(format!("{ctx}: every loop needs at least 3 points"));
                }
                loops.push(l);
            }
            let depth: Vec<usize> = (0..loops.len())
                .map(|i| (0..loops.len()).filter(|&j| j != i && inside(loops[i][0], &loops[j])).count())
                .collect();
            let mut parts = Vec::new();
            for (i, outer) in loops.iter().enumerate().filter(|(i, _)| depth[*i] % 2 == 0) {
                // Holes: loops one level deeper whose smallest enclosing even loop is this one.
                let holes: Vec<Val> = (0..loops.len())
                    .filter(|&h| depth[h] == depth[i] + 1 && inside(loops[h][0], outer))
                    .map(|h| xy_val(&loops[h]))
                    .collect();
                let holes = (!holes.is_empty()).then_some(Val::List(holes));
                parts.push(call(p, outer, holes)?);
            }
            let op_id = p.scene.next_op();
            combine(parts, op_id, ctx).map(Val::Mesh)
        };
        return Some(run(p));
    }
    let (pts, d2) = path(v, ctx).ok()?;
    if d2 && !fp::is_closed(&pts) {
        return None;
    }
    let outer = loop_xy(&pts);
    let holes = kw.get("holes").cloned();
    Some(call(p, &outer, holes).map(Val::Mesh))
}

// ---------------------------------------------------------------------------------------------
// C3: curve primitives and path operations
// ---------------------------------------------------------------------------------------------

fn count(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, keys: &[&str], def: f64, ctx: &str) -> Result<usize, String> {
    whole_count(num(pos, kw, idx, keys, Some(def), ctx)?, ctx)
}

fn primitive(name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let n = |idx, keys: &[&str], def| num(pos, kw, idx, keys, def, ctx);
    let pts = match name {
        "circle_path" => fp::circle_path(n(0, &["r", "radius"], None)?, count(pos, kw, 1, &["segs", "segments"], 32.0, ctx)?),
        "arc_path" => fp::arc_path(
            n(0, &["r", "radius"], None)?,
            n(1, &["start"], Some(0.0))?,
            n(2, &["end"], Some(90.0))?,
            count(pos, kw, 3, &["segs", "segments"], 16.0, ctx)?,
        ),
        "spiral_path" => {
            let r0 = n(0, &["r0"], None)?;
            fp::spiral_path(
                r0,
                n(1, &["r1"], Some(r0))?,
                n(2, &["turns"], Some(1.0))?,
                n(3, &["h", "height"], Some(0.0))?,
                count(pos, kw, 4, &["segs", "segments"], 32.0, ctx)?,
            )
        }
        "star_path" => {
            let r_out = n(1, &["r_out", "r1"], Some(1.0))?;
            fp::star_path(count(pos, kw, 0, &["n", "points"], 5.0, ctx)?, r_out, n(2, &["r_in", "r2"], Some(0.4 * r_out))?)
        }
        _ => {
            let sx = n(0, &["sx", "w", "width"], None)?;
            fp::rect_path(
                sx,
                n(1, &["sy", "d", "depth"], Some(sx))?,
                n(2, &["r", "radius"], Some(0.0))?,
                count(pos, kw, 3, &["segs", "segments"], 4.0, ctx)?,
            )
        }
    };
    Ok(path_val(&pts.map_err(|e| format!("{ctx}: {e}"))?, name != "spiral_path"))
}

/// A path-to-path transform.
type PathMap<'a> = dyn FnMut(&[Vec3]) -> Result<Vec<Vec3>, String> + 'a;

/// Apply `f` to one path or to every path of a list (keeping 2D paths 2D).
fn map_paths(v: &Val, ctx: &str, f: &mut PathMap<'_>) -> Result<Val, String> {
    if is_path_list(v) {
        let Val::List(items) = v else { return Err(format!("{ctx}: expected a list of paths")) };
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            out.push(map_paths(it, ctx, f)?);
        }
        return Ok(Val::List(out));
    }
    let (pts, d2) = path(v, ctx)?;
    Ok(path_val(&f(&pts).map_err(|e| format!("{ctx}: {e}"))?, d2))
}

fn path_op(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let pv = arg(pos, kw, 0, &["path"]).ok_or(format!("{ctx}: missing path"))?;
    let n = |idx, keys: &[&str], def| num(pos, kw, idx, keys, def, ctx);
    match name {
        "resample" => {
            if let Some(len) = kw.get("length") {
                let d = len.as_num(ctx)?;
                return map_paths(pv, ctx, &mut |pts| fp::resample_length(pts, d));
            }
            let c = whole_count(n(1, &["n", "count"], None)?, ctx)?;
            map_paths(pv, ctx, &mut |pts| fp::resample(pts, c))
        }
        "trim" => {
            let (s, e) = (n(1, &["start"], Some(0.0))?, n(2, &["end"], Some(1.0))?);
            map_paths(pv, ctx, &mut |pts| fp::trim(pts, s, e))
        }
        "reverse" => map_paths(pv, ctx, &mut |pts| Ok(fp::reverse(pts))),
        "subdivide_path" => {
            let c = whole_count(n(1, &["n", "cuts"], Some(1.0))?, ctx)?;
            map_paths(pv, ctx, &mut |pts| fp::subdivide_path(pts, c))
        }
        "smooth_path" => {
            let f = n(1, &["factor"], Some(0.5))?;
            let it = whole_count(n(2, &["iterations", "repeat"], Some(1.0))?, ctx)?;
            map_paths(pv, ctx, &mut |pts| fp::smooth_path(pts, f, it))
        }
        "fillet_path" => {
            let r = n(1, &["r", "radius"], None)?;
            let segs = whole_count(n(2, &["segs", "segments"], Some(4.0))?, ctx)?;
            let mut reduced = 0;
            let out = map_paths(pv, ctx, &mut |pts| {
                let (o, k) = fp::fillet_path(pts, r, segs)?;
                reduced += k;
                Ok(o)
            })?;
            if reduced > 0 {
                p.scene.push_warning(format!(
                    "{ctx}: {reduced} corner(s) had segments too short for r={r} and got the largest radius that fits"
                ));
            }
            Ok(out)
        }
        _ => {
            let d = n(1, &["d", "dist", "offset"], None)?;
            map_paths(pv, ctx, &mut |pts| fp::offset_path(pts, d))
        }
    }
}

/// `join_paths(a, b, ...)` or `join_paths([a, b, ...])`.
fn join(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let items: Vec<&Val> = match (kw.get("paths"), pos) {
        (Some(v), _) | (None, [v]) if is_path_list(v) => match v {
            Val::List(items) => items.iter().collect(),
            _ => Vec::new(),
        },
        (None, items) => items.iter().collect(),
        (Some(_), _) => return Err(format!("{ctx}: paths must be a list of paths")),
    };
    let mut paths = Vec::with_capacity(items.len());
    let mut all2d = true;
    for it in items {
        let (pts, d2) = path(it, ctx)?;
        all2d &= d2;
        paths.push(pts);
    }
    let out = fp::join_paths(&paths).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(path_val(&out, all2d))
}

fn length(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let v = arg(pos, kw, 0, &["path"]).ok_or(format!("{ctx}: missing path"))?;
    let total = if is_path_list(v) {
        let Val::List(items) = v else { return Err(format!("{ctx}: expected a list of paths")) };
        items.iter().map(|it| path(it, ctx).map(|(p, _)| fp::path_length(&p))).sum::<Result<f64, String>>()?
    } else {
        fp::path_length(&path(v, ctx)?.0)
    };
    Ok(Val::Num(total))
}

/// `pick(list, i)`: item `i` of a list (a path of a curve, a point of a path); negative from the end.
fn pick(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let Some(Val::List(items)) = arg(pos, kw, 0, &["list"]) else {
        return Err(format!("{ctx}: first argument must be a list"));
    };
    let i = num(pos, kw, 1, &["i", "index"], None, ctx)?;
    if !i.is_finite() || i.fract() != 0.0 {
        return Err(format!("{ctx}: index must be a whole number (got {i})"));
    }
    let len = items.len() as f64;
    let k = if i < 0.0 { len + i } else { i };
    if k < 0.0 || k >= len {
        return Err(format!("{ctx}: index {i} is out of range for a list of {} item(s)", items.len()));
    }
    Ok(items[k as usize].clone())
}

/// `path | op(...)`: path ops and `move` / `rot` / `scale` on a path or a list of paths. `None`
/// when `cur` is not a path (the normal mesh pipe handles it).
pub(super) fn pipe(
    p: &mut Parser,
    cur: &Val,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    line: usize,
) -> Option<Result<Val, String>> {
    if !(is_path_list(cur) || path(cur, "").is_ok()) {
        return None;
    }
    let ctx = format!("line {line}: | {op}()");
    let res = match op {
        "move" | "translate" | "rot" | "rotate" | "scale" => transform(op, cur, pos, kw, &ctx),
        _ if PATH_PIPE_OPS.contains(&op) => {
            let mut pos2 = vec![cur.clone()];
            pos2.extend(pos.iter().cloned());
            let ctx = format!("line {line}: {op}()");
            if let Err(e) = super::check_allowed_kwargs(kw, allowed_kwargs(op).unwrap_or(&[]), &ctx) {
                return Some(Err(e));
            }
            path_op(p, op, &pos2, kw, &ctx)
        }
        _ => Err(format!(
            "{ctx}: the value piped in is a path; on paths the pipe takes move, rot, scale, {}",
            PATH_PIPE_OPS.join(", ")
        )),
    };
    Some(res)
}

/// `move(x, y, z)`, `rot(rx, ry, rz)` (degrees, as for parts), `scale(s)` / `scale(sx, sy, sz)`.
fn transform(op: &str, cur: &Val, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    if !kw.is_empty() {
        return Err(format!("{ctx}: takes positional arguments only"));
    }
    let nums = |def: f64| -> Result<[f64; 3], String> {
        if let [one @ Val::List(_)] = pos {
            let v = one.as_vec3(ctx)?;
            return Ok([v.x, v.y, v.z]);
        }
        let mut out = [def; 3];
        for (i, v) in pos.iter().take(3).enumerate() {
            out[i] = v.as_num(ctx)?;
        }
        Ok(out)
    };
    let f: Box<dyn Fn(Vec3) -> Vec3> = match op {
        "move" | "translate" => {
            let [x, y, z] = nums(0.0)?;
            Box::new(move |p| p + Vec3::new(x, y, z))
        }
        "rot" | "rotate" => {
            let [x, y, z] = nums(0.0)?;
            let m = Vec3::euler_xyz_deg_matrix(x, y, z);
            Box::new(move |p| p.mul_mat3(&m))
        }
        _ => {
            let sx = pos.first().ok_or(format!("{ctx}: missing scale"))?.as_num(ctx)?;
            let sy = pos.get(1).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(sx);
            let sz = pos.get(2).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(sy);
            if ![sx, sy, sz].iter().all(|s| s.is_finite() && s.abs() > 1e-12) {
                return Err(format!("{ctx}: scale requires non-zero finite factors"));
            }
            Box::new(move |p| Vec3::new(p.x * sx, p.y * sy, p.z * sz))
        }
    };
    // A 2D path stays 2D only while the transform keeps it in the XY plane.
    let keeps_flat = match op {
        "move" | "translate" => nums(0.0)?[2] == 0.0,
        "rot" | "rotate" => {
            let [x, y, _] = nums(0.0)?;
            x == 0.0 && y == 0.0
        }
        _ => true,
    };
    map_paths_flat(cur, ctx, keeps_flat, &|pts| pts.iter().map(|&q| f(q)).collect())
}

fn map_paths_flat(v: &Val, ctx: &str, keep_2d: bool, f: &dyn Fn(&[Vec3]) -> Vec<Vec3>) -> Result<Val, String> {
    if is_path_list(v) {
        let Val::List(items) = v else { return Err(format!("{ctx}: expected a list of paths")) };
        return items.iter().map(|it| map_paths_flat(it, ctx, keep_2d, f)).collect::<Result<Vec<_>, _>>().map(Val::List);
    }
    let (pts, d2) = path(v, ctx)?;
    Ok(path_val(&f(&pts), d2 && keep_2d))
}

// ---------------------------------------------------------------------------------------------
// C2: curve geometry (radius per point, taper, tilt, fill, ribbons)
// ---------------------------------------------------------------------------------------------

/// A value along a path: a number, a list of numbers (one per path point when the counts match,
/// otherwise spread evenly over the length) or a list of `(t, value)` pairs.
fn along(v: &Val, n_points: usize, what: &str, ctx: &str) -> Result<Along, String> {
    match v {
        Val::Num(x) => Ok(Along::Const(*x)),
        Val::List(items) if !items.is_empty() && items.iter().all(|it| matches!(it, Val::Num(_))) => {
            let vals: Vec<f64> = items.iter().map(|it| it.as_num(ctx)).collect::<Result<_, _>>()?;
            Ok(if vals.len() == n_points { Along::PerPoint(vals) } else { Along::even(&vals) })
        }
        Val::List(items) if !items.is_empty() => {
            let mut pairs = Vec::with_capacity(items.len());
            for it in items {
                match it {
                    Val::List(p) if p.len() == 2 => pairs.push((p[0].as_num(ctx)?, p[1].as_num(ctx)?)),
                    _ => return Err(format!("{ctx}: {what} must be a number, a list of numbers or a list of (t, value) pairs")),
                }
            }
            Ok(Along::Curve(pairs))
        }
        _ => Err(format!("{ctx}: {what} must be a number, a list of numbers or a list of (t, value) pairs")),
    }
}

/// Path argument, with a repeated closing point removed (`closed` comes back true then) and any
/// per-point values trimmed to match.
fn shaped_path(v: &Val, kw_closed: bool, ctx: &str) -> Result<(Vec<Vec3>, bool, usize), String> {
    let (pts, _) = path(v, ctx)?;
    let n_given = pts.len();
    if fp::is_closed(&pts) {
        return Ok((pts[..pts.len() - 1].to_vec(), true, n_given));
    }
    Ok((pts, kw_closed, n_given))
}

/// Drop the value of the repeated closing point from a per-point list.
fn fit_per_point(a: Along, n_given: usize, n: usize) -> Along {
    match a {
        Along::PerPoint(mut v) if v.len() == n_given && n_given == n + 1 => {
            v.pop();
            Along::PerPoint(v)
        }
        other => other,
    }
}

fn shape_from(kw: &HashMap<String, Val>, radius: Along, n_given: usize, n: usize, ctx: &str) -> Result<CurveShape, String> {
    let mut shape = CurveShape { radius: fit_per_point(radius, n_given, n), ..CurveShape::default() };
    if let Some(t) = kw.get("taper") {
        shape.taper = fit_per_point(along(t, n_given, "taper", ctx)?, n_given, n);
    }
    if let Some(t) = kw.get("tilt") {
        shape.tilt_deg = fit_per_point(along(t, n_given, "tilt", ctx)?, n_given, n);
    }
    if let Some(t) = kw.get("twist").or_else(|| kw.get("twist_deg")) {
        shape.twist_deg = t.as_num(ctx)?;
    }
    if let Some(c) = kw.get("corners") {
        shape.corners = cg::Corners::parse(c.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    Ok(shape)
}

/// `tube(path | bezier=[...] | nurbs=[...], r, bevel_resolution=k, fill=, extrude=, fill_caps=true,
/// tilt=, taper=, resolution_u=12, degree=, knots=, weights=)`: a bevelled curve with Blender's rules (see
/// [`cg::make_tube_blender`]).
fn blender_tube(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let res = whole_count(kw.get("bevel_resolution").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(4.0), ctx)?;
    if kw.contains_key("bezier") && kw.contains_key("nurbs") {
        return Err(format!("{ctx}: give bezier=[...] or nurbs=[...], not both"));
    }
    let (points, cyclic, end_dirs) = match kw.get("bezier") {
        Some(v) => {
            if arg(pos, kw, 0, &["points", "pts"]).is_some() {
                return Err(format!("{ctx}: give either the path or bezier=[...]"));
            }
            let ctrl = v.as_vec3_list(ctx)?;
            if ctrl.len() < 4 || (ctrl.len() - 1) % 3 != 0 || ctrl.len() > 3 * 256 + 1 {
                return Err(format!("{ctx}: bezier= takes p0, h0, h1, p1, h1', h2, p2, ...: 3k+1 points (got {})", ctrl.len()));
            }
            let ru = whole_count(kw.get("resolution_u").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(12.0), ctx)?;
            if !(1..=1024).contains(&ru) {
                return Err(format!("{ctx}: resolution_u must be 1..=1024 (got {ru})"));
            }
            let k = (ctrl.len() - 1) / 3;
            let mut pts = Vec::with_capacity(k * ru + 1);
            for s in 0..k {
                let [a, b, c, d] = [ctrl[3 * s], ctrl[3 * s + 1], ctrl[3 * s + 2], ctrl[3 * s + 3]];
                for i in 0..ru {
                    let t = i as f64 / ru as f64;
                    let u = 1.0 - t;
                    pts.push(a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t));
                }
            }
            let n = ctrl.len();
            pts.push(ctrl[n - 1]);
            (pts, false, Some((ctrl[1] - ctrl[0], ctrl[n - 1] - ctrl[n - 2])))
        }
        None if kw.contains_key("nurbs") => {
            if arg(pos, kw, 0, &["points", "pts"]).is_some() {
                return Err(format!("{ctx}: give either the path or nurbs=[...]"));
            }
            let mut ctrl = kw["nurbs"].as_vec3_list(ctx)?;
            let cyclic = flag(&[], kw, 0, &["closed"], ctx)?;
            if cyclic && ctrl.len() > 3 && fp::is_closed(&ctrl) {
                ctrl.pop();
            }
            let n = ctrl.len();
            if n < 2 {
                return Err(format!("{ctx}: nurbs= needs at least 2 control points"));
            }
            let ru = whole_count(kw.get("resolution_u").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(12.0), ctx)?;
            if !(1..=1024).contains(&ru) {
                return Err(format!("{ctx}: resolution_u must be 1..=1024 (got {ru})"));
            }
            let degree = whole_count(kw.get("degree").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(3.0), ctx)?;
            let mode = match kw.get("knots") {
                Some(v) => nurbs::KnotMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                None => nurbs::KnotMode::Endpoint,
            };
            let weights: Option<Vec<f64>> = match kw.get("weights") {
                Some(Val::List(items)) => Some(items.iter().map(|it| it.as_num(ctx)).collect::<Result<Vec<_>, _>>()?),
                Some(_) => return Err(format!("{ctx}: weights must be a list of numbers")),
                None => None,
            };
            // Blender's rule: resolution_u points per span, ends included on an open curve.
            let segs = if cyclic { ru * n } else { (ru * (n - 1)).saturating_sub(1) };
            let mut pts = nurbs::eval_nurbs_curve(&ctrl, weights.as_deref(), degree, segs, cyclic, mode).map_err(|e| format!("{ctx}: {e}"))?;
            if cyclic {
                pts.pop();
            }
            // Blender points an open NURBS curve's ends along its first and last control legs.
            (pts, cyclic, (!cyclic).then(|| (ctrl[1] - ctrl[0], ctrl[n - 1] - ctrl[n - 2])))
        }
        None => {
            if kw.contains_key("resolution_u") {
                return Err(format!("{ctx}: resolution_u= goes with bezier=[...] or nurbs=[...]; sample a path with spline(segs=) or nurbs(resolution_u=)"));
            }
            let pv = arg(pos, kw, 0, &["points", "pts"]).ok_or(format!("{ctx}: missing points"))?;
            let mut pts = pv.as_vec3_list(ctx)?;
            let ends_meet = pts.len() > 2 && (pts[0] - pts[pts.len() - 1]).len() < 1e-9;
            let cyclic = flag(&[], kw, 0, &["closed"], ctx)? || ends_meet;
            if cyclic && ends_meet {
                pts.pop();
            }
            (pts, cyclic, None)
        }
    };
    let n = points.len();
    let (depth, radius) = match kw.get("r").or_else(|| kw.get("radius")).or_else(|| pos.get(1)) {
        None => (0.08, Vec::new()),
        Some(Val::List(v)) => {
            let r: Vec<f64> = v.iter().map(|x| x.as_num(ctx)).collect::<Result<_, _>>()?;
            if r.len() != n {
                return Err(format!("{ctx}: with bevel_resolution=, r=[...] takes one radius per path point ({n}), got {}", r.len()));
            }
            (1.0, r)
        }
        Some(v) => (v.as_num(ctx)?, Vec::new()),
    };
    let tilt: Vec<f64> = match kw.get("tilt") {
        None => Vec::new(),
        Some(Val::List(v)) => {
            let t: Vec<f64> = v.iter().map(|x| x.as_num(ctx).map(f64::to_radians)).collect::<Result<_, _>>()?;
            if t.len() != n {
                return Err(format!("{ctx}: with bevel_resolution=, tilt=[...] takes one angle per path point ({n}), got {}", t.len()));
            }
            t
        }
        Some(v) => vec![v.as_num(ctx)?.to_radians(); n],
    };
    // Taper: (t, value) pairs, or values spread evenly; t is the point index fraction like Blender's.
    let taper: Vec<(f64, f64)> = match kw.get("taper") {
        None => Vec::new(),
        Some(Val::List(v)) => {
            let mut out = Vec::with_capacity(v.len());
            let m = v.len();
            for (i, x) in v.iter().enumerate() {
                match x {
                    Val::List(pr) if pr.len() == 2 => out.push((pr[0].as_num(ctx)?, pr[1].as_num(ctx)?)),
                    _ => out.push((if m > 1 { i as f64 / (m - 1) as f64 } else { 0.0 }, x.as_num(ctx)?)),
                }
            }
            if out.windows(2).any(|w| w[1].0 < w[0].0) {
                return Err(format!("{ctx}: taper= (t, value) pairs need increasing t"));
            }
            out
        }
        Some(v) => vec![(0.0, 1.0), (1.0, v.as_num(ctx)?)],
    };
    let fill = match kw.get("fill") {
        None => cg::BlenderFill::Full,
        Some(v) => {
            let s = v.as_str(ctx)?;
            cg::BlenderFill::parse(s).ok_or(format!("{ctx}: with bevel_resolution=, fill is Blender's \"full\", \"half\", \"front\" or \"back\" (got '{s}')"))?
        }
    };
    let extrude = kw.get("extrude").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let caps = kw.get("fill_caps").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true);
    let t = cg::BlenderTube { points, cyclic, end_dirs, depth, extrude, bevel_resolution: res, fill, caps, radius, tilt, taper };
    let op_id = p.scene.next_op();
    Ok(Val::Mesh(cg::make_tube_blender(&t, op_id).map_err(|e| format!("{ctx}: {e}"))?))
}

/// `tube(path, r=[...] | taper= | tilt= | fill=)`: `None` unless one of those is used.
fn shaped_tube(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    if ["bevel_resolution", "bezier", "nurbs", "resolution_u", "extrude", "fill_caps"].iter().any(|k| kw.contains_key(*k)) {
        return Some(blender_tube(p, pos, kw, ctx));
    }
    let r_val = kw.get("r").or_else(|| kw.get("radius")).or_else(|| pos.get(1));
    let needs = matches!(r_val, Some(Val::List(_))) || ["taper", "tilt", "fill", "corners"].iter().any(|k| kw.contains_key(*k));
    if !needs {
        return None;
    }
    let op_id = p.scene.next_op();
    let run = || -> Result<Val, String> {
        let pv = arg(pos, kw, 0, &["points", "pts"]).ok_or(format!("{ctx}: missing points"))?;
        let kw_closed = flag(&[], kw, 0, &["closed"], ctx)?;
        let (pts, closed, n_given) = shaped_path(pv, kw_closed, ctx)?;
        let radius = match r_val {
            Some(v) => along(v, n_given, "r", ctx)?,
            None => Along::Const(0.08),
        };
        let shape = shape_from(kw, radius, n_given, pts.len(), ctx)?;
        let segs = whole_count(num(pos, kw, 2, &["segs", "segments"], Some(12.0), ctx)?, ctx)?;
        let fill = match kw.get("fill") {
            None => TubeFill::Full,
            Some(v) => match v.as_str(ctx)?.to_ascii_lowercase().as_str() {
                "full" => TubeFill::Full,
                "half" => TubeFill::Half,
                other => return Err(format!("{ctx}: fill must be \"full\" or \"half\" (got '{other}')")),
            },
        };
        let caps = super::tube_caps(kw, ctx)?;
        let m = cg::make_tube_shaped(&pts, &shape, segs, closed, caps, fill, op_id).map_err(|e| format!("{ctx}: {e}"))?;
        Ok(Val::Mesh(m))
    };
    Some(run())
}

/// `sweep(profile, path, r= | taper=[...] | tilt=)`: `None` unless one of those is used.
fn shaped_sweep(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    let needs = ["r", "radius", "tilt", "corners"].iter().any(|k| kw.contains_key(*k)) || matches!(kw.get("taper"), Some(Val::List(_)));
    if !needs {
        return None;
    }
    let op_id = p.scene.next_op();
    let run = || -> Result<Val, String> {
        let prof_v = arg(pos, kw, 0, &["profile"]).ok_or(format!("{ctx}: missing 2D profile"))?;
        let prof: Vec<(f64, f64)> = loop_xy(&path(prof_v, ctx)?.0);
        let pv = arg(pos, kw, 1, &["path"]).ok_or(format!("{ctx}: missing 3D path"))?;
        let kw_closed = flag(&[], kw, 0, &["closed"], ctx)?;
        let (pts, closed, n_given) = shaped_path(pv, kw_closed, ctx)?;
        let radius = match kw.get("r").or_else(|| kw.get("radius")) {
            Some(v) => along(v, n_given, "r", ctx)?,
            None => Along::Const(1.0),
        };
        let mut shape = shape_from(kw, radius, n_given, pts.len(), ctx)?;
        if let Some(Val::Num(s)) = kw.get("scale_end").or_else(|| kw.get("taper")) {
            // Linear end scale on top of the radius, as sweep(scale_end=) does alone.
            shape.taper = Along::Curve(vec![(0.0, 1.0), (1.0, *s)]);
        }
        let m = cg::make_sweep_shaped(&prof, &pts, closed, &shape, op_id).map_err(|e| format!("{ctx}: {e}"))?;
        Ok(Val::Mesh(m))
    };
    Some(run())
}

/// `ribbon(path, w=0.1, profile=, r=, taper=, tilt=, twist=, closed=)`: an open-surface strip.
fn ribbon(pos: &[Val], kw: &HashMap<String, Val>, op_id: u32, ctx: &str) -> Result<Val, String> {
    let pv = arg(pos, kw, 0, &["path", "points", "pts"]).ok_or(format!("{ctx}: missing path"))?;
    let kw_closed = flag(&[], kw, 0, &["closed"], ctx)?;
    let (pts, closed, n_given) = shaped_path(pv, kw_closed, ctx)?;
    let w = num(pos, kw, 1, &["w", "width"], Some(0.1), ctx)?;
    if !w.is_finite() || w <= 0.0 {
        return Err(format!("{ctx}: w must be > 0 (got {w})"));
    }
    let profile: Vec<(f64, f64)> = match kw.get("profile") {
        Some(v) => path(v, ctx)?.0.iter().map(|p| (p.x, p.y)).collect(),
        // Bottom to top, as Blender extrudes a curve.
        None => vec![(0.0, -0.5 * w), (0.0, 0.5 * w)],
    };
    let radius = match kw.get("r").or_else(|| kw.get("radius")) {
        Some(v) => along(v, n_given, "r", ctx)?,
        None => Along::Const(1.0),
    };
    let shape = shape_from(kw, radius, n_given, pts.len(), ctx)?;
    let m = cg::make_ribbon(&profile, &pts, closed, &shape, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(Val::Mesh(m))
}

fn surface_trim(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    use marmor_core::shrinkwrap::WrapDir;
    use marmor_core::surface_trim::{surface_trim, SectionStation, TrimOptions};

    let host = arg(pos, kw, 0, &["host"]).ok_or(format!("{ctx}: missing host"))?.as_mesh(ctx)?;
    let guide = arg(pos, kw, 1, &["path"]).ok_or(format!("{ctx}: missing guide path"))?;
    let profile = arg(pos, kw, 2, &["profile"]).ok_or(format!("{ctx}: missing profile"))?;
    let closed = flag(&[], kw, 0, &["closed"], ctx)?;
    let (points, closed, _) = shaped_path(guide, closed, ctx)?;
    let direction = match kw.get("dir").map(|dir| super::wrap_dir_arg(dir, false, ctx)).transpose()? {
        Some(WrapDir::Axis(axis)) => axis,
        _ => -Vec3::Z,
    };
    let limit = num(&[], kw, 0, &["limit"], None, ctx)?;
    let tolerance = num(&[], kw, 0, &["tolerance"], None, ctx)?;
    let step = num(&[], kw, 0, &["step"], None, ctx)?;
    let max_triangles = whole_count(num(&[], kw, 0, &["max_triangles"], Some(16_000.0), ctx)?, ctx)?;
    let sections = kw.get("sections").map(|v| v.as_vec3_list(ctx)).transpose()?
        .unwrap_or_default().into_iter().map(|v| SectionStation { fraction: v.x, width: v.y, height: v.z }).collect();
    let options = TrimOptions { direction, limit, tolerance, step, max_triangles, closed, sections };
    let (mesh, report) = surface_trim(&host, &points, &loop_xy(&path(profile, ctx)?.0), &options, p.scene.next_op())
        .map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!(
        "surface_trim: {} triangles, max probe error {:.6} {}",
        report.triangles, report.max_probe_error, p.scene.unit.symbol(),
    ));
    Ok(Val::Mesh(mesh))
}

/// `rot=` / `at=` (one point) / `z0=` placement, as on the built-in primitives.
fn place(v: Val, kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let Val::Mesh(mut m) = v else { return Ok(v) };
    if let Some(rot) = kw.get("rot").or_else(|| kw.get("rotate")) {
        let r = rot.as_vec3(ctx)?;
        m.rotate_deg(r.x, r.y, r.z);
    }
    if let Some(at) = kw.get("at").or_else(|| kw.get("center")) {
        m.translate(at.as_vec3(ctx).map_err(|_| format!("{ctx}: at= takes one point (x, y, z) here"))?);
    }
    if let Some(z0) = kw.get("z0") {
        let bb = m.aabb();
        if bb.is_valid() {
            m.translate(Vec3::new(0.0, 0.0, z0.as_num(ctx)? - bb.min.z));
        }
    }
    Ok(Val::Mesh(m))
}

/// Entry point from `eval_call_inner`: curve functions and curve-aware variants of `tube` /
/// `sweep`. `None` = not handled here.
pub(super) fn call(
    p: &mut Parser,
    name: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    names: &ArgNames,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    let res = match name {
        "spline" => spline(p, pos, kw, ctx),
        "circle_path" | "arc_path" | "spiral_path" | "star_path" | "rect_path" => primitive(name, pos, kw, ctx),
        "resample" | "trim" | "reverse" | "subdivide_path" | "smooth_path" | "fillet_path" | "offset_path" => {
            path_op(p, name, pos, kw, ctx)
        }
        "join_paths" => join(pos, kw, ctx),
        "path_length" => length(pos, kw, ctx),
        "pick" => pick(pos, kw, ctx),
        "tube" | "sweep" => {
            if let Some(res) = multi_spline(p, name, pos, kw, names, line, ctx) {
                return Some(res);
            }
            let res = if name == "tube" { shaped_tube(p, pos, kw, ctx) } else { shaped_sweep(p, pos, kw, ctx) };
            return res.map(|r| r.and_then(|v| place(v, kw, ctx)));
        }
        "ribbon" => {
            let op_id = p.scene.next_op();
            ribbon(pos, kw, op_id, ctx).and_then(|v| place(v, kw, ctx))
        }
        "surface_trim" => surface_trim(p, pos, kw, ctx),
        "extrude2d" => return extrude2d(p, pos, kw, names, line, ctx),
        "boundary_paths" | "section_path" | "edge_path" => mesh_to_curve(name, pos, kw, ctx),
        "nurbs" | "bspline" => return nurbs_curve(p, pos, kw, ctx),
        "text3d" | "text" => return text_font(p, pos, kw, ctx),
        "metaball" => metaball_call(p, pos, kw, ctx).and_then(|v| place(v, kw, ctx)),
        "text_path" => text_path(p, pos, kw, ctx),
        "nurbs_circle" | "nurbs_sphere" | "nurbs_torus" | "nurbs_cylinder" => {
            nurbs_preset(p, name, pos, kw, ctx).and_then(|v| place(v, kw, ctx))
        }
        "loft" => return loft(p, pos, kw, names, line, ctx),
        _ => return None,
    };
    Some(res)
}

// ---------------------------------------------------------------------------------------------
// C7: mesh to curve
// ---------------------------------------------------------------------------------------------

fn paths_val(paths: &[Vec<Vec3>]) -> Val {
    Val::List(paths.iter().map(|p| path_val(p, false)).collect())
}

/// `boundary_paths(part)`, `section_path(part, z, normal=)`, `edge_path(part, "selector")`: lists
/// of paths taken from a part.
fn mesh_to_curve(name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let m = match arg(pos, kw, 0, &["part"]) {
        Some(Val::Mesh(m)) => m,
        _ => return Err(format!("{ctx}: the first argument must be a part")),
    };
    let paths = match name {
        "boundary_paths" => {
            let loops = mesh_curve::boundary_paths(m);
            if loops.is_empty() {
                return Err(format!(
                    "{ctx}: the part has no open boundary (boundary_paths reads open surfaces; on a solid use section_path or edge_path)"
                ));
            }
            loops
        }
        "section_path" => {
            let offset = num(pos, kw, 1, &["z", "offset"], Some(0.0), ctx)?;
            let normal = match kw.get("normal") {
                Some(v) => v.as_vec3(ctx)?,
                None => Vec3::new(0.0, 0.0, 1.0),
            };
            let loops = mesh_curve::section_paths(m, normal, offset).map_err(|e| format!("{ctx}: {e}"))?;
            if loops.is_empty() {
                return Err(format!("{ctx}: the plane does not cut the part"));
            }
            loops
        }
        _ => {
            let sel_s = arg(pos, kw, 1, &["edges", "sel"]).ok_or(format!("{ctx}: missing edge selector"))?.as_str(ctx)?;
            let sel = marmor_core::selector::EdgeSelector::parse_simple(sel_s).map_err(|e| format!("{ctx}: {e}"))?;
            mesh_curve::edge_paths(m, &sel).map_err(|e| format!("{ctx}: {e}"))?
        }
    };
    Ok(paths_val(&paths))
}

/// `loft` with sections given as paths from the curve tools: `(z, path)` with a 3D path, or a bare flat 3D path (z read from its points). Plain `(z, [(x,y), ...])` sections go
/// through untouched.
fn loft(
    p: &mut Parser,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    names: &ArgNames,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    let key = ["sections", "profiles"].into_iter().find(|k| kw.contains_key(*k));
    let Val::List(items) = (match key {
        Some(k) => kw.get(k)?,
        None => pos.first()?,
    }) else {
        return None;
    };
    let is_3d_path = |v: &Val| matches!(v, Val::List(ps) if ps.len() >= 3 && ps.iter().all(is_point) && ps.iter().any(|q| matches!(q, Val::List(c) if c.len() == 3)));
    let needs = items.iter().any(|it| match it {
        Val::List(pair) if pair.len() == 2 && matches!(pair[0], Val::Num(_)) => is_3d_path(&pair[1]),
        other => is_3d_path(other),
    });
    if !needs {
        return None;
    }
    let run = |p: &mut Parser| -> Result<Val, String> {
        let mut secs = Vec::with_capacity(items.len());
        for it in items {
            let (z, pts) = match it {
                Val::List(pair) if pair.len() == 2 && matches!(pair[0], Val::Num(_)) => (pair[0].as_num(ctx)?, path(&pair[1], ctx)?.0),
                other if is_3d_path(other) => {
                    let pts = path(other, ctx)?.0;
                    let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| (lo.fmin(q.z), hi.fmax(q.z)));
                    if hi - lo > 1e-9 * (1.0 + hi.abs().fmax(lo.abs())) {
                        return Err(format!("{ctx}: a loft section path must lie in one z plane (z runs {lo} .. {hi})"));
                    }
                    (lo, pts)
                }
                _ => return Err(format!("{ctx}: each loft section must be (z, [(x,y), ...]) or a flat 3D path")),
            };
            secs.push(Val::List(vec![Val::Num(z), xy_val(&loop_xy(&pts))]));
        }
        let mut kw2 = kw.clone();
        let mut pos2 = pos.to_vec();
        match key {
            Some(k) => {
                kw2.insert(k.to_string(), Val::List(secs));
            }
            None => pos2[0] = Val::List(secs),
        }
        p.eval_call_inner("loft", pos2, kw2, names, line)
    };
    Some(run(p))
}

// ---------------------------------------------------------------------------------------------
// C4: NURBS knot modes, cyclic curves and surface presets
// ---------------------------------------------------------------------------------------------

/// `nurbs(points, degree=3, segs=32, weights=, cyclic=, knots=)`: `None` (the built-in clamped
/// curve) unless `cyclic=` or `knots=` is given.
fn nurbs_curve(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    if !kw.contains_key("cyclic") && !kw.contains_key("knots") && !kw.contains_key("resolution_u") {
        return None;
    }
    let run = |p: &mut Parser| -> Result<Val, String> {
        let ctrl = arg(pos, kw, 0, &["points", "pts"]).ok_or(format!("{ctx}: missing control points"))?;
        let (ctrl, d2) = path(ctrl, ctx)?;
        let degree = whole_count(num(pos, kw, 1, &["degree", "deg"], Some(3.0), ctx)?, ctx)?;
        let resolution_u = kw.get("resolution_u").map(|v| v.as_num(ctx)).transpose()?;
        if resolution_u.is_some() && (pos.len() > 2 || kw.contains_key("segs") || kw.contains_key("segments")) {
            return Err(format!("{ctx}: give segs= or resolution_u=, not both"));
        }
        let segs = whole_count(num(pos, kw, 2, &["segs", "segments"], Some(32.0), ctx)?, ctx)?;
        let weights: Option<Vec<f64>> = kw
            .get("weights")
            .map(|v| match v {
                Val::List(items) => items.iter().map(|it| it.as_num(ctx)).collect::<Result<Vec<_>, _>>(),
                _ => Err(format!("{ctx}: weights must be a list of numbers")),
            })
            .transpose()?;
        let cyclic = flag(&[], kw, 0, &["cyclic"], ctx)?;
        let mode = match kw.get("knots") {
            Some(v) => nurbs::KnotMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            None => nurbs::KnotMode::Endpoint,
        };
        // A cyclic net given with its first point repeated at the end: drop the repeat.
        let (ctrl, weights) = if cyclic && fp::is_closed(&ctrl) {
            let n = ctrl.len() - 1;
            (ctrl[..n].to_vec(), weights.map(|mut w| {
                w.truncate(n);
                w
            }))
        } else {
            (ctrl, weights)
        };
        // Blender's rule: resolution_u points per span, resolution_u * (n - 1) points over an
        // open curve (ends included) and resolution_u * n around a cyclic one.
        let segs = match resolution_u {
            Some(r) => {
                let r = whole_count(r, ctx)?;
                if r == 0 {
                    return Err(format!("{ctx}: resolution_u must be >= 1"));
                }
                if cyclic { r * ctrl.len() } else { (r * (ctrl.len() - 1)).saturating_sub(1) }
            }
            None => segs,
        };
        super::warn_if_clamped(p.scene, "nurbs", "segs", segs, 4, 1024);
        let pts = nurbs::eval_nurbs_curve(&ctrl, weights.as_deref(), degree, segs, cyclic, mode).map_err(|e| format!("{ctx}: {e}"))?;
        Ok(path_val(&pts, d2))
    };
    Some(run(p))
}

/// `nurbs_circle(r=1, segs=32)` path and `nurbs_sphere` / `nurbs_torus` / `nurbs_cylinder` parts.
fn nurbs_preset(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let segs_at = |i: usize| -> Result<usize, String> { whole_count(num(pos, kw, i, &["segs", "segments"], Some(32.0), ctx)?, ctx) };
    match name {
        "nurbs_circle" => {
            let r = num(pos, kw, 0, &["r", "radius"], Some(1.0), ctx)?;
            let pts = nurbs::nurbs_circle_path(r, segs_at(1)?).map_err(|e| format!("{ctx}: {e}"))?;
            Ok(path_val(&pts, true))
        }
        "nurbs_sphere" => {
            let r = num(pos, kw, 0, &["r", "radius"], Some(1.0), ctx)?;
            let segs = segs_at(1)?;
            let op = p.scene.next_op();
            Ok(Val::Mesh(nurbs::make_nurbs_sphere(r, segs, op).map_err(|e| format!("{ctx}: {e}"))?))
        }
        "nurbs_torus" => {
            let big = num(pos, kw, 0, &["R", "major", "r1"], Some(1.0), ctx)?;
            let r = num(pos, kw, 1, &["r", "minor", "r2"], Some(0.25), ctx)?;
            let segs = segs_at(2)?;
            let op = p.scene.next_op();
            Ok(Val::Mesh(nurbs::make_nurbs_torus(big, r, segs, op).map_err(|e| format!("{ctx}: {e}"))?))
        }
        _ => {
            let r = num(pos, kw, 0, &["r", "radius"], Some(1.0), ctx)?;
            let h = num(pos, kw, 1, &["h", "height"], Some(2.0), ctx)?;
            let segs = segs_at(2)?;
            let op = p.scene.next_op();
            Ok(Val::Mesh(nurbs::make_nurbs_cylinder(r, h, segs, op).map_err(|e| format!("{ctx}: {e}"))?))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// C5: text from font files
// ---------------------------------------------------------------------------------------------

/// Keyword arguments of `text3d` that need `font=`.
const FONT_ONLY_KWARGS: &[&str] = &[
    "spacing", "align", "line_spacing", "bevel", "bevel_segs", "kerning", "path", "resolution", "word_spacing", "align_y", "offset_x",
    "offset_y", "shear", "box", "boxes", "overflow", "underline", "underline_position", "underline_height", "small_caps",
    "small_caps_scale", "bold", "italic", "bold_font", "italic_font", "bold_italic_font", "extrude", "bend", "fill", "bevel_depth",
    "bevel_resolution", "offset",
];

/// `true` / `false` for the whole text, or character ranges `[(start, end), ...]` (end exclusive).
fn char_flags(v: &Val, n: usize, what: &str, ctx: &str) -> Result<Vec<bool>, String> {
    if let Val::Bool(b) = v {
        return Ok(vec![*b; n]);
    }
    let bad = || format!("{ctx}: {what}= takes true/false or character ranges [(start, end), ...] (end exclusive)");
    let Val::List(items) = v else { return Err(bad()) };
    let mut out = vec![false; n];
    // A single (start, end) pair is accepted as well as a list of them.
    let pairs: Vec<&Val> = if items.len() == 2 && items.iter().all(|x| matches!(x, Val::Num(_))) { vec![v] } else { items.iter().collect() };
    for pr in pairs {
        let Val::List(ab) = pr else { return Err(bad()) };
        if ab.len() != 2 {
            return Err(bad());
        }
        let (a, b) = (ab[0].as_num(ctx)?, ab[1].as_num(ctx)?);
        if !(a.is_finite() && b.is_finite()) || a < 0.0 || b < a || a.fract() != 0.0 || b.fract() != 0.0 {
            return Err(bad());
        }
        for f in out.iter_mut().take((b as usize).min(n)).skip(a as usize) {
            *f = true;
        }
    }
    Ok(out)
}

fn text_box(v: &Val, ctx: &str) -> Result<font::TextBox, String> {
    let bad = || {
        format!(
            "{ctx}: a text box is (x, y, width, height) with x, y its top-left corner (width 0 = no wrapping, height 0 = unlimited), or (width, height) for a box at (0, 0): box=(0, 0, 3, 0) or box=(3, 0)"
        )
    };
    let Val::List(xs) = v else { return Err(bad()) };
    let n: Vec<f64> = xs.iter().map(|x| x.as_num(ctx)).collect::<Result<_, _>>().map_err(|_| bad())?;
    match n[..] {
        [x, y, w, h] => Ok(font::TextBox { x, y, w, h }),
        [w, h] => Ok(font::TextBox { x: 0.0, y: 0.0, w, h }),
        _ => Err(bad()),
    }
}

/// Text layout options from the keywords (Blender's Text object settings).
fn font_options(p: &mut Parser, text: &str, size: f64, kw: &HashMap<String, Val>, ctx: &str) -> Result<font::TextOptions, String> {
    let mut o = font::TextOptions { size, ..font::TextOptions::default() };
    let n = text.replace("\\n", "\n").replace('\r', "").chars().count();
    let numk = |k: &str| -> Result<Option<f64>, String> { kw.get(k).map(|v| v.as_num(ctx)).transpose() };
    if let Some(v) = numk("spacing")? {
        o.spacing = v;
    }
    if let Some(v) = numk("word_spacing")? {
        o.word_spacing = v;
    }
    if let Some(v) = numk("line_spacing")? {
        o.line_spacing = v;
    }
    if let Some(v) = kw.get("align") {
        o.align = font::Align::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(v) = kw.get("align_y") {
        o.align_y = font::AlignY::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    o.offset = (numk("offset_x")?.unwrap_or(0.0), numk("offset_y")?.unwrap_or(0.0));
    if let Some(v) = numk("shear")? {
        o.shear = v;
    }
    if let Some(v) = kw.get("resolution") {
        o.segs = whole_count(v.as_num(ctx)?, ctx)?;
    }
    if let Some(v) = kw.get("kerning") {
        o.kerning = v.as_bool(ctx)?;
    }
    match (kw.get("box"), kw.get("boxes")) {
        (Some(_), Some(_)) => return Err(format!("{ctx}: give box= or boxes=, not both")),
        (Some(b), None) => o.boxes = vec![text_box(b, ctx)?],
        (None, Some(Val::List(bs))) => {
            if bs.is_empty() || bs.len() > 64 {
                return Err(format!("{ctx}: boxes= takes 1 to 64 text boxes"));
            }
            o.boxes = bs.iter().map(|b| text_box(b, ctx)).collect::<Result<_, _>>()?;
        }
        (None, Some(_)) => return Err(format!("{ctx}: boxes= takes a list of (x, y, width, height)")),
        (None, None) => {}
    }
    if let Some(v) = kw.get("overflow") {
        o.overflow = font::Overflow::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
    }
    if let Some(v) = numk("small_caps_scale")? {
        o.small_caps_scale = v;
    }
    if let Some(v) = numk("underline_position")? {
        o.underline_position = v;
    }
    if let Some(v) = numk("underline_height")? {
        o.underline_height = v;
    }
    let flag = |k: &str| -> Result<Option<Vec<bool>>, String> { kw.get(k).map(|v| char_flags(v, n, k, ctx)).transpose() };
    let (ul, sc, bo, it) = (flag("underline")?, flag("small_caps")?, flag("bold")?, flag("italic")?);
    if ul.is_some() || sc.is_some() || bo.is_some() || it.is_some() {
        o.styles = (0..n)
            .map(|i| font::CharStyle {
                underline: ul.as_ref().is_some_and(|f| f[i]),
                small_caps: sc.as_ref().is_some_and(|f| f[i]),
                bold: bo.as_ref().is_some_and(|f| f[i]),
                italic: it.as_ref().is_some_and(|f| f[i]),
            })
            .collect();
    }
    let extra = |k: &str| -> Result<Option<Vec<u8>>, String> {
        kw.get(k).map(|v| -> Result<Vec<u8>, String> { font::read_font_bytes(p.scene, v.as_str(ctx)?).map_err(|e| format!("{ctx}: {k}: {e}")) }).transpose()
    };
    o.bold_font = extra("bold_font")?;
    o.italic_font = extra("italic_font")?;
    o.bold_italic_font = extra("bold_italic_font")?;
    Ok(o)
}

/// `text3d(text, size, depth, font="file.ttf", ...)`: `None` (the built-in block font) unless
/// `font=` is given.
fn text_font(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    let Some(font_v) = kw.get("font") else {
        return FONT_ONLY_KWARGS
            .iter()
            .find(|k| kw.contains_key(**k))
            .map(|k| Err(format!("{ctx}: {k}= needs a font file: text3d(\"Text\", font=\"path.ttf\", {k}=...); the built-in block font only takes size and depth")));
    };
    let run = |p: &mut Parser| -> Result<Val, String> {
        let text = arg(pos, kw, 0, &["text"]).ok_or(format!("{ctx}: missing text string"))?.as_str(ctx)?;
        let font_path = font_v.as_str(ctx)?;
        let size = num(pos, kw, 1, &["size", "h", "height"], Some(0.5), ctx)?;
        let mut o = font_options(p, text, size, kw, ctx)?;
        // extrude= is Blender's Extrude: the solid spans z in [-extrude, extrude].
        let extrude = kw.get("extrude").map(|v| v.as_num(ctx)).transpose()?;
        if extrude.is_some() && (pos.len() > 2 || ["depth", "d", "t"].iter().any(|k| kw.contains_key(*k))) {
            return Err(format!("{ctx}: give depth or extrude=, not both (extrude= e spans z -e..e, depth d spans z 0..d)"));
        }
        o.depth = match extrude {
            Some(e) => 2.0 * e,
            None => num(pos, kw, 2, &["depth", "d", "t"], Some(0.1), ctx)?,
        };
        if let Some(v) = kw.get("bevel") {
            o.bevel = v.as_num(ctx)?;
            if !o.bevel.is_finite() || o.bevel < 0.0 {
                return Err(format!("{ctx}: bevel must be >= 0 (got {})", o.bevel));
            }
        }
        if let Some(v) = kw.get("bevel_segs") {
            o.bevel_segs = whole_count(v.as_num(ctx)?, ctx)?;
        }
        if let Some(v) = kw.get("bend") {
            o.bend = v.as_bool(ctx)?;
        }
        // Blender's Geometry panel: fill mode, round bevel depth / resolution and offset.
        if ["fill", "bevel_depth", "bevel_resolution", "offset"].iter().any(|k| kw.contains_key(*k)) {
            if kw.contains_key("bevel") || kw.contains_key("bevel_segs") {
                return Err(format!("{ctx}: bevel= (an inward chamfer) does not combine with Blender's fill= / bevel_depth= / offset=; use bevel_depth="));
            }
            if extrude.is_none() && (pos.len() > 2 || ["depth", "d", "t"].iter().any(|k| kw.contains_key(*k))) {
                return Err(format!("{ctx}: with fill= / bevel_depth= / offset= give Blender's extrude= (z from -extrude to extrude), not depth"));
            }
            let numk = |k: &str| -> Result<Option<f64>, String> { kw.get(k).map(|v| v.as_num(ctx)).transpose() };
            o.geom = Some(font::TextGeom {
                extrude: extrude.unwrap_or(0.0),
                bevel_depth: numk("bevel_depth")?.unwrap_or(0.0),
                bevel_resolution: whole_count(numk("bevel_resolution")?.unwrap_or(4.0), ctx)?,
                offset: numk("offset")?.unwrap_or(0.0),
                fill: match kw.get("fill") {
                    Some(v) => font::TextFill::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                    None => font::TextFill::Both,
                },
            });
        }
        let along = match kw.get("path") {
            Some(v) => Some(path(v, ctx)?.0),
            None => None,
        };
        let bytes = font::read_font_bytes(p.scene, font_path).map_err(|e| format!("{ctx}: {e}"))?;
        let op = p.scene.next_op();
        let mut m = font::make_text_font(&bytes, text, &o, along.as_deref(), op).map_err(|e| format!("{ctx}: {e}"))?;
        if let (Some(e), None) = (extrude, &o.geom) {
            m.translate(Vec3::new(0.0, 0.0, -e));
        }
        Ok(Val::Mesh(m))
    };
    Some(run(p).and_then(|v| place(v, kw, ctx)))
}

/// `text_path("Text", size, font=, align=, spacing=, ...)`: the glyph outlines (and underline
/// runs) as a list of closed 2D paths (outer loops CCW, holes CW).
fn text_path(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let text = arg(pos, kw, 0, &["text"]).ok_or(format!("{ctx}: missing text string"))?.as_str(ctx)?;
    let font_path = kw.get("font").ok_or(format!("{ctx}: needs font=\"file.ttf\""))?.as_str(ctx)?;
    let size = num(pos, kw, 1, &["size", "h", "height"], Some(0.5), ctx)?;
    let o = font_options(p, text, size, kw, ctx)?;
    let along = match kw.get("path") {
        Some(v) => Some(path(v, ctx)?.0),
        None => None,
    };
    let bytes = font::read_font_bytes(p.scene, font_path).map_err(|e| format!("{ctx}: {e}"))?;
    let loops = font::text_outlines_on(&bytes, text, &o, along.as_deref()).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(Val::List(
        loops
            .iter()
            .map(|l| {
                let mut pts: Vec<Vec3> = l.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect();
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
                path_val(&pts, true)
            })
            .collect(),
    ))
}

// ---------------------------------------------------------------------------------------------
// C6: metaballs
// ---------------------------------------------------------------------------------------------

/// One metaball element: `(shape, pos, radius[, stiffness=2[, negative=false[, size[, rot]]]])`.
fn meta_elem(v: &Val, i: usize, ctx: &str) -> Result<metaball::MetaElem, String> {
    let bad = || {
        format!(
            "{ctx}: element {i} must be (shape, (x,y,z), radius[, stiffness[, negative[, size[, rot]]]]) with shape ball, capsule, plane, cube or ellipsoid"
        )
    };
    let Val::List(t) = v else { return Err(bad()) };
    if t.len() < 3 || t.len() > 7 {
        return Err(bad());
    }
    let Val::Str(shape) = &t[0] else { return Err(bad()) };
    let shape = metaball::MetaShape::parse(shape).map_err(|e| format!("{ctx}: element {i}: {e}"))?;
    let pos = t[1].as_vec3(ctx).map_err(|_| bad())?;
    let radius = t[2].as_num(ctx)?;
    let stiffness = match t.get(3) {
        Some(v) => v.as_num(ctx)?,
        None => 2.0,
    };
    let negative = match t.get(4) {
        Some(v) => v.as_bool(ctx)?,
        None => false,
    };
    let default_size = match shape {
        metaball::MetaShape::Ellipsoid => Vec3::new(1.0, 1.0, 1.0),
        metaball::MetaShape::Ball => Vec3::ZERO,
        _ => Vec3::new(0.5, 0.5, 0.5),
    };
    let size = match t.get(5) {
        Some(Val::Num(s)) => Vec3::new(*s, *s, *s),
        Some(v) => v.as_vec3(ctx)?,
        None => default_size,
    };
    let rot_deg = match t.get(6) {
        Some(v) => v.as_vec3(ctx)?,
        None => Vec3::ZERO,
    };
    Ok(metaball::MetaElem { shape, pos, radius, stiffness, negative, size, rot_deg })
}

/// `metaball([elements], threshold=0.6, resolution=0)`.
fn metaball_call(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let list = arg(pos, kw, 0, &["elements", "elems", "balls"]).ok_or(format!("{ctx}: missing list of elements"))?;
    let items: Vec<Val> = match list {
        // One element given without the outer list.
        Val::List(t) if matches!(t.first(), Some(Val::Str(_))) => vec![list.clone()],
        Val::List(t) => t.clone(),
        _ => return Err(format!("{ctx}: elements must be a list of (shape, (x,y,z), radius, ...) tuples")),
    };
    let elems = items.iter().enumerate().map(|(i, v)| meta_elem(v, i, ctx)).collect::<Result<Vec<_>, _>>()?;
    let threshold = num(pos, kw, 1, &["threshold"], Some(0.6), ctx)?;
    let resolution = num(pos, kw, 2, &["resolution", "res", "cell"], Some(0.0), ctx)?;
    if !resolution.is_finite() || resolution < 0.0 {
        return Err(format!("{ctx}: resolution must be >= 0 (0 = automatic, got {resolution})"));
    }
    let op = p.scene.next_op();
    metaball::make_metaball(&elems, threshold, resolution, op).map(Val::Mesh).map_err(|e| format!("{ctx}: {e}"))
}
