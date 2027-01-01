//! Marmor-Pipe bindings for the procedural backlog (parity N1, N2): point distribution
//! (`scatter`, `scatter_volume`, `points_of`), instance alignment and jitter on `inst`, sampling
//! queries (`raycast`, `proximity`, `sample_surface`, `dist_to`), part measures (`bbox`, `volume`,
//! `area`, `centroid`) and a few scalar maths helpers (`exp`, `log`, `pow`, `min`, `max`, `clamp`,
//! `floor`, `ceil`).
//! Engine code lives in `marmor_core::scatter` and `marmor_core::sampling`.
//!
//! `call` runs before the built-in function table and returns `None` for names that are not ours,
//! so existing scripts take their original code paths.

use marmor_core::fmath::Fmath;
use super::{check_allowed_kwargs, check_positional_count, whole_count, ArgNames, Parser, Tok, Val};
use marmor_core::math::Vec3;
use marmor_core::sampling::{self as smp, MeshSampler};
use marmor_core::scatter::{self as sc, OrientedPoint};
use marmor_core::PolyMesh;
use std::cell::RefCell;
use marmor_core::hash::HashMap;
use std::sync::Arc;

#[path = "pipeline_sdf.rs"]
mod sdf_ops;
pub(super) use sdf_ops::voxel_note;
pub(super) use sdf_ops::formula as sdf_formula;
pub(super) use sdf_ops::numbers as sdf_numbers;
#[path = "pipeline_meshops.rs"]
mod mesh_ops;
#[path = "pipeline_multires.rs"]
mod multires_ops;
#[path = "pipeline_sculpt.rs"]
mod sculpt_ops;
pub(super) use sculpt_ops::curve_arg;

/// Functions defined here with names no script could mean otherwise (for hints and `def` checks).
pub(super) const FUNCS: &[&str] =
    &["scatter", "scatter_volume", "points_of", "raycast", "proximity", "sample_surface", "dist_to"];

/// Generic names also handled here; they stay redefinable by `def` so older scripts keep working.
const SOFT_FUNCS: &[&str] = &["len", "sum", "bbox", "volume", "area", "centroid", "exp", "log", "pow", "hypot", "min", "max", "clamp", "smoothstep", "floor", "ceil", "round", "sign"];

/// The functions that give a value inside a formula (`attr(expr=)`, `set_position`, ...), for its
/// "did you mean" hint.
pub(super) const IN_FORMULA: &[&str] = &[
    "abs", "acos", "area", "asin", "atan", "atan2", "bbox", "ceil", "centroid", "clamp", "cos", "deg", "dist_to", "exp", "floor", "hypot", "len",
    "log", "max", "min", "noise", "pick", "pow", "proximity", "rad", "rand", "random", "raycast", "round", "sample_surface", "sign", "sin", "smoothstep",
    "sqrt", "sum", "tan", "volume", "voronoi",
];

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] = &["offset"];

/// Names piped onto a part or an sdf here (`part | offset(d)`, `sdf(a) | sdf_union(b)`, `| dual_mesh()`).
pub(super) fn pipe_ops() -> Vec<&'static str> {
    OPS.iter()
        .chain(mesh_ops::OPS.iter())
        .chain(multires_ops::OPS.iter())
        .chain(sculpt_ops::OPS.iter())
        .chain(sdf_ops::FUNCS.iter().filter(|n| **n != "sdf"))
        .copied()
        .collect()
}

/// All names, for "did you mean" hints.
pub(super) fn known() -> Vec<&'static str> {
    FUNCS.iter().chain(SOFT_FUNCS.iter()).chain(sdf_ops::FUNCS.iter()).chain(OPS.iter()).chain(mesh_ops::OPS.iter()).chain(multires_ops::OPS.iter()).chain(sculpt_ops::OPS.iter()).copied().collect()
}

/// Names a `def` may not take.
pub(super) fn is_builtin(name: &str) -> bool {
    FUNCS.contains(&name) || sdf_ops::FUNCS.contains(&name)
}

/// A pipe step on a non-part value (an sdf). `None` = not ours.
pub(super) fn pipe(p: &mut Parser, cur: &Val, op: &str, pos: &[Val], kw: &HashMap<String, Val>, line: usize) -> Option<Result<Val, String>> {
    sdf_ops::pipe(p, cur, op, pos, kw, line)
}

