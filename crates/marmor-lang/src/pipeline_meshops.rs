//! Marmor-Pipe bindings for Geometry Nodes mesh operations (parity N4): `dual_mesh`,
//! `scale_elements`, `flip_faces`, `split_edges`. Engine code is in `marmor_core::element_ops`
//! (`split_edges` reuses `facetools::edge_split`). Also `remesh(mode="quad")` (parity G7,
//! `marmor_core::quad_remesh`), taken before the other remesh modes.

use super::super::{check_allowed_kwargs, check_positional_count, Parser, Val};
use marmor_core::element_ops as eo;
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] = &["dual_mesh", "scale_elements", "flip_faces", "split_edges"];

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn allowed(op: &str) -> (&'static [&'static str], usize) {
    match op {
        "scale_elements" => (&["sel", "factor", "domain", "axis"], 2),
        "flip_faces" => (&["sel"], 1),
        "split_edges" => (&["sel", "edges"], 1),
        _ => (&[], 0),
    }
}

/// `part | op(...)`; `None` = not ours.
pub(super) fn dispatch(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Option<Result<PolyMesh, String>> {
    if !OPS.contains(&op) {
        return None;
    }
    let (names, max_pos) = allowed(op);
    let res = (|| {
        check_allowed_kwargs(kw, names, ctx)?;
        check_positional_count(pos.len(), Some(max_pos), Some(names), ctx)?;
        match op {
            "dual_mesh" => {
                let out = eo::dual_mesh(mesh, op_id).map_err(|e| format!("{ctx}: {e}"))?;
                p.scene.push_note(format!("dual_mesh: {} faces -> {} faces", mesh.faces.len(), out.faces.len()));
                Ok(out)
            }
            "scale_elements" => scale_elements(p, mesh, pos, kw, ctx),
            "flip_faces" => {
                let sel = match arg(pos, kw, 0, &["sel"]) {
                    Some(v) => Some(face_sel(mesh, v, ctx)?),
                    None => None,
                };
                let (out, n) = eo::flip_faces(mesh, sel.as_deref()).map_err(|e| format!("{ctx}: {e}"))?;
                p.scene.push_note(format!("flip_faces: {n} face(s) flipped"));
                Ok(out)
            }
            "split_edges" => {
                let Some(v) = arg(pos, kw, 0, &["sel", "edges"]) else {
                    return Err(format!("{ctx}: needs the edges to split: split_edges(\"top_rim\") (to split by angle use edge_split(angle))"));
                };
                let edges = edge_sel(mesh, v, ctx)?;
                let (out, rep) = marmor_core::facetools::edge_split(mesh, None, &edges).map_err(|e| format!("{ctx}: {e}"))?;
                p.scene.push_note(format!("split_edges: split {} edge(s); the part is an open surface of {} faces", rep.changed, out.faces.len()));
                Ok(out)
            }
            _ => Err(format!("{ctx}: unknown mesh operation")),
        }
    })();
    Some(res)
}

/// `op(part, ...)`; `None` = not ours.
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
    Some(dispatch(p, &m, name, &rest, &kw2, ctx, op_id)?.map(Val::Mesh))
}

fn face_sel(mesh: &PolyMesh, v: &Val, ctx: &str) -> Result<Vec<usize>, String> {
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: sel= must be a face selector string such as \"top\""))?;
    let f = marmor_core::selector::FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?.select(mesh);
    if f.is_empty() {
        return Err(format!("{ctx}: sel=\"{s}\" matches no faces"));
    }
    Ok(f)
}

fn edge_sel(mesh: &PolyMesh, v: &Val, ctx: &str) -> Result<Vec<(usize, usize)>, String> {
    let s = v.as_str(ctx).map_err(|_| format!("{ctx}: the edges must be an edge selector string such as \"top_rim\""))?;
    let e = marmor_core::selector::EdgeSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?.select(mesh);
    if e.is_empty() {
        return Err(format!("{ctx}: \"{s}\" matches no edges"));
    }
    Ok(e)
}

