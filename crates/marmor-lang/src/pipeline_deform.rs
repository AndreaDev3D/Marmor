//! Marmor-Pipe bindings for the deformers (parity backlog F5, D2, N2, D4-D10, S1): the scalar
//! functions `random`, `rand`, `noise`, `voronoi`, the pipe ops `displace`, `set_position`, and the
//! `deform(...)` extensions (lattice grids, Simple Deform limits / origin / locks, `sel=`), the
//! smoothing ops `laplacian_smooth`, `corrective_smooth`, `smooth_verts(sel=)`, the mesh filters
//! `inflate`, `relax`, `sharpen`, `warp`, `wave`, and the cage deforms `mesh_deform`,
//! `surface_deform`, `laplacian_deform`.
//! Engine code lives in `marmor_core::noise` and `marmor_core::deformers`.
//!
//! `call` runs before the built-in function table, `dispatch` before the built-in op table; each
//! returns `None` for names (or argument shapes) that are not ours, so existing scripts take the
//! original code paths.

use super::{check_allowed_kwargs, check_positional_count, edit_falloff_args, tokenize, whole_count, Parser, Tok, Val};
use marmor_core::blender_tex::BlenderTexture;
use marmor_core::deformers::{self as df, Direction, DisplaceOpts, Influence, TexSpace, TextureOpts, VertexCtx};
use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, Texture, VoronoiFeature};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Scalar functions defined here (for "did you mean" hints and the built-in name check).
pub(super) const FUNCS: &[&str] = &["rand", "noise", "voronoi"];

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] =
    &[
        "displace", "set_position", "laplacian_smooth", "corrective_smooth", "inflate", "relax", "sharpen", "warp", "wave", "mesh_deform",
        "surface_deform", "laplacian_deform", "vertex_warp",
    ];

/// Keywords each op accepts.
fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "displace" => &[
            "strength", "tex", "scale", "roughness", "feature", "direction", "dir", "midlevel", "space", "seed", "expr", "sel", "falloff",
            "falloff_type", "connected", "subdivs", "texture", "noise_scale", "noise_depth", "noise_basis", "noise_type", "turbulence", "intensity", "contrast",
            "cloud_type", "wood_type", "marble_type", "noise_basis_2", "progression", "use_flip_axis", "stucci_type", "musgrave_type",
            "dimension_max", "lacunarity", "octaves", "offset", "gain", "noise_intensity", "distance_metric", "color_mode", "weight_1",
            "weight_2", "weight_3", "weight_4", "minkovsky_exponent", "distortion", "noise_distortion", "texture_coords", "texture_object",
        ],
        "set_position" => &["expr", "position", "offset", "sel", "falloff", "falloff_type", "connected", "subdivs"],
        "laplacian_smooth" => &[
            "lambda", "factor", "lambda_border", "iterations", "repeat", "preserve_volume", "normalized", "sel", "falloff", "falloff_type", "connected",
            "axes", "method", "vgroup", "invert_vgroup",
        ],
        "corrective_smooth" => &["rest", "factor", "iterations", "repeat", "scale", "smooth_type", "only_smooth", "pin_boundaries", "vgroup", "invert_vgroup", "sel", "falloff", "falloff_type", "connected"],
        "inflate" => &["d", "distance", "sel", "falloff", "falloff_type", "connected"],
        "relax" | "sharpen" => &["factor", "iterations", "repeat", "sel", "falloff", "falloff_type", "connected"],
        "warp" => &[
            "from", "to", "radius", "strength", "falloff_type", "falloff_curve", "preserve_volume", "rot", "scale", "sel", "subdivs", "vgroup",
            "invert_vgroup", "texture", "noise_scale", "noise_depth", "noise_basis", "noise_type", "turbulence", "intensity", "contrast",
            "cloud_type", "wood_type", "marble_type", "noise_basis_2", "progression", "use_flip_axis", "stucci_type", "musgrave_type",
            "dimension_max", "lacunarity", "octaves", "offset", "gain", "noise_intensity", "distance_metric", "color_mode", "weight_1",
            "weight_2", "weight_3", "weight_4", "minkovsky_exponent", "distortion", "noise_distortion", "texture_coords", "texture_object",
        ],
        "mesh_deform" => &["cage", "deformed", "precision", "dynamic", "method", "sel", "falloff", "falloff_type", "connected", "subdivs"],
        "surface_deform" => &["target", "deformed", "falloff", "strength", "sparse_bind", "vgroup", "invert_vgroup", "method", "sel", "subdivs"],
        "laplacian_deform" => &["anchors", "iterations", "repeat", "subdivs", "method"],
        "vertex_warp" => &["angle", "warp_angle", "offset_angle", "center", "view", "min", "max", "sel"],
        "wave" => &[
            "time", "height", "width", "narrowness", "speed", "axis", "start", "falloff", "normals", "cyclic", "time_offset", "lifetime",
            "damping", "sel", "subdivs", "texture", "noise_scale", "noise_depth", "noise_basis", "noise_type", "turbulence", "intensity", "contrast",
            "cloud_type", "wood_type", "marble_type", "noise_basis_2", "progression", "use_flip_axis", "stucci_type", "musgrave_type",
            "dimension_max", "lacunarity", "octaves", "offset", "gain", "noise_intensity", "distance_metric", "color_mode", "weight_1",
            "weight_2", "weight_3", "weight_4", "minkovsky_exponent", "distortion", "noise_distortion", "texture_coords", "texture_object",
        ],
        _ => return None,
    })
}

fn max_positional(op: &str) -> usize {
    match op {
        "displace" => 2,
        "set_position" | "inflate" | "vertex_warp" => 1,
        "laplacian_smooth" | "relax" | "sharpen" | "wave" | "mesh_deform" | "surface_deform" | "laplacian_deform" => 2,
        "corrective_smooth" | "warp" => 3,
        _ => 0,
    }
}

/// The keywords each positional argument of a deformer stands for (index = position after the
/// piped part). A value given both ways is refused instead of one being dropped silently.
fn positional_keys(op: &str) -> &'static [&'static [&'static str]] {
    match op {
        "displace" => &[&["strength"], &["texture", "tex"]],
        "set_position" => &[&["expr", "position"]],
        "laplacian_smooth" => &[&["lambda", "factor"], &["iterations", "repeat"]],
        "corrective_smooth" => &[&["rest"], &["factor"], &["iterations", "repeat"]],
        "inflate" => &[&["d", "distance"]],
        "relax" => &[&["iterations", "repeat"], &["factor"]],
        "sharpen" | "smooth_verts" => &[&["factor"], &["iterations", "repeat"]],
        "warp" => &[&["from"], &["to"], &["radius"]],
        "wave" => &[&["time"], &["height"]],
        "mesh_deform" => &[&["cage"], &["deformed"]],
        "surface_deform" => &[&["target"], &["deformed"]],
        "laplacian_deform" => &[&["anchors"], &["iterations", "repeat"]],
        "cast" => &[&["shape"], &["factor"]],
        "vertex_warp" => &[&["angle", "warp_angle"]],
        _ => &[],
    }
}

fn check_positional_keywords(op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<(), String> {
    for (i, keys) in positional_keys(op).iter().enumerate().take(pos.len()) {
        if let Some(k) = keys.iter().find(|k| kw.contains_key(**k)) {
            return Err(format!("{ctx}: argument {} is given twice, by position and as {k}=", i + 1));
        }
    }
    Ok(())
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn opt_num(kw: &HashMap<String, Val>, keys: &[&str], ctx: &str) -> Result<Option<f64>, String> {
    keys.iter().find_map(|k| kw.get(*k)).map(|v| v.as_num(ctx)).transpose()
}

fn finite(v: f64, what: &str, ctx: &str) -> Result<f64, String> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(format!("{ctx}: {what} must be finite (got {v})"))
    }
}

// ---------------------------------------------------------------------------------------------
// Scalar functions (F5)
// ---------------------------------------------------------------------------------------------

/// A point from `f(x, y, z, ...)` or `f((x, y, z), ...)`; returns it and the number of positional
/// arguments it used.
fn point_args(pos: &[Val], ctx: &str) -> Result<(Vec3, usize), String> {
    match pos.first() {
        Some(Val::List(_)) => Ok((pos[0].as_vec3(ctx)?, 1)),
        Some(_) if pos.len() >= 3 => Ok((Vec3::new(pos[0].as_num(ctx)?, pos[1].as_num(ctx)?, pos[2].as_num(ctx)?), 3)),
        _ => Err(format!("{ctx}: needs a point: x, y, z or (x, y, z)")),
    }
}

fn seed_arg(v: Option<&Val>, ctx: &str) -> Result<f64, String> {
    finite(v.map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0), "seed", ctx)
}

