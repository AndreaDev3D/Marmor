//! UV maps written by the curve, sweep, text, revolve, extrude and loft constructors.
//!
//! Blender converts a bevelled or extruded curve and a Text object to a mesh with a "UVMap"
//! (`mesh_nurbs_displist_to_mesh`): every swept surface is a grid whose corner takes
//! `(row / rows, column / columns)`, U along the path (or around an extruded outline) and V
//! across the section, the seam faces taking 1 instead of 0; every filled cap is a triangle
//! fan whose corner takes `(vertex index / (vertices - 1), 0)`. The constructors here write the
//! same map as they build their faces ([`on`] says whether to). It is off unless a caller turns
//! it on with [`scope`], so core's own uses of these builders (knife cutters, gear teeth,
//! booleans' tools) keep building parts without UVs.

use std::cell::Cell;

use crate::attributes::AttrCarry;
use crate::boolean::{boolean_op, BoolOp};
use crate::marks_layers;
use crate::mesh::PolyMesh;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
}

/// Whether the constructors running now write their UV map.
pub fn on() -> bool {
    ON.with(Cell::get)
}

/// Turns the constructors' UV maps on or off until the returned guard is dropped.
#[must_use = "the setting lasts only while the guard lives"]
pub fn scope(on: bool) -> Scope {
    Scope { prev: ON.with(|c| c.replace(on)) }
}

/// See [`scope`].
pub struct Scope {
    prev: bool,
}

impl Drop for Scope {
    fn drop(&mut self) {
        ON.with(|c| c.set(self.prev));
    }
}

/// A grid corner: `along / n_along`, `across / n_across`. Pass the seam's index unwrapped
/// (`along == n_along` gives 1, Blender's seam correction).
pub(crate) fn surf(along: usize, n_along: usize, across: usize, n_across: usize) -> [f32; 2] {
    let f = |a: usize, n: usize| if n == 0 { 0.0 } else { (a as f64 / n as f64) as f32 };
    [f(along, n_along), f(across, n_across)]
}

/// A filled cap's corner: vertex `k` of the cap's `n`.
pub(crate) fn cap(k: usize, n: usize) -> [f32; 2] {
    [if n > 1 { (k as f64 / (n - 1) as f64) as f32 } else { 0.0 }, 0.0]
}

/// Blender's index of point `i` of an outline that Marmor winds the other way round (an outer
/// loop counter-clockwise, a hole clockwise: Blender's 2D curves run clockwise outside and
/// counter-clockwise in holes, reversed from the last point), for the wall face from `i` to
/// `i + 1`: the indices of its two ends, the seam face taking `n` for 0.
pub(crate) fn reversed_pair(i: usize, n: usize) -> (usize, usize) {
    let a = if i + 1 == n { n } else { n - 1 - i };
    (a, a - 1)
}

/// Add a face with its corners' UVs (when [`on`]), dropping a corner that repeats the one
/// before it (a collapsed ring) or the first one. Returns the face, or `None` when fewer than
/// three corners are left.
pub(crate) fn add_face(m: &mut PolyMesh, verts: &[usize], uvs: &[[f32; 2]], op_id: u32, tag: Option<&str>) -> Option<usize> {
    let mut f: smallvec::SmallVec<[usize; 4]> = smallvec::SmallVec::new();
    let mut u: Vec<[f32; 2]> = Vec::with_capacity(verts.len());
    for (k, &v) in verts.iter().enumerate() {
        if f.last() != Some(&v) && f.first() != Some(&v) {
            f.push(v);
            u.push(uvs.get(k).copied().unwrap_or([0.0, 0.0]));
        }
    }
    if f.len() < 3 {
        return None;
    }
    let fi = m.add_face(f, op_id, tag);
    if on() {
        m.faces[fi].uvs = u;
    }
    Some(fi)
}

/// Set the UVs of face `fi` when [`on`].
pub(crate) fn set(m: &mut PolyMesh, fi: usize, uvs: Vec<[f32; 2]>) {
    if on() && uvs.len() == m.faces[fi].verts.len() {
        m.faces[fi].uvs = uvs;
    }
}

/// [`boolean_op`] that keeps both operands' UV maps on the faces taken from them (the carry
/// of a pipe boolean, for the booleans a constructor runs inside: several splines or glyphs
/// that overlap, copies at `at=[...]`).
pub fn boolean_keep_uvs(a: &PolyMesh, b: &PolyMesh, op: BoolOp, op_id: u32) -> Result<PolyMesh, String> {
    if !marks_layers::has_active_uvs(a) && !marks_layers::has_active_uvs(b) {
        return boolean_op(a, b, op, None, op_id);
    }
    let (mut a, mut b) = (a.clone(), b.clone());
    if !marks_layers::has_active_uvs(&a) {
        // The input's map is the one carried: give a part without one the (0, 0) map Blender
        // gives a boolean's faces that have no source.
        for f in &mut a.faces {
            f.uvs = vec![[0.0, 0.0]; f.verts.len()];
        }
    }
    let before = marks_layers::inject(&mut a);
    let carry = match marks_layers::active_uv_layer(&a) {
        Some(name) => {
            marks_layers::inject_operand_uvs(&mut b, &name);
            AttrCarry::prepare(&mut a, &mut [(&mut b, Vec::new())])
        }
        None => None,
    };
    let mut out = boolean_op(&a, &b, op, None, op_id)?;
    if let Some(c) = carry {
        c.finish(&mut out);
    }
    if let Some(bf) = before {
        marks_layers::restore(&mut out, &bf, None);
    }
    Ok(out)
}