/// Runs before the other pipe-op tables: `remesh(mode="quad")`. `None` = not ours.
pub(super) fn intercept(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Option<Result<PolyMesh, String>> {
    mesh_ops::intercept(p, mesh, op, pos, kw, ctx, op_id)
}

/// Pipe ops on a part handled here. `None` = not ours.
pub(super) fn dispatch(
    p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Option<Result<PolyMesh, String>> {
    match op {
        "offset" => Some(sdf_ops::offset_op(mesh, pos, kw, ctx, op_id)),
        _ => mesh_ops::dispatch(p, mesh, op, pos, kw, ctx, op_id).or_else(|| multires_ops::dispatch(p, mesh, op, pos, kw, ctx, op_id)).or_else(|| sculpt_ops::dispatch(p, mesh, op, pos, kw, ctx, op_id)),
    }
}

fn allowed_kwargs(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "scatter" => &["part", "n", "count", "density", "seed", "mode", "min_dist", "distance", "sel", "faces", "density_expr", "normal", "get"],
        "scatter_volume" => &["part", "n", "count", "density", "spacing", "mode", "seed", "get"],
        "points_of" => &["part", "what", "domain", "sel", "get"],
        "raycast" => &["part", "origin", "from", "dir", "direction", "get"],
        "proximity" => &["part", "p", "point", "get"],
        "sample_surface" => &["part", "p", "point", "get"],
        "dist_to" => &["part", "p", "point", "signed"],
        "bbox" => &["part", "get"],
        "volume" | "area" | "centroid" => &["part"],
        "exp" | "log" | "floor" | "ceil" | "round" | "sign" => &["x"],
        "pow" => &["x", "y"],
        "hypot" => &["a", "b", "c"],
        "min" | "max" => &[],
        "clamp" => &["x", "lo", "hi"],
        "smoothstep" => &["from", "to", "v"],
        "len" | "sum" => &["list"],
        _ => return None,
    })
}

fn max_positional(name: &str) -> usize {
    match name {
        "scatter" | "scatter_volume" => 2,
        "points_of" => 2,
        "raycast" => 3,
        "proximity" | "sample_surface" | "dist_to" => 2,
        "bbox" | "volume" | "area" | "centroid" => 1,
        "exp" | "log" | "floor" | "ceil" | "round" | "sign" => 1,
        "pow" => 2,
        "clamp" | "smoothstep" | "hypot" => 3,
        "min" | "max" => 64,
        "len" | "sum" => 1,
        _ => 0,
    }
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn finite(v: f64, what: &str, ctx: &str) -> Result<f64, String> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(format!("{ctx}: {what} must be finite (got {v})"))
    }
}

fn num(v: Option<&Val>, def: f64, what: &str, ctx: &str) -> Result<f64, String> {
    finite(v.map(|v| v.as_num(ctx)).transpose()?.unwrap_or(def), what, ctx)
}

fn v3(p: Vec3) -> Val {
    Val::List(vec![Val::Num(p.x), Val::Num(p.y), Val::Num(p.z)])
}

// ---------------------------------------------------------------------------------------------
// Parts as arguments without copies: `dist_to(other)` inside a per-vertex expression runs once
// per vertex, so the part is passed by name and its sampler is cached.
// ---------------------------------------------------------------------------------------------

/// Prefix of the string a part name is swapped to while a sampling call's arguments are parsed.
const PART_REF: &str = "\u{1}part:";

/// Sampling functions whose first argument may be a part name.
const BY_NAME: &[&str] = &["dist_to", "raycast", "proximity", "sample_surface"];

/// Called from `parse_atom` before a call's arguments are evaluated. For `f(name, ...)` with `f`
/// a sampling function and `name` a part, the part is passed by reference instead of copied.
pub(super) fn fast_call(p: &mut Parser, id: &str, line: usize) -> Option<Result<Val, String>> {
    if !BY_NAME.contains(&id) || p.macros.contains_key(id) {
        return None;
    }
    let at = p.pos + 1;
    let Some((Tok::Ident(name), _)) = p.toks.get(at) else { return None };
    if !matches!(p.toks.get(at + 1).map(|t| &t.0), Some(Tok::Comma | Tok::RParen)) {
        return None;
    }
    let name = name.clone();
    let is_part = match p.vars.get(&name) {
        Some(Val::Mesh(_)) => true,
        Some(_) => false,
        None => p.scene.get_part(&name).is_ok(),
    };
    if !is_part {
        return None;
    }
    let saved = p.toks[at].0.clone();
    p.toks[at].0 = Tok::Str(format!("{PART_REF}{name}"));
    let res = (|| {
        let (pos, kw, names) = p.parse_call_args_named()?;
        p.eval_call(id, pos, kw, &names, line)
    })();
    p.toks[at].0 = saved;
    Some(res)
}

thread_local! {
    static SAMPLERS: RefCell<Vec<(u64, Arc<MeshSampler>)>> = const { RefCell::new(Vec::new()) };
}

/// Content hash of a mesh (vertex positions and face corners).
fn mesh_hash(m: &PolyMesh) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (m.verts.len() as u64) ^ ((m.faces.len() as u64) << 32);
    let mut mix = |x: u64| {
        h ^= x;
        h = h.wrapping_mul(0x0000_0100_0000_01B3).rotate_left(17);
    };
    for v in &m.verts {
        mix(v.x.to_bits());
        mix(v.y.to_bits());
        mix(v.z.to_bits());
    }
    for f in &m.faces {
        mix(f.verts.len() as u64);
        for &v in &f.verts {
            mix(v as u64);
        }
    }
    h
}

