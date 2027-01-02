//! Marmor-Pipe bindings for the edit-mode topology tools (parity backlog E1, E2c, E5, E6, E7, E8):
//! loop tools (`loop_cut`, `edge_slide`, `vert_slide`, `offset_edge_loops`,
//! `subdivide_edge_ring`). Engine code lives in `marmor_core::loop_tools`.
//!
//! `call` runs before the built-in function table, `dispatch` before the built-in op table; each
//! returns `None` for names that are not ours, so existing scripts take the original code paths.

use marmor_core::fmath::Fmath;
use super::{check_allowed_kwargs, check_positional_count, edit_axis_arg, whole_count, Parser, Val};
use marmor_core::loop_tools as lt;
use marmor_core::selection::VertSelector;
use marmor_core::selector::EdgeSelector;
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] = &[
    "loop_cut",
    "edge_slide",
    "vert_slide",
    "offset_edge_loops",
    "subdivide_edge_ring",
    "connect",
    "groove",
    "split",
    "rip",
    "join",
    "grid_fill",
    "collapse",
    "delete_edge_loop",
    "snap_to_symmetry",
    "spin",
    "face_from",
    "rip_edge",
    "lasso_trim",
    "box_trim",
    "line_project",
];

/// Keywords each op accepts.
fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "split" => &["faces"],
        "rip" => &["edges", "verts", "move", "fill", "ends"],
        "join" => &["parts", "material_mode", "overlap"],
        "grid_fill" => &["loops", "edges", "span", "offset"],
        "collapse" => &["faces", "edges", "verts"],
        "delete_edge_loop" => &["edges"],
        "snap_to_symmetry" => &["axis", "direction", "threshold", "factor"],
        "connect" => &["path", "verts", "tag"],
        "groove" => &["outline", "outlines", "paths", "edges", "width", "depth", "profile", "dir", "closed", "tag", "edge_bevel", "edge_segs"],
        "loop_cut" => &["edges", "seed", "cuts", "factor", "even", "flipped"],
        "edge_slide" => &["edges", "factor", "even", "flipped"],
        "vert_slide" => &["verts", "factor", "dir", "even"],
        "offset_edge_loops" => &["edges", "offset", "even"],
        "subdivide_edge_ring" => &["edges", "cuts", "smoothness", "profile", "factor", "interpolation"],
        "spin" => &["faces", "edges", "angle", "steps", "axis", "center", "copies"],
        "face_from" => &["verts"],
        "rip_edge" => &["verts", "offset", "d"],
        "lasso_trim" => &["outline", "mode", "dir", "depth"],
        "box_trim" => &["min", "max", "mode", "dir", "depth"],
        "line_project" => &["a", "b", "dir", "flip"],
        _ => return None,
    })
}

fn max_positional(op: &str) -> usize {
    match op {
        "loop_cut" | "edge_slide" | "vert_slide" | "subdivide_edge_ring" => 3,
        "offset_edge_loops" => 2,
        "spin" => 3,
        "face_from" => 1,
        "rip_edge" | "lasso_trim" | "line_project" => 2,
        "box_trim" => 3,
        "connect" | "split" | "rip" | "collapse" | "delete_edge_loop" => 1,
        "groove" => 3,
        "join" => 1024,
        "grid_fill" => 0,
        "snap_to_symmetry" => 4,
        _ => 0,
    }
}

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn num(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, keys: &[&str], def: Option<f64>, ctx: &str) -> Result<f64, String> {
    match arg(pos, kw, idx, keys) {
        Some(v) => v.as_num(ctx),
        None => def.ok_or_else(|| format!("{ctx}: missing argument '{}'", keys[0])),
    }
}

fn flag(kw: &HashMap<String, Val>, key: &str, ctx: &str) -> Result<bool, String> {
    kw.get(key).map(|v| v.as_bool(ctx)).transpose().map(|b| b.unwrap_or(false))
}

/// An edge selection: a selector string, or a point `(x, y, z)` meaning the nearest edge.
fn edge_sel(v: Option<&Val>, ctx: &str, usage: &str) -> Result<EdgeSelector, String> {
    let err = |e: String| format!("{ctx}: {e}");
    match v {
        Some(Val::Str(s)) => EdgeSelector::parse_simple(s).map_err(err),
        Some(p @ Val::List(_)) => {
            let p = p.as_vec3(ctx)?;
            EdgeSelector::parse_simple(&format!("nearest(({}, {}, {}))", p.x, p.y, p.z)).map_err(err)
        }
        _ => Err(format!("{ctx}: missing edge selection: {usage}")),
    }
}

fn vert_sel(v: Option<&Val>, ctx: &str, usage: &str) -> Result<VertSelector, String> {
    let err = |e: String| format!("{ctx}: {e}");
    match v {
        Some(Val::Str(s)) => VertSelector::parse_simple(s).map_err(err),
        Some(p @ Val::List(_)) => {
            let p = p.as_vec3(ctx)?;
            VertSelector::parse_simple(&format!("nearest(({}, {}, {}))", p.x, p.y, p.z)).map_err(err)
        }
        _ => Err(format!("{ctx}: missing vertex selection: {usage}")),
    }
}

/// A list of `(x, y, z)` points.
fn points3(v: &Val, ctx: &str) -> Result<Vec<marmor_core::math::Vec3>, String> {
    match v {
        Val::List(items) if !items.is_empty() => items.iter().map(|it| it.as_vec3(ctx)).collect(),
        _ => Err(format!("{ctx}: expected a path [(x,y,z), ...]")),
    }
}

/// `dir=` for projected lines: `(x,y,z)` or a view / axis name; default top (+Z).
fn view_dir(v: Option<&Val>, ctx: &str) -> Result<marmor_core::math::Vec3, String> {
    match v {
        Some(Val::Str(s)) => marmor_core::knife::parse_dir_name(s).map_err(|e| format!("{ctx}: {e}")),
        Some(v) => v.as_vec3(ctx),
        None => Ok(marmor_core::math::Vec3::Z),
    }
}