/// `random(seed)`, `rand(lo, hi, seed)`, `noise(x, y, z, ...)`, `voronoi(x, y, z, ...)`, and the
/// functional form `op(part, ...)` of the ops in [`OPS`]. `None` = not ours (`random(sel, ratio)` with a selection is the selector function).
pub(super) fn call(
    p: &mut Parser,
    name: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    let res = match name {
        "random" if pos.len() <= 1 && pos.iter().all(|v| matches!(v, Val::Num(_))) && kw.keys().all(|k| k == "seed") => {
            seed_arg(arg(pos, kw, 0, &["seed"]), ctx).map(|s| Val::Num(nz::random(s)))
        }
        "rand" => (|| {
            check_allowed_kwargs(kw, &["lo", "hi", "seed"], ctx)?;
            check_positional_count(pos.len(), Some(3), None, ctx)?;
            let lo = finite(arg(pos, kw, 0, &["lo"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0), "lo", ctx)?;
            let hi = finite(arg(pos, kw, 1, &["hi"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0), "hi", ctx)?;
            let seed = seed_arg(arg(pos, kw, 2, &["seed"]), ctx)?;
            Ok(Val::Num(lo + (hi - lo) * nz::random(seed)))
        })(),
        "noise" => (|| {
            check_allowed_kwargs(kw, &["scale", "octaves", "roughness", "seed"], ctx)?;
            let (pt, used) = point_args(pos, ctx)?;
            check_positional_count(pos.len(), Some(used), None, ctx)?;
            let scale = finite(opt_num(kw, &["scale"], ctx)?.unwrap_or(1.0), "scale", ctx)?;
            let octaves = octaves_arg(kw, 1, ctx)?;
            let rough = finite(opt_num(kw, &["roughness"], ctx)?.unwrap_or(0.5), "roughness", ctx)?;
            let seed = nz::seed_bits(seed_arg(kw.get("seed"), ctx)?);
            Ok(Val::Num(nz::fbm(pt * scale, octaves, rough, seed)))
        })(),
        "voronoi" => (|| {
            check_allowed_kwargs(kw, &["scale", "seed", "feature"], ctx)?;
            let (pt, used) = point_args(pos, ctx)?;
            check_positional_count(pos.len(), Some(used), None, ctx)?;
            let scale = finite(opt_num(kw, &["scale"], ctx)?.unwrap_or(1.0), "scale", ctx)?;
            let seed = nz::seed_bits(seed_arg(kw.get("seed"), ctx)?);
            let feature = match kw.get("feature") {
                Some(v) => VoronoiFeature::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
                None => VoronoiFeature::F1,
            };
            Ok(Val::Num(nz::voronoi(pt * scale, feature, seed)))
        })(),
        op if OPS.contains(&op) => match pos.first() {
            Some(Val::Mesh(base)) => p.apply_pipe_op(base.clone(), op, pos[1..].to_vec(), kw.clone(), line).map(Val::Mesh),
            _ => Err(format!("{ctx}: requires target mesh as first argument (or use `mesh | {op}(...)`)")),
        },
        _ => return None,
    };
    Some(res)
}

fn octaves_arg(kw: &HashMap<String, Val>, def: usize, ctx: &str) -> Result<usize, String> {
    match opt_num(kw, &["octaves"], ctx)? {
        None => Ok(def),
        Some(v) => {
            let n = whole_count(v, ctx)?;
            if n == 0 || n > nz::MAX_OCTAVES {
                return Err(format!("{ctx}: octaves must be 1..={} (got {n})", nz::MAX_OCTAVES));
            }
            Ok(n)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pipe ops
// ---------------------------------------------------------------------------------------------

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
    if let Err(e) = check_positional_keywords(op, pos, kw, ctx) {
        return Some(Err(e));
    }
    if op == "smooth_verts" {
        // With a selection or a vertex group: the same smoothing with per-vertex weights applied at
        // every iteration, as Blender's Smooth modifier (the plain form keeps its code path).
        let limited = ["sel", "falloff", "falloff_type", "connected", "axes", "vgroup", "invert_vgroup"].iter().any(|k| kw.contains_key(*k));
        return limited.then(|| filter(mesh, op, pos, kw, ctx));
    }
    if op == "deform" {
        // Simple Deform (Blender's formulas and axis meaning) and the new keywords take the
        // extended path; `curve` and the plain 8-corner lattice keep their original one.
        return (deform_is_extended(kw) || deform_is_simple(pos, kw)).then(|| deform_ext(p, mesh, pos, kw, ctx, op_id));
    }
    let allowed = allowed_kwargs(op)?;
    let res = (|| {
        check_allowed_kwargs(kw, allowed, ctx)?;
        check_positional_count(pos.len(), Some(max_positional(op)), Some(allowed), ctx)?;
        match op {
            "displace" => displace(p, mesh, pos, kw, ctx, op_id),
            "set_position" => set_position(p, mesh, pos, kw, ctx, op_id),
            "laplacian_smooth" => laplacian_smooth(mesh, pos, kw, ctx),
            "corrective_smooth" => corrective_smooth(mesh, pos, kw, ctx),
            "inflate" | "relax" | "sharpen" => filter(mesh, op, pos, kw, ctx),
            "warp" => warp(p, mesh, pos, kw, ctx, op_id),
            "wave" => wave(p, mesh, pos, kw, ctx, op_id),
            "mesh_deform" => mesh_deform(p, mesh, pos, kw, ctx, op_id),
            "surface_deform" => surface_deform(p, mesh, pos, kw, ctx, op_id),
            "laplacian_deform" => laplacian_deform(p, mesh, pos, kw, ctx, op_id),
            "vertex_warp" => vertex_warp(mesh, pos, kw, ctx),
            _ => Err(format!("{ctx}: unknown deform op '{op}'")),
        }
    })();
    Some(res)
}

fn budget(p: &Parser) -> usize {
    if p.scene.max_faces_per_part > 0 { p.scene.max_faces_per_part } else { 1_000_000 }
}

fn subdivs_arg(kw: &HashMap<String, Val>, ctx: &str) -> Result<usize, String> {
    whole_count(opt_num(kw, &["subdivs"], ctx)?.unwrap_or(0.0), ctx)
}

/// `sel="..."` (vertex selection language; face words select the faces' vertices) with
/// `falloff=`, `falloff_type=`, `connected=`.
pub(super) fn influence_arg(kw: &HashMap<String, Val>, ctx: &str) -> Result<Influence, String> {
    let prop = edit_falloff_args(kw, ctx)?;
    let sel = match kw.get("sel") {
        None => None,
        Some(v) => {
            let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a selector string such as \"top\" or \"z>0.4\""))?;
            Some(marmor_core::selection::VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?)
        }
    };
    if sel.is_none() && prop.radius > 0.0 {
        return Err(format!("{ctx}: falloff= needs a selection: sel=\"...\""));
    }
    Ok(Influence { sel, prop })
}

fn direction_arg(v: Option<&Val>, ctx: &str) -> Result<Direction, String> {
    match v {
        None => Ok(Direction::Normal),
        Some(Val::Str(s)) => Direction::parse_name(s).map_err(|e| format!("{ctx}: {e}")),
        Some(other) => Ok(Direction::Axis(other.as_vec3(ctx)?)),
    }
}

/// Variables an expression sees for each vertex.
const EXPR_VARS: [&str; 7] = ["x", "y", "z", "nx", "ny", "nz", "index"];

/// A per-vertex expression: the token list of a quoted expression, evaluated by the script's own
/// expression evaluator once per vertex with `x, y, z` (position), `nx, ny, nz` (unit vertex
/// normal) and `index` bound, plus every script variable and `def` macro.
pub(super) struct VertexExpr {
    src: String,
    toks: Vec<(Tok, usize)>,
    /// Stored attributes the expression reads, with one value per element (see `bind_attrs`).
    pub(super) binds: Vec<(String, Vec<Val>)>,
}

impl VertexExpr {
    pub(super) fn compile(src: &str, ctx: &str) -> Result<Self, String> {
        let toks = tokenize(src).map_err(|e| format!("{ctx}: expr \"{src}\": {}", strip_line(&e)))?;
        if toks.len() <= 1 {
            return Err(format!("{ctx}: expr is empty"));
        }
        if toks.iter().any(|(t, _)| matches!(t, Tok::Newline | Tok::Pipe)) {
            return Err(format!("{ctx}: expr \"{src}\" must be a single expression (no new lines, ';' or '|')"));
        }
        Ok(Self { src: src.to_string(), toks, binds: Vec::new() })
    }

    /// Names (identifiers) the expression uses.
    pub(super) fn idents(&self) -> Vec<String> {
        self.toks.iter().filter_map(|(t, _)| if let Tok::Ident(s) = t { Some(s.clone()) } else { None }).collect()
    }
}

fn strip_line(e: &str) -> &str {
    match e.strip_prefix("line ") {
        Some(rest) => rest.split_once(": ").map(|(_, r)| r).unwrap_or(e),
        None => e,
    }
}

impl Parser<'_> {
    /// Run `body` with `expr`'s tokens swapped in. `body` gets an evaluator that binds the vertex
    /// variables and evaluates the expression; the parser state is restored afterwards.
    pub(super) fn with_vertex_expr<R>(
        &mut self,
        expr: &VertexExpr,
        ctx: &str,
        body: impl FnOnce(&mut dyn FnMut(&VertexCtx) -> Result<Val, String>) -> Result<R, String>,
    ) -> Result<R, String> {
        // The expression's tokens go after the script's own (whose positions `def` macros keep).
        let start = self.toks.len();
        self.toks.extend(expr.toks.iter().cloned());
        self.has_if |= super::expr_ops::uses_if(&expr.toks);
        let saved_pos = self.pos;
        let saved_vars: Vec<Option<Val>> = EXPR_VARS.iter().map(|k| self.vars.get(*k).cloned()).collect();
        let saved_binds: Vec<Option<Val>> = expr.binds.iter().map(|(k, _)| self.vars.get(k).cloned()).collect();
        let (macro_calls, comp_steps) = (self.macro_calls, self.comp_steps);
        let outer = std::mem::replace(&mut self.in_formula, true);
        let res = {
            let mut eval = |c: &VertexCtx| -> Result<Val, String> {
                let vals = [c.pos.x, c.pos.y, c.pos.z, c.normal.x, c.normal.y, c.normal.z, c.index as f64];
                for (k, v) in EXPR_VARS.iter().zip(vals) {
                    self.vars.insert((*k).to_string(), Val::Num(v));
                }
                for (k, vs) in &expr.binds {
                    self.vars.insert(k.clone(), vs.get(c.index).cloned().unwrap_or(Val::Num(0.0)));
                }
                // Each vertex is a fresh evaluation: per-script limits count once, not per vertex.
                self.macro_calls = macro_calls;
                self.comp_steps = comp_steps;
                self.pos = start;
                let v = self.parse_pipe().map_err(|e| format!("{ctx}: expr \"{}\": {}", expr.src, strip_line(&e)))?;
                if !matches!(self.peek(), Tok::Eof) {
                    return Err(format!("{ctx}: expr \"{}\": unexpected {} after the expression", expr.src, self.peek().describe()));
                }
                Ok(v)
            };
            body(&mut eval)
        };
        self.toks.truncate(start);
        self.pos = saved_pos;
        self.macro_calls = macro_calls;
        self.comp_steps = comp_steps;
        self.in_formula = outer;
        for (k, old) in EXPR_VARS.iter().zip(saved_vars) {
            match old {
                Some(v) => {
                    self.vars.insert((*k).to_string(), v);
                }
                None => {
                    self.vars.remove(*k);
                }
            }
        }
        for ((k, _), old) in expr.binds.iter().zip(saved_binds) {
            match old {
                Some(v) => {
                    self.vars.insert(k.clone(), v);
                }
                None => {
                    self.vars.remove(k);
                }
            }
        }
        res
    }
}

/// Marmor's own displacement textures under their explicit names (the names they had before
/// `texture=` took Blender's textures); `random` and the other names Blender does not use still
/// reach them directly.
const MARMOR_TEXTURES: &str = "marmor_noise, marmor_clouds, marmor_voronoi, marmor_marble, marmor_wood, marmor_blend, random";

/// Settings read only by Marmor's own textures.
const MARMOR_TEX_KWARGS: [&str; 5] = ["scale", "octaves", "roughness", "feature", "seed"];

/// The Marmor texture a `texture=` name stands for, if it names one: `marmor_<name>`, or an old name
/// that is not one of Blender's texture types.
fn marmor_texture_name(name: &str) -> Option<String> {
    let n = name.trim().to_ascii_lowercase();
    if let Some(rest) = n.strip_prefix("marmor_") {
        return Some(rest.to_string());
    }
    matches!(n.as_str(), "random" | "white" | "white_noise" | "perlin" | "fbm" | "worley" | "cells").then_some(n)
}

/// `displace(strength=1, texture="none", direction="normal", midlevel=0.5, space="local",
/// <Blender texture settings>, texture_coords="local", sel=, falloff=, subdivs=0)`,
/// `displace(strength, texture="marmor_noise", scale=1, octaves=, roughness=, feature=, seed=0)`
/// or `displace(strength, expr="...")`.
fn displace(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let strength = finite(arg(pos, kw, 0, &["strength"]).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0), "strength", ctx)?;
    let expr = kw.get("expr").map(|v| v.as_str(ctx).map(str::to_string)).transpose()?;
    let tex_v = arg(pos, kw, 1, &["texture", "tex"]);
    if expr.is_some() && tex_v.is_some() {
        return Err(format!("{ctx}: give either texture= or expr=, not both"));
    }
    let midlevel = opt_num(kw, &["midlevel"], ctx)?.unwrap_or(if expr.is_some() { 0.0 } else { 0.5 });
    // Blender's Space (of the X / Y / Z / RGB to XYZ directions): Marmor parts have a position
    // (the part origin) but no rotation or scale, so local and global directions are the same; the
    // texture is placed from the part origin (local) or the world origin (global).
    let space = match kw.get("space").map(|v| v.as_str(ctx)).transpose()? {
        None => TexSpace::Local,
        Some(s) => match s.trim().to_ascii_lowercase().as_str() {
            "local" | "object" => TexSpace::Local,
            "global" | "world" => TexSpace::Global,
            o => return Err(format!("{ctx}: unknown space '{o}' (use \"local\" or \"global\")")),
        },
    };
    let opts = DisplaceOpts {
        strength,
        midlevel: finite(midlevel, "midlevel", ctx)?,
        direction: direction_arg(kw.get("direction").or_else(|| kw.get("dir")), ctx)?,
        subdivs: subdivs_arg(kw, ctx)?,
        influence: influence_arg(kw, ctx)?,
    };
    let max_faces = budget(p);
    let wrap = |e: String| if e.starts_with("line ") { e } else { format!("{ctx}: {e}") };
    let blender_kw = || super::tex_ops::TEXTURE_KWARGS.iter().find(|k| **k != "octaves" && kw.contains_key(**k));
    if let Some(src) = expr {
        if let Some(k) = MARMOR_TEX_KWARGS.iter().find(|k| kw.contains_key(**k)).or_else(blender_kw) {
            return Err(format!("{ctx}: {k}= is a texture setting; with expr= call noise()/voronoi() in the expression instead"));
        }
        let mut ve = VertexExpr::compile(&src, ctx)?;
        super::attr_ops::bind_point_attrs(&mut ve, mesh, opts.subdivs, ctx)?;
        super::attr_ops::bind_point_fields(p, &mut ve, mesh, opts.subdivs, ctx)?;
        return p
            .with_vertex_expr(&ve, ctx, |eval| {
                df::displace_with(mesh, &opts, max_faces, op_id, |c| match eval(&c)? {
                    Val::Num(n) => Ok(n),
                    Val::Bool(b) => Ok(if b { 1.0 } else { 0.0 }),
                    _ => Err(format!("{ctx}: expr \"{src}\" must give a number")),
                })
            })
            .map_err(wrap);
    }
    let name = tex_v.map(|v| v.as_str(ctx)).transpose()?.unwrap_or("none");
    let lname = name.trim().to_ascii_lowercase();
    if lname == "none" {
        // Blender's Displace without a texture: every vertex moves strength * (1 - midlevel).
        if let Some(k) = MARMOR_TEX_KWARGS.iter().find(|k| kw.contains_key(**k)).or_else(blender_kw) {
            return Err(format!(
                "{ctx}: {k}= is a texture setting; give texture= (Blender's {}, or Marmor's {MARMOR_TEXTURES}): without one Blender's Displace moves every vertex by strength * (1 - midlevel)",
                BlenderTexture::NAMES
            ));
        }
        if opts.direction == Direction::RgbXyz {
            // Blender's Displace leaves the mesh as it is: RGB to XYZ reads the texture's colour.
            p.scene.push_note(format!("{ctx}: direction=\"rgb_xyz\" without a texture moves nothing, as in Blender"));
            return df::refine(mesh, opts.subdivs, max_faces, op_id, "displace").map_err(wrap);
        }
        return df::displace_with(mesh, &opts, max_faces, op_id, |_| Ok(1.0)).map_err(wrap);
    }
    if lname == "noise" {
        return Err(format!(
            "{ctx}: Blender's Noise texture is random on every evaluation, so it has no reproducible result; use texture=\"marmor_noise\" (Marmor's Perlin noise, the old \"noise\") or \"random\" (seeded white noise)"
        ));
    }
    let Some(old) = marmor_texture_name(&lname) else {
        if BlenderTexture::new(&lname).is_err() {
            return Err(format!("{ctx}: unknown texture '{name}' (Blender's: {}; Marmor's: {MARMOR_TEXTURES})", BlenderTexture::NAMES));
        }
        if let Some(k) = MARMOR_TEX_KWARGS.iter().find(|k| **k != "octaves" && kw.contains_key(**k)) {
            return Err(format!(
                "{ctx}: {k}= is read by Marmor's textures ({MARMOR_TEXTURES}); Blender's {lname} texture takes noise_scale= and its own settings"
            ));
        }
        let tex = super::tex_ops::texture_arg(&lname, kw, ctx)?;
        let base = df::refine(mesh, opts.subdivs, max_faces, op_id, "displace").map_err(wrap)?;
        let coords = tex.coords.of(&base).map_err(wrap)?;
        let flat = DisplaceOpts { subdivs: 0, ..opts };
        if flat.direction == Direction::RgbXyz {
            return df::displace_rgb_with(&base, &flat, max_faces, op_id, |c| Ok(tex.texture.rgb(coords[c.index]))).map_err(wrap);
        }
        return df::displace_with(&base, &flat, max_faces, op_id, |c| Ok(tex.texture.value(coords[c.index]))).map_err(wrap);
    };
    if let Some(k) = blender_kw() {
        return Err(format!("{ctx}: {k}= is read by Blender's textures ({}); '{name}' is a Marmor texture", BlenderTexture::NAMES));
    }
    let mut texture = Texture::parse(&old).map_err(|e| format!("{ctx}: {e}"))?;
    let octaves = opt_num(kw, &["octaves"], ctx)?.map(|_| octaves_arg(kw, 1, ctx)).transpose()?;
    let rough = opt_num(kw, &["roughness"], ctx)?.map(|r| finite(r, "roughness", ctx)).transpose()?;
    match &mut texture {
        Texture::Noise { octaves: o, roughness: r } | Texture::Clouds { octaves: o, roughness: r } => {
            *o = octaves.unwrap_or(*o);
            *r = rough.unwrap_or(*r);
        }
        Texture::Marble { octaves: o, .. } => {
            *o = octaves.unwrap_or(*o);
        }
        _ if octaves.is_some() || rough.is_some() => {
            return Err(format!("{ctx}: octaves= / roughness= apply to the marmor_noise, marmor_clouds and marmor_marble textures"));
        }
        _ => {}
    }
    if let Some(f) = kw.get("feature") {
        match &mut texture {
            Texture::Voronoi(feat) => *feat = VoronoiFeature::parse(f.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            _ => return Err(format!("{ctx}: feature= applies to texture=\"marmor_voronoi\"")),
        }
    }
    let tex = TextureOpts {
        texture,
        scale: opt_num(kw, &["scale"], ctx)?.unwrap_or(1.0),
        space,
        seed: nz::seed_bits(finite(opt_num(kw, &["seed"], ctx)?.unwrap_or(0.0), "seed", ctx)?),
    };
    df::displace(mesh, &opts, &tex, max_faces, op_id).map_err(wrap)
}

/// `set_position("(x, y, z + 0.1*sin(4*x))")` (new position) or `set_position(offset="(0, 0, 0.1*x)")`.
fn set_position(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let position = arg(pos, kw, 0, &["expr", "position"]);
    let offset = kw.get("offset");
    let (src, is_offset) = match (position, offset) {
        (Some(v), None) => (v.as_str(ctx)?.to_string(), false),
        (None, Some(v)) => (v.as_str(ctx)?.to_string(), true),
        (Some(_), Some(_)) => return Err(format!("{ctx}: give either a position expression or offset=, not both")),
        (None, None) => {
            return Err(format!("{ctx}: missing expression: set_position(\"(x, y, z + 0.1*x)\") or set_position(offset=\"(0, 0, 0.1*x)\")"))
        }
    };
    let mut ve = VertexExpr::compile(&src, ctx)?;
    let infl = influence_arg(kw, ctx)?;
    let subdivs = subdivs_arg(kw, ctx)?;
    super::attr_ops::bind_point_attrs(&mut ve, mesh, subdivs, ctx)?;
    super::attr_ops::bind_point_fields(p, &mut ve, mesh, subdivs, ctx)?;
    let max_faces = budget(p);
    let wrap = |e: String| if e.starts_with("line ") { e } else { format!("{ctx}: {e}") };
    p.with_vertex_expr(&ve, ctx, |eval| {
        df::set_position_with(mesh, subdivs, &infl, max_faces, op_id, |c| {
            let v = eval(&c)?;
            let q = v.as_vec3(ctx).map_err(|_| format!("{ctx}: expr \"{src}\" must give a point (x, y, z)"))?;
            Ok(if is_offset { c.pos + q } else { q })
        })
    })
    .map_err(wrap)
}

// ---------------------------------------------------------------------------------------------
// deform(...) extensions: lattice grids (D4), Simple Deform limits / origin / locks (D6)
// ---------------------------------------------------------------------------------------------

/// `deform` keywords beyond the original ones; any of them takes the extended code path.
const DEFORM_EXT_KEYS: &[&str] = &[
    "grid", "points", "offsets", "interp", "bounds", "limits", "origin", "lock", "along", "closed", "tilt", "radius", "fit", "bezier", "segs", "sel", "falloff",
    "falloff_type", "connected", "strength",
];

/// `deform("bend" | "twist" | "taper" | "stretch", ...)`.
fn deform_is_simple(pos: &[Val], kw: &HashMap<String, Val>) -> bool {
    match arg(pos, kw, 0, &["mode"]) {
        Some(Val::Str(m)) => df::SimpleMode::parse(m).is_ok() || m.eq_ignore_ascii_case("curve"),
        // No mode: Blender's default Simple Deform (Twist).
        None => true,
        _ => false,
    }
}

fn deform_is_extended(kw: &HashMap<String, Val>) -> bool {
    DEFORM_EXT_KEYS.iter().any(|k| kw.contains_key(*k))
}

fn refuse_keys(kw: &HashMap<String, Val>, keys: &[&str], what: &str, ctx: &str) -> Result<(), String> {
    match keys.iter().find(|k| kw.contains_key(**k)) {
        Some(k) => Err(format!("{ctx}: {k}= does not apply to {what}")),
        None => Ok(()),
    }
}

fn deform_ext(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    // No mode is Blender's default Simple Deform: Twist.
    let mode = arg(pos, kw, 0, &["mode"]).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("twist").to_ascii_lowercase();
    let influence = influence_arg(kw, ctx)?;
    match mode.as_str() {
        "lattice" => deform_lattice(p, mesh, pos, kw, influence, ctx, op_id),
        "curve" => deform_curve(mesh, pos, kw, influence, ctx, op_id),
        _ => {
            refuse_keys(kw, &["grid", "points", "offsets", "interp", "bounds", "corners", "path", "strength"], &format!("deform(\"{mode}\")"), ctx)?;
            let simple = df::SimpleMode::parse(&mode).map_err(|e| format!("{ctx}: {e}"))?;
            let letter = |s: &str| if s.chars().count() == 1 { s.chars().next().unwrap_or('?') } else { '?' };
            let along = kw.get("along").map(|v| v.as_str(ctx)).transpose()?.map(letter);
            // After the mode, by position: an axis letter and the amount (the angle for bend and
            // twist, the factor for taper and stretch), in either order. Nothing is dropped.
            let amount_key = if matches!(simple, df::SimpleMode::Bend | df::SimpleMode::Twist) { "angle" } else { "factor" };
            let (mut pos_axis, mut pos_amount) = (None, None);
            for v in pos.iter().skip(1) {
                match v {
                    Val::Str(a) if pos_axis.is_none() => pos_axis = Some(a.as_str()),
                    Val::Num(x) if pos_amount.is_none() => pos_amount = Some(*x),
                    _ => {
                        return Err(format!(
                            "{ctx}: deform(\"{mode}\") takes at most an axis letter and the {amount_key} by position, e.g. deform(\"{mode}\", \"z\", {}); give the rest as keywords",
                            if amount_key == "angle" { "45" } else { "0.3" }
                        ))
                    }
                }
            }
            if pos_axis.is_some() && kw.contains_key("axis") {
                return Err(format!("{ctx}: the axis is given twice, by position and as axis="));
            }
            if pos_amount.is_some() && kw.contains_key(amount_key) {
                return Err(format!("{ctx}: the {amount_key} is given twice, by position and as {amount_key}="));
            }
            let axis = match kw.get("axis").map(|v| v.as_str(ctx)).transpose()?.or(pos_axis) {
                Some(a) => letter(a),
                // `along=` alone: Marmor's original bend (the part along that axis, turned about
                // Y, or about X for a part along Y).
                None => match along {
                    Some(l) if simple == df::SimpleMode::Bend => {
                        ['x', 'y', 'z'][df::legacy_bend_axis(df::axis_index(l).map_err(|e| format!("{ctx}: {e}"))?)]
                    }
                    // Blender's default deform axis.
                    _ => 'x',
                },
            };
            let by_pos = |key: &str| if key == amount_key { pos_amount } else { None };
            let angle = match kw.get("angle") {
                Some(v) => v.as_num(ctx)?,
                None => by_pos("angle").unwrap_or(45.0),
            };
            let factor = match kw.get("factor") {
                Some(v) => v.as_num(ctx)?,
                // Blender's Simple Deform default: 0.785398 (pi / 4; the property it shares with the angle).
                None => by_pos("factor").unwrap_or(std::f64::consts::FRAC_PI_4),
            };
            let limits = match kw.get("limits") {
                None => None,
                Some(Val::List(v)) if v.len() == 2 => Some((v[0].as_num(ctx)?, v[1].as_num(ctx)?)),
                Some(_) => return Err(format!("{ctx}: limits= must be (lo, hi), fractions 0..1 of the part along the axis")),
            };
            let origin = kw.get("origin").map(|v| v.as_vec3(ctx)).transpose()?;
            let lock = lock_arg(kw.get("lock"), ctx)?;
            let opts = df::SimpleOpts { limits, origin, lock, along, subdivs: subdivs_arg(kw, ctx)?, influence };
            if simple == df::SimpleMode::Bend && opts.subdivs == 0 {
                // Bend moves the part as it is (Blender): say so when it cannot curve.
                if let Ok(ax) = df::axis_index(axis) {
                    let l = match along {
                        Some(c) => df::axis_index(c).unwrap_or(df::blender_bend_along(ax)),
                        None => df::blender_bend_along(ax),
                    };
                    let lc = ['x', 'y', 'z'][l];
                    if !marmor_core::deform::has_inner_vertices(mesh, lc) {
                        p.scene.push_note(format!(
                            "{ctx}: the part has no vertices between its ends along {lc}, so the bend only moves its ends (as Blender); add subdivs=n to cut it into n slices first"
                        ));
                    }
                }
            }
            df::deform_simple_ext(mesh, simple, axis, angle, factor, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))
        }
    }
}