fn sampler_for(m: &PolyMesh, shared: Option<&Arc<PolyMesh>>) -> Arc<MeshSampler> {
    let key = mesh_hash(m);
    if let Some(s) = SAMPLERS.with(|c| c.borrow().iter().find(|(k, _)| *k == key).map(|(_, s)| Arc::clone(s))) {
        return s;
    }
    let arc = shared.cloned().unwrap_or_else(|| Arc::new(m.clone()));
    let s = Arc::new(MeshSampler::from_arc(arc, None));
    SAMPLERS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 8 {
            c.remove(0);
        }
        c.push((key, Arc::clone(&s)));
    });
    s
}

/// The part argument of a sampling function: a part value or a part passed by name.
fn part_sampler(p: &Parser, v: Option<&Val>, ctx: &str) -> Result<Arc<MeshSampler>, String> {
    match v {
        Some(Val::Mesh(m)) => Ok(sampler_for(m, None)),
        Some(Val::Str(s)) if s.starts_with(PART_REF) => {
            let name = &s[PART_REF.len()..];
            match p.vars.get(name) {
                Some(Val::Mesh(m)) => Ok(sampler_for(m, None)),
                _ => {
                    let m = p.scene.get_part(name).map_err(|e| format!("{ctx}: {e}"))?;
                    Ok(sampler_for(m, Some(m)))
                }
            }
        }
        Some(_) => Err(format!("{ctx}: the first argument must be a part")),
        None => Err(format!("{ctx}: missing the part to sample")),
    }
}

fn part_arg(v: Option<&Val>, ctx: &str) -> Result<PolyMesh, String> {
    match v {
        Some(Val::Mesh(m)) => Ok(m.clone()),
        Some(_) => Err(format!("{ctx}: the first argument must be a part")),
        None => Err(format!("{ctx}: missing the part")),
    }
}

/// A point argument, or the per-vertex `x, y, z` inside an expression.
fn point_or_vertex(p: &Parser, v: Option<&Val>, ctx: &str) -> Result<Vec3, String> {
    if let Some(v) = v {
        return v.as_vec3(ctx);
    }
    let get = |k: &str| match p.vars.get(k) {
        Some(Val::Num(n)) => Some(*n),
        _ => None,
    };
    match (get("x"), get("y"), get("z")) {
        (Some(x), Some(y), Some(z)) => Ok(Vec3::new(x, y, z)),
        _ => Err(format!("{ctx}: needs a point (x, y, z); inside a per-vertex expr= the vertex position is used")),
    }
}

// ---------------------------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------------------------

/// Functions defined here. `None` = not ours.
pub(super) fn call(
    p: &mut Parser,
    name: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    arg_names: &ArgNames,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    if name == "inst" || name == "instance" {
        return inst_ext(p, pos, kw, arg_names, ctx);
    }
    if let Some(r) = sdf_ops::call(p, name, pos, kw, ctx) {
        return Some(r);
    }
    if let Some(r) = mesh_ops::call(p, name, pos, kw, ctx) {
        return Some(r);
    }
    if let Some(r) = multires_ops::call(p, name, pos, kw, ctx) {
        return Some(r);
    }
    if let Some(r) = sculpt_ops::call(p, name, pos, kw, ctx) {
        return Some(r);
    }
    let allowed = allowed_kwargs(name)?;
    // Soft names only when they look like ours: `min(...)` etc. with numbers, measures of a part.
    if matches!(name, "bbox" | "volume" | "area" | "centroid") && !matches!(arg(pos, kw, 0, &["part"]), Some(Val::Mesh(_))) {
        return Some(Err(format!("{ctx}: needs a part: {name}(part)")));
    }
    let res = (|| {
        check_allowed_kwargs(kw, allowed, ctx)?;
        check_positional_count(pos.len(), Some(max_positional(name)), Some(allowed), ctx)?;
        match name {
            "scatter" => scatter(p, pos, kw, line, ctx),
            "scatter_volume" => scatter_volume(pos, kw, ctx),
            "points_of" => points_of(pos, kw, ctx),
            "raycast" => raycast(p, pos, kw, ctx),
            "proximity" | "sample_surface" => proximity(p, name, pos, kw, ctx),
            "dist_to" => dist_to(p, pos, kw, ctx),
            "bbox" => {
                let m = part_arg(arg(pos, kw, 0, &["part"]), ctx)?;
                let bb = m.aabb();
                match kw.get("get").map(|v| v.as_str(ctx)).transpose()? {
                    None => Ok(Val::List(vec![v3(bb.min), v3(bb.max)])),
                    Some("min") => Ok(v3(bb.min)),
                    Some("max") => Ok(v3(bb.max)),
                    Some("size") => Ok(v3(bb.size())),
                    Some("center") => Ok(v3(bb.center())),
                    Some(o) => Err(format!("{ctx}: get= takes \"min\", \"max\", \"size\" or \"center\" (got \"{o}\")")),
                }
            }
            "volume" => Ok(Val::Num(smp::volume(&part_arg(arg(pos, kw, 0, &["part"]), ctx)?))),
            "area" => Ok(Val::Num(smp::area(&part_arg(arg(pos, kw, 0, &["part"]), ctx)?))),
            "centroid" => Ok(v3(smp::centroid(&part_arg(arg(pos, kw, 0, &["part"]), ctx)?))),
            "len" => match arg(pos, kw, 0, &["list"]) {
                Some(Val::List(v)) => Ok(Val::Num(v.len() as f64)),
                Some(Val::Str(s)) => Ok(Val::Num(s.chars().count() as f64)),
                _ => Err(format!("{ctx}: needs a list")),
            },
            "sum" => match arg(pos, kw, 0, &["list"]) {
                Some(Val::List(v)) => {
                    let mut acc = 0.0;
                    for it in v {
                        acc += it.as_num(ctx).map_err(|_| format!("{ctx}: needs a list of numbers"))?;
                    }
                    Ok(Val::Num(finite(acc, "sum", ctx)?))
                }
                _ => Err(format!("{ctx}: needs a list of numbers")),
            },
            _ => maths(name, pos, kw, ctx),
        }
    })();
    Some(res)
}