/// `scale_elements(sel="all", factor=1, domain="faces"|"edges", axis=)`: Blender's Scale
/// Elements node, with its defaults (Selection: everything, Scale 1, Face domain, Uniform).
fn scale_elements(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Result<PolyMesh, String> {
    let all = Val::Str("all".to_string());
    let selv = arg(pos, kw, 0, &["sel"]).unwrap_or(&all);
    let factor = match arg(pos, kw, 1, &["factor"]) {
        Some(v) => v.as_num(ctx)?,
        None => 1.0,
    };
    if !factor.is_finite() || factor <= 0.0 {
        return Err(format!("{ctx}: factor must be > 0 (got {factor}); 0 collapses the elements and a negative factor turns them inside out"));
    }
    let domain = match kw.get("domain") {
        Some(v) => v.as_str(ctx)?.to_string(),
        None => "faces".to_string(),
    };
    let elements: Vec<Vec<usize>> = match domain.as_str() {
        "faces" | "face" => face_sel(mesh, selv, ctx)?.into_iter().map(|f| mesh.faces[f].verts.to_vec()).collect(),
        "edges" | "edge" => edge_sel(mesh, selv, ctx)?.into_iter().map(|(a, b)| vec![a, b]).collect(),
        o => return Err(format!("{ctx}: domain= takes \"faces\" or \"edges\" (got \"{o}\")")),
    };
    let mode = match kw.get("axis") {
        None => eo::ScaleMode::Uniform,
        Some(v) => {
            use marmor_core::math::Vec3;
            let a = match v {
                Val::Str(s) => match s.as_str() {
                    "x" => Vec3::new(1.0, 0.0, 0.0),
                    "y" => Vec3::new(0.0, 1.0, 0.0),
                    "z" => Vec3::new(0.0, 0.0, 1.0),
                    o => return Err(format!("{ctx}: axis= takes \"x\", \"y\", \"z\" or a vector (got \"{o}\")")),
                },
                other => other.as_vec3(ctx)?,
            };
            if a.len() < 1e-12 {
                return Err(format!("{ctx}: axis= must not be the zero vector"));
            }
            eo::ScaleMode::Axis(a)
        }
    };
    let mut out = mesh.clone();
    let groups = eo::scale_elements(&mut out, &elements, factor, mode).map_err(|e| format!("{ctx}: {e}"))?;
    eo::check_valid("scale_elements", &out).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("scale_elements: {} element(s) in {groups} group(s) scaled by {factor}", elements.len()));
    Ok(out)
}

const QUAD_ONLY: &[&str] = &["faces", "ratio", "edge_length", "preserve_sharp", "preserve_boundary", "symmetry", "seed", "smooth_normals"];