/// `deform("curve", path, axis="x"|"-x"|..., closed=, tilt=, radius=, fit=false, sel=)`:
/// Blender's Curve modifier (the part keeps its length along the path); `fit=true` is Marmor's
/// original stretch-to-fit warp.
fn deform_curve(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, influence: Influence, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    refuse_keys(kw, &["grid", "points", "offsets", "interp", "bounds", "corners", "limits", "origin", "lock", "along", "angle", "factor", "strength"], "deform(\"curve\")", ctx)?;
    if pos.len() > 3 {
        return Err(format!("{ctx}: deform(\"curve\") takes the path and the axis by position; give closed=, tilt=, radius=, fit= as keywords"));
    }
    if (pos.len() > 1 && kw.contains_key("path")) || (pos.len() > 2 && kw.contains_key("axis")) {
        return Err(format!("{ctx}: deform(\"curve\"): a value is given twice, by position and as a keyword"));
    }
    // bezier=[p0, h0, h1, p1, ...], segs=: a Bezier spline as Blender evaluates it (`segs` points
    // per segment, tilt and radius linear per segment, the ends pointing along the handles);
    // path= a poly curve with one tilt / radius per point.
    let (path, end_dirs, knots, segs) = match kw.get("bezier") {
        Some(v) => {
            if pos.len() > 1 || kw.contains_key("path") {
                return Err(format!("{ctx}: deform(\"curve\"): give either path= or bezier="));
            }
            let ctrl = v.as_vec3_list(ctx)?;
            if ctrl.len() < 4 || (ctrl.len() - 1) % 3 != 0 || ctrl.len() > 3 * 256 + 1 {
                return Err(format!(
                    "{ctx}: bezier= takes p0, h0, h1, p1, h1', h2, p2, ...: 3k+1 points for k Bezier segments (got {})",
                    ctrl.len()
                ));
            }
            let segs = whole_count(opt_num(kw, &["segs"], ctx)?.unwrap_or(12.0), ctx)?;
            if !(1..=128).contains(&segs) {
                return Err(format!("{ctx}: segs= must be 1..=128 (got {segs})"));
            }
            let k = (ctrl.len() - 1) / 3;
            let mut pts = Vec::with_capacity(k * segs + 1);
            for s in 0..k {
                let [a, b, c, d] = [ctrl[3 * s], ctrl[3 * s + 1], ctrl[3 * s + 2], ctrl[3 * s + 3]];
                for i in 0..segs {
                    let t = i as f64 / segs as f64;
                    let u = 1.0 - t;
                    pts.push(a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t));
                }
            }
            pts.push(ctrl[ctrl.len() - 1]);
            let n = ctrl.len();
            (pts, Some((ctrl[1] - ctrl[0], ctrl[n - 1] - ctrl[n - 2])), k + 1, segs)
        }
        None => {
            if kw.contains_key("segs") {
                return Err(format!("{ctx}: segs= goes with bezier=[control points]"));
            }
            let path = arg(pos, kw, 1, &["path"]).ok_or(format!("{ctx}: deform(\"curve\") needs path=[(x, y, z), ...] or bezier=[...]"))?;
            let path = path.as_vec3_list(ctx)?;
            let n = path.len();
            (path, None, n, 1)
        }
    };
    if path.len() > 4096 {
        return Err(format!("{ctx}: deform(\"curve\"): at most 4096 path points (got {})", path.len()));
    }
    let axis_s = arg(pos, kw, 2, &["axis"]).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("x");
    let fit = kw.get("fit").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    // One value, or one per path point (per Bezier knot), spread linearly over each segment.
    let per_point = |key: &str, scale: f64| -> Result<Vec<f64>, String> {
        let vals: Vec<f64> = match kw.get(key) {
            None => return Ok(Vec::new()),
            Some(Val::List(v)) => v.iter().map(|x| x.as_num(ctx).map(|n| n * scale)).collect::<Result<_, _>>()?,
            Some(v) => vec![v.as_num(ctx)? * scale; knots],
        };
        if vals.len() != knots {
            let what = if end_dirs.is_some() { "Bezier point" } else { "path point" };
            return Err(format!("{ctx}: {key}= takes one number or one per {what} ({knots}), got {}", vals.len()));
        }
        if segs == 1 {
            return Ok(vals);
        }
        let mut out = Vec::with_capacity(path.len());
        for w in vals.windows(2) {
            for i in 0..segs {
                let t = i as f64 / segs as f64;
                out.push(w[0] + (w[1] - w[0]) * t);
            }
        }
        out.push(vals[knots - 1]);
        Ok(out)
    };
    let tilt = per_point("tilt", std::f64::consts::PI / 180.0)?;
    let radius = per_point("radius", 1.0)?;
    let ends_meet = path.len() > 2 && (path[0] - path[path.len() - 1]).len() < 1e-9;
    let cyclic = kw.get("closed").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(ends_meet);
    if fit {
        if influence.sel.is_some() || !tilt.is_empty() || !radius.is_empty() || kw.contains_key("closed") || end_dirs.is_some() {
            return Err(format!("{ctx}: fit=true (the original stretch-to-fit warp) takes path= and axis= only"));
        }
        let axis = match axis_s.trim().to_ascii_lowercase().as_str() {
            "x" => 'x',
            "y" => 'y',
            "z" => 'z',
            o => return Err(format!("{ctx}: fit=true takes axis x, y or z (got '{o}')")),
        };
        return marmor_core::deform::deform_curve(mesh, &path, axis, op_id).map_err(|e| format!("{ctx}: {e}"));
    }
    let axis = df::CurveAxis::parse(axis_s).map_err(|e| format!("{ctx}: {e}"))?;
    if end_dirs.is_some() && cyclic {
        return Err(format!("{ctx}: bezier= makes an open curve (closed= does not apply)"));
    }
    let opts = df::CurveDeformOpts { axis, cyclic, tilt, radius, end_dirs, influence };
    df::curve_deform(mesh, &path, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))
}