fn maths(name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let x = || num(arg(pos, kw, 0, &["x"]), f64::NAN, "x", ctx).map_err(|_| format!("{ctx}: needs a number"));
    let out = match name {
        "exp" => x()?.fexp(),
        "log" => {
            let v = x()?;
            if v <= 0.0 {
                return Err(format!("{ctx}: log needs a number > 0 (got {v})"));
            }
            v.fln()
        }
        "floor" => x()?.floor(),
        "ceil" => x()?.ceil(),
        // Half away from zero; adding 0 turns a -0 into 0.
        "round" => x()?.round() + 0.0,
        "sign" => match x()? {
            v if v > 0.0 => 1.0,
            v if v < 0.0 => -1.0,
            _ => 0.0,
        },
        "pow" => {
            let b = num(arg(pos, kw, 1, &["y"]), f64::NAN, "y", ctx).map_err(|_| format!("{ctx}: pow(x, y) needs two numbers"))?;
            x()?.fpowf(b)
        }
        // The same as in a paint formula: the length of (a, b) or (a, b, c).
        "hypot" => {
            let [a, b, c] = [(0, "a"), (1, "b"), (2, "c")].map(|(i, key)| arg(pos, kw, i, &[key]));
            if a.is_none() || b.is_none() {
                return Err(format!("{ctx}: hypot(a, b[, c]) needs two or three numbers"));
            }
            let (a, b, c) = (num(a, 0.0, "a", ctx)?, num(b, 0.0, "b", ctx)?, num(c, 0.0, "c", ctx)?);
            a.fhypot(b).fhypot(c)
        }
        "clamp" => {
            let lo = num(arg(pos, kw, 1, &["lo"]), 0.0, "lo", ctx)?;
            let hi = num(arg(pos, kw, 2, &["hi"]), 1.0, "hi", ctx)?;
            x()?.fmax(lo).fmin(hi)
        }
        // The same order of arguments as in a paint formula; `from` > `to` runs the other way.
        "smoothstep" => {
            let get = |i: usize, key: &str| num(arg(pos, kw, i, &[key]), f64::NAN, key, ctx);
            let (from, to, v) = (get(0, "from")?, get(1, "to")?, get(2, "v")?);
            if from.is_nan() || to.is_nan() || v.is_nan() {
                return Err(format!("{ctx}: smoothstep(from, to, v) needs three numbers"));
            }
            if from == to {
                return Err(format!("{ctx}: smoothstep needs from and to to differ (got {from})"));
            }
            let t = ((v - from) / (to - from)).fmax(0.0).fmin(1.0);
            t * t * (3.0 - 2.0 * t)
        }
        _ => {
            // min / max of numbers or of one list of numbers.
            let items: Vec<&Val> = match pos {
                [Val::List(v)] => v.iter().collect(),
                _ => pos.iter().collect(),
            };
            if items.is_empty() {
                return Err(format!("{ctx}: needs at least one number"));
            }
            let mut acc = items[0].as_num(ctx)?;
            for it in &items[1..] {
                let v = it.as_num(ctx)?;
                acc = if name == "min" { acc.fmin(v) } else { acc.fmax(v) };
            }
            acc
        }
    };
    if !out.is_finite() {
        return Err(format!("{ctx}: non-finite result ({out})"));
    }
    Ok(Val::Num(out))
}

// ---------------------------------------------------------------------------------------------
// N1: point distribution
// ---------------------------------------------------------------------------------------------

/// What a distribution function returns.
#[derive(Clone, Copy, PartialEq)]
enum Get {
    Points,
    Normals,
    Rotations,
    Oriented,
}

fn get_arg(kw: &HashMap<String, Val>, ctx: &str) -> Result<Get, String> {
    match kw.get("get").map(|v| v.as_str(ctx)).transpose()? {
        None | Some("points") | Some("point") => Ok(Get::Points),
        Some("normals") | Some("normal") => Ok(Get::Normals),
        Some("rotations") | Some("rotation") | Some("rot") => Ok(Get::Rotations),
        Some("oriented") | Some("both") => Ok(Get::Oriented),
        Some(o) => Err(format!("{ctx}: get= takes \"points\", \"normals\", \"rotations\" or \"oriented\" (got \"{o}\")")),
    }
}

