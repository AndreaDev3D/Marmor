//! Hairline gaps of `add`. A plate that is meant to lie on a part often hovers over it by a rounding
//! error (coordinates written with five decimals, angles that were multiplied out). The kernel's
//! tolerances take such a pair for touching in one place and for apart in the next, and the result
//! folds or is refused; a little wider, the plate comes out as a loose piece. So the piece first
//! moves onto the part, by the gap and nothing more.

use super::{coplanar_tris_overlap_area, norm_scale, project_onto_planes, Tri, TriBvh};
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;

/// The widest gap taken for a rounding error, in the kernel's normalized units: 1/50,000 of the
/// extent of both parts together (less for a part that is thin beside the other). The kernel's own
/// tolerance is half of it, so no gap is left that it could take either way.
const HAIRLINE: f64 = 2e-5;
/// Gaps the kernel closes by itself.
const CLOSED: f64 = 1e-9;
/// Faces that look at each other: the cosine of their normals (1e-3 rad).
const FACING: f64 = -0.999_999_5;

/// Moves every loose piece of `b` that hovers a hairline over one of `others` onto it (up to three
/// faces at an angle at once). Returns the widest move, 0 when nothing hovers.
pub fn close_hairline_gaps(others: &[&PolyMesh], b: &mut PolyMesh) -> f64 {
    let planes = hovering(others, b, Vec3::ZERO);
    if planes.is_empty() {
        return 0.0;
    }
    let (of_face, count) = crate::shell_contact::shells(b);
    let mut widest = 0.0f64;
    for shell in 0..count as u32 {
        let Some(shift) = shift_onto(planes.iter().filter(|p| of_face[p.face] == shell)) else { continue };
        let mut mine = vec![false; b.verts.len()];
        for (f, _) in b.faces.iter().zip(&of_face).filter(|(_, &s)| s == shell) {
            f.verts.iter().for_each(|&v| mine[v] = true);
        }
        b.verts.iter_mut().zip(mine).filter(|(_, m)| *m).for_each(|(v, _)| *v += shift);
        widest = widest.fmax(shift.len());
    }
    widest
}

/// The move that puts `b`, placed at `at`, onto the parts it hovers over by a hairline.
pub fn hairline_shift(others: &[&PolyMesh], b: &PolyMesh, at: Vec3) -> Option<Vec3> {
    shift_onto(hovering(others, b, at).iter())
}

/// A face of the piece over a face of another part.
struct Over {
    face: usize,
    /// The other face's normal: the way out of that part.
    n: Vec3,
    /// How far the piece is above it (below 0: inside), and the largest gap that counts.
    gap: f64,
    unit: f64,
}

/// The faces of `b` (moved by `at`) that lie over a face of `others`, no further than a hairline.
/// Empty unless one of them hovers.
fn hovering(others: &[&PolyMesh], b: &PolyMesh, at: Vec3) -> Vec<Over> {
    let mut out = Vec::new();
    let bb = {
        let q = b.aabb();
        Aabb { min: q.min + at, max: q.max + at }
    };
    for o in others {
        let ob = o.aabb();
        if !ob.is_valid() || !bb.is_valid() {
            continue;
        }
        let unit = norm_scale(&ob, &bb).0;
        if !ob.overlaps(&bb, HAIRLINE * unit) {
            continue;
        }
        // Only what lies in both boxes can touch.
        let pad = Vec3::splat(2.0 * HAIRLINE * unit);
        let room = Aabb { min: ob.min.max(bb.min) - pad, max: ob.max.min(bb.max) + pad };
        let mid = room.center();
        let local = |p: Vec3| (p - mid) * (1.0 / unit);
        let tris = |m: &PolyMesh, by: Vec3| {
            let mut list: Vec<(usize, Tri)> = Vec::new();
            for (fi, f) in m.faces.iter().enumerate() {
                let mut fb = Aabb::empty();
                f.verts.iter().for_each(|&v| fb.include(m.verts[v] + by));
                if fb.overlaps(&room, 0.0) {
                    let t = m.triangulate_face(fi).into_iter().filter_map(|[i, j, k]| {
                        Tri::from_verts(local(m.verts[i] + by), local(m.verts[j] + by), local(m.verts[k] + by), 0, 0, 0)
                    });
                    list.extend(t.map(|t| (fi, t)));
                }
            }
            list
        };
        let theirs: Vec<Tri> = tris(o, Vec3::ZERO).into_iter().map(|t| t.1).collect();
        let bvh = TriBvh::build(&theirs);
        let mut near: Vec<u32> = Vec::new();
        for (face, t) in tris(b, at) {
            bvh.query_aabb(&t.aabb, HAIRLINE, &mut near);
            near.sort_unstable();
            for &i in &near {
                let s = &theirs[i as usize];
                if s.normal.dot(t.normal) > FACING {
                    continue;
                }
                let gap = t.v.iter().map(|&p| s.normal.dot(p) - s.w).fold(f64::NEG_INFINITY, f64::fmax);
                let deep = t.v.iter().map(|&p| s.normal.dot(p) - s.w).fold(f64::INFINITY, f64::fmin);
                // Faces that share a strip no wider than the hairline meet along an edge.
                let long = |t: &Tri| (0..3).map(|k| (t.v[(k + 1) % 3] - t.v[k]).len()).fold(0.0, f64::fmax);
                if gap <= HAIRLINE && deep >= -HAIRLINE && coplanar_tris_overlap_area(&s.v, &t.v, s.normal) > 4.0 * HAIRLINE * long(s).fmin(long(&t)) {
                    out.push(Over { face, n: s.normal, gap: gap * unit, unit });
                }
            }
        }
    }
    if out.iter().all(|o| o.gap <= CLOSED * o.unit) {
        out.clear();
    }
    out
}

/// The shortest move that closes all gaps; `None` when there is none to close or no one move does it.
fn shift_onto<'a>(over: impl Iterator<Item = &'a Over>) -> Option<Vec3> {
    let mut planes: Vec<(Vec3, f64)> = Vec::new();
    let (mut unit, mut open) = (0.0f64, false);
    for o in over {
        open |= o.gap > CLOSED * o.unit;
        unit = unit.fmax(o.unit);
        // One plane, seen by several faces: the widest gap counts.
        match planes.iter_mut().find(|p| p.0.dot(o.n) > -FACING) {
            Some(p) => p.1 = p.1.fmin(-o.gap),
            None => planes.push((o.n, -o.gap.fmax(0.0))),
        }
    }
    if !open {
        return None;
    }
    project_onto_planes(Vec3::ZERO, &planes, CLOSED * unit).filter(|s| s.len() <= 4.0 * HAIRLINE * unit)
}