/// `lock="x"`, `"xy"` or `["x", "y"]`.
fn lock_arg(v: Option<&Val>, ctx: &str) -> Result<[bool; 3], String> {
    let mut lock = [false; 3];
    let mut add = |s: &str| -> Result<(), String> {
        for c in s.chars().filter(|c| !matches!(c, ' ' | ',')) {
            match c.to_ascii_lowercase() {
                'x' => lock[0] = true,
                'y' => lock[1] = true,
                'z' => lock[2] = true,
                o => return Err(format!("{ctx}: lock= takes axis letters x, y, z (got '{o}')")),
            }
        }
        Ok(())
    };
    match v {
        None => {}
        Some(Val::Str(s)) => add(s)?,
        Some(Val::List(items)) => {
            for it in items {
                add(it.as_str(ctx)?)?;
            }
        }
        Some(_) => return Err(format!("{ctx}: lock= must be axis letters such as \"x\" or \"xy\"")),
    }
    Ok(lock)
}

/// `deform("lattice", grid=(nu,nv,nw), points=[...] | offsets=[((i,j,k), (dx,dy,dz)), ...] |
/// corners=[8 points], interp="bspline"|"catmull_rom"|"cardinal"|"linear", bounds=((x0,y0,z0), (x1,y1,z1)), strength=1, sel=, subdivs=)`.
fn deform_lattice(
    p: &mut Parser,
    mesh: &PolyMesh,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    influence: Influence,
    ctx: &str,
    op_id: u32,
) -> Result<PolyMesh, String> {
    refuse_keys(kw, &["limits", "origin", "lock", "angle", "factor", "axis", "path"], "deform(\"lattice\")", ctx)?;
    if pos.len() > 2 {
        return Err(format!("{ctx}: deform(\"lattice\") takes only the 8 corners by position; give grid=, points=, offsets=, interp= as keywords"));
    }
    if pos.len() == 2 && ["corners", "points", "offsets"].iter().any(|k| kw.contains_key(*k)) {
        return Err(format!("{ctx}: the lattice points are given twice, by position and as a keyword"));
    }
    let corners = kw.get("corners").or_else(|| pos.get(1)).map(|v| v.as_vec3_list(ctx)).transpose()?;
    let res = match kw.get("grid") {
        Some(Val::List(v)) if v.len() == 3 => {
            let mut r = [0usize; 3];
            for (k, it) in v.iter().enumerate() {
                r[k] = whole_count(it.as_num(ctx)?, ctx)?;
            }
            r
        }
        Some(_) => return Err(format!("{ctx}: grid= must be (nu, nv, nw), the lattice points per axis")),
        None if corners.is_some() => [2, 2, 2],
        None => return Err(format!("{ctx}: deform(\"lattice\") needs grid=(nu, nv, nw) with points= or offsets= (or corners=[8 points])")),
    };
    let interp = match kw.get("interp") {
        Some(v) => df::LatticeInterp::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => df::LatticeInterp::BSpline,
    };
    let (min, max) = match kw.get("bounds") {
        Some(Val::List(v)) if v.len() == 2 => (v[0].as_vec3(ctx)?, v[1].as_vec3(ctx)?),
        Some(_) => return Err(format!("{ctx}: bounds= must be ((x0, y0, z0), (x1, y1, z1))")),
        None => {
            let bb = mesh.aabb();
            (bb.min, bb.max)
        }
    };
    if min.x > max.x || min.y > max.y || min.z > max.z {
        return Err(format!("{ctx}: bounds= must go from the low corner to the high corner"));
    }
    let mut lat = df::Lattice::rest(res, min, max, interp).map_err(|e| format!("{ctx}: {e}"))?;
    let n = lat.points.len();
    let given = [corners.is_some(), kw.contains_key("points"), kw.contains_key("offsets")].iter().filter(|b| **b).count();
    if given != 1 {
        return Err(format!("{ctx}: give the moved lattice as exactly one of points=[{n} points], offsets=[((i,j,k), (dx,dy,dz)), ...] or corners=[8 points]"));
    }
    if let Some(pts) = corners.or(kw.get("points").map(|v| v.as_vec3_list(ctx)).transpose()?) {
        if pts.len() != n {
            return Err(format!("{ctx}: a {}x{}x{} lattice needs {n} points (x fastest, then y, then z), got {}", res[0], res[1], res[2], pts.len()));
        }
        lat.points = pts;
    } else if let Some(v) = kw.get("offsets") {
        let Val::List(items) = v else {
            return Err(format!("{ctx}: offsets= must be a list of ((i, j, k), (dx, dy, dz)) pairs"));
        };
        for it in items {
            let pair = match it {
                Val::List(pr) if pr.len() == 2 => pr,
                _ => return Err(format!("{ctx}: offsets= must be a list of ((i, j, k), (dx, dy, dz)) pairs")),
            };
            let ijk = pair[0].as_vec3(ctx)?;
            let d = pair[1].as_vec3(ctx)?;
            let idx = [ijk.x, ijk.y, ijk.z];
            let mut c = [0usize; 3];
            for k in 0..3 {
                let i = whole_count(idx[k], ctx)?;
                if i >= res[k] {
                    return Err(format!("{ctx}: offsets index ({}, {}, {}) is outside the {}x{}x{} grid (indices start at 0)", ijk.x, ijk.y, ijk.z, res[0], res[1], res[2]));
                }
                c[k] = i;
            }
            let li = lat.index(c[0], c[1], c[2]);
            lat.points[li] += d;
        }
    }
    // Blender's Strength: every lattice point's offset from its rest place is scaled, which
    // scales each vertex's move (the deformation is linear in the offsets), as MOD_lattice does.
    if let Some(v) = kw.get("strength") {
        let strength = v.as_num(ctx)?;
        if !strength.is_finite() {
            return Err(format!("{ctx}: strength= must be a finite number (1 = the full lattice move)"));
        }
        let rest = df::Lattice::rest(res, min, max, interp).map_err(|e| format!("{ctx}: {e}"))?;
        for (p, r) in lat.points.iter_mut().zip(&rest.points) {
            *p = *r + (*p - *r) * strength;
        }
    }
    let subdivs = subdivs_arg(kw, ctx)?;
    df::lattice_deform(mesh, &lat, subdivs, &influence, budget(p), op_id).map_err(|e| format!("{ctx}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Smoothing (D5), mesh filters (S1), warp (D7), wave (D8), cage deforms (D9), Laplacian deform (D10)
// ---------------------------------------------------------------------------------------------

/// `sel="..."` alone, for ops whose `falloff=` / `falloff_type=` are their own Blender options.
fn plain_sel_arg(kw: &HashMap<String, Val>, ctx: &str) -> Result<Influence, String> {
    let sel = match kw.get("sel") {
        None => None,
        Some(v) => {
            let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a selector string such as \"top\" or \"z>0.4\""))?;
            Some(marmor_core::selection::VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: sel: {e}"))?)
        }
    };
    Ok(Influence { sel, ..Influence::all() })
}

fn count_arg(v: Option<&Val>, def: usize, ctx: &str) -> Result<usize, String> {
    match v {
        None => Ok(def),
        Some(v) => whole_count(v.as_num(ctx)?, ctx),
    }
}

fn num_arg(v: Option<&Val>, def: f64, what: &str, ctx: &str) -> Result<f64, String> {
    finite(v.map(|v| v.as_num(ctx)).transpose()?.unwrap_or(def), what, ctx)
}

fn mesh_arg(v: Option<&Val>, what: &str, ctx: &str) -> Result<PolyMesh, String> {
    match v {
        Some(Val::Mesh(m)) => Ok(m.clone()),
        Some(_) => Err(format!("{ctx}: {what} must be a part")),
        None => Err(format!("{ctx}: missing {what} (a part)")),
    }
}

/// `laplacian_smooth(lambda=0.5, iterations=1, lambda_border=, preserve_volume=true, sel=, falloff=)`.
fn laplacian_smooth(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    // vgroup= scales each vertex's lambda inside the solve, as Blender's Smooth Laplacian does
    // (the other methods blend their result by the weight).
    let vg = super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?;
    let blend = |out: PolyMesh| -> Result<PolyMesh, String> {
        match &vg {
            Some(w) => marmor_core::vgroups::blend_deform(mesh, &out, w, ctx),
            None => Ok(out),
        }
    };
    let (uniform, edit) = match kw.get("method") {
        None => (false, false),
        Some(v) => match v.as_str(ctx)?.trim().to_ascii_lowercase().as_str() {
            "blender" | "cotangent" | "modifier" => (false, false),
            "edit" => (false, true),
            "uniform" => (true, false),
            o => return Err(format!("{ctx}: method= is \"blender\" (default, the modifier), \"edit\" (edit-mode Smooth Laplacian) or \"uniform\" (got \"{o}\")")),
        },
    };
    if edit {
        // Blender's edit-mode Vertex > Smooth Laplacian: its own defaults, the selection instead of
        // a weight, no Normalized switch.
        use marmor_core::laplacian_smooth_bl as lb;
        for k in ["normalized", "falloff"] {
            if kw.contains_key(k) {
                return Err(format!("{ctx}: {k}= is not an option of the edit-mode Smooth Laplacian (method=\"edit\"); drop it or use the modifier (method=\"blender\")"));
            }
        }
        let w = influence_arg(kw, ctx)?.weights(mesh, "laplacian_smooth")?;
        let sel: Option<Vec<bool>> = if w.iter().all(|&x| x == 1.0) { None } else { Some(w.iter().map(|&x| x > 0.0).collect()) };
        let opts = lb::BlenderLaplacianOpts {
            lambda: num_arg(arg(pos, kw, 0, &["lambda", "factor"]), 1.0, "lambda", ctx)?,
            lambda_border: num_arg(kw.get("lambda_border"), 0.00005, "lambda_border", ctx)?,
            iterations: count_arg(arg(pos, kw, 1, &["iterations", "repeat"]), 1, ctx)?,
            preserve_volume: kw.get("preserve_volume").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true),
            normalized: false,
            axes: axes_arg(kw, ctx)?.unwrap_or([true; 3]),
            weights: None,
        };
        return blend(lb::laplacian_smooth_blender_edit_part(mesh, &opts, sel.as_deref()).map_err(|e| format!("{ctx}: {e}"))?);
    }
    if uniform && kw.contains_key("normalized") {
        return Err(format!("{ctx}: normalized= is an option of Blender's Smooth Laplacian, not of method=\"uniform\""));
    }
    if !uniform {
        // Blender's Smooth Laplacian exactly (cotangent weights, Blender's lambda units and defaults).
        use marmor_core::laplacian_smooth_bl as lb;
        let influence = influence_arg(kw, ctx)?;
        let mut w = influence.weights(mesh, "laplacian_smooth")?;
        if let Some(vg) = &vg {
            for (a, b) in w.iter_mut().zip(vg) {
                *a *= b;
            }
        }
        let opts = lb::BlenderLaplacianOpts {
            lambda: num_arg(arg(pos, kw, 0, &["lambda", "factor"]), 0.01, "lambda", ctx)?,
            lambda_border: num_arg(kw.get("lambda_border"), 0.01, "lambda_border", ctx)?,
            iterations: count_arg(arg(pos, kw, 1, &["iterations", "repeat"]), 1, ctx)?,
            preserve_volume: kw.get("preserve_volume").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true),
            normalized: kw.get("normalized").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true),
            axes: axes_arg(kw, ctx)?.unwrap_or([true; 3]),
            weights: if w.iter().all(|&x| x == 1.0) { None } else { Some(w) },
        };
        return lb::laplacian_smooth_blender_part(mesh, &opts).map_err(|e| format!("{ctx}: {e}"));
    }
    let opts = df::LaplacianSmoothOpts {
        lambda: num_arg(arg(pos, kw, 0, &["lambda", "factor"]), 0.5, "lambda", ctx)?,
        lambda_border: kw.get("lambda_border").map(|v| v.as_num(ctx)).transpose()?,
        iterations: count_arg(arg(pos, kw, 1, &["iterations", "repeat"]), 1, ctx)?,
        preserve_volume: kw.get("preserve_volume").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(true),
        influence: influence_arg(kw, ctx)?,
    };
    let Some(axes) = axes_arg(kw, ctx)? else {
        return blend(df::laplacian_smooth(mesh, &opts).map_err(|e| format!("{ctx}: {e}"))?);
    };
    // Blender solves each repeat on the current shape and writes back only the chosen axes.
    let mut cur = mesh.clone();
    let one = df::LaplacianSmoothOpts { iterations: 1, ..opts.clone() };
    for _ in 0..opts.iterations {
        let next = df::laplacian_smooth(&cur, &one).map_err(|e| format!("{ctx}: {e}"))?;
        cur = keep_axes(&cur, next, axes);
    }
    blend(cur)
}