/// `remesh(mode="quad", faces=4000 | ratio= | edge_length=, preserve_sharp=false|true|angle,
/// preserve_boundary=false, symmetry="x", seed=0, smooth_normals=false)`: Blender's QuadriFlow
/// Remesh operator options, with its defaults.
pub(super) fn intercept(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Option<Result<PolyMesh, String>> {
    if op != "remesh" {
        return None;
    }
    let quad = matches!(kw.get("mode"), Some(Val::Str(s)) if s == "quad");
    if !quad {
        if let Some(k) = QUAD_ONLY.iter().find(|k| kw.contains_key(**k)) {
            return Some(Err(format!("{ctx}: {k}= is a quad remesh option: remesh(mode=\"quad\", faces= | ratio= | edge_length=, preserve_sharp=, preserve_boundary=, symmetry=, seed=, smooth_normals=)")));
        }
        return None;
    }
    Some(quad_remesh(p, mesh, pos, kw, ctx, op_id))
}

fn quad_remesh(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    use marmor_core::quad_remesh as qr;
    let usage = "remesh(mode=\"quad\", faces=4000 | ratio= | edge_length=, preserve_sharp=false|true|angle, preserve_boundary=false, symmetry=\"x\"|\"y\"|\"z\", seed=0, smooth_normals=false)";
    if !pos.is_empty() {
        return Err(format!("{ctx}: quad remesh takes keywords only: {usage}"));
    }
    if let Some(k) = ["voxel_size", "size", "depth", "scale"].iter().find(|k| kw.contains_key(**k)) {
        return Err(format!("{ctx}: {k}= is a voxel remesh option; quad remesh takes {usage}"));
    }
    // Blender's three target modes: Faces, Ratio (of the current face count) and Edge Length
    // (the mesh area over the squared length).
    let given: Vec<&str> = ["faces", "ratio", "edge_length"].into_iter().filter(|k| kw.contains_key(*k)).collect();
    if given.len() > 1 {
        return Err(format!("{ctx}: give one of faces=, ratio= and edge_length= (got {})", given.join(", ")));
    }
    let wanted = match given.first().copied() {
        Some("ratio") => {
            let r = kw["ratio"].as_num(ctx)?;
            if !(r.is_finite() && r > 0.0) {
                return Err(format!("{ctx}: ratio= must be above 0 (got {r})"));
            }
            (mesh.faces.len() as f64 * r).floor()
        }
        Some("edge_length") => {
            let l = kw["edge_length"].as_num(ctx)?;
            if !(l.is_finite() && l > 0.0) {
                return Err(format!("{ctx}: edge_length= must be above 0 (got {l})"));
            }
            let area: f64 = (0..mesh.faces.len()).map(|f| mesh.face_area(f)).sum();
            (area / (l * l)).floor()
        }
        Some(_) => {
            let n = kw["faces"].as_num(ctx)?;
            if !(n.is_finite() && n.fract() == 0.0) {
                return Err(format!("{ctx}: faces= must be a whole number from 6 to 200000 (got {n})"));
            }
            n
        }
        // Blender's default target.
        None => 4000.0,
    };
    if !(6.0..=200_000.0).contains(&wanted) {
        let from = given.first().map(|k| format!(" ({k}= gives {wanted})")).unwrap_or_default();
        return Err(format!("{ctx}: the target must be from 6 to 200000 faces{from}"));
    }
    let faces = wanted as usize;
    let seed = match kw.get("seed") {
        Some(v) => {
            let n = v.as_num(ctx)?;
            if !(n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= 1e9) {
                return Err(format!("{ctx}: seed= must be a whole number from 0 (got {n})"));
            }
            n as u64
        }
        None => 0,
    };
    let smooth_normals = kw.get("smooth_normals").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    // Blender's defaults: Preserve Sharp and Preserve Mesh Boundary off.
    let sharp_deg = match kw.get("preserve_sharp") {
        Some(Val::Bool(true)) => Some(30.0),
        None | Some(Val::Bool(false)) => None,
        Some(Val::Num(a)) if *a > 0.0 && *a < 180.0 => Some(*a),
        Some(_) => return Err(format!("{ctx}: preserve_sharp= takes true, false or an angle in degrees (0..180)")),
    };
    let keep_boundary = match kw.get("preserve_boundary") {
        Some(v) => v.as_bool(ctx)?,
        None => false,
    };
    let symmetry = match kw.get("symmetry") {
        None | Some(Val::Bool(false)) => None,
        Some(Val::Str(s)) => Some(match s.as_str() {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            o => return Err(format!("{ctx}: symmetry= takes \"x\", \"y\" or \"z\" (got \"{o}\")")),
        }),
        Some(_) => return Err(format!("{ctx}: symmetry= takes \"x\", \"y\" or \"z\"")),
    };
    let (mut out, rep) = qr::quad_remesh(mesh, &qr::QuadOpts { faces, sharp_deg, keep_boundary, symmetry, seed }, op_id).map_err(|e| format!("{ctx}: quad remesh: {e}"))?;
    if smooth_normals {
        // Blender's Smooth Normals: the result shades smooth all over.
        out.smooth_angle_deg = Some(180.0);
        out.weighted_normals = false;
    }
    p.scene.push_note(format!(
        "remesh quad: {} faces ({} quads), edge {:.4}, {} irregular vertices, max deviation {:.2e}, layout: {}{}",
        rep.faces,
        rep.quads,
        rep.edge_length,
        rep.irregular,
        rep.max_dev,
        if rep.field_regions > 0 {
            format!("cross field on {} of {} regions, the rest structured grids or paired", rep.field_regions, rep.regions)
        } else if rep.fallback.is_empty() {
            format!("structured grids on {} regions, the rest paired", rep.regions)
        } else {
            format!("triangle pairing ({})", rep.fallback)
        },
        if rep.retries > 0 { format!(" (faces={faces} was too coarse for a thin feature; remeshed finer)") } else { String::new() }
    ));
    if let Some(at) = rep.lost_at {
        p.scene.push_warning(format!(
            "{ctx}: the quads are too large for a feature near ({:.3}, {:.3}, {:.3}), which is gone: the old surface reaches {:.4} from the new one, {:.1} quad edges. Give more faces=, remesh that feature as a part of its own, or thicken it",
            at.x,
            at.y,
            at.z,
            rep.max_dev,
            rep.max_dev / rep.edge_length
        ));
    }
    if rep.kept_sharp > 0 {
        // Blender's QuadriFlow rounds these edges (by about 0.1 on a module-0.2 gear's teeth);
        // a smooth cross field folds over them, so they are kept as layout lines.
        p.scene.push_note(format!(
            "remesh quad: kept {} sharp edges (over 30 degrees) as layout lines although preserve_sharp is off; Blender's QuadriFlow rounds them (by about 0.1 on a module-0.2 gear's teeth). preserve_sharp=true keeps them on purpose, preserve_sharp=<degrees> sets the angle",
            rep.kept_sharp
        ));
    }
    Ok(out)
}