fn emit(pts: &[OrientedPoint], get: Get) -> Val {
    Val::List(
        pts.iter()
            .map(|q| match get {
                Get::Points => v3(q.pos),
                Get::Normals => v3(q.normal),
                Get::Rotations => v3(sc::euler_xyz_deg(&smp::align_z_to(q.normal))),
                Get::Oriented => Val::List(vec![v3(q.pos), v3(q.normal)]),
            })
            .collect(),
    )
}

fn count_or_density(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<(Option<usize>, Option<f64>), String> {
    let n = arg(pos, kw, 1, &["n", "count"]).map(|v| v.as_num(ctx).and_then(|x| whole_count(x, ctx))).transpose()?;
    let d = kw.get("density").map(|v| v.as_num(ctx)).transpose()?;
    Ok((n, d))
}

fn face_mask(m: &PolyMesh, v: Option<&Val>, ctx: &str) -> Result<Option<Vec<bool>>, String> {
    let Some(v) = v else { return Ok(None) };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a face selector string such as \"top\""))?;
    let sel = marmor_core::selector::FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?;
    let mut mask = vec![false; m.faces.len()];
    for f in sel.select(m) {
        mask[f] = true;
    }
    if !mask.iter().any(|b| *b) {
        return Err(format!("{ctx}: sel=\"{s}\" selects no faces"));
    }
    Ok(Some(mask))
}

/// `scatter(part, n | density=10, seed=0, mode="random"|"poisson", min_dist=0, sel=, density_expr=,
/// normal="face"|"smooth", get=)`: Distribute Points on Faces, with Blender's defaults (Density
/// 10, Distance Min 0, Seed 0, Random).
fn scatter(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, _line: usize, ctx: &str) -> Result<Val, String> {
    let m = part_arg(arg(pos, kw, 0, &["part"]), ctx)?;
    let (count, density) = count_or_density(pos, kw, ctx)?;
    if count.is_some() && density.is_some() {
        return Err(format!("{ctx}: give the number of points n or density= (points per unit area), not both"));
    }
    let density = if count.is_none() { Some(density.unwrap_or(10.0)) } else { None };
    let mut mode = match kw.get("mode") {
        Some(v) => sc::SurfaceMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None if kw.contains_key("min_dist") || kw.contains_key("distance") => sc::SurfaceMode::Poisson,
        None => sc::SurfaceMode::Random,
    };
    let mut min_dist = kw.get("min_dist").or_else(|| kw.get("distance")).map(|v| v.as_num(ctx)).transpose()?;
    if min_dist.is_some() && mode == sc::SurfaceMode::Random {
        return Err(format!("{ctx}: min_dist= applies to mode=\"poisson\""));
    }
    // Blender's Distance Min is 0 by default, and with 0 the Poisson disk keeps every point (the
    // random distribution at the density). With n points (Marmor's) the distance is derived from n.
    if mode == sc::SurfaceMode::Poisson && (min_dist == Some(0.0) || (min_dist.is_none() && count.is_none())) {
        mode = sc::SurfaceMode::Random;
        min_dist = None;
    }
    let smooth = match kw.get("normal").map(|v| v.as_str(ctx)).transpose()? {
        None | Some("face") => false,
        Some("smooth") => true,
        Some(o) => return Err(format!("{ctx}: normal= takes \"face\" or \"smooth\" (got \"{o}\")")),
    };
    let opts = sc::SurfaceOpts {
        count,
        density,
        mode,
        min_dist,
        seed: num(kw.get("seed"), 0.0, "seed", ctx)?,
        faces: face_mask(&m, kw.get("sel").or_else(|| kw.get("faces")), ctx)?,
        smooth_normals: smooth,
    };
    let get = get_arg(kw, ctx)?;
    let pts = match kw.get("density_expr") {
        None => sc::scatter_surface(&m, &opts, |_, _| Ok(1.0)),
        Some(v) => {
            let src = v.as_str(ctx)?.to_string();
            let ve = super::deform_ops::VertexExpr::compile(&src, ctx)?;
            p.with_vertex_expr(&ve, ctx, |eval| {
                let mut i = 0usize;
                sc::scatter_surface(&m, &opts, |q, n| {
                    let c = marmor_core::deformers::VertexCtx { index: i, pos: q, normal: n };
                    i += 1;
                    match eval(&c)? {
                        Val::Num(x) if x.is_finite() => Ok(x),
                        Val::Bool(b) => Ok(if b { 1.0 } else { 0.0 }),
                        _ => Err(format!("{ctx}: density_expr \"{src}\" must give a number")),
                    }
                })
            })
        }
    }
    .map_err(|e| if e.starts_with("line ") { e } else { format!("{ctx}: {e}") })?;
    Ok(emit(&pts, get))
}