/// `axes="xz"`: the coordinate axes a smoothing op may change (Blender's X / Y / Z switches).
fn axes_arg(kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<[bool; 3]>, String> {
    let Some(v) = kw.get("axes") else { return Ok(None) };
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: axes= must be axis letters such as \"xy\""))?;
    let mut axes = [false; 3];
    for c in s.chars() {
        match c.to_ascii_lowercase() {
            'x' => axes[0] = true,
            'y' => axes[1] = true,
            'z' => axes[2] = true,
            o => return Err(format!("{ctx}: axes= takes letters from \"xyz\" (got '{o}')")),
        }
    }
    if !axes.iter().any(|&a| a) {
        return Err(format!("{ctx}: axes= needs at least one of x, y, z"));
    }
    Ok(Some(axes))
}

/// `new` with the coordinates of the axes not in `axes` taken back from `old`.
fn keep_axes(old: &PolyMesh, mut new: PolyMesh, axes: [bool; 3]) -> PolyMesh {
    for (n, o) in new.verts.iter_mut().zip(&old.verts) {
        if !axes[0] {
            n.x = o.x;
        }
        if !axes[1] {
            n.y = o.y;
        }
        if !axes[2] {
            n.z = o.z;
        }
    }
    new
}

/// `corrective_smooth(rest, factor=0.5, iterations=5, scale=1, smooth_type="simple", only_smooth=false,
/// pin_boundaries=false, sel=, falloff=, vgroup=)`: Blender's Corrective Smooth.
fn corrective_smooth(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let rest = mesh_arg(arg(pos, kw, 0, &["rest"]), "rest", ctx)?;
    let factor = num_arg(arg(pos, kw, 1, &["factor"]), 0.5, "factor", ctx)?;
    let iterations = count_arg(arg(pos, kw, 2, &["iterations", "repeat"]), 5, ctx)?;
    let scale = num_arg(kw.get("scale"), 1.0, "scale", ctx)?;
    let flag = |k: &str| kw.get(k).map(|v| v.as_bool(ctx)).transpose().map(|b| b.unwrap_or(false));
    let o = df::CorrectiveOpts {
        factor,
        iterations,
        scale,
        smooth_type: match kw.get("smooth_type") {
            Some(v) => df::CorrectiveSmoothType::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            None => df::CorrectiveSmoothType::Simple,
        },
        only_smooth: flag("only_smooth")?,
        pin_boundary: flag("pin_boundaries")?,
    };
    let vg = super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?;
    df::corrective_smooth_with(mesh, &rest, &o, &influence_arg(kw, ctx)?, vg.as_deref()).map_err(|e| format!("{ctx}: {e}"))
}

