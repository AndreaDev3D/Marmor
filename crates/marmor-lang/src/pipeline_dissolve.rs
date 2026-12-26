//! Marmor-Pipe bindings for dissolve and clean-up (parity backlog E5/E10): `limited_dissolve`,
//! `dissolve`, `make_planar`, `split_nonplanar`, `split_concave`, `delete_loose`,
//! `dissolve_degenerate`. Engine code lives in `marmor_core::dissolve`.

use super::{elem_sel_arg, whole_count, Parser, Val};
use marmor_core::dissolve as dz;
use marmor_core::edit::ElemSel;
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;

fn num(pos: &[Val], kw: &HashMap<String, Val>, idx: usize, keys: &[&str], default: f64, ctx: &str) -> Result<f64, String> {
    match keys.iter().find_map(|k| kw.get(*k)).or_else(|| pos.get(idx)) {
        Some(v) => v.as_num(ctx),
        None => Ok(default),
    }
}

/// `steel plate` -> `steel_plate`: lower-case letters, digits and `_` only.
fn ident_part(s: &str) -> String {
    let t: String = s.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if t.is_empty() { "material".into() } else { t }
}

impl Parser<'_> {
    /// `separate("body", by="loose"|"material", prefix=)`: replace part `body` by one part per
    /// loose shell (`body_1`, `body_2`, ... largest volume first) or per material (`body_steel`,
    /// ...). The new parts keep the original's group. One piece: nothing changes. Returns the
    /// number of parts.
    pub(super) fn separate_part(&mut self, target: &str, by: &str, prefix: &str, ctx: &str) -> Result<usize, String> {
        use marmor_core::separate::{split_by_material, split_shells};
        let mesh = (**self.scene.get_part(target).map_err(|e| format!("{ctx}: {e}"))?).clone();
        if mesh.surface {
            return Err(format!("{ctx}: separate() works on solids; '{target}' is an open surface"));
        }
        let pieces: Vec<(String, PolyMesh)> = match by.trim().to_ascii_lowercase().as_str() {
            "loose" | "shells" | "parts" => {
                split_shells(&mesh).into_iter().enumerate().map(|(i, m)| (format!("{prefix}_{}", i + 1), m)).collect()
            }
            "material" | "materials" | "mat" => split_by_material(&mesh)
                .map_err(|e| format!("{ctx}: {e}"))?
                .into_iter()
                .map(|(mat, m)| (format!("{prefix}_{}", ident_part(&mat)), m))
                .collect(),
            o => return Err(format!("{ctx}: unknown by='{o}' (use \"loose\", \"material\" or \"selection\" with faces=)")),
        };
        if pieces.len() <= 1 {
            self.scene.push_note(format!("separate: '{target}' is a single {}; nothing to separate", if by == "material" { "material" } else { "shell" }));
            return Ok(pieces.len());
        }
        let mut seen = marmor_core::hash::HashSet::default();
        for (name, _) in &pieces {
            if !seen.insert(name.clone()) {
                return Err(format!("{ctx}: two pieces would both be named '{name}'"));
            }
            if name != target && self.scene.get_part(name).is_ok() {
                return Err(format!("{ctx}: part '{name}' already exists; pass prefix=\"...\" for other names"));
            }
        }
        let group = self.scene.part_group(target).map(str::to_string);
        self.scene.remove_part(target).map_err(|e| format!("{ctx}: {e}"))?;
        self.vars.remove(target);
        let mut names = Vec::new();
        for (name, mut m) in pieces {
            let _ = marmor_core::attributes::carry_by_position(&mesh, &mut m);
            // Blender's Separate keeps the object origin for every new object.
            m.origin = mesh.origin;
            self.scene.set_part(name.clone(), m).map_err(|e| format!("{ctx}: {e}"))?;
            if let Some(g) = &group {
                self.scene.set_part_group(&name, g).map_err(|e| format!("{ctx}: {e}"))?;
            }
            let stored = (**self.scene.get_part(&name).map_err(|e| format!("{ctx}: {e}"))?).clone();
            self.vars.insert(name.clone(), Val::Mesh(stored));
            names.push(name);
        }
        self.scene.push_note(format!("separate: '{target}' -> {}", names.join(", ")));
        Ok(names.len())
    }
}

/// Run one dissolve / clean-up op; returns the new mesh and a one-line note.
pub(super) fn apply(
    op: &str,
    mesh: &PolyMesh,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
    op_id: u32,
) -> Result<(PolyMesh, String), String> {
    let wrap = |e: String| format!("{ctx}: {e}");
    let (out, st) = match op {
        "limited_dissolve" => {
            let angle = num(pos, kw, 0, &["angle"], 5.0, ctx)?;
            dz::limited_dissolve(mesh, angle, op_id).map_err(wrap)?
        }
        "dissolve" => {
            let sel = elem_sel_arg(pos, kw, op, ctx)?;
            let empty = |what: &str| format!("{ctx}: the selection matches no {what}");
            match &sel {
                ElemSel::Faces(s) => {
                    let f = s.select(mesh);
                    if f.is_empty() {
                        return Err(empty("faces"));
                    }
                    dz::dissolve_faces(mesh, &f, op_id).map_err(wrap)?
                }
                ElemSel::Edges(s) => {
                    let e = s.select(mesh);
                    if e.is_empty() {
                        return Err(empty("edges"));
                    }
                    dz::dissolve_edges(mesh, &e, op_id).map_err(wrap)?
                }
                ElemSel::Verts(s) => {
                    let v = s.select(mesh);
                    if v.is_empty() {
                        return Err(empty("vertices"));
                    }
                    dz::dissolve_verts(mesh, &v, op_id).map_err(wrap)?
                }
            }
        }
        "make_planar" => {
            let factor = num(pos, kw, 0, &["factor"], 1.0, ctx)?;
            let iters = whole_count(num(pos, kw, 1, &["iterations", "n"], 10.0, ctx)?, ctx)?;
            let (out, st, before, after) = dz::make_planar(mesh, factor, iters).map_err(wrap)?;
            let note = format!("{}; max off-plane {before:.3e} -> {after:.3e}", st.summary("make_planar"));
            return Ok((out, note));
        }
        "split_nonplanar" => {
            let angle = num(pos, kw, 0, &["angle"], 5.0, ctx)?;
            dz::split_nonplanar(mesh, angle, op_id).map_err(wrap)?
        }
        "split_concave" => dz::split_concave(mesh, op_id).map_err(wrap)?,
        "delete_loose" => {
            let (out, st) = dz::delete_loose(mesh).map_err(wrap)?;
            let note = format!("delete_loose: removed {} unused vertices", st.targets);
            return Ok((out, note));
        }
        "dissolve_degenerate" => {
            let dist = num(pos, kw, 0, &["dist", "d"], 1e-4, ctx)?;
            dz::dissolve_degenerate(mesh, dist).map_err(wrap)?
        }
        _ => return Err(format!("{ctx}: unknown dissolve op '{op}'")),
    };
    Ok((out, st.summary(op)))
}