/// `scatter_volume(part, n | density=1, mode="random"|"grid", spacing=0.3, seed=0, get=)`:
/// Distribute Points in Volume, with Blender's defaults.
fn scatter_volume(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let m = part_arg(arg(pos, kw, 0, &["part"]), ctx)?;
    let (count, density) = count_or_density(pos, kw, ctx)?;
    let mut spacing = kw.get("spacing").map(|v| v.as_num(ctx)).transpose()?;
    let mode = match kw.get("mode") {
        Some(v) => sc::VolumeMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None if spacing.is_some() => sc::VolumeMode::Grid,
        None => sc::VolumeMode::Random,
    };
    // Blender's defaults: Density 1 (random), Spacing 0.3 (grid).
    let density = if mode == sc::VolumeMode::Random && count.is_none() { Some(density.unwrap_or(1.0)) } else { density };
    if mode == sc::VolumeMode::Grid && spacing.is_none() && count.is_none() && density.is_none() {
        spacing = Some(0.3);
    }
    match mode {
        sc::VolumeMode::Random if count.is_some() && density.is_some() => {
            return Err(format!("{ctx}: give the number of points n or density= (points per unit volume), not both"))
        }
        sc::VolumeMode::Random if spacing.is_some() => return Err(format!("{ctx}: spacing= applies to mode=\"grid\"")),
        sc::VolumeMode::Grid if count.is_some() || density.is_some() => {
            return Err(format!("{ctx}: mode=\"grid\" takes spacing= (not a count or density)"))
        }
        _ => {}
    }
    let o = sc::VolumeOpts { mode, count, density, spacing, seed: num(kw.get("seed"), 0.0, "seed", ctx)? };
    let pts = sc::scatter_volume(&m, &o).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(emit(&pts, get_arg(kw, ctx)?))
}

/// `points_of(part, "verts"|"edges"|"faces", sel=, get=)`.
fn points_of(pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let m = part_arg(arg(pos, kw, 0, &["part"]), ctx)?;
    let el = match arg(pos, kw, 1, &["what", "domain"]) {
        Some(v) => sc::Element::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => sc::Element::Verts,
    };
    let mask = match kw.get("sel") {
        None => None,
        Some(v) => {
            let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a selector string"))?;
            Some(match el {
                sc::Element::Faces => face_mask(&m, Some(v), ctx)?.unwrap_or_default(),
                sc::Element::Verts => {
                    let sel = marmor_core::selection::VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?;
                    let mut mask = vec![false; m.verts.len()];
                    for v in sel.select(&m) {
                        mask[v] = true;
                    }
                    mask
                }
                sc::Element::Edges => {
                    let sel = marmor_core::selector::EdgeSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?;
                    let chosen: marmor_core::hash::HashSet<(usize, usize)> =
                        sel.select(&m).into_iter().map(|(a, b)| marmor_core::mesh::edge_key(a, b)).collect();
                    sc::sorted_edges(&m).iter().map(|(e, _)| chosen.contains(e)).collect()
                }
            })
        }
    };
    let pts = sc::points_of(&m, el, mask.as_deref());
    Ok(emit(&pts, get_arg(kw, ctx)?))
}

// ---------------------------------------------------------------------------------------------
// N2: sampling queries
// ---------------------------------------------------------------------------------------------

/// `raycast(part, origin, dir, get=)` -> `(hit, point, normal, dist)`; a miss gives
/// `(false, origin, (0, 0, 0), -1)`.
fn raycast(p: &Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let s = part_sampler(p, arg(pos, kw, 0, &["part"]), ctx)?;
    let o = arg(pos, kw, 1, &["origin", "from"]).ok_or(format!("{ctx}: missing origin (x, y, z)"))?.as_vec3(ctx)?;
    let d = arg(pos, kw, 2, &["dir", "direction"]).ok_or(format!("{ctx}: missing dir (x, y, z)"))?.as_vec3(ctx)?;
    if d.len_sq() == 0.0 {
        return Err(format!("{ctx}: dir must not be (0, 0, 0)"));
    }
    let h = s.raycast(o, d);
    let (hit, pt, n, dist) = match h {
        Some(h) => (true, h.point, h.normal, h.dist),
        None => (false, o, Vec3::ZERO, -1.0),
    };
    match kw.get("get").map(|v| v.as_str(ctx)).transpose()? {
        None | Some("all") => Ok(Val::List(vec![Val::Bool(hit), v3(pt), v3(n), Val::Num(dist)])),
        Some("hit") => Ok(Val::Bool(hit)),
        Some("point") | Some("position") => Ok(v3(pt)),
        Some("normal") => Ok(v3(n)),
        Some("dist") | Some("distance") => Ok(Val::Num(dist)),
        Some(o) => Err(format!("{ctx}: get= takes \"hit\", \"point\", \"normal\", \"dist\" or \"all\" (got \"{o}\")")),
    }
}

