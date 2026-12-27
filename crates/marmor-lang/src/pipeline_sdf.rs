//! Marmor-Pipe bindings for signed distance fields (parity backlog N3): `sdf(part)` values,
//! `sdf_union`, `sdf_cut`, `sdf_intersect`, `sdf_offset`, `sdf_shell`, `sdf_smooth`,
//! `sdf_displace`, `to_mesh`, and `offset(part, d)`. Engine code lives in `marmor_core::sdf`.

use super::super::{check_allowed_kwargs, check_positional_count, tokenize, Parser, Tok, Val};
use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, Texture};
use marmor_core::sdf::{self as sd, Sdf, SdfTexture, ToMeshOpts};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;
use std::sync::Arc;

/// SDF functions (also pipe ops on an SDF value or a part).
pub(crate) const FUNCS: &[&str] =
    &["sdf", "sdf_points", "sdf_union", "sdf_cut", "sdf_intersect", "sdf_offset", "sdf_shell", "sdf_smooth", "sdf_displace", "to_mesh"];

fn allowed_kwargs(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "sdf" => &["part"],
        "sdf_points" => &["points", "radius", "r"],
        "sdf_union" | "sdf_cut" | "sdf_intersect" => &["a", "b", "blend", "k"],
        "sdf_offset" => &["sdf", "d", "distance"],
        "sdf_shell" => &["sdf", "t", "thickness"],
        "sdf_smooth" => &["sdf", "r", "radius"],
        "sdf_displace" => &["sdf", "strength", "texture", "tex", "scale", "octaves", "roughness", "feature", "midlevel", "seed", "expr", "bound"],
        "to_mesh" => &["sdf", "voxel", "voxel_size", "adaptivity", "threshold"],
        "offset" => &["part", "d", "distance", "voxel", "voxel_size", "join", "segments", "adaptivity"],
        _ => return None,
    })
}