/// `inflate(d)`, `relax(iterations=1, factor=0.5)`, `sharpen(factor=0.5, iterations=1)`, and
/// `smooth_verts(factor, iterations, sel=)`; all take `sel=`, `falloff=`.
fn filter(mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let f = match op {
        "inflate" => df::Filter::Inflate(num_arg(arg(pos, kw, 0, &["d", "distance"]), 0.05, "d", ctx)?),
        "relax" => df::Filter::Relax {
            iterations: count_arg(arg(pos, kw, 0, &["iterations", "repeat"]), 1, ctx)?,
            factor: num_arg(arg(pos, kw, 1, &["factor"]), 0.5, "factor", ctx)?,
        },
        "sharpen" => df::Filter::Sharpen {
            factor: num_arg(arg(pos, kw, 0, &["factor"]), 0.5, "factor", ctx)?,
            iterations: count_arg(arg(pos, kw, 1, &["iterations", "repeat"]), 1, ctx)?,
        },
        _ => df::Filter::Smooth {
            factor: num_arg(arg(pos, kw, 0, &["factor"]), 0.5, "factor", ctx)?,
            iterations: count_arg(arg(pos, kw, 1, &["iterations", "repeat"]), 1, ctx)?,
        },
    };
    let mut w = influence_arg(kw, ctx)?.weights(mesh, df::filter_name(f))?;
    if let Some(vg) = super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)? {
        // Blender's Smooth modifier scales each vertex's step by its weight at every iteration.
        for (a, b) in w.iter_mut().zip(vg) {
            *a *= b;
        }
    }
    let out = df::mesh_filter_weighted(mesh, f, &w).map_err(|e| format!("{ctx}: {e}"))?;
    // Vertex averaging is separable per coordinate, so masking the result equals masking each step.
    Ok(match axes_arg(kw, ctx)? {
        Some(axes) => keep_axes(mesh, out, axes),
        None => out,
    })
}

