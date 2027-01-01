//! Marmor-Pipe bindings for signed distance fields (parity backlog N3): `sdf(part)` values,
//! `sdf_union`, `sdf_cut`, `sdf_intersect`, `sdf_offset`, `sdf_shell`, `sdf_smooth`,
//! `sdf_displace`, `to_mesh`, and `offset(part, d)`. Engine code lives in `marmor_core::sdf`.

use super::super::{check_allowed_kwargs, check_positional_count, tokenize, Parser, Tok, Val};
use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, Texture};
use marmor_core::eyelids::Eye;
use marmor_core::fmath::Fmath;
use marmor_core::formula::{Formula, Named, Rows};
use marmor_core::sdf::{self as sd, Sdf, SdfTexture, ToMeshOpts};
use marmor_core::sdf_body::{Cone, Cones, Mouth, MouthShape, Plates};
use marmor_core::sdf_hulls::Hulls;
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;
use std::sync::Arc;

/// SDF functions (also pipe ops on an SDF value or a part).
pub(crate) const FUNCS: &[&str] =
    &["sdf", "sdf_points", "sdf_union", "sdf_cut", "sdf_intersect", "sdf_offset", "sdf_shell", "sdf_smooth", "sdf_displace", "sdf_cones", "sdf_plates", "sdf_hulls", "sdf_mouth", "to_mesh", "eyelids", "eyelid_bones"];

