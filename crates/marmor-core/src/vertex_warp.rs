//! Blender's edit-mode Warp tool (`transform.vertex_warp`, `object_warp.cc`): the selected
//! vertices bend round `center` in the view plane. In view space (the view matrix rolled by
//! `offset_angle` about its Z axis), relative to the centre, a vertex's x in `[min, max]` becomes
//! an angle `phi = -(x - mid) / (max - min) * warp_angle` and the vertex goes to
//! `(-sin(phi) * y, cos(phi) * y)`; outside the range it continues along the end direction
//! (`(cos(phi/2), sin(phi/2))` past `max`, mirrored past `min`). View-space z is kept. Without
//! `min` / `max` the range is the selection's x extent, as Blender sets it.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

#[derive(Clone, Debug)]
pub struct VertexWarpOpts {
    /// Warp angle in radians (Blender's default 360 degrees).
    pub warp_angle: f64,
    /// Roll of the view about its Z axis, in radians.
    pub offset_angle: f64,
    /// The 3D cursor.
    pub center: Vec3,
    /// Rows of the view rotation (world to view); the identity is Blender's Top view.
    pub view: [Vec3; 3],
    /// The x range in view space relative to the centre; `None` takes the selection's extent.
    pub range: Option<(f64, f64)>,
}

impl Default for VertexWarpOpts {
    fn default() -> Self {
        Self {
            warp_angle: std::f64::consts::TAU,
            offset_angle: 0.0,
            center: Vec3::ZERO,
            view: [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)],
            range: None,
        }
    }
}

/// The view rotation of Blender's named views (`top`, `bottom`, `front`, `back`, `right`, `left`).
pub fn named_view(name: &str) -> Option<[Vec3; 3]> {
    let v = Vec3::new;
    Some(match name {
        "top" => [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)],
        "bottom" => [v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0), v(0.0, 0.0, -1.0)],
        "front" => [v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), v(0.0, -1.0, 0.0)],
        "back" => [v(-1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), v(0.0, 1.0, 0.0)],
        "right" => [v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0)],
        "left" => [v(0.0, -1.0, 0.0), v(0.0, 0.0, 1.0), v(-1.0, 0.0, 0.0)],
        _ => return None,
    })
}

/// Warp the selected vertices (all when `sel` is `None`). Returns the mesh unchanged when the
/// range is empty, as Blender does.
pub fn vertex_warp(mesh: &PolyMesh, o: &VertexWarpOpts, sel: Option<&[bool]>) -> PolyMesh {
    let mut out = mesh.clone();
    let (s, c) = o.offset_angle.fsin_cos();
    // Blender's viewmat_roll = Rz(offset) * viewmat.
    let [r0, r1, r2] = o.view;
    let rows = [r0 * c - r1 * s, r0 * s + r1 * c, r2];
    let to_view = |p: Vec3| Vec3::new(rows[0].dot(p), rows[1].dot(p), rows[2].dot(p));
    let from_view = |q: Vec3| rows[0] * q.x + rows[1] * q.y + rows[2] * q.z;
    let cv = to_view(o.center);
    let picked: Vec<usize> = (0..mesh.verts.len()).filter(|&v| sel.is_none_or(|m| m[v])).collect();
    if picked.is_empty() {
        return out;
    }
    let (mut min, mut max) = o.range.unwrap_or_else(|| {
        picked.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
            let x = to_view(mesh.verts[v]).x - cv.x;
            (lo.fmin(x), hi.fmax(x))
        })
    });
    if min > max {
        std::mem::swap(&mut min, &mut max);
    }
    if min == max {
        return out;
    }
    let angle = -o.warp_angle;
    let range = max - min;
    let mid = min + 0.5 * range;
    let (dy, dx) = (angle * 0.5).fsin_cos();
    for &v in &picked {
        let q = to_view(mesh.verts[v]);
        let (mut x, y) = (q.x - cv.x, q.y - cv.y);
        let (mut ax, mut ay) = (0.0, 0.0);
        if x < min {
            (ax, ay) = (-dx * (min - x), dy * (min - x));
            x = min;
        } else if x > max {
            (ax, ay) = (dx * (x - max), dy * (x - max));
            x = max;
        }
        let phi = (x - mid) / range * angle;
        let (sp, cp) = phi.fsin_cos();
        let w = Vec3::new(-sp * y + ax + cv.x, cp * y + ay + cv.y, q.z);
        out.verts[v] = from_view(w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_turn_bends_a_strip_round_the_centre() {
        // A strip along x at y = 1, warped 180 degrees: its ends go to (-1, 0) and (1, 0)
        // and its middle to (0, 1).
        let mut m = PolyMesh::new();
        for x in [-1.0, 0.0, 1.0] {
            m.add_vert(Vec3::new(x, 1.0, 0.0));
        }
        let o = VertexWarpOpts { warp_angle: std::f64::consts::PI, ..Default::default() };
        let w = vertex_warp(&m, &o, None);
        assert!((w.verts[0] - Vec3::new(-1.0, 0.0, 0.0)).len() < 1e-12, "{:?}", w.verts[0]);
        assert!((w.verts[1] - Vec3::new(0.0, 1.0, 0.0)).len() < 1e-12, "{:?}", w.verts[1]);
        assert!((w.verts[2] - Vec3::new(1.0, 0.0, 0.0)).len() < 1e-12, "{:?}", w.verts[2]);
    }
}