/// `warp(from=, to=, radius=1, strength=1, falloff_type="smooth", rot=, scale=, sel=, subdivs=)`.
/// `vertex_warp(angle=360, offset_angle=0, center=(0,0,0), view="top", min=, max=, sel=)`:
/// Blender's edit-mode Warp tool (`transform.vertex_warp`) on the selected vertices; angles in
/// degrees; `view=` a named view or the 3 rows of a view rotation; `min=` / `max=` the x range
/// in view space about the centre (Blender's -1 / 1 for the one not given), the selection's
/// extent when neither is.
fn vertex_warp(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    use marmor_core::vertex_warp as vw;
    let deg = |v: Option<&Val>, d: f64, what: &str| -> Result<f64, String> {
        Ok(finite(v.map(|v| v.as_num(ctx)).transpose()?.unwrap_or(d), what, ctx)?.to_radians())
    };
    let view = match kw.get("view") {
        None => vw::named_view("top").expect("top view"),
        Some(Val::Str(s)) => vw::named_view(s).ok_or_else(|| format!("{ctx}: view= must be top, bottom, front, back, right, left or 3 rows ((x,y,z), (x,y,z), (x,y,z))"))?,
        Some(Val::List(rows)) if rows.len() == 3 => {
            let r: Vec<Vec3> = rows.iter().map(|r| r.as_vec3(ctx)).collect::<Result<_, _>>()?;
            [r[0], r[1], r[2]]
        }
        Some(_) => return Err(format!("{ctx}: view= must be top, bottom, front, back, right, left or 3 rows ((x,y,z), (x,y,z), (x,y,z))")),
    };
    let lo = opt_num(kw, &["min"], ctx)?;
    let hi = opt_num(kw, &["max"], ctx)?;
    let range = if lo.is_none() && hi.is_none() {
        None
    } else {
        Some((finite(lo.unwrap_or(-1.0), "min", ctx)?, finite(hi.unwrap_or(1.0), "max", ctx)?))
    };
    let o = vw::VertexWarpOpts {
        warp_angle: deg(arg(pos, kw, 0, &["angle", "warp_angle"]), 360.0, "angle")?,
        offset_angle: deg(kw.get("offset_angle"), 0.0, "offset_angle")?,
        center: kw.get("center").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO),
        view,
        range,
    };
    let sel = super::attr_ops::vert_mask(mesh, kw, ctx)?;
    Ok(vw::vertex_warp(mesh, &o, sel.as_deref()))
}

fn warp(p: &Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let from = arg(pos, kw, 0, &["from"]).ok_or(format!("{ctx}: missing from=(x, y, z)"))?.as_vec3(ctx)?;
    let to = arg(pos, kw, 1, &["to"]).ok_or(format!("{ctx}: missing to=(x, y, z)"))?.as_vec3(ctx)?;
    let falloff = match kw.get("falloff_type") {
        Some(v) => df::WarpFalloff::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => df::WarpFalloff::Curve(marmor_core::edit::Falloff::Smooth),
    };
    let scale = match kw.get("scale") {
        None => Vec3::splat(1.0),
        Some(Val::Num(s)) => Vec3::splat(*s),
        Some(v) => v.as_vec3(ctx)?,
    };
    let o = df::WarpOpts {
        from,
        to,
        rot_deg: kw.get("rot").map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO),
        scale,
        radius: num_arg(arg(pos, kw, 2, &["radius"]), 1.0, "radius", ctx)?,
        strength: num_arg(kw.get("strength"), 1.0, "strength", ctx)?,
        falloff,
        curve: match kw.get("falloff_curve") {
            None => None,
            Some(_) if falloff != df::WarpFalloff::Custom => return Err(format!("{ctx}: falloff_curve= is read by falloff_type=\"curve\"")),
            Some(v) => Some(super::falloff_curve_arg(v, ctx)?),
        },
        preserve_volume: kw.get("preserve_volume").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false),
        texture: match kw.get("texture") {
            Some(t) => Some(super::tex_ops::texture_arg(t.as_str(ctx)?, kw, ctx)?),
            None => match super::tex_ops::TEXTURE_KWARGS.iter().find(|k| kw.contains_key(**k)) {
                Some(k) => return Err(format!("{ctx}: {k}= is read by texture=")),
                None => None,
            },
        },
        vgroup: super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?,
        subdivs: subdivs_arg(kw, ctx)?,
        influence: plain_sel_arg(kw, ctx)?,
    };
    df::warp(mesh, &o, budget(p), op_id).map_err(|e| format!("{ctx}: {e}"))
}

/// `wave(time=0, height=0.5, width=1.5, narrowness=1.5, speed=0.25, axis="xy", start=(0, 0),
/// falloff=0, normals=false, cyclic=true, texture=, sel=, subdivs=)`.
fn wave(p: &Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let d = df::WaveOpts::default();
    let start = match kw.get("start") {
        None => d.start,
        Some(Val::List(v)) if v.len() == 2 || v.len() == 3 => (v[0].as_num(ctx)?, v[1].as_num(ctx)?),
        Some(_) => return Err(format!("{ctx}: start= must be (x, y)")),
    };
    let motion = match kw.get("axis") {
        Some(v) => df::WaveMotion::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
        None => d.motion,
    };
    // normals=true, or the normal components to follow ("xy", "z", ...; Blender's X / Y / Z).
    let (normals, normal_axes) = match kw.get("normals") {
        None => (d.normals, d.normal_axes),
        Some(Val::Str(s)) => {
            let mut axes = [false; 3];
            for c in s.chars() {
                match c.to_ascii_lowercase() {
                    'x' => axes[0] = true,
                    'y' => axes[1] = true,
                    'z' => axes[2] = true,
                    o => return Err(format!("{ctx}: normals= takes true/false or axis letters such as \"xyz\" (got '{o}')")),
                }
            }
            (true, axes)
        }
        Some(v) => (v.as_bool(ctx)?, d.normal_axes),
    };
    let o = df::WaveOpts {
        // Blender evaluates the Wave at the scene frame, 1 in a new scene.
        time: num_arg(arg(pos, kw, 0, &["time"]), 1.0, "time", ctx)?,
        height: num_arg(arg(pos, kw, 1, &["height"]), d.height, "height", ctx)?,
        width: num_arg(kw.get("width"), d.width, "width", ctx)?,
        narrowness: num_arg(kw.get("narrowness"), d.narrowness, "narrowness", ctx)?,
        speed: num_arg(kw.get("speed"), d.speed, "speed", ctx)?,
        motion,
        start,
        falloff: num_arg(kw.get("falloff"), d.falloff, "falloff", ctx)?,
        normals,
        normal_axes,
        time_offset: num_arg(kw.get("time_offset"), d.time_offset, "time_offset", ctx)?,
        lifetime: num_arg(kw.get("lifetime"), d.lifetime, "lifetime", ctx)?,
        damping: num_arg(kw.get("damping"), d.damping, "damping", ctx)?,
        cyclic: kw.get("cyclic").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(d.cyclic),
        texture: blender_texture_kw(kw, ctx)?,
        subdivs: subdivs_arg(kw, ctx)?,
        influence: plain_sel_arg(kw, ctx)?,
    };
    df::wave(mesh, &o, budget(p), op_id).map_err(|e| format!("{ctx}: {e}"))
}