fn max_positional(name: &str) -> usize {
    match name {
        "sdf" | "to_mesh" => 1,
        "sdf_points" => 2,
        "sdf_union" | "sdf_cut" | "sdf_intersect" => 3,
        "sdf_offset" | "sdf_shell" | "sdf_smooth" | "offset" => 2,
        "sdf_displace" => 3,
        _ => 0,
    }
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn num(v: Option<&Val>, def: Option<f64>, what: &str, ctx: &str) -> Result<f64, String> {
    let x = match v {
        Some(v) => v.as_num(ctx)?,
        None => def.ok_or(format!("{ctx}: missing {what}"))?,
    };
    if x.is_finite() {
        Ok(x)
    } else {
        Err(format!("{ctx}: {what} must be finite (got {x})"))
    }
}

/// An SDF operand: an SDF value or a closed part.
fn sdf_arg(v: Option<&Val>, what: &str, ctx: &str) -> Result<Arc<Sdf>, String> {
    match v {
        Some(Val::Sdf(s)) => Ok(Arc::clone(s)),
        Some(Val::Mesh(m)) => Ok(Arc::new(Sdf::part(m).map_err(|e| format!("{ctx}: {e}"))?)),
        Some(_) => Err(format!("{ctx}: {what} must be an sdf(...) value or a part")),
        None => Err(format!("{ctx}: missing {what} (an sdf(...) value or a part)")),
    }
}

/// The functional form; `None` = not ours.
pub(crate) fn call(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    if !FUNCS.contains(&name) && name != "offset" {
        return None;
    }
    // `offset(...)` with a part first is ours; anything else keeps its old meaning (none today).
    if name == "offset" && !matches!(arg(pos, kw, 0, &["part"]), Some(Val::Mesh(_))) {
        return Some(Err(format!("{ctx}: needs a closed part first: offset(part, d) (or `part | offset(d)`)")));
    }
    Some(eval(p, name, pos, kw, ctx))
}

/// A pipe step on an SDF value (or a part piped into an `sdf_*` op / `to_mesh`). `None` = not ours.
pub(crate) fn pipe(p: &mut Parser, cur: &Val, op: &str, pos: &[Val], kw: &HashMap<String, Val>, line: usize) -> Option<Result<Val, String>> {
    let ours = FUNCS.contains(&op) && op != "sdf";
    match cur {
        Val::Sdf(_) if !ours => Some(Err(format!(
            "line {line}: | {op}(): an sdf value only takes sdf_union, sdf_cut, sdf_intersect, sdf_offset, sdf_shell, sdf_smooth, sdf_displace and to_mesh"
        ))),
        Val::Sdf(_) | Val::Mesh(_) if ours => {
            let ctx = format!("line {line}: | {op}()");
            let mut all = Vec::with_capacity(pos.len() + 1);
            all.push(cur.clone());
            all.extend_from_slice(pos);
            Some(eval(p, op, &all, kw, &ctx))
        }
        _ => None,
    }
}

/// `| offset(d, join=, segments=, voxel=, adaptivity=)` on a part (dispatch from the pipe-op table).
pub(crate) fn offset_op(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    let allowed = allowed_kwargs("offset").unwrap_or(&[]);
    check_allowed_kwargs(kw, allowed, ctx)?;
    check_positional_count(pos.len(), Some(1), Some(allowed), ctx)?;
    let d = num(arg(pos, kw, 0, &["d", "distance"]), None, "distance d", ctx)?;
    let voxel = kw.get("voxel").or_else(|| kw.get("voxel_size")).map(|v| v.as_num(ctx)).transpose()?;
    let join = kw.get("join").map(|v| v.as_str(ctx).and_then(|s| marmor_core::offset_exact::Join::parse(s).map_err(|e| format!("{ctx}: {e}")))).transpose()?;
    let segments = match kw.get("segments") {
        Some(v) => {
            let n = v.as_num(ctx)?;
            if !(n.fract() == 0.0 && (1.0..=64.0).contains(&n)) {
                return Err(format!("{ctx}: segments must be a whole number 1..64 (got {n})"));
            }
            Some(n as usize)
        }
        None => None,
    };
    let adaptivity = kw.get("adaptivity").map(|v| v.as_num(ctx)).transpose()?;
    let o = sd::OffsetOpts { voxel, join, segments, adaptivity };
    sd::offset_with(mesh, d, &o, op_id).map_err(|e| format!("{ctx}: {e}"))
}

fn eval(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<Val, String> {
    let allowed = allowed_kwargs(name).unwrap_or(&[]);
    check_allowed_kwargs(kw, allowed, ctx)?;
    check_positional_count(pos.len(), Some(max_positional(name)), Some(allowed), ctx)?;
    let wrap = |s: Sdf| Ok(Val::Sdf(Arc::new(s)));
    match name {
        "sdf" => wrap((*sdf_arg(arg(pos, kw, 0, &["part"]), "part", ctx)?).clone()),
        "sdf_points" => {
            let pts: Vec<Vec3> = match arg(pos, kw, 0, &["points"]) {
                Some(Val::List(xs)) if !xs.is_empty() => xs.iter().map(|p| p.as_vec3(ctx)).collect::<Result<_, _>>()?,
                Some(Val::Mesh(m)) if !m.verts.is_empty() => m.verts.clone(),
                _ => return Err(format!("{ctx}: needs points: sdf_points([(x,y,z), ...] | scatter(...) | part, radius=)")),
            };
            let r = num(arg(pos, kw, 1, &["radius", "r"]), None, "radius", ctx)?;
            if r <= 0.0 {
                return Err(format!("{ctx}: radius must be > 0 (got {r})"));
            }
            if pts.len() > 1_000_000 {
                return Err(format!("{ctx}: at most 1,000,000 points (got {})", pts.len()));
            }
            wrap(Sdf::Points(Arc::new(pts), r))
        }
        "sdf_union" | "sdf_cut" | "sdf_intersect" => {
            let a = sdf_arg(arg(pos, kw, 0, &["a"]), "a", ctx)?;
            let b = sdf_arg(arg(pos, kw, 1, &["b"]), "b", ctx)?;
            let k = num(arg(pos, kw, 2, &["blend", "k"]), Some(0.0), "blend", ctx)?;
            if k < 0.0 {
                return Err(format!("{ctx}: blend must be >= 0 (got {k})"));
            }
            wrap(match name {
                "sdf_union" => Sdf::Union(a, b, k),
                "sdf_cut" => Sdf::Cut(a, b, k),
                _ => Sdf::Intersect(a, b, k),
            })
        }
        "sdf_offset" => {
            let a = sdf_arg(arg(pos, kw, 0, &["sdf"]), "sdf", ctx)?;
            wrap(Sdf::Offset(a, num(arg(pos, kw, 1, &["d", "distance"]), None, "distance d", ctx)?))
        }
        "sdf_shell" => {
            let a = sdf_arg(arg(pos, kw, 0, &["sdf"]), "sdf", ctx)?;
            let t = num(arg(pos, kw, 1, &["t", "thickness"]), None, "thickness t", ctx)?;
            if t <= 0.0 {
                return Err(format!("{ctx}: thickness must be > 0 (got {t})"));
            }
            wrap(Sdf::Shell(a, t))
        }
        "sdf_smooth" => {
            let a = sdf_arg(arg(pos, kw, 0, &["sdf"]), "sdf", ctx)?;
            let r = num(arg(pos, kw, 1, &["r", "radius"]), None, "radius r", ctx)?;
            if r <= 0.0 {
                return Err(format!("{ctx}: radius must be > 0 (got {r})"));
            }
            wrap(Sdf::Smooth(a, r))
        }
        "sdf_displace" => {
            let a = sdf_arg(arg(pos, kw, 0, &["sdf"]), "sdf", ctx)?;
            if let Some(e) = kw.get("expr") {
                for k in ["strength", "texture", "tex", "scale", "octaves", "roughness", "feature", "midlevel", "seed"] {
                    if kw.contains_key(k) {
                        return Err(format!("{ctx}: {k}= is a texture setting; with expr= the expression is the growth"));
                    }
                }
                let src = e.as_str(ctx)?.to_string();
                compile(&src, ctx)?;
                let bound = num(kw.get("bound"), None, "bound", ctx)
                    .map_err(|_| format!("{ctx}: expr= needs bound= (the largest |growth| the expression gives)"))?;
                return wrap(Sdf::Expr(a, src, bound.abs()));
            }
            let strength = num(arg(pos, kw, 1, &["strength"]), Some(0.1), "strength", ctx)?;
            let tex_name = arg(pos, kw, 2, &["texture", "tex"]).map(|v| v.as_str(ctx)).transpose()?.unwrap_or("noise");
            let mut texture = Texture::parse(tex_name).map_err(|e| format!("{ctx}: {e}"))?;
            let octaves = kw.get("octaves").map(|v| v.as_num(ctx)).transpose()?.map(|o| o as usize);
            let rough = kw.get("roughness").map(|v| v.as_num(ctx)).transpose()?;
            if let Texture::Noise { octaves: o, roughness: r } | Texture::Clouds { octaves: o, roughness: r } = &mut texture {
                *o = octaves.unwrap_or(*o).clamp(1, nz::MAX_OCTAVES);
                *r = rough.unwrap_or(*r);
            }
            if let (Some(f), Texture::Voronoi(feat)) = (kw.get("feature"), &mut texture) {
                *feat = nz::VoronoiFeature::parse(f.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
            }
            let t = SdfTexture {
                texture,
                strength,
                scale: num(kw.get("scale"), Some(1.0), "scale", ctx)?,
                midlevel: num(kw.get("midlevel"), Some(0.5), "midlevel", ctx)?,
                seed: nz::seed_bits(num(kw.get("seed"), Some(0.0), "seed", ctx)?),
            };
            wrap(Sdf::Displace(a, t))
        }
        "to_mesh" => {
            let a = sdf_arg(arg(pos, kw, 0, &["sdf"]), "sdf", ctx)?;
            // Blender's Grid to Mesh threshold (0.1 by default): the surface is the level where
            // the distance is `threshold`, so a positive one grows the shape by that much.
            let threshold = num(kw.get("threshold"), Some(0.1), "threshold", ctx)?;
            if !threshold.is_finite() {
                return Err(format!("{ctx}: threshold must be a number"));
            }
            let a = if threshold == 0.0 { a } else { Arc::new(Sdf::Offset(a, threshold)) };
            // Blender's Voxel Size (0.3) by default, unless the shape is too small for it (it
            // would come out empty or in pieces); voxel="auto" (or 0) picks a size from the shape.
            let auto = || a.auto_voxel().ok_or_else(|| format!("{ctx}: the field is empty"));
            let (h, how) = match kw.get("voxel").or_else(|| kw.get("voxel_size")) {
                Some(Val::Str(s)) if s == "auto" => (auto()?, " (automatic)".to_string()),
                Some(v) => {
                    let v = v.as_num(ctx).map_err(|_| format!("{ctx}: voxel= takes a size or \"auto\""))?;
                    if v == 0.0 { (auto()?, " (automatic)".to_string()) } else { (v, String::new()) }
                }
                None if a.keeps_at(sd::BLENDER_VOXEL) => (sd::BLENDER_VOXEL, " (Blender's default)".to_string()),
                None => (
                    auto()?,
                    format!(" (automatic: Blender's default {} would leave the {:.3}-wide part empty or in pieces)", sd::BLENDER_VOXEL, a.smallest_part()),
                ),
            };
            let voxel = Some(h);
            let adaptivity = num(kw.get("adaptivity"), Some(0.0), "adaptivity", ctx)?;
            if !(0.0..=1.0).contains(&adaptivity) {
                return Err(format!("{ctx}: adaptivity must be 0..1 (got {adaptivity})"));
            }
            let op_id = p.scene.next_op();
            let mut cache: HashMap<String, Vec<(Tok, usize)>> = HashMap::default();
            let mut ev = |src: &str, q: Vec3| -> Result<f64, String> {
                if !cache.contains_key(src) {
                    cache.insert(src.to_string(), compile(src, ctx)?);
                }
                eval_at(p, &cache[src], src, q, ctx)
            };
            let m = sd::to_mesh(&a, &ToMeshOpts { voxel, adaptivity }, &mut ev, op_id).map_err(|e| if e.starts_with("line ") { e } else { format!("{ctx}: {e}") })?;
            let mut note = voxel_note("to_mesh", h, &how, a.smallest_part(), "voxel");
            if threshold != 0.0 {
                note.push_str(&format!("; threshold {threshold} (the surface sits {threshold} outside the field's zero level; threshold=0 meshes the zero level)"));
            }
            p.scene.push_note(note);
            Ok(Val::Mesh(m))
        }
        "offset" => {
            let m = match arg(pos, kw, 0, &["part"]) {
                Some(Val::Mesh(m)) => m.clone(),
                _ => return Err(format!("{ctx}: needs a closed part first: offset(part, d)")),
            };
            let op_id = p.scene.next_op();
            let rest: Vec<Val> = pos.iter().skip(1).cloned().collect();
            let mut kw2 = kw.clone();
            kw2.remove("part");
            Ok(Val::Mesh(offset_op(&m, &rest, &kw2, ctx, op_id)?))
        }
        _ => Err(format!("{ctx}: unknown sdf function")),
    }
}

fn compile(src: &str, ctx: &str) -> Result<Vec<(Tok, usize)>, String> {
    let toks = tokenize(src).map_err(|e| format!("{ctx}: expr \"{src}\": {e}"))?;
    if toks.len() <= 1 {
        return Err(format!("{ctx}: expr is empty"));
    }
    if toks.iter().any(|(t, _)| matches!(t, Tok::Newline | Tok::Pipe)) {
        return Err(format!("{ctx}: expr \"{src}\" must be a single expression"));
    }
    Ok(toks)
}

/// Evaluate a compiled expression with `x, y, z` bound to `q` (script variables and macros
/// visible); the parser state is restored afterwards.
fn eval_at(p: &mut Parser, toks: &[(Tok, usize)], src: &str, q: Vec3, ctx: &str) -> Result<f64, String> {
    let start = p.toks.len();
    p.toks.extend(toks.iter().cloned());
    p.has_if |= super::super::expr_ops::uses_if(toks);
    let saved_pos = p.pos;
    let keys = ["x", "y", "z"];
    let saved: Vec<Option<Val>> = keys.iter().map(|k| p.vars.get(*k).cloned()).collect();
    for (k, v) in keys.iter().zip([q.x, q.y, q.z]) {
        p.vars.insert((*k).to_string(), Val::Num(v));
    }
    let (mc, cs) = (p.macro_calls, p.comp_steps);
    p.pos = start;
    let outer = std::mem::replace(&mut p.in_formula, true);
    let res = p.parse_pipe();
    p.in_formula = outer;
    let trailing = !matches!(p.peek(), Tok::Eof);
    p.toks.truncate(start);
    p.pos = saved_pos;
    p.macro_calls = mc;
    p.comp_steps = cs;
    for (k, old) in keys.iter().zip(saved) {
        match old {
            Some(v) => {
                p.vars.insert((*k).to_string(), v);
            }
            None => {
                p.vars.remove(*k);
            }
        }
    }
    if trailing {
        return Err(format!("{ctx}: expr \"{src}\": unexpected text after the expression"));
    }
    match res.map_err(|e| format!("{ctx}: expr \"{src}\": {e}"))? {
        Val::Num(n) => Ok(n),
        _ => Err(format!("{ctx}: expr \"{src}\" must give a number")),
    }
}

/// The voxel an op sampled at and how many of them span the smallest part, with the fix when
/// that is coarse (`key` is the op's voxel keyword).
pub(crate) fn voxel_note(op: &str, h: f64, how: &str, smallest: f64, key: &str) -> String {
    let across = smallest / h;
    let mut s = format!("{op}: voxel {h:.4}{how}, {across:.1} voxels across the smallest part");
    if across < 12.0 {
        s.push_str(&format!(", the result is coarse; pass {key}=\"auto\" or a smaller {key}"));
    }
    s
}