/// `imprint(lines, closed=false, dir=, tag=, through=)`: open scored lines.
#[expect(clippy::too_many_arguments, reason = "the imprint op's parsed arguments")]
pub(super) fn imprint_open(
    p: &mut Parser,
    mesh: &PolyMesh,
    src: &Val,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    tag: &str,
    ctx: &str,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if matches!(src, Val::Mesh(_)) {
        return Err(format!("{ctx}: closed=false applies to lines [(x,y),...], not to a part"));
    }
    let mut lines = super::outline_list_arg(src, ctx)?;
    let dir = view_dir(kw.get("dir").or_else(|| pos.get(1)), ctx)?;
    let through = kw.get("through").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
    let snap = kw.get("snap").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    let corners = marmor_core::knife::snap_outline_corners(mesh, &mut lines, dir, snap, false).map_err(|e| format!("{ctx}: {e}"))?;
    if corners.moved > 0 {
        p.scene.push_note(format!(
            "imprint: snap={snap} moved {} point(s) onto the part's vertices or edges (largest move {:.4})",
            corners.moved, corners.largest_move
        ));
    }
    let opts = marmor_core::score::ScoreOptions { dir, tag: tag.to_string(), through };
    let (out, st) = marmor_core::score::score_lines(mesh, &lines, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    if let Some(n) = corners.note(&out) {
        p.scene.push_note(n);
    }
    p.scene.push_note(st.summary("imprint", tag));
    Ok(out)
}

/// The functional form `op(part, ...)` of the ops in [`OPS`]. `None` = not ours.
pub(super) fn call(
    p: &mut Parser,
    name: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    line: usize,
    ctx: &str,
) -> Option<Result<Val, String>> {
    if let Some(r) = wire_call(p, name, pos, kw, ctx) {
        return Some(r);
    }
    if name == "spin" {
        if let Some(paths) = pos.first().and_then(as_paths) {
            let op_id = p.scene.next_op();
            return Some(wire_op(p, &paths, "spin", &pos[1..], kw, ctx, op_id));
        }
    }
    if !OPS.contains(&name) {
        return None;
    }
    Some(match pos {
        [Val::Mesh(base), rest @ ..] => p.apply_pipe_op(base.clone(), name, rest.to_vec(), kw.clone(), line).map(Val::Mesh),
        // join([a, b, c]): the first part takes the others.
        [Val::List(items), rest @ ..] if name == "join" && matches!(items.first(), Some(Val::Mesh(_))) => {
            let all: Vec<Val> = items.iter().chain(rest).cloned().collect();
            return call(p, name, &all, kw, line, ctx);
        }
        _ => Err(format!("{ctx}: requires target mesh as first argument (or use `mesh | {name}(...)`)")),
    })
}

/// Run one of our pipe ops. `None` = not ours.
pub(super) fn dispatch(
    p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Option<Result<PolyMesh, String>> {
    let allowed = allowed_kwargs(op)?;
    let res = (|| {
        check_allowed_kwargs(kw, allowed, ctx)?;
        check_positional_count(pos.len(), Some(max_positional(op)), Some(allowed), ctx)?;
        let wrap = |e: String| format!("{ctx}: {e}");
        match op {
            "connect" => {
                let src = arg(pos, kw, 0, &["path", "verts"]).ok_or(format!(
                    "{ctx}: missing path: connect([(x,y,z), ...]) or connect(verts=\"<vertex selector>\")"
                ))?;
                let tag = kw.get("tag").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("score");
                let (out, note) = if let Val::Str(s) = src {
                    if kw.contains_key("tag") {
                        return Err(format!("{ctx}: tag= applies to a path of points, not to a vertex selection"));
                    }
                    let sel = VertSelector::parse_simple(s).map_err(wrap)?;
                    let (out, n) = marmor_core::score::connect_verts(mesh, &sel, op_id).map_err(wrap)?;
                    (out, format!("connect: {n} new edge(s) between selected vertices"))
                } else {
                    let pts = points3(src, ctx)?;
                    let (out, st) = marmor_core::score::connect_path(mesh, &pts, tag, op_id).map_err(wrap)?;
                    (out, st.summary("connect", tag))
                };
                p.scene.push_note(note);
                return Ok(out);
            }
            "groove" => {
                let src = arg(pos, kw, 0, &["outline", "outlines", "paths", "edges"])
                    .ok_or(format!("{ctx}: missing path: groove([(x,y),...], width, depth) or groove(edges=\"loop(...)\", width, depth)"))?;
                let edge_segs = num(pos, kw, usize::MAX, &["edge_segs"], Some(1.0), ctx)?;
                if edge_segs.fract() != 0.0 || !(1.0..=16.0).contains(&edge_segs) {
                    return Err(format!("{ctx}: edge_segs must be a whole number 1..16"));
                }
                let o = marmor_core::groove::GrooveOptions {
                    width: num(pos, kw, 1, &["width"], None, ctx)?,
                    depth: num(pos, kw, 2, &["depth"], None, ctx)?,
                    profile: match kw.get("profile") {
                        Some(v) => marmor_core::groove::GrooveProfile::parse(v.as_str(ctx)?).map_err(wrap)?,
                        None => marmor_core::groove::GrooveProfile::V,
                    },
                    tag: kw.get("tag").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("groove").to_string(),
                    edge_bevel: num(pos, kw, usize::MAX, &["edge_bevel"], Some(0.0), ctx)?,
                    edge_segs: edge_segs as usize,
                };
                let (out, st) = if let Val::Str(s) = src {
                    if kw.contains_key("dir") || kw.contains_key("closed") {
                        return Err(format!("{ctx}: dir= and closed= apply to outlines; an edge selection follows its own loops"));
                    }
                    let sel = EdgeSelector::parse_simple(s).map_err(wrap)?;
                    marmor_core::groove::groove_edges(mesh, &sel, &o, op_id).map_err(wrap)?
                } else {
                    let outlines = super::outline_list_arg(src, ctx)?;
                    let dir = view_dir(kw.get("dir"), ctx)?;
                    // closed=: one flag, one per path, or inferred (a two-point path is open).
                    let closed: Vec<bool> = match kw.get("closed") {
                        Some(Val::List(v)) => {
                            if v.len() != outlines.len() {
                                return Err(format!("{ctx}: closed= has {} flag(s) for {} path(s); give one per path or a single true/false", v.len(), outlines.len()));
                            }
                            v.iter().map(|x| x.as_bool(ctx)).collect::<Result<_, _>>()?
                        }
                        Some(v) => vec![v.as_bool(ctx)?],
                        None => outlines.iter().map(|ol| ol.len() > 2).collect(),
                    };
                    marmor_core::groove::groove_paths(mesh, &outlines, dir, &closed, &o, op_id).map_err(wrap)?
                };
                p.scene.push_note(st.summary(&o.tag));
                return Ok(out);
            }
            "spin" => return spin_part(p, mesh, pos, kw, ctx, op_id),
            "face_from" | "rip_edge" | "lasso_trim" | "box_trim" | "line_project" => return create_ops(p, mesh, op, pos, kw, ctx, op_id),
            "split" | "rip" | "join" | "grid_fill" | "collapse" | "delete_edge_loop" | "snap_to_symmetry" => {
                let (out, note) = edit_ops(p, mesh, op, pos, kw, ctx, op_id)?;
                p.scene.push_note(note);
                return Ok(out);
            }
            _ => {}
        }
        let (out, stats) = match op {
            "loop_cut" => {
                let seed = edge_sel(arg(pos, kw, 0, &["edges", "seed"]), ctx, "loop_cut((x,y,z)) or loop_cut(edges=\"...\")")?;
                let opts = lt::LoopCutOpts {
                    cuts: whole_count(num(pos, kw, 1, &["cuts"], Some(1.0), ctx)?, ctx)?,
                    factor: num(pos, kw, 2, &["factor"], Some(0.0), ctx)?,
                    even: flag(kw, "even", ctx)?,
                    flipped: flag(kw, "flipped", ctx)?,
                };
                lt::loop_cut(mesh, &seed, opts, op_id).map_err(wrap)?
            }
            "edge_slide" => {
                let sel = edge_sel(arg(pos, kw, 0, &["edges"]), ctx, "edge_slide(\"loop((x,y,z))\", factor)")?;
                let f = num(pos, kw, 1, &["factor"], None, ctx)?;
                lt::edge_slide(mesh, &sel, f, flag(kw, "even", ctx)?, flag(kw, "flipped", ctx)?).map_err(wrap)?
            }
            "vert_slide" => {
                let sel = vert_sel(arg(pos, kw, 0, &["verts"]), ctx, "vert_slide(\"nearest((x,y,z))\", factor, dir=(x,y,z))")?;
                let f = num(pos, kw, 1, &["factor"], None, ctx)?;
                let dir = match arg(pos, kw, 2, &["dir"]) {
                    Some(v) => edit_axis_arg(v, ctx)?,
                    None => return Err(format!("{ctx}: missing dir=(x,y,z): the direction to slide toward")),
                };
                lt::vert_slide(mesh, &sel, f, dir, flag(kw, "even", ctx)?).map_err(wrap)?
            }
            "offset_edge_loops" => {
                let sel = edge_sel(arg(pos, kw, 0, &["edges"]), ctx, "offset_edge_loops(\"loop((x,y,z))\", offset)")?;
                let off = num(pos, kw, 1, &["offset"], Some(0.5), ctx)?;
                lt::offset_edge_loops(mesh, &sel, off, flag(kw, "even", ctx)?, op_id).map_err(wrap)?
            }
            "subdivide_edge_ring" => {
                let sel = edge_sel(arg(pos, kw, 0, &["edges"]), ctx, "subdivide_edge_ring(\"ring((x,y,z))\", cuts)")?;
                // Blender's Subdivide Edge Ring default: 10 cuts.
                let cuts = whole_count(num(pos, kw, 1, &["cuts"], Some(10.0), ctx)?, ctx)?;
                let shape = ring_shape(pos, kw, 2, ctx)?;
                lt::subdivide_edge_ring(mesh, &sel, cuts, shape, op_id).map_err(wrap)?
            }
            _ => return Err(format!("{ctx}: unknown topology op '{op}'")),
        };
        p.scene.push_note(stats.summary(op));
        Ok(out)
    })();
    Some(res)
}

/// Blender's ring shape options: `interpolation="linear"|"path"|"surface"`, `smoothness=`
/// (handle length for path and surface; positional `smooth_pos`), `profile=`, `factor=`.
pub(super) fn ring_shape(pos: &[Val], kw: &HashMap<String, Val>, smooth_pos: usize, ctx: &str) -> Result<marmor_core::ring_interp::RingShape, String> {
    use marmor_core::ring_interp::{RingInterp, RingShape};
    let wrap = |e: String| format!("{ctx}: {e}");
    let interp = match kw.get("interpolation") {
        Some(v) => RingInterp::parse(v.as_str(ctx)?).map_err(wrap)?,
        // Blender's Subdivide Edge Ring and Bridge Edge Loops default: Path, smoothness 1.
        None => RingInterp::Path,
    };
    let smoothness = num(pos, kw, smooth_pos, &["smoothness"], Some(if interp == RingInterp::Linear { 0.0 } else { 1.0 }), ctx)?;
    if interp == RingInterp::Linear && smoothness != 0.0 {
        return Err(format!(
            "{ctx}: smoothness= shapes interpolation=\"path\" or \"surface\" (Blender's default is path with smoothness 1); for a bulge along the cut use factor= (Blender's Profile Factor; factor=1 is the old smoothness=1)"
        ));
    }
    let profile = match kw.get("profile") {
        Some(v) => lt::parse_profile(v.as_str(ctx)?).map_err(wrap)?,
        None => marmor_core::edit::Falloff::Smooth,
    };
    let factor = num(pos, kw, usize::MAX, &["factor"], Some(0.0), ctx)?;
    Ok(RingShape { interp, smoothness, profile, factor })
}

fn str_arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, key: &str, ctx: &str) -> Result<Option<&'a str>, String> {
    arg(pos, kw, idx, &[key]).map(|v| v.as_str(ctx)).transpose()
}