/// `proximity(part, p, get=)` -> `(point, normal, dist)` (face normal) and
/// `sample_surface(part, p, get=)` -> `(point, normal, face)` (smooth normal, face index).
fn proximity(p: &Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let s = part_sampler(p, arg(pos, kw, 0, &["part"]), ctx)?;
    let q = point_or_vertex(p, arg(pos, kw, 1, &["p", "point"]), ctx)?;
    let h = s.closest(q).ok_or(format!("{ctx}: the part has no faces"))?;
    let smooth = name == "sample_surface";
    let n = if smooth { h.smooth_normal } else { h.normal };
    let get = kw.get("get").map(|v| v.as_str(ctx)).transpose()?;
    match get {
        None | Some("all") if smooth => Ok(Val::List(vec![v3(h.point), v3(n), Val::Num(h.face as f64)])),
        None | Some("all") => Ok(Val::List(vec![v3(h.point), v3(n), Val::Num(h.dist)])),
        Some("point") | Some("position") => Ok(v3(h.point)),
        Some("normal") => Ok(v3(n)),
        Some("dist") | Some("distance") => Ok(Val::Num(h.dist)),
        Some("face") => Ok(Val::Num(h.face as f64)),
        Some("inside") if !smooth => Ok(Val::Bool(!s.mesh.surface && s.inside(q))),
        Some(o) => Err(format!("{ctx}: get= takes \"point\", \"normal\", \"dist\", \"face\"{} or \"all\" (got \"{o}\")", if smooth { "" } else { ", \"inside\"" })),
    }
}

/// `dist_to(part)` (inside a per-vertex expression: from the vertex) or `dist_to(part, p)`;
/// `signed=true` is negative inside a solid.
fn dist_to(p: &Parser, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let s = part_sampler(p, arg(pos, kw, 0, &["part"]), ctx)?;
    let q = point_or_vertex(p, arg(pos, kw, 1, &["p", "point"]), ctx)?;
    let d = s.closest(q).ok_or(format!("{ctx}: the part has no faces"))?.dist;
    let signed = kw.get("signed").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    if signed && s.mesh.surface {
        return Err(format!("{ctx}: signed=true needs a closed solid (this part is an open surface)"));
    }
    Ok(Val::Num(if signed && s.inside(q) { -d } else { d }))
}

// ---------------------------------------------------------------------------------------------
// inst(..., align=, rot_random=, scale_random=, seed=) and oriented points
// ---------------------------------------------------------------------------------------------

const INST_EXT_KEYS: &[&str] = &["align", "rot_random", "scale_random", "seed"];

/// `(point, normal)` pairs as produced by `get="oriented"`.
fn oriented_list(v: &Val, ctx: &str) -> Option<Result<Vec<(Vec3, Vec3)>, String>> {
    let Val::List(items) = v else { return None };
    let is_pair = |it: &Val| matches!(it, Val::List(pr) if pr.len() == 2 && matches!(&pr[0], Val::List(a) if a.len() == 3));
    if items.is_empty() || !items.iter().all(is_pair) {
        return None;
    }
    Some(
        items
            .iter()
            .map(|it| match it {
                Val::List(pr) => Ok((pr[0].as_vec3(ctx)?, pr[1].as_vec3(ctx)?)),
                _ => unreachable!(),
            })
            .collect(),
    )
}