fn allowed_kwargs(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "sdf" => &["part"],
        "sdf_points" => &["points", "radius", "r"],
        "sdf_union" | "sdf_cut" | "sdf_intersect" => &["a", "b", "blend", "k"],
        "sdf_offset" => &["sdf", "d", "distance"],
        "sdf_shell" => &["sdf", "t", "thickness"],
        "sdf_smooth" => &["sdf", "r", "radius"],
        "sdf_displace" => &["sdf", "strength", "texture", "tex", "scale", "octaves", "roughness", "feature", "midlevel", "seed", "expr", "bound"],
        "sdf_cones" => &["rows", "blend", "mirror"],
        "sdf_plates" => &["outlines", "t", "thickness", "taper", "mirror"],
        "sdf_hulls" => &["corners", "round", "mirror"],
        "sdf_mouth" => &["sdf", "hinge", "front", "up", "open", "corner", "lip", "round", "wall", "roof", "floor", "bowl", "soft", "upper", "lower", "skin", "neck", "side", "plain"],
        "eyelids" => &["head", "at", "r", "look", "corner", "width", "height", "point", "reach", "meet", "names", "rest", "segs", "rows"],
        "eyelid_bones" => &["at", "r", "look", "corner", "width", "height", "point", "meet", "names", "parent"],
        "to_mesh" => &["sdf", "voxel", "voxel_size", "adaptivity", "threshold", "fine", "detail", "crumbs"],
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
        "sdf_cones" => 1,
        "sdf_plates" | "sdf_hulls" => 2,
        "sdf_mouth" | "eyelids" => 1,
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

/// `fine=(x0, y0, z0, x1, y1, z1, voxel)` or a list of them.
fn fine_boxes(v: Option<&Val>, ctx: &str) -> Result<Vec<sd::Fine>, String> {
    let bad = || format!("{ctx}: fine= takes (x0,y0,z0, x1,y1,z1, voxel) or a list of them");
    let one = |v: &Val| -> Result<sd::Fine, String> {
        let Val::List(t) = v else { return Err(bad()) };
        let n: Vec<f64> = t.iter().map(|x| x.as_num(ctx)).collect::<Result<_, _>>().map_err(|_| bad())?;
        let &[a, b, c, d, e, f, voxel] = n.as_slice() else { return Err(bad()) };
        let (p, q) = (Vec3::new(a, b, c), Vec3::new(d, e, f));
        Ok(sd::Fine { min: p.min(q), max: p.max(q), voxel })
    };
    match v {
        None => Ok(Vec::new()),
        Some(Val::List(l)) if l.iter().all(|x| matches!(x, Val::List(_))) => l.iter().map(one).collect(),
        Some(v) => Ok(vec![one(v)?]),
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
    let ours = FUNCS.contains(&op) && op != "sdf" && op != "eyelid_bones";
    match cur {
        Val::Sdf(_) if !ours => Some(Err(format!(
            "line {line}: | {op}(): an sdf value only takes sdf_union, sdf_cut, sdf_intersect, sdf_offset, sdf_shell, sdf_smooth, sdf_displace, sdf_mouth, eyelids and to_mesh"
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
                let bound = |kw: &HashMap<String, Val>| {
                    num(kw.get("bound"), None, "bound", ctx).map_err(|_| format!("{ctx}: expr= needs bound= (the largest |growth| the expression gives)")).map(f64::abs)
                };
                // A formula runs on all cores; what it cannot say (macros, parts) is read token by token.
                match formula(p, &src) {
                    Ok(f) if f.uses_normal() => return Err(format!("{ctx}: nx ny nz are not known inside a field; use them in paint(expr=)")),
                    Ok(f) => return wrap(Sdf::Formula(a, Arc::new(f), bound(kw)?)),
                    Err(e) => {
                        if compile(&src, ctx).and_then(|t| eval_at(p, &t, &src, Vec3::new(0.1, 0.2, 0.3), ctx)).is_err() {
                            return Err(format!("{ctx}: expr: {e}"));
                        }
                    }
                }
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
        "sdf_cones" => {
            let rows = match arg(pos, kw, 0, &["rows"]) {
                Some(Val::List(r)) if !r.is_empty() => r,
                _ => return Err(format!("{ctx}: needs rows (x0,y0,z0,r0, x1,y1,z1,r1[, blend[, squash[, 1 | -1]]])")),
            };
            let blend = num(kw.get("blend"), Some(0.0), "blend", ctx)?;
            let mut list = Vec::with_capacity(rows.len());
            for (i, r) in rows.iter().enumerate() {
                let v = numbers(r).filter(|v| (8..=11).contains(&v.len()) && v.iter().all(|x| x.is_finite()));
                let v = v.ok_or_else(|| format!("{ctx}: row {i} needs 8 to 11 numbers: x0,y0,z0,r0, x1,y1,z1,r1[, blend[, squash[, 1 | -1]]]"))?;
                let c = Cone {
                    a: Vec3::new(v[0], v[1], v[2]),
                    ra: v[3],
                    b: Vec3::new(v[4], v[5], v[6]),
                    rb: v[7],
                    blend: v.get(8).copied().unwrap_or(blend),
                    squash: v.get(9).copied().unwrap_or(1.0),
                    cut: v.get(10).is_some_and(|s| *s < 0.0),
                };
                if c.ra < 0.0 || c.rb < 0.0 || c.ra + c.rb <= 0.0 || c.blend < 0.0 || c.squash <= 0.0 {
                    return Err(format!("{ctx}: row {i}: radii and blend must be >= 0 (one radius above 0) and squash > 0"));
                }
                list.push(c);
            }
            if list[0].cut {
                return Err(format!("{ctx}: the first row must add a cone, not cut one"));
            }
            wrap(Sdf::Cones(Arc::new(Cones::new(list, mirrored(kw, ctx)?))))
        }
        "sdf_plates" => {
            let points = |v: &Val| match v {
                Val::List(c) => c.iter().map(|p| p.as_vec3(ctx).ok()).collect::<Option<Vec<Vec3>>>(),
                _ => None,
            };
            let outlines = match arg(pos, kw, 0, &["outlines"]) {
                Some(v @ Val::List(l)) => points(v).map(|p| vec![p]).or_else(|| l.iter().map(points).collect()),
                _ => None,
            };
            let outlines = outlines.ok_or_else(|| format!("{ctx}: needs an outline [(x,y,z), ...] or a list of outlines"))?;
            let t = num(arg(pos, kw, 1, &["t", "thickness"]), None, "thickness t", ctx)?;
            let taper = num(kw.get("taper"), Some(0.0), "taper", ctx)?;
            if t <= 0.0 || !(0.0..=2.0).contains(&taper) {
                return Err(format!("{ctx}: thickness must be > 0 and taper 0..2 (thicker by that much a unit inwards)"));
            }
            wrap(Sdf::Plates(Arc::new(Plates::new(&outlines, t, taper, mirrored(kw, ctx)?).map_err(|e| format!("{ctx}: {e}"))?)))
        }
        "sdf_hulls" => {
            let points = |v: &Val| match v {
                Val::List(c) => c.iter().map(|p| p.as_vec3(ctx).ok()).collect::<Option<Vec<Vec3>>>(),
                _ => None,
            };
            let bodies = match arg(pos, kw, 0, &["corners"]) {
                Some(v @ Val::List(l)) => points(v).map(|p| vec![p]).or_else(|| l.iter().map(points).collect()),
                _ => None,
            };
            let bodies = bodies.ok_or_else(|| format!("{ctx}: needs the corners of a body [(x,y,z), ...] or a list of bodies"))?;
            let round = num(arg(pos, kw, 1, &["round"]), Some(0.0), "round", ctx)?;
            if round < 0.0 {
                return Err(format!("{ctx}: round must be >= 0"));
            }
            wrap(Sdf::Hulls(Arc::new(Hulls::new(&bodies, round, mirrored(kw, ctx)?).map_err(|e| format!("{ctx}: {e}"))?)))
        }
        "sdf_mouth" => {
            let head = sdf_arg(arg(pos, kw, 0, &["sdf"]), "sdf", ctx)?;
            let plain = match kw.get("plain") {
                Some(v) => sdf_arg(Some(v), "plain", ctx)?,
                None => Arc::clone(&head),
            };
            let at = |k: &str| kw.get(k).ok_or_else(|| format!("{ctx}: missing {k}=(x,y,z)")).and_then(|v| v.as_vec3(ctx));
            let (hinge, front) = (at("hinge")?, at("front")?);
            let len = (front - hinge).len();
            let n = |k: &str, d: f64| num(kw.get(k), Some(d), k, ctx).and_then(|v| if v >= 0.0 { Ok(v) } else { Err(format!("{ctx}: {k} must be >= 0 (got {v})")) });
            let line = |k: &str| match kw.get(k) {
                None => Ok(Vec::new()),
                Some(Val::List(l)) => l.iter().map(|p| p.as_vec3(ctx)).collect::<Result<Vec<_>, _>>(),
                Some(_) => Err(format!("{ctx}: {k} must be a list of points on the lip, joint to front")),
            };
            let lip = n("lip", 0.02 * len)?.fmax(1e-9);
            let skin = match kw.get("skin").map(numbers) {
                None => None,
                Some(Some(v)) if v.len() == 3 && v.iter().all(|x| *x > 0.0) => Some((v[0], v[1], v[2])),
                Some(_) => return Err(format!("{ctx}: skin must be (reach in front of the corner, depth under the cheek, thickness)")),
            };
            let limit = |key: &str, what: &str| match kw.get(key).map(numbers) {
                None => Ok(None),
                Some(Some(v)) if v.len() == 2 && v[0] > 0.0 && v[1] > v[0] => Ok(Some((v[0], v[1]))),
                Some(_) => Err(format!("{ctx}: {key} must be ({what} where nothing moves any more)")),
            };
            let neck = limit("neck", "depth of the jaw under its lip, depth")?;
            let side = limit("side", "half the width of the head, distance from its middle")?;
            let shape = MouthShape {
                hinge,
                front,
                up: kw.get("up").map_or(Ok(Vec3::Z), |v| v.as_vec3(ctx))?,
                open: n("open", 30.0)?,
                corner: n("corner", 0.25 * len)?,
                lip,
                round: n("round", 3.0 * lip)?.fmax(1e-9),
                wall: n("wall", 0.065 * len)?,
                roof: n("roof", 0.07 * len)?,
                floor: n("floor", 0.08 * len)?,
                bowl: n("bowl", 0.04 * len)?,
                soft: n("soft", 0.2 * len)?.fmax(1e-9),
                upper: line("upper")?,
                lower: line("lower")?,
                skin,
                neck,
                side,
            };
            wrap(Sdf::Mouth(Arc::new(Mouth::new(head, plain, shape).map_err(|e| format!("{ctx}: {e}"))?)))
        }
        "eyelids" | "eyelid_bones" => {
            let dir = |k: &str| kw.get(k).ok_or_else(|| format!("{ctx}: missing {k}=(x,y,z)")).and_then(|v| v.as_vec3(ctx));
            let list = |k: &str, d: &[f64]| -> Result<Vec<f64>, String> {
                match kw.get(k) {
                    None => Ok(d.to_vec()),
                    Some(Val::Num(v)) if *v > 0.0 => Ok(vec![*v; d.len()]),
                    Some(v) => numbers(v).filter(|v| v.len() == d.len() && v.iter().all(|x| *x > 0.0)).ok_or_else(|| format!("{ctx}: {k} takes {} numbers > 0", d.len())),
                }
            };
            let (w, h, pt, re) = (list("width", &[1.15, 1.05])?, list("height", &[0.45, 0.45])?, list("point", &[1.3, 1.1])?, list("reach", &[1.7, 1.6, 1.45, 1.4])?);
            let eye = Eye {
                at: dir("at")?,
                r: num(kw.get("r"), None, "radius r", ctx)?,
                look: dir("look")?,
                corner: dir("corner")?,
                width: [w[0], w[1]],
                height: [h[0], h[1]],
                point: [pt[0], pt[1]],
                reach: [re[0], re[1], re[2], re[3]],
                meet: num(kw.get("meet"), Some(0.36), "meet", ctx)?,
            };
            if eye.r <= 0.0 || !(0.0..=1.0).contains(&eye.meet) || w.iter().chain(&h).any(|a| *a > 1.5) {
                return Err(format!("{ctx}: r must be > 0, meet 0..1, width and height up to 1.5 radians"));
            }
            let names = match kw.get("names") {
                None => ["lid_up".to_string(), "lid_low".to_string()],
                Some(Val::List(l)) if l.len() == 2 => [l[0].as_str(ctx)?.to_string(), l[1].as_str(ctx)?.to_string()],
                Some(_) => return Err(format!("{ctx}: names takes (\"upper lid bone\", \"lower lid bone\")")),
            };
            if name == "eyelid_bones" {
                let parent = kw.get("parent").map(|v| v.as_str(ctx).map(str::to_string)).transpose()?.unwrap_or_else(|| "head".into());
                let bones = eye.bones().map_err(|e| format!("{ctx}: {e}"))?;
                p.scene.push_note(format!("eyelid_bones: shut at {}={:.1}, {}={:.1} degrees about each bone's own x axis", names[0], bones[0].shut, names[1], bones[1].shut));
                let v3 = |v: Vec3| Val::List(vec![Val::Num(v.x), Val::Num(v.y), Val::Num(v.z)]);
                return Ok(Val::List(bones.iter().zip(&names).map(|(b, n)| Val::List(vec![Val::Str(n.clone()), v3(b.head), v3(b.tail), Val::Str(parent.clone()), Val::Num(b.roll)])).collect()));
            }
            let head = sdf_arg(arg(pos, kw, 0, &["head"]), "head", ctx)?;
            let count = |k: &str, d: f64, lo: f64, hi: f64| num(kw.get(k), Some(d), k, ctx).and_then(|v| if v.fract() == 0.0 && (lo..=hi).contains(&v) { Ok(v as usize) } else { Err(format!("{ctx}: {k} must be a whole number {lo}..{hi} (got {v})")) });
            let (segs, rows) = (count("segs", 48.0, 8.0, 256.0)?, count("rows", 16.0, 4.0, 96.0)?);
            let op_id = p.scene.next_op();
            let lids = eye.lids(&head, segs, rows, op_id).map_err(|e| format!("{ctx}: {e}"))?;
            let mut mesh = lids.mesh;
            let rest = kw.get("rest").map(|v| v.as_str(ctx).map(str::to_string)).transpose()?.unwrap_or_else(|| "head".into());
            for (k, n) in [&names[0], &names[1], &rest].into_iter().enumerate() {
                let mut g = marmor_core::vgroups::Group::open(&mut mesh, n).map_err(|e| format!("{ctx}: {e}"))?;
                for (i, w) in lids.weights.iter().enumerate() {
                    let w = if k < 2 { w[k] } else { 1.0 - w[0] - w[1] };
                    if w > 1e-6 {
                        g.set(i, w);
                    }
                }
                g.write(&mut mesh);
            }
            p.scene.push_note(format!("eyelids: shut at {}={:.1}, {}={:.1} degrees about each bone's own x axis; bones from eyelid_bones() with the same eye", names[0], lids.bones[0].shut, names[1], lids.bones[1].shut));
            Ok(Val::Mesh(mesh))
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
            let fine = fine_boxes(kw.get("fine"), ctx)?;
            let detail = kw.get("detail").map(|v| v.as_num(ctx)).transpose()?;
            let crumbs = kw.get("crumbs").map(|v| v.as_num(ctx)).transpose()?;
            if crumbs.is_some_and(|c| !c.is_finite() || c < 0.0) || (crumbs.is_some() && detail.is_none()) {
                return Err(format!("{ctx}: crumbs= is the size (>= 0) below which loose pieces are dropped; it needs detail="));
            }
            let op_id = p.scene.next_op();
            let mut cache: HashMap<String, Vec<(Tok, usize)>> = HashMap::default();
            let mut ev = |src: &str, q: Vec3| -> Result<f64, String> {
                if !cache.contains_key(src) {
                    cache.insert(src.to_string(), compile(src, ctx)?);
                }
                eval_at(p, &cache[src], src, q, ctx)
            };
            let m = sd::to_mesh(&a, &ToMeshOpts { voxel, adaptivity, fine, detail, crumbs }, &mut ev, op_id).map_err(|e| if e.starts_with("line ") { e } else { format!("{ctx}: {e}") })?;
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

/// A row of numbers.
fn numbers(v: &Val) -> Option<Vec<f64>> {
    match v {
        Val::List(l) => l.iter().map(|x| if let Val::Num(n) = x { Some(*n) } else { None }).collect(),
        _ => None,
    }
}

fn mirrored(kw: &HashMap<String, Val>, ctx: &str) -> Result<bool, String> {
    match kw.get("mirror") {
        None | Some(Val::Bool(false)) => Ok(false),
        Some(Val::Bool(true)) => Ok(true),
        Some(Val::Str(s)) if s == "x" => Ok(true),
        Some(_) => Err(format!("{ctx}: mirror must be \"x\": the list then describes the side with x > 0")),
    }
}

/// A formula that reads the script's numbers, lists of rows, fields and texts by name.
pub(crate) fn formula(p: &Parser, src: &str) -> Result<Formula, String> {
    Formula::parse(src, &mut |name| {
        Some(match p.vars.get(name)? {
            Val::Num(v) => Named::Num(*v),
            Val::Bool(b) => Named::Num(f64::from(*b)),
            Val::Str(s) => Named::Formula(s.clone()),
            Val::Sdf(f) => Named::Field(Arc::clone(f)),
            Val::List(l) => Named::Rows(Rows::new(&l.iter().map(numbers).collect::<Option<Vec<_>>>()?).ok()?),
            Val::Mesh(_) => return None,
        })
    })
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
