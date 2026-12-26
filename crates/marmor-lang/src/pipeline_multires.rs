//! Marmor-Pipe bindings for multiresolution (parity G14): `multires`, `multires_level`,
//! `apply_base`, `rebuild_subdiv`, `unsubdivide`, `multires_apply`. Engine code is in
//! `marmor_core::multires`; the stack travels with the part (`PolyMesh::multires`).

use super::super::{check_allowed_kwargs, check_positional_count, Parser, Val};
use marmor_core::multires::{Multires, MAX_LEVELS};
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;
use std::sync::Arc;

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] = &["multires", "multires_level", "apply_base", "rebuild_subdiv", "unsubdivide", "multires_apply"];

fn arg<'a>(pos: &'a [Val], kw: &'a HashMap<String, Val>, idx: usize, keys: &[&str]) -> Option<&'a Val> {
    keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx))
}

fn allowed(op: &str) -> (&'static [&'static str], usize) {
    match op {
        "multires" => (&["levels", "simple"], 1),
        "multires_level" => (&["level"], 1),
        "rebuild_subdiv" => (&["levels"], 1),
        _ => (&[], 0),
    }
}

fn level_arg(v: Option<&Val>, what: &str, ctx: &str) -> Result<Option<usize>, String> {
    match v {
        None => Ok(None),
        Some(v) => {
            let n = v.as_num(ctx)?;
            if !(n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= MAX_LEVELS as f64) {
                return Err(format!("{ctx}: {what} must be a whole number 0..={MAX_LEVELS} (got {n})"));
            }
            Ok(Some(n as usize))
        }
    }
}

/// Remember a stack shown in this evaluation, so that a part whose operation rebuilt the mesh
/// (and so dropped `PolyMesh::multires`) without changing its vertices still finds its stack.
/// The list lives on the parser: one script never sees another script's stacks.
fn remember(p: &mut Parser, st: &Arc<Multires>) {
    let r = &mut p.multires_recent;
    r.retain(|x| !Arc::ptr_eq(x, st));
    r.push(Arc::clone(st));
    if r.len() > 32 {
        r.remove(0);
    }
}

/// The part's own stack, or the closest stack shown earlier in this evaluation whose level it
/// still matches (the first one shown wins a tie).
pub(super) fn stack_of(p: &Parser, mesh: &PolyMesh) -> Option<Arc<Multires>> {
    if let Some(st) = mesh.multires.as_ref() {
        return Some(Arc::clone(st));
    }
    p.multires_recent
        .iter()
        // A level-0 snapshot is just the cage: an untouched copy of the base would
        // match it too, so a cage is only recovered once something has edited it.
        .filter(|st| st.matches(mesh) && (st.level > 0 || st.moved(mesh) > 1e-12))
        .min_by(|a, b| a.moved(mesh).total_cmp(&b.moved(mesh)))
        .cloned()
}

/// The part's stack with the shown level's edits folded in.
fn synced(p: &Parser, mesh: &PolyMesh, ctx: &str, op: &str) -> Result<Multires, String> {
    let Some(st) = stack_of(p, mesh) else {
        return Err(format!("{ctx}: this part has no multires stack (or an operation changed its vertices or faces since a level was shown); start one with `| multires(levels)` (or `| rebuild_subdiv()` on a subdivided mesh) before {op}()"));
    };
    let mut m = (*st).clone();
    m.sync(mesh).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(m)
}

fn note(p: &mut Parser, op: &str, m: &Multires, out: &PolyMesh) {
    p.scene.push_note(format!(
        "{op}: level {} of {} ({} faces, base {} faces, max displacement {:.4})",
        m.level,
        m.levels,
        out.faces.len(),
        m.base.faces.len(),
        m.max_displacement()
    ));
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
        let wrap = |e: String| format!("{ctx}: {e}");
        let (stack, level) = match op {
            "multires" => {
                let levels = level_arg(arg(pos, kw, 0, &["levels"]), "levels", ctx)?.unwrap_or(1);
                if levels == 0 {
                    return Err(format!("{ctx}: levels must be at least 1"));
                }
                let simple = kw.get("simple").map(|v| v.as_bool(ctx)).transpose()?.unwrap_or(false);
                let m = match stack_of(p, mesh) {
                    None => Multires::new(mesh, levels, simple).map_err(wrap)?,
                    Some(_) => {
                        let cur = synced(p, mesh, ctx, op)?;
                        if kw.contains_key("simple") && simple != cur.simple {
                            return Err(format!("{ctx}: the stack already uses {} subdivision", if cur.simple { "simple" } else { "Catmull-Clark" }));
                        }
                        match levels.cmp(&cur.levels) {
                            std::cmp::Ordering::Greater => cur.extend(levels).map_err(wrap)?,
                            std::cmp::Ordering::Equal => cur,
                            std::cmp::Ordering::Less => {
                                return Err(format!(
                                    "{ctx}: the stack has {} levels; multires_level({levels}) shows a lower one (levels are never deleted here)",
                                    cur.levels
                                ))
                            }
                        }
                    }
                };
                let top = m.levels;
                (m, top)
            }
            "multires_level" => {
                let m = synced(p, mesh, ctx, op)?;
                let Some(n) = level_arg(arg(pos, kw, 0, &["level"]), "level", ctx)? else {
                    return Err(format!("{ctx}: needs the level to show: multires_level(n), 0 = base cage, {} = top", m.levels));
                };
                if n > m.levels {
                    return Err(format!("{ctx}: level {n} is above the stack's {} levels (add levels with multires({n}))", m.levels));
                }
                (m, n)
            }
            "apply_base" => {
                let mut m = synced(p, mesh, ctx, op)?;
                m.apply_base();
                let l = m.level;
                (m, l)
            }
            "rebuild_subdiv" => {
                let max = level_arg(arg(pos, kw, 0, &["levels"]), "levels", ctx)?.unwrap_or(MAX_LEVELS);
                let m = Multires::rebuild(mesh, max, op_id).map_err(wrap)?;
                let top = m.levels;
                (m, top)
            }
            "unsubdivide" => {
                let m = match stack_of(p, mesh) {
                    Some(_) => synced(p, mesh, ctx, op)?.unsubdivide(op_id).map_err(wrap)?,
                    None => Multires::rebuild(mesh, 1, op_id).map_err(wrap)?,
                };
                let top = m.levels;
                (m, top)
            }
            "multires_apply" => {
                let m = synced(p, mesh, ctx, op)?;
                let mut out = mesh.clone();
                out.multires = None;
                p.scene.push_note(format!("multires_apply: kept level {} ({} faces); the stack is dropped", m.level, out.faces.len()));
                return Ok(out);
            }
            _ => return Err(format!("{ctx}: unknown multires operation")),
        };
        let mut out = stack.mesh_at(level, op_id).map_err(wrap)?;
        // UV maps and other layers: subdivided as subsurf does (Blender's Multires UVs).
        stack.carry_layers(mesh, level, &mut out);
        let shown = out.multires.clone().expect("stack");
        remember(p, &shown);
        note(p, op, &shown, &out);
        Ok(out)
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