/// `texture=` with Blender's texture settings (Warp, Wave), or `None`; a texture setting without
/// `texture=` is refused.
fn blender_texture_kw(kw: &HashMap<String, Val>, ctx: &str) -> Result<Option<marmor_core::blender_tex::ModTexture>, String> {
    match kw.get("texture") {
        Some(t) => Ok(Some(super::tex_ops::texture_arg(t.as_str(ctx)?, kw, ctx)?)),
        None => match super::tex_ops::TEXTURE_KWARGS.iter().find(|k| kw.contains_key(**k)) {
            Some(k) => Err(format!("{ctx}: {k}= is read by texture=")),
            None => Ok(None),
        },
    }
}

/// `mesh_deform(cage, deformed, sel=, falloff=, subdivs=)`.
fn mesh_deform(p: &Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "mesh_deform";
    let rest = mesh_arg(arg(pos, kw, 0, &["cage"]), "cage", ctx)?;
    let moved = mesh_arg(arg(pos, kw, 1, &["deformed"]), "deformed cage", ctx)?;
    let method = match kw.get("method") {
        None => "blender".to_string(),
        Some(v) => v.as_str(ctx)?.trim().to_ascii_lowercase(),
    };
    match method.as_str() {
        "mvc" => {
            if kw.contains_key("precision") || kw.contains_key("dynamic") {
                return Err(format!("{ctx}: precision= and dynamic= belong to method=\"blender\""));
            }
            df::mesh_deform(mesh, &rest, &moved, subdivs_arg(kw, ctx)?, &influence_arg(kw, ctx)?, budget(p), op_id).map_err(|e| format!("{ctx}: {e}"))
        }
        "blender" => {
            if moved.verts.len() != rest.verts.len() || moved.faces.len() != rest.faces.len() || moved.faces.iter().zip(&rest.faces).any(|(a, b)| a.verts != b.verts) {
                return Err(format!("{ctx}: the deformed cage must have the same vertices and faces as the cage ({} vs {} vertices; move a copy of it with transform, set_position, lattice ...)", moved.verts.len(), rest.verts.len()));
            }
            let precision = num_arg(kw.get("precision"), 5.0, "precision", ctx)?;
            if precision.fract() != 0.0 || !(2.0..=10.0).contains(&precision) {
                return Err(format!("{ctx}: precision must be a whole number 2..=10 as in Blender (got {precision})"));
            }
            let dynamic = kw.get("dynamic").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
            let influence = influence_arg(kw, ctx)?;
            let base = df::refine(mesh, subdivs_arg(kw, ctx)?, budget(p), op_id, WHAT).map_err(|e| format!("{ctx}: {e}"))?;
            let w = influence.weights(&base, WHAT).map_err(|e| format!("{ctx}: {e}"))?;
            let disp = marmor_core::mesh_deform_blender::mesh_deform_blender(&base, &rest, &moved, precision as u32, dynamic).map_err(|e| format!("{ctx}: {e}"))?;
            let mut out = base.clone();
            for ((v, d), wi) in out.verts.iter_mut().zip(&disp).zip(&w) {
                *v += *d * *wi;
            }
            df::finish(&base, out, WHAT).map_err(|e| format!("{ctx}: {e}"))
        }
        o => Err(format!("{ctx}: method= is \"blender\" (default, Blender's Mesh Deform with harmonic weights) or \"mvc\" (the older mean value coordinates) (got \"{o}\")")),
    }
}

/// `surface_deform(target, deformed, falloff=4, strength=1, sparse_bind=false, vgroup=, invert_vgroup=, method="blender"|"nearest", sel=, subdivs=)`.
fn surface_deform(p: &Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "surface_deform";
    let rest = mesh_arg(arg(pos, kw, 0, &["target"]), "target", ctx)?;
    let moved = mesh_arg(arg(pos, kw, 1, &["deformed"]), "deformed target", ctx)?;
    let falloff = num_arg(kw.get("falloff"), 4.0, "falloff", ctx)?;
    let method = match kw.get("method") {
        None => "blender".to_string(),
        Some(v) => v.as_str(ctx)?.trim().to_ascii_lowercase(),
    };
    // Blender's vertex group is read here (not blended afterwards): Sparse Bind skips the
    // vertices of weight 0, and the weight scales each move as Blender's `deformVert` does.
    let vg = super::attr_ops::vgroup_weights_kw(mesh, kw, ctx)?;
    if vg.is_some() && subdivs_arg(kw, ctx)? > 0 {
        return Err(format!("{ctx}: vgroup= needs subdivs=0 (the new vertices have no weights yet; subdivide first: subdivide(n) | ...)"));
    }
    match method.as_str() {
        "nearest" => {
            if kw.contains_key("strength") || kw.contains_key("sparse_bind") {
                return Err(format!("{ctx}: strength= and sparse_bind= belong to method=\"blender\""));
            }
            let out = df::surface_deform(mesh, &rest, &moved, falloff, subdivs_arg(kw, ctx)?, &plain_sel_arg(kw, ctx)?, budget(p), op_id).map_err(|e| format!("{ctx}: {e}"))?;
            match vg {
                Some(w) => marmor_core::vgroups::blend_deform(mesh, &out, &w, ctx),
                None => Ok(out),
            }
        }
        "blender" => {
            if moved.verts.len() != rest.verts.len() || moved.faces.len() != rest.faces.len() || moved.faces.iter().zip(&rest.faces).any(|(a, b)| a.verts != b.verts) {
                return Err(format!("{ctx}: the deformed target must have the same vertices and faces as the target ({} vs {} vertices; move a copy of it)", moved.verts.len(), rest.verts.len()));
            }
            let strength = num_arg(kw.get("strength"), 1.0, "strength", ctx)?;
            let sparse = kw.get("sparse_bind").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
            let base = df::refine(mesh, subdivs_arg(kw, ctx)?, budget(p), op_id, WHAT).map_err(|e| format!("{ctx}: {e}"))?;
            let mut w = plain_sel_arg(kw, ctx)?.weights(&base, WHAT).map_err(|e| format!("{ctx}: {e}"))?;
            if let Some(g) = &vg {
                for (x, y) in w.iter_mut().zip(g) {
                    *x *= y;
                }
            }
            let pts = marmor_core::surface_deform_blender::surface_deform_blender(&base.verts, Some(&w), sparse, &rest, &moved.verts, falloff, strength)
                .map_err(|e| format!("{ctx}: {e}"))?;
            let mut out = base.clone();
            out.verts = pts;
            df::finish(&base, out, WHAT).map_err(|e| format!("{ctx}: {e}"))
        }
        o => Err(format!("{ctx}: method= is \"blender\" (default, Blender's Surface Deform) or \"nearest\" (the older nearest-triangle binding) (got \"{o}\")")),
    }
}

/// `laplacian_deform(anchors=[(sel, move), (sel, move, rot), ...], iterations=1, subdivs=)`.
fn laplacian_deform(p: &Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    const SHAPE: &str = "anchors= must be a list of (\"selector\", (dx, dy, dz)) or (\"selector\", (dx, dy, dz), (rx, ry, rz))";
    let Some(Val::List(items)) = arg(pos, kw, 0, &["anchors"]) else {
        return Err(format!("{ctx}: {SHAPE}"));
    };
    let mut anchors = Vec::with_capacity(items.len());
    for it in items {
        let Val::List(t) = it else { return Err(format!("{ctx}: {SHAPE}")) };
        if !(t.len() == 2 || t.len() == 3) {
            return Err(format!("{ctx}: {SHAPE}"));
        }
        let Val::Str(s) = &t[0] else { return Err(format!("{ctx}: {SHAPE}")) };
        let sel = marmor_core::selection::VertSelector::parse_simple(s).map_err(|e| format!("{ctx}: anchor \"{s}\": {e}"))?;
        let offset = t[1].as_vec3(ctx)?;
        let rot_deg = t.get(2).map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(Vec3::ZERO);
        anchors.push(df::Anchor { sel, offset, rot_deg });
    }
    let iterations = count_arg(arg(pos, kw, 1, &["iterations", "repeat"]), 1, ctx)?;
    match kw.get("method").map(|v| v.as_str(ctx).map(|s| s.trim().to_ascii_lowercase())).transpose()?.as_deref() {
        None | Some("blender") => marmor_core::laplacian_blender::laplacian_deform_anchored(mesh, &anchors, iterations, budget(p), subdivs_arg(kw, ctx)?, op_id),
        Some("uniform") => df::laplacian_deform(mesh, &anchors, iterations, budget(p), subdivs_arg(kw, ctx)?, op_id),
        Some(o) => Err(format!("method must be \"blender\" or \"uniform\" (got \"{o}\")")),
    }
    .map_err(|e| format!("{ctx}: {e}"))
}