fn loops_list(v: Option<&Val>, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    match v {
        None => Ok(None),
        Some(Val::List(items)) => items.iter().map(|it| whole_count(it.as_num(ctx)?, ctx)).collect::<Result<Vec<_>, _>>().map(Some),
        Some(other) => Ok(Some(vec![whole_count(other.as_num(ctx)?, ctx)?])),
    }
}

/// `edges=` (a selector string) picking boundary loops, or `loops=` indices.
fn pick_loops(mesh: &PolyMesh, kw: &HashMap<String, Val>, tool: &str, ctx: &str) -> Result<Option<Vec<usize>>, String> {
    if let Some(v) = kw.get("edges") {
        if kw.contains_key("loops") {
            return Err(format!("{ctx}: give loops= or edges=, not both"));
        }
        let sel = EdgeSelector::parse_simple(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
        return marmor_core::fill_tools::loops_of_edges(mesh, &sel, tool).map(Some).map_err(|e| format!("{ctx}: {e}"));
    }
    loops_list(kw.get("loops"), ctx)
}

/// Split, rip, join, grid fill, collapse, delete edge loops, snap to symmetry.
fn edit_ops(
    _p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<(PolyMesh, String), String> {
    use marmor_core::split_join as sj;
    let wrap = |e: String| format!("{ctx}: {e}");
    let sel_str = |key: &str| -> Result<Option<&str>, String> { str_arg(pos, kw, 0, key, ctx) };
    Ok(match op {
        "split" => {
            let s = sel_str("faces")?.ok_or(format!("{ctx}: missing faces selector, e.g. split(\"top\")"))?;
            let sel = marmor_core::selector::FaceSelector::parse_simple(s).map_err(wrap)?;
            let (out, n) = sj::split_faces(mesh, &sel).map_err(wrap)?;
            (out, format!("split: {n} vertex(es) duplicated; the part is an open surface"))
        }
        "rip" => {
            let o = sj::RipOpts {
                ends: match kw.get("ends") {
                    None => sj::RipEnds::Blender,
                    Some(v) => match v.as_str(ctx)? {
                        "blender" => sj::RipEnds::Blender,
                        "joined" => sj::RipEnds::Joined,
                        other => return Err(format!("{ctx}: ends must be \"blender\" (the tear goes one edge past each end inside the part, as Blender) or \"joined\" (ends stay joined), got \"{other}\"")),
                    },
                },
                offset: match kw.get("move") {
                    Some(v) => Some(v.as_vec3(ctx)?),
                    None => None,
                },
                fill: flag(kw, "fill", ctx)?,
            };
            let (out, st) = if let Some(v) = kw.get("verts") {
                let sel = VertSelector::parse_simple(v.as_str(ctx)?).map_err(wrap)?;
                sj::rip_verts(mesh, &sel, &o).map_err(wrap)?
            } else {
                let s = sel_str("edges")?.ok_or(format!("{ctx}: missing edges selector, e.g. rip(\"loop((1,0,0))\") or rip(verts=\"...\")"))?;
                sj::rip_edges(mesh, &EdgeSelector::parse_simple(s).map_err(wrap)?, &o).map_err(wrap)?
            };
            let mut note = format!("rip: {} edge(s) torn, +{} verts", st.ripped_edges, st.new_verts);
            if st.moved_verts > 0 {
                note += &format!(", {} vert(s) moved", st.moved_verts);
            }
            if st.fill_faces > 0 {
                note += &format!(", {} fill face(s)", st.fill_faces);
            }
            let kind = if out.surface { "an open surface" } else { "a closed solid" };
            (out, format!("{note}; {} open loop(s); {kind}", st.openings))
        }
        "join" => {
            let mut others: Vec<PolyMesh> = Vec::new();
            let mut push = |v: &Val| -> Result<(), String> {
                match v {
                    Val::Mesh(m) => {
                        others.push(m.clone());
                        Ok(())
                    }
                    Val::List(items) => items.iter().try_for_each(|it| it.as_mesh(ctx).map(|m| others.push(m))),
                    _ => Err(format!("{ctx}: join() takes parts, e.g. a | join(b, c)")),
                }
            };
            for v in pos {
                push(v)?;
            }
            if let Some(v) = kw.get("parts") {
                push(v)?;
            }
            if let Some(v) = kw.get("material_mode") {
                let m = v.as_str(ctx)?;
                if m.trim() != "transfer" {
                    return Err(format!("{ctx}: every part keeps its own materials and paint in a join, which is material_mode=\"transfer\" (got \"{m}\")"));
                }
            }
            let mut all: Vec<&PolyMesh> = vec![mesh];
            all.extend(others.iter());
            let (mut out, st) = sj::join_parts(&all).map_err(wrap)?;
            if kw.get("overlap").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false) {
                // Meant to reach into each other (the pieces of a trunk, roots in a foot): kept as they are.
                out.attrs.touching = true;
                return Ok((out, format!("join: {} parts -> one part with {} shell(s) that may reach into each other", st.parts, st.shells)));
            }
            defer_shell_check(ctx, "join", "the joined parts", "union them (a | add(b), the default weld), leave a gap between them, or keep them as separate named parts or instances (inst)");
            (out, format!("join: {} parts -> one part with {} shell(s)", st.parts, st.shells))
        }
        "grid_fill" => {
            let loops = pick_loops(mesh, kw, "grid_fill", ctx)?;
            let span = kw.get("span").map(|v| whole_count(v.as_num(ctx)?, ctx)).transpose()?;
            let offset = kw.get("offset").map(|v| whole_count(v.as_num(ctx)?, ctx)).transpose()?.unwrap_or(0);
            let (out, st) = marmor_core::fill_tools::grid_fill(mesh, loops.as_deref(), span, offset, op_id).map_err(wrap)?;
            let kind = if out.surface { "the part stays a surface" } else { "no boundary left, the part is a solid again" };
            let tris = if st.tris > 0 { format!(" + {} corner triangle(s)", st.tris) } else { String::new() };
            (out, format!("grid_fill: {} loop(s), {} quads{tris} (last grid {}x{}); {kind}", st.loops, st.quads, st.grid.0, st.grid.1))
        }
        "collapse" => {
            let sel = super::elem_sel_arg(pos, kw, op, ctx)?;
            let (out, st) = marmor_core::edit::merge(mesh, &sel, marmor_core::edit::MergeAt::Collapse)
                .map_err(|e| wrap(e.replacen("merge", "collapse", 1)))?;
            (out, format!("collapse: {} vertex(es) merged away", st.merged))
        }
        "delete_edge_loop" => {
            let s = sel_str("edges")?.ok_or(format!("{ctx}: missing edges selector, e.g. delete_edge_loop(\"loop((1,0,0))\")"))?;
            let sel = EdgeSelector::parse_simple(s).map_err(wrap)?;
            let (out, st) = marmor_core::topo_misc::delete_edge_loops(mesh, &sel, op_id).map_err(wrap)?;
            (out, format!("delete_edge_loop: faces {}->{}, verts {}->{}", st.faces_before, st.faces_after, st.verts_before, st.verts_after))
        }
        "snap_to_symmetry" => {
            let dir = str_arg(pos, kw, 1, "direction", ctx)?;
            let axis_s = str_arg(pos, kw, 0, "axis", ctx)?;
            let (mut axis, mut from_positive) = (None, false);
            if let Some(d) = dir {
                let d = d.trim().to_ascii_lowercase();
                from_positive = match d.chars().next() {
                    Some('+') => true,
                    Some('-') => false,
                    _ => return Err(format!("{ctx}: direction must name the source side: \"-x\" (-X to +X), \"+x\", \"-y\", ...")),
                };
                axis = d.chars().nth(1);
            }
            let axis = match axis.or_else(|| axis_s.and_then(|s| s.trim().to_ascii_lowercase().chars().next())).unwrap_or('x') {
                'x' => 0,
                'y' => 1,
                'z' => 2,
                o => return Err(format!("{ctx}: unknown axis '{o}' (x, y or z)")),
            };
            // Blender's Snap to Symmetry default distance.
            let threshold = num(pos, kw, 2, &["threshold"], Some(0.05), ctx)?;
            let factor = num(pos, kw, 3, &["factor"], Some(0.5), ctx)?;
            let (out, st) = marmor_core::topo_misc::snap_to_symmetry(mesh, axis, from_positive, threshold, factor).map_err(wrap)?;
            (out, format!("snap_to_symmetry: {} pair(s), {} on the plane, {} without a partner; largest move {:.6}", st.pairs, st.centered, st.unmatched, st.max_move))
        }
        _ => return Err(format!("{ctx}: unknown topology op '{op}'")),
    })
}

/// Selection forms of built-in ops: `delete(verts=|edges=)`, `fill(mode="beauty")`,
/// `fill(edges=)`, `bridge(edges=)`, `extrude_edges(d, edges=)`. `None` = not ours (the built-in
/// op runs as before).
pub(super) fn intercept(
    p: &mut Parser,
    mesh: &PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Option<Result<PolyMesh, String>> {
    let wrap = |e: String| format!("{ctx}: {e}");
    if op == "bridge" {
        if let Some(r) = part_bridge(mesh, pos, kw, ctx, op_id) {
            return Some(r.map(|(out, note)| {
                p.scene.push_note(note);
                out
            }));
        }
    }
    let res = match op {
        "delete" if kw.contains_key("verts") || kw.contains_key("edges") => (|| {
            if !pos.is_empty() || kw.contains_key("faces") || (kw.contains_key("verts") && kw.contains_key("edges")) {
                return Err(format!("{ctx}: give one selection: delete(faces), delete(verts=\"...\") or delete(edges=\"...\")"));
            }
            let (out, n) = if let Some(v) = kw.get("verts") {
                marmor_core::topo_misc::delete_verts(mesh, &VertSelector::parse_simple(v.as_str(ctx)?).map_err(wrap)?).map_err(wrap)?
            } else {
                let s = kw["edges"].as_str(ctx)?;
                marmor_core::topo_misc::delete_edges(mesh, &EdgeSelector::parse_simple(s).map_err(wrap)?).map_err(wrap)?
            };
            p.scene.push_note(format!("delete: removed {n} face(s){}", if out.surface { "; the part is an open surface" } else { "" }));
            Ok(out)
        })(),
        "fill" => {
            let beauty = match arg(pos, kw, 0, &["mode"]) {
                Some(Val::Str(s)) => s.trim().eq_ignore_ascii_case("beauty"),
                _ => false,
            };
            if !beauty && !kw.contains_key("edges") {
                return None;
            }
            (|| {
                let loops = pick_loops(mesh, kw, "fill", ctx)?;
                if beauty {
                    if kw.contains_key("sides") || pos.len() > 1 {
                        return Err(format!("{ctx}: sides= does not apply to mode=\"beauty\"; pick loops with loops= or edges="));
                    }
                    let (out, n) = marmor_core::fill_tools::fill_beauty(mesh, loops.as_deref(), op_id).map_err(wrap)?;
                    p.scene.push_note(format!("fill: beauty, {n} triangle(s){}", if out.surface { "; the part stays a surface" } else { "; the part is a solid again" }));
                    return Ok(out);
                }
                let mode = match arg(pos, kw, 0, &["mode"]) {
                    Some(v) => marmor_core::surface::FillMode::parse(v.as_str(ctx)?).map_err(wrap)?,
                    None => marmor_core::surface::FillMode::Ngon,
                };
                let sides = whole_count(num(pos, kw, 1, &["sides"], Some(0.0), ctx)?, ctx)?;
                let (out, rep) = marmor_core::surface::fill_holes(mesh, mode, sides, loops.as_deref(), op_id).map_err(wrap)?;
                p.scene.push_note(format!("fill: closed {} loop(s); {} open loop(s) left", rep.filled, rep.open_loops));
                Ok(out)
            })()
        }
        "bridge" if kw.contains_key("edges") => (|| {
            if kw.contains_key("loops") {
                return Err(format!("{ctx}: give loops= or edges=, not both"));
            }
            let other = match arg(pos, kw, 0, &["other"]) {
                Some(v) => Some(v.as_mesh(ctx)?),
                None => None,
            };
            let mut base = mesh.clone();
            if let Some(o) = &other {
                base.append_mesh(o);
            }
            let picked = pick_loops(&base, kw, "bridge", ctx)?.unwrap_or_default();
            let [i, j] = picked[..] else {
                return Err(format!("{ctx}: the edges must touch exactly two boundary loops (they touch {})", picked.len()));
            };
            let cuts = whole_count(num(&[], kw, 0, &["cuts"], Some(0.0), ctx)?, ctx)?;
            marmor_core::surface::bridge_loops(&base, None, Some((i, j)), cuts, op_id).map_err(wrap)
        })(),
        "extrude_edges" if kw.contains_key("edges") => (|| {
            if kw.contains_key("loops") {
                return Err(format!("{ctx}: give loops= or edges=, not both"));
            }
            let how = match arg(pos, kw, 0, &["d", "dist", "offset"]) {
                Some(Val::Num(d)) => marmor_core::surface::EdgeExtrude::Outward(*d),
                Some(v @ Val::List(_)) => marmor_core::surface::EdgeExtrude::Offset(v.as_vec3(ctx)?),
                _ => return Err(format!("{ctx}: missing d: a distance (outward in the surface) or an offset (dx,dy,dz)")),
            };
            let sel = EdgeSelector::parse_simple(kw["edges"].as_str(ctx)?).map_err(wrap)?;
            let (out, n) = marmor_core::fill_tools::extrude_edge_chains(mesh, &sel, how, op_id).map_err(wrap)?;
            p.scene.push_note(format!("extrude_edges: extruded {n} edge chain(s)"));
            Ok(out)
        })(),
        _ => return None,
    };
    Some(res)
}

/// `separate("part", by="selection", faces="sel", prefix="name", keep=false)`: the selected faces
/// become a part of their own (`name`, default `<part>_sel`); the rest stays under the old name.
/// `keep=true` copies the faces instead (Blender's Duplicate then Separate) and leaves the part as it is.
pub(super) fn separate_selection(p: &mut Parser, target: &str, faces: Option<&Val>, keep: Option<&Val>, name: &str, ctx: &str) -> Result<usize, String> {
    let keep = match keep {
        None => false,
        Some(Val::Bool(b)) => *b,
        Some(_) => return Err(format!("{ctx}: keep= must be true or false")),
    };
    let s = faces.ok_or(format!("{ctx}: by=\"selection\" needs faces=\"<face selector>\""))?.as_str(ctx)?;
    let sel = marmor_core::selector::FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: {e}"))?;
    let mesh = (**p.scene.get_part(target).map_err(|e| format!("{ctx}: {e}"))?).clone();
    if name != target && p.scene.get_part(name).is_ok() {
        return Err(format!("{ctx}: part '{name}' already exists; pass prefix=\"...\" for another name"));
    }
    if name == target {
        return Err(format!("{ctx}: prefix= must name a new part, not '{target}'"));
    }
    let (rest, picked) = marmor_core::split_join::separate_faces(&mesh, &sel).map_err(|e| format!("{ctx}: {e}"))?;
    let mesh_origin = mesh.origin;
    let group = p.scene.part_group(target).map(str::to_string);
    let rest = if keep { mesh } else { rest };
    let kinds = format!("{} / {}", if rest.surface { "surface" } else { "solid" }, if picked.surface { "surface" } else { "solid" });
    let parts: Vec<(String, marmor_core::mesh::PolyMesh)> =
        if keep { vec![(name.to_string(), picked)] } else { vec![(target.to_string(), rest), (name.to_string(), picked)] };
    let origin = mesh_origin;
    for (n, mut m) in parts {
        // Blender's Separate keeps the object origin for every new object.
        m.origin = origin;
        p.scene.set_part(n.clone(), m).map_err(|e| format!("{ctx}: {e}"))?;
        if let Some(g) = &group {
            p.scene.set_part_group(&n, g).map_err(|e| format!("{ctx}: {e}"))?;
        }
        let stored = (**p.scene.get_part(&n).map_err(|e| format!("{ctx}: {e}"))?).clone();
        p.vars.insert(n, Val::Mesh(stored));
    }
    if keep {
        p.scene.push_note(format!("separate: copied faces of '{target}' -> {name} ({}); {target} unchanged", kinds.split(" / ").nth(1).unwrap_or("")));
    } else {
        p.scene.push_note(format!("separate: '{target}' -> {target}, {name} ({kinds})"));
    }
    Ok(2)
}

// ---------------------------------------------------------------------------------------------
// Spin, and the wire forms: edges without faces are paths
// ---------------------------------------------------------------------------------------------
//
// A part holds faces only, so what Blender keeps as loose edges (an unfilled circle, an extruded
// vertex) is a path here: `circle(r, fill="none")` and `extrude_verts(...)` return paths, and
// `fill`, `extrude_edges`, `bridge` and `spin` piped on a path build faces from it (`tube`,
// `skin`, `sweep`, `loft` and `extrude2d` take paths already).

/// `spin(...)` options: angle (degrees, default 90 as Blender), steps (default 12), axis, center.
fn spin_opts(pos: &[Val], kw: &HashMap<String, Val>, angle_pos: usize, ctx: &str) -> Result<marmor_core::spin::SpinOpts, String> {
    let angle = num(pos, kw, angle_pos, &["angle"], Some(90.0), ctx)?;
    let steps = whole_count(num(pos, kw, angle_pos + 1, &["steps"], Some(12.0), ctx)?, ctx)?;
    let axis = match kw.get("axis") {
        Some(v) => edit_axis_arg(v, ctx)?,
        None => marmor_core::math::Vec3::Z,
    };
    let center = match kw.get("center") {
        Some(v) => v.as_vec3(ctx)?,
        None => marmor_core::math::Vec3::ZERO,
    };
    Ok(marmor_core::spin::SpinOpts { axis, center, angle_deg: angle, steps })
}

/// `part | spin("faces", angle=90, steps=12, axis="z", center=(0,0,0), copies=false)` or
/// `spin(edges="sel", ...)`.
fn spin_part(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    use marmor_core::spin;
    let wrap = |e: String| format!("{ctx}: {e}");
    let o = spin_opts(pos, kw, 1, ctx)?;
    let copies = flag(kw, "copies", ctx)?;
    let (out, st) = if let Some(v) = kw.get("edges") {
        if copies {
            return Err(format!("{ctx}: copies=true copies faces; give faces, not edges="));
        }
        if !pos.is_empty() || kw.contains_key("faces") {
            return Err(format!("{ctx}: give faces or edges=, not both"));
        }
        let sel = EdgeSelector::parse_simple(v.as_str(ctx)?).map_err(wrap)?;
        spin::spin_edges(mesh, &sel.select(mesh), &o, op_id).map_err(wrap)?
    } else {
        let s = str_arg(pos, kw, 0, "faces", ctx)?.unwrap_or("all");
        let faces = marmor_core::selector::FaceSelector::parse_simple(s).map_err(wrap)?.select(mesh);
        if copies {
            spin::spin_copies(mesh, &faces, &o, op_id).map_err(wrap)?
        } else {
            spin::spin_faces(mesh, &faces, &o, op_id).map_err(wrap)?
        }
    };
    p.scene.push_note(st.summary(&out));
    Ok(out)
}

fn as_point(v: &Val) -> Option<marmor_core::math::Vec3> {
    match v {
        Val::List(c) if (c.len() == 2 || c.len() == 3) && c.iter().all(|x| matches!(x, Val::Num(_))) => {
            let n = |i: usize| if let Val::Num(x) = c[i] { x } else { 0.0 };
            Some(marmor_core::math::Vec3::new(n(0), n(1), if c.len() == 3 { n(2) } else { 0.0 }))
        }
        _ => None,
    }
}

/// A path: a list of at least two points.
fn as_path(v: &Val) -> Option<Vec<marmor_core::math::Vec3>> {
    match v {
        Val::List(items) if items.len() >= 2 => items.iter().map(as_point).collect(),
        _ => None,
    }
}

/// A path or a list of paths.
fn as_paths(v: &Val) -> Option<Vec<Vec<marmor_core::math::Vec3>>> {
    if let Some(p) = as_path(v) {
        return Some(vec![p]);
    }
    match v {
        Val::List(items) if !items.is_empty() => items.iter().map(as_path).collect(),
        _ => None,
    }
}

/// Without a repeated end point; `true` when the path was closed.
fn open_points(p: &[marmor_core::math::Vec3]) -> (Vec<marmor_core::math::Vec3>, bool) {
    let closed = p.len() > 3 && (p[0] - p[p.len() - 1]).len() <= 1e-12 * (1.0 + p[0].len());
    (if closed { p[..p.len() - 1].to_vec() } else { p.to_vec() }, closed)
}

fn path_val(pts: &[marmor_core::math::Vec3]) -> Val {
    Val::List(pts.iter().map(|q| Val::List(vec![Val::Num(q.x), Val::Num(q.y), Val::Num(q.z)])).collect())
}

thread_local! {
    /// Ops of the current statement that keep several shells in one part (array / mirror with
    /// union=false, join, spin copies, trim join): context, op, what, ways out.
    static SHELL_OPS: std::cell::RefCell<Vec<[String; 4]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Remember an op that kept separate shells; the touching rule is checked when the statement
/// stores a part (so `array(..., union=false) | merge(d)` still works), with this op's wording.
pub(super) fn defer_shell_check(ctx: &str, op: &str, what: &str, ways: &str) {
    SHELL_OPS.with(|s| s.borrow_mut().push([ctx.to_string(), op.to_string(), what.to_string(), ways.to_string()]));
}

pub(super) fn clear_shell_checks() {
    SHELL_OPS.with(|s| s.borrow_mut().clear());
}

/// The part about to be stored: refused (with the last such op's wording) when two of its shells
/// share a wall or overlap. Clears the record.
pub(super) fn run_shell_checks(m: &PolyMesh) -> Result<(), String> {
    let last = SHELL_OPS.with(|s| std::mem::take(&mut *s.borrow_mut())).pop();
    match last {
        Some([ctx, op, what, ways]) => match marmor_core::shell_contact::refusal(m, &op, &what, &ways) {
            Some(e) => Err(format!("{ctx}: {e}")),
            None => Ok(()),
        },
        None => Ok(()),
    }
}

/// Several separate pieces in one part: appended, refused if they share a wall or overlap.
fn join_pieces(pieces: Vec<PolyMesh>, op: &str, ctx: &str) -> Result<PolyMesh, String> {
    let mut it = pieces.into_iter();
    let mut out = it.next().ok_or(format!("{ctx}: nothing to build"))?;
    let mut n = 1;
    for m in it {
        out.append_mesh(&m);
        n += 1;
    }
    if n > 1 {
        if let Some(e) = marmor_core::shell_contact::refusal(&out, op, "the pieces built from the paths", "one path per part, or move the paths apart") {
            return Err(format!("{ctx}: {e}"));
        }
    }
    Ok(out)
}

/// Ops that also take a path (see above).
pub(super) const WIRE_OPS: &[&str] = &["spin", "fill", "extrude_edges", "extrude_verts", "bridge"];

/// `path | op(...)` for the wire forms (see above). `None` when `cur` is not a path or `op` is
/// not one of them.
pub(super) fn wire_pipe(p: &mut Parser, cur: &Val, op: &str, pos: &[Val], kw: &HashMap<String, Val>, line: usize) -> Option<Result<Val, String>> {
    if !WIRE_OPS.contains(&op) {
        return None;
    }
    if op == "extrude_verts" {
        if let Val::Mesh(_) = cur {
            let mut args = vec![cur.clone()];
            args.extend(pos.iter().cloned());
            return wire_call(p, op, &args, kw, &format!("line {line}: | {op}()"));
        }
    }
    let paths = as_paths(cur)?;
    let ctx = format!("line {line}: | {op}()");
    let op_id = p.scene.next_op();
    Some(wire_op(p, &paths, op, pos, kw, &ctx, op_id))
}

fn wire_op(
    p: &mut Parser,
    paths: &[Vec<marmor_core::math::Vec3>],
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<Val, String> {
    let allowed: &[&str] = match op {
        "spin" => &["angle", "steps", "axis", "center", "flip"],
        "fill" => &[],
        "extrude_edges" => &["d", "dist", "offset", "flip"],
        "extrude_verts" => &["offset", "d", "at"],
        "bridge" => &["other", "cuts", "twist", "interpolation", "smoothness", "profile", "factor", "merge", "merge_factor", "mode", "flip"],
        _ => &[],
    };
    check_allowed_kwargs(kw, allowed, ctx)?;
    // Sheets swept from paths face (path direction) x (sweep direction); flip=true reverses one.
    let flip = kw.contains_key("flip") && flag(kw, "flip", ctx)?;
    let out = wire_op_inner(p, paths, op, pos, kw, ctx, op_id)?;
    if !flip {
        return Ok(out);
    }
    match out {
        Val::Mesh(mut m) if m.surface => {
            m.flip_winding();
            Ok(Val::Mesh(m))
        }
        Val::Mesh(_) => Err(format!("{ctx}: flip= turns an open sheet; this {op} made a closed solid, which always faces outward")),
        _ => Err(format!("{ctx}: flip= turns the faces of a sheet; this {op} made a path")),
    }
}

fn wire_op_inner(
    p: &mut Parser,
    paths: &[Vec<marmor_core::math::Vec3>],
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<Val, String> {
    use marmor_core::math::Vec3;
    let wrap = |e: String| format!("{ctx}: {e}");
    match op {
        "spin" => {
            let o = spin_opts(pos, kw, 0, ctx)?;
            let pieces = paths.iter().map(|pts| marmor_core::spin::spin_points(pts, &o, op_id).map_err(wrap)).collect::<Result<Vec<_>, _>>()?;
            let out = join_pieces(pieces, "spin", ctx)?;
            p.scene.push_note(format!("spin: {} path(s) swept {} degrees in {} steps; {}", paths.len(), o.angle_deg, o.steps, if out.surface { "an open surface" } else { "a solid" }));
            Ok(Val::Mesh(out))
        }
        "fill" => {
            let mut pieces = Vec::new();
            for pts in paths {
                let (pts, closed) = open_points(pts);
                if !closed {
                    return Err(format!("{ctx}: fill needs closed paths (ending on their first point), e.g. circle(1, fill=\"none\") or circle_path(1)"));
                }
                let mut m = PolyMesh::new();
                let ids: Vec<usize> = pts.iter().map(|&q| m.add_vert(q)).collect();
                m.add_face(ids, op_id, Some("fill"));
                marmor_core::surface::mark_surface(&mut m);
                let inv = marmor_core::invariants::MeshInvariants::compute(&m);
                if !inv.is_valid_surface() {
                    return Err(format!("{ctx}: a path does not make a valid face (repeated or collinear points?)"));
                }
                pieces.push(m);
            }
            let out = join_pieces(pieces, "fill", ctx)?;
            p.scene.push_note(format!("fill: {} face(s) from paths; an open surface", out.faces.len()));
            Ok(Val::Mesh(out))
        }
        "extrude_edges" => {
            let d = arg(pos, kw, 0, &["d", "dist", "offset"]).ok_or(format!("{ctx}: missing offset (dx,dy,dz) or a distance along a closed path's normal"))?;
            let mut pieces = Vec::new();
            for pts in paths {
                let (q, closed) = open_points(pts);
                let off = match d {
                    Val::Num(x) => {
                        let mut n = Vec3::ZERO;
                        for i in 0..q.len() {
                            n += q[i].cross(q[(i + 1) % q.len()]);
                        }
                        if !closed || n.len() < 1e-12 {
                            return Err(format!("{ctx}: a distance needs a closed, flat-ish path (it moves along the path's normal); give an offset (dx,dy,dz)"));
                        }
                        n.normalized() * *x
                    }
                    v => v.as_vec3(ctx)?,
                };
                if off.len() < 1e-12 {
                    return Err(format!("{ctx}: the offset must not be zero"));
                }
                let mut m = PolyMesh::new();
                let a: Vec<usize> = q.iter().map(|&x| m.add_vert(x)).collect();
                let b: Vec<usize> = q.iter().map(|&x| m.add_vert(x + off)).collect();
                let n = q.len();
                let segs = if closed { n } else { n - 1 };
                for i in 0..segs {
                    let j = (i + 1) % n;
                    m.add_face(vec![a[i], a[j], b[j], b[i]], op_id, Some("extrude"));
                }
                marmor_core::surface::mark_surface(&mut m);
                pieces.push(m);
            }
            let out = join_pieces(pieces, "extrude_edges", ctx)?;
            let inv = marmor_core::invariants::MeshInvariants::compute(&out);
            if !inv.is_valid_surface() {
                return Err(format!("{ctx}: the extruded strip is not a valid surface (does the path cross itself?)"));
            }
            p.scene.push_note(format!("extrude_edges: {} path(s) -> a strip of {} faces (open surface)", paths.len(), out.faces.len()));
            Ok(Val::Mesh(out))
        }
        "extrude_verts" => {
            let off = arg(pos, kw, 0, &["offset", "d"]).ok_or(format!("{ctx}: missing offset (dx,dy,dz)"))?.as_vec3(ctx)?;
            let at = kw.get("at").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("end");
            let mut out = Vec::new();
            for pts in paths {
                let mut q = pts.clone();
                match at {
                    "end" => {
                        let e = q[q.len() - 1];
                        q.push(e + off);
                    }
                    "start" => {
                        let s0 = q[0];
                        q.insert(0, s0 + off);
                    }
                    o => return Err(format!("{ctx}: at= is \"end\" or \"start\" (got \"{o}\")")),
                }
                out.push(path_val(&q));
            }
            Ok(if out.len() == 1 { out.pop().unwrap_or(Val::List(vec![])) } else { Val::List(out) })
        }
        "bridge" => wire_bridge(p, paths, pos, kw, ctx, op_id),
        _ => Err(format!("{ctx}: unknown wire op '{op}'")),
    }
}

/// Function forms handled before the built-in table: `circle(r, fill="none")` (a closed path),
/// `extrude_verts(part, "sel", (dx,dy,dz))` / `extrude_verts(path, (dx,dy,dz), at=)`.
fn wire_call(p: &mut Parser, name: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> Option<Result<Val, String>> {
    match name {
        // Blender's Circle fills nothing by default: the ring alone, a closed path here.
        "circle" if arg(pos, kw, 2, &["fill"]).is_none_or(|v| matches!(v, Val::Str(s) if s.trim().eq_ignore_ascii_case("none"))) => Some((|| {
            use marmor_core::math::Vec3;
            check_allowed_kwargs(kw, &["r", "radius", "segs", "segments", "sides", "fill", "rot", "rotate", "at", "center", "z0", "calc_uvs"], ctx)?;
            let r = num(pos, kw, 0, &["r", "radius"], Some(1.0), ctx)?;
            let segs = whole_count(num(pos, kw, 1, &["segs", "segments", "sides"], Some(32.0), ctx)?, ctx)?;
            if !(r.is_finite() && r > 1e-9) || !(3..=1024).contains(&segs) {
                return Err(format!("{ctx}: circle needs r > 0 and segs 3..=1024"));
            }
            let mut m = PolyMesh::new();
            for k in 0..segs {
                let a = std::f64::consts::TAU * k as f64 / segs as f64;
                m.add_vert(Vec3::new(-r * a.fsin(), r * a.fcos(), 0.0));
            }
            if let Some(v) = kw.get("rot").or_else(|| kw.get("rotate")) {
                let rv = v.as_vec3(ctx)?;
                m.rotate_deg(rv.x, rv.y, rv.z);
            }
            if let Some(v) = kw.get("at").or_else(|| kw.get("center")) {
                m.translate(v.as_vec3(ctx)?);
            }
            if let Some(v) = kw.get("z0") {
                let z0 = v.as_num(ctx)?;
                let lo = m.verts.iter().map(|q| q.z).fold(f64::INFINITY, f64::fmin);
                m.translate(Vec3::new(0.0, 0.0, z0 - lo));
            }
            let mut pts = m.verts.clone();
            pts.push(pts[0]);
            Ok(path_val(&pts))
        })()),
        "extrude_verts" => Some((|| {
            match pos.first() {
                Some(Val::Mesh(m)) => {
                    check_allowed_kwargs(kw, &["verts", "offset", "d"], ctx)?;
                    let s = arg(pos, kw, 1, &["verts"]).ok_or(format!("{ctx}: missing vertex selection: extrude_verts(part, \"sel\", (dx,dy,dz))"))?;
                    let sel = vert_sel(Some(s), ctx, "extrude_verts(part, \"sel\", (dx,dy,dz))")?;
                    let off = arg(pos, kw, 2, &["offset", "d"]).ok_or(format!("{ctx}: missing offset (dx,dy,dz)"))?.as_vec3(ctx)?;
                    let vs = sel.select(m);
                    if vs.is_empty() {
                        return Err(format!("{ctx}: the vertex selection matched no vertex"));
                    }
                    let paths: Vec<Val> = vs.iter().map(|&v| path_val(&[m.verts[v], m.verts[v] + off])).collect();
                    p.scene.push_note(format!("extrude_verts: {} new edge(s) as 2-point paths (a part holds faces only)", paths.len()));
                    Ok(Val::List(paths))
                }
                Some(v) => {
                    let paths = as_paths(v).ok_or(format!("{ctx}: extrude_verts takes a part or a path"))?;
                    let op_id = p.scene.next_op();
                    wire_op(p, &paths, "extrude_verts", &pos[1..], kw, ctx, op_id)
                }
                None => Err(format!("{ctx}: extrude_verts(part, \"sel\", (dx,dy,dz)) or extrude_verts(path, (dx,dy,dz), at=\"end\")")),
            }
        })()),
        _ => None,
    }
}

/// Bridge options: `cuts=`, `twist=`, `interpolation=`, `smoothness=`, `profile=`, `factor=`,
/// `merge=`, `merge_factor=`, `mode="open"|"closed"|"pairs"`.
fn bridge_opts(kw: &HashMap<String, Val>, ctx: &str) -> Result<marmor_core::bridge_tools::BridgeOpts, String> {
    use marmor_core::bridge_tools::{BridgeMode, BridgeOpts};
    let twist = num(&[], kw, usize::MAX, &["twist"], Some(0.0), ctx)?;
    if twist.fract() != 0.0 || twist.abs() > 1e6 {
        return Err(format!("{ctx}: twist= is a whole number of vertex steps"));
    }
    let cuts = whole_count(num(&[], kw, usize::MAX, &["cuts"], Some(0.0), ctx)?, ctx)?;
    // The default shape (path, smoothness 1, as Blender) only acts on cuts; without cuts or
    // shape options the bridge stays the plain one, and a shape option given alone still errs.
    let shaped = ["interpolation", "smoothness", "profile", "factor"].iter().any(|k| kw.contains_key(*k));
    let shape = if cuts == 0 && !shaped { marmor_core::ring_interp::RingShape::default() } else { ring_shape(&[], kw, usize::MAX, ctx)? };
    Ok(BridgeOpts {
        cuts,
        twist: twist as i64,
        shape,
        merge: flag(kw, "merge", ctx)?,
        merge_factor: num(&[], kw, usize::MAX, &["merge_factor"], Some(0.5), ctx)?,
        mode: match kw.get("mode") {
            Some(v) => BridgeMode::parse(v.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?,
            None => BridgeMode::Open,
        },
    })
}

/// `path | bridge(other_path_or_paths, ...)`: faces between paths (Blender's wire loops).
fn wire_bridge(
    p: &mut Parser,
    paths: &[Vec<marmor_core::math::Vec3>],
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<Val, String> {
    use marmor_core::bridge_tools::{bridge_paths, Bridged, WirePath};
    let mut all: Vec<Vec<marmor_core::math::Vec3>> = paths.to_vec();
    if let Some(other) = arg(pos, kw, 0, &["other"]) {
        all.extend(as_paths(other).ok_or(format!("{ctx}: bridge on a path takes another path (or a list of paths)"))?);
    }
    let wires: Vec<WirePath> = all
        .iter()
        .map(|q| {
            let (pts, closed) = open_points(q);
            WirePath { pts, closed }
        })
        .collect();
    let opts = bridge_opts(kw, ctx)?;
    let (out, note) = bridge_paths(&wires, &opts, op_id).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(note);
    Ok(match out {
        Bridged::Mesh(m) => Val::Mesh(*m),
        Bridged::Path(mut pts, closed) => {
            if closed {
                pts.push(pts[0]);
            }
            path_val(&pts)
        }
    })
}

/// True when the two loops a plain `bridge` would join differ in size: those take Blender's
/// joining (and cuts) in `bridge_tools` instead of the old zip.
fn unequal_loops(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str) -> bool {
    let mut base = mesh.clone();
    if let Some(v) = arg(pos, kw, 0, &["other"]) {
        match v.as_mesh(ctx) {
            Ok(o) => base.append_mesh(&o),
            Err(_) => return false,
        }
    }
    let all = marmor_core::surface::boundary_loops(&base);
    let picked = match pick_loops(&base, kw, "bridge", ctx) {
        Ok(Some(l)) => l,
        Ok(None) => (0..all.len()).collect(),
        Err(_) => return false,
    };
    matches!(picked[..], [i, j] if i != j && i < all.len() && j < all.len() && all[i].len() != all[j].len())
}

/// `part | bridge(...)` with the new options (twist, interpolation, merge, mode). `None` when only
/// the old options are given, so existing scripts take `surface::bridge_loops` as before.
fn part_bridge(mesh: &PolyMesh, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Option<Result<(PolyMesh, String), String>> {
    const NEW: &[&str] = &["twist", "interpolation", "smoothness", "profile", "factor", "merge", "merge_factor", "mode"];
    if !NEW.iter().any(|k| kw.contains_key(*k)) && !unequal_loops(mesh, pos, kw, ctx) {
        return None;
    }
    Some((|| {
        if kw.contains_key("loops") && kw.contains_key("edges") {
            return Err(format!("{ctx}: give loops= or edges=, not both"));
        }
        let mut base = mesh.clone();
        if let Some(v) = arg(pos, kw, 0, &["other"]) {
            base.append_mesh(&v.as_mesh(ctx)?);
        }
        let loops = pick_loops(&base, kw, "bridge", ctx)?;
        let opts = bridge_opts(kw, ctx)?;
        marmor_core::bridge_tools::bridge_part(&base, loops.as_deref(), &opts, op_id).map_err(|e| format!("{ctx}: {e}"))
    })())
}

/// 2D points `[(x, y), ...]` of a view-plane outline.
fn outline2(v: &Val, ctx: &str) -> Result<Vec<(f64, f64)>, String> {
    match v {
        Val::List(items) if items.len() >= 3 => items
            .iter()
            .map(|it| match it {
                Val::List(c) if c.len() == 2 => Ok((c[0].as_num(ctx)?, c[1].as_num(ctx)?)),
                _ => Err(format!("{ctx}: the outline is a list of (x, y) points in the view plane")),
            })
            .collect(),
        _ => Err(format!("{ctx}: the outline is a list of three or more (x, y) points in the view plane")),
    }
}

fn point2(v: &Val, ctx: &str) -> Result<(f64, f64), String> {
    match v {
        Val::List(c) if c.len() == 2 => Ok((c[0].as_num(ctx)?, c[1].as_num(ctx)?)),
        _ => Err(format!("{ctx}: expected an (x, y) point in the view plane")),
    }
}

/// Face from vertices, rip edge, box / lasso trim, line project (marmor_core::edge_create).
fn create_ops(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &HashMap<String, Val>, ctx: &str, op_id: u32) -> Result<PolyMesh, String> {
    use marmor_core::edge_create as ec;
    let wrap = |e: String| format!("{ctx}: {e}");
    let trim_args = |kw: &HashMap<String, Val>, mode_pos: Option<&Val>| -> Result<(marmor_core::math::Vec3, ec::TrimMode, Option<f64>), String> {
        let dir = view_dir(kw.get("dir"), ctx)?;
        let mode = match kw.get("mode").or(mode_pos) {
            Some(v) => ec::TrimMode::parse(v.as_str(ctx)?).map_err(wrap)?,
            None => ec::TrimMode::Difference,
        };
        let depth = kw.get("depth").map(|v| v.as_num(ctx)).transpose()?;
        Ok((dir, mode, depth))
    };
    let (out, note) = match op {
        "face_from" => {
            let sel = vert_sel(arg(pos, kw, 0, &["verts"]), ctx, "face_from(\"<vertex selector>\")")?;
            let vs = sel.select(mesh);
            if vs.len() == 2 {
                let (out, n) = marmor_core::score::connect_verts(mesh, &sel, op_id).map_err(wrap)?;
                (out, format!("face_from: two vertices make an edge: {n} new edge(s) splitting the face they share (as connect)"))
            } else {
                ec::face_from_verts(mesh, &vs, op_id).map_err(wrap)?
            }
        }
        "rip_edge" => {
            let sel = vert_sel(arg(pos, kw, 0, &["verts"]), ctx, "rip_edge(\"<vertex selector>\", (dx,dy,dz))")?;
            let off = arg(pos, kw, 1, &["offset", "d"]).ok_or(format!("{ctx}: missing offset (dx,dy,dz)"))?.as_vec3(ctx)?;
            let (out, n) = ec::rip_edge(mesh, &sel.select(mesh), off, op_id).map_err(wrap)?;
            let note = format!("rip_edge: extended {n} vertex(es) along an edge; {}", if out.surface { "an open surface" } else { "a closed solid" });
            (out, note)
        }
        "lasso_trim" | "box_trim" => {
            let (outline, mode_pos) = if op == "lasso_trim" {
                (outline2(arg(pos, kw, 0, &["outline"]).ok_or(format!("{ctx}: missing outline [(x,y), ...]"))?, ctx)?, pos.get(1))
            } else {
                let a = point2(arg(pos, kw, 0, &["min"]).ok_or(format!("{ctx}: missing min corner (x, y)"))?, ctx)?;
                let b = point2(arg(pos, kw, 1, &["max"]).ok_or(format!("{ctx}: missing max corner (x, y)"))?, ctx)?;
                let (x0, x1, y0, y1) = (a.0.fmin(b.0), a.0.fmax(b.0), a.1.fmin(b.1), a.1.fmax(b.1));
                (vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)], pos.get(2))
            };
            let (dir, mode, depth) = trim_args(kw, mode_pos)?;
            let out = ec::trim(mesh, &outline, dir, mode, depth, op_id).map_err(wrap)?;
            (out, format!("{op}: {:?} with a {}-corner shape{}", mode, outline.len(), depth.map(|d| format!(", depth {d}")).unwrap_or_default()).to_lowercase())
        }
        "line_project" => {
            let a = point2(arg(pos, kw, 0, &["a"]).ok_or(format!("{ctx}: missing line start (x, y)"))?, ctx)?;
            let b = point2(arg(pos, kw, 1, &["b"]).ok_or(format!("{ctx}: missing line end (x, y)"))?, ctx)?;
            let dir = view_dir(kw.get("dir"), ctx)?;
            let out = ec::line_project(mesh, a, b, dir, flag(kw, "flip", ctx)?, op_id).map_err(wrap)?;
            (out, "line_project: cut along the line, kept the left side (seen from dir) and capped it".to_string())
        }
        _ => return Err(format!("{ctx}: unknown op '{op}'")),
    };
    p.scene.push_note(note);
    Ok(out)
}