/// `inst` with the N1 keywords or oriented points; `None` hands plain calls to the original code.
fn inst_ext(p: &mut Parser, pos: &[Val], kw: &HashMap<String, Val>, arg_names: &ArgNames, ctx: &str) -> Option<Result<Val, String>> {
    let at_val = kw.get("at").or_else(|| kw.get("pos")).or_else(|| pos.get(1));
    let oriented = at_val.and_then(|v| oriented_list(v, ctx));
    if oriented.is_none() && !INST_EXT_KEYS.iter().any(|k| kw.contains_key(*k)) {
        return None;
    }
    Some((|| {
        let allowed = &[
            "part", "mesh", "proto", "at", "pos", "rot", "rotate", "scale", "group", "parent", "name", "align", "rot_random", "scale_random",
            "seed",
        ];
        check_allowed_kwargs(kw, allowed, ctx)?;
        check_positional_count(pos.len(), Some(4), Some(allowed), ctx)?;
        let proto = kw
            .get("part")
            .or_else(|| kw.get("mesh"))
            .or_else(|| kw.get("proto"))
            .or_else(|| pos.first())
            .ok_or(format!("{ctx}: missing prototype mesh"))?
            .as_mesh(ctx)?;
        let at_val = at_val.ok_or(format!("{ctx}: missing at=(x,y,z) or at=[(x,y,z), ...]"))?;
        let (points, normals): (Vec<Vec3>, Option<Vec<Vec3>>) = match oriented {
            Some(r) => {
                let pairs = r?;
                (pairs.iter().map(|q| q.0).collect(), Some(pairs.iter().map(|q| q.1).collect()))
            }
            None => (if let Ok(v) = at_val.as_vec3(ctx) { vec![v] } else { at_val.as_vec3_list(ctx)? }, None),
        };
        let n = points.len();
        if n == 0 {
            return Err(format!("{ctx}: at list must not be empty"));
        }
        if n > sc::MAX_POINTS {
            return Err(format!("{ctx}: {n} instances (at most {})", sc::MAX_POINTS));
        }
        // Per-instance lists or one value for all.
        let per = |v: Option<&Val>, what: &str| -> Result<Option<Vec<Vec3>>, String> {
            let Some(v) = v else { return Ok(None) };
            if let Ok(one) = v.as_vec3(ctx) {
                return Ok(Some(vec![one; n]));
            }
            let list = v.as_vec3_list(ctx)?;
            match list.len() {
                1 => Ok(Some(vec![list[0]; n])),
                k if k == n => Ok(Some(list)),
                k => Err(format!("{ctx}: {what} list length ({k}) must match at length ({n})")),
            }
        };
        let rots = per(kw.get("rot").or_else(|| kw.get("rotate")).or_else(|| pos.get(2)), "rot")?.unwrap_or_else(|| vec![Vec3::ZERO; n]);
        let scales: Vec<Vec3> = match kw.get("scale").or_else(|| pos.get(3)) {
            None => vec![Vec3::splat(1.0); n],
            Some(Val::Num(s)) => vec![Vec3::splat(*s); n],
            Some(Val::List(items)) if items.iter().all(|v| matches!(v, Val::Num(_))) && items.len() != 3 => {
                if items.len() != n {
                    return Err(format!("{ctx}: scale list length ({}) must match at length ({n})", items.len()));
                }
                items.iter().map(|v| v.as_num(ctx).map(Vec3::splat)).collect::<Result<_, _>>()?
            }
            Some(v) => per(Some(v), "scale")?.unwrap_or_default(),
        };
        if scales.iter().any(|s| !(s.x > 1e-9 && s.y > 1e-9 && s.z > 1e-9) || !s.is_finite()) {
            return Err(format!("{ctx}: scale components must be positive"));
        }
        // Alignment: "normal" (oriented points), a part (nearest surface normal), a direction,
        // or "none".
        let align: Option<Vec<Vec3>> = match kw.get("align") {
            None => normals,
            Some(Val::Str(s)) if s == "none" => None,
            Some(Val::Str(s)) if s == "normal" => Some(normals.ok_or(format!(
                "{ctx}: align=\"normal\" needs oriented points (scatter(..., get=\"oriented\")) or align=part to take normals from a part's surface"
            ))?),
            Some(Val::Mesh(m)) => {
                let s = MeshSampler::new(m);
                Some(points.iter().map(|q| s.closest(*q).map(|h| h.smooth_normal).unwrap_or(Vec3::Z)).collect())
            }
            Some(Val::Str(s)) => return Err(format!("{ctx}: align= takes \"normal\", \"none\", a part or a direction (x, y, z) (got \"{s}\")")),
            Some(v) => Some(vec![v.as_vec3(ctx)?; n]),
        };
        let rot_random = match kw.get("rot_random") {
            None => Vec3::ZERO,
            Some(Val::Num(r)) => Vec3::new(0.0, 0.0, *r),
            Some(v) => v.as_vec3(ctx)?,
        };
        let scale_random = match kw.get("scale_random") {
            None => (1.0, 1.0),
            Some(Val::Num(s)) if (0.0..1.0).contains(s) => (1.0 - s, 1.0 + s),
            Some(Val::Num(s)) => return Err(format!("{ctx}: scale_random= must be in 0..1 (factor 1 +- s) or (lo, hi) (got {s})")),
            Some(Val::List(v)) if v.len() == 2 => {
                let (lo, hi) = (v[0].as_num(ctx)?, v[1].as_num(ctx)?);
                if !(lo > 0.0 && hi >= lo && hi.is_finite()) {
                    return Err(format!("{ctx}: scale_random=(lo, hi) needs 0 < lo <= hi"));
                }
                (lo, hi)
            }
            Some(_) => return Err(format!("{ctx}: scale_random= must be a number s (factor 1 +- s) or (lo, hi)")),
        };
        let jitter = sc::InstanceJitter { rot: rot_random, scale: scale_random, seed: num(kw.get("seed"), 0.0, "seed", ctx)? };
        let mut transforms = Vec::with_capacity(n);
        for i in 0..n {
            let nrm = align.as_ref().map(|nr| nr[i]);
            let t = sc::instance_trs(points[i], nrm, rots[i], scales[i], Some((&jitter, i)))
                .ok_or(format!("{ctx}: instance {i} has a degenerate transform"))?;
            transforms.push(t);
        }
        let grp = kw.get("group").or_else(|| kw.get("parent")).map(|v| v.as_str(ctx).map(str::to_string)).transpose()?;
        let default_name = arg_names
            .pos
            .first()
            .and_then(|o| o.as_deref())
            .or_else(|| arg_names.kw.get("part").map(String::as_str))
            .or_else(|| arg_names.kw.get("proto").map(String::as_str))
            .map(|s| s.trim_start_matches('_'))
            .filter(|s| !s.is_empty())
            .unwrap_or("inst");
        let inst_name = kw.get("name").map(|v| v.as_str(ctx)).transpose()?.unwrap_or(default_name).to_string();
        let added = p.scene.add_instances(inst_name, proto, transforms, grp).map_err(|e| format!("{ctx}: {e}"))?;
        Ok(Val::Num(added as f64))
    })())
}
