//! Eyelids that shut: a ring of skin from the head to an almond opening over the eyeball, with the
//! weights of an upper and a lower lid bone and the angles at which both rims meet.

use crate::armature_blender::mat3_vec_to_roll;
use crate::fmath::Fmath;
use crate::formula::smoothstep;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::sdf::Sdf;
use smallvec::smallvec;

/// The opening of an eye. Angles are radians on the eyeball, pairs are (inner, outer) corner or
/// (up, down).
#[derive(Debug, Clone)]
pub struct Eye {
    pub at: Vec3,
    pub r: f64,
    /// Where the eye looks, and towards its inner corner.
    pub look: Vec3,
    pub corner: Vec3,
    pub width: [f64; 2],
    pub height: [f64; 2],
    /// How pointed the corners are.
    pub point: [f64; 2],
    /// How far the ring reaches over the head, in eye radii: inner, outer, up, down.
    pub reach: [f64; 4],
    /// Where the rims meet: 0 at the lower one, 1 at the upper one.
    pub meet: f64,
}

/// One lid bone: turning it by `shut` degrees about its own x axis shuts the lid.
#[derive(Debug, Clone, Copy)]
pub struct LidBone {
    pub head: Vec3,
    pub tail: Vec3,
    /// Roll in degrees that puts the bone's x axis on the axis of the lid.
    pub roll: f64,
    pub axis: Vec3,
    pub shut: f64,
}

/// The ring and, for each vertex, how much the upper and the lower lid bone hold it.
pub struct Lids {
    pub mesh: PolyMesh,
    pub weights: Vec<[f64; 2]>,
    pub bones: [LidBone; 2],
}

/// How far past the meeting line the rims go, so that no gap stays.
const OVER: f64 = 0.05;
/// Room between a lid and the eyeball, in eye radii.
const FREE: f64 = 1.075;

struct Frame {
    ax: Vec3,
    e1: Vec3,
    e2: Vec3,
}

/// Rotate about a unit axis.
fn turn(v: Vec3, axis: Vec3, a: f64) -> Vec3 {
    let (s, c) = a.fsin_cos();
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}

impl Eye {
    fn frame(&self) -> Result<Frame, String> {
        let ax = self.look.normalized();
        let e1 = self.corner - ax * self.corner.dot(ax);
        if ax.len() < 0.5 || e1.len() < 1e-6 {
            return Err("look and corner must be two different directions".into());
        }
        let e1 = e1.normalized();
        let e2 = ax.cross(e1);
        Ok(Frame { ax, e1, e2: if e2.z < 0.0 { -e2 } else { e2 } })
    }

    /// Rim of the opening at `t` of the way round (0 = inner corner, 0.25 = top), as an offset
    /// along the two axes across the look, in radians.
    fn rim(&self, t: f64) -> (f64, f64) {
        let (s, c) = (t * std::f64::consts::TAU).fsin_cos();
        let q = if c > 0.0 { self.point[0] } else { self.point[1] } * c.abs().sqrt();
        (c * if c > 0.0 { self.width[0] } else { self.width[1] }, s * s.abs().fpowf(q) * if s > 0.0 { self.height[0] } else { self.height[1] })
    }

    /// Height of the rim as an angle about the lid axis.
    fn lift(&self, t: f64) -> f64 {
        let (x, y) = self.rim(t);
        let r = x.fhypot(y);
        let k = if r > 1e-9 { r.fsin() / r } else { 1.0 };
        (y * k).fatan2(r.fcos())
    }

    /// Upper rim, lower rim and the line where they meet, over the point `t` in 0..0.5.
    fn gap(&self, t: f64) -> (f64, f64, f64) {
        let (u, d) = (self.lift(t), self.lift(1.0 - t));
        (u, d, d + self.meet * (u - d))
    }

    /// Angles that shut the upper and the lower lid.
    fn shut(&self) -> [f64; 2] {
        let mut most = [0.0f64; 2];
        for i in 1..200 {
            let (u, d, m) = self.gap(0.5 * i as f64 / 200.0);
            most = [most[0].fmax(u - m), most[1].fmax(m - d)];
        }
        most.map(|a| a + OVER)
    }

    /// `round` corners once round, `rows` from the head to the rim. `head`: the field of the skin.
    pub fn lids(&self, head: &Sdf, round: usize, rows: usize, op_id: u32) -> Result<Lids, String> {
        head.at_ok()?;
        let Frame { ax, e1, e2 } = self.frame()?;
        let (r, full) = (self.r, self.shut());
        if full.iter().any(|a| *a > 1.4) {
            return Err("the eye is open too wide to shut; use a smaller height".into());
        }
        let normal = |p: Vec3| {
            let e = 0.02 * r;
            let g = |d: Vec3| head.at(p + d * e) - head.at(p - d * e);
            Vec3::new(g(Vec3::X), g(Vec3::Y), g(Vec3::Z)).normalized()
        };
        let axis = e2.cross(ax);
        let axes = [axis, -axis];
        // The share a bone needs so that the straight way between rest and full turn ends at `need`.
        let share = |need: f64, full: f64| {
            let t = need.clamp(0.0, full).ftan();
            (t / (full.fsin() + t * (1.0 - full.fcos()))).clamp(0.0, 1.0)
        };
        let hold = |t: f64, b: f64| -> [f64; 2] {
            let up = t > 0.0 && t < 0.5;
            let k = if up { t } else { 1.0 - t };
            if k <= 0.0 || k >= 0.5 {
                return [0.0; 2];
            }
            let ((u, d, m), f) = (self.gap(k), smoothstep(0.0, 0.5, b));
            let more = OVER * (k * std::f64::consts::TAU).fsin();
            if up { [f * share(u - m + more, full[0]), 0.0] } else { [0.0, f * share(m - d + more, full[1])] }
        };
        let place = |t: f64, b: f64| -> Vec3 {
            let (s, c) = (t * std::f64::consts::TAU).fsin_cos();
            let (x, y) = self.rim(t);
            let a = x.fhypot(y).fmax(1e-9);
            let d = e1 * (x / a) + e2 * (y / a);
            let reach = (if c > 0.0 { self.reach[0] } else { self.reach[1] }, if s > 0.0 { self.reach[2] } else { self.reach[3] });
            let mut o = self.at + ax * (0.5 * r) + e1 * (c * reach.0 * r) + e2 * (s * reach.1 * r);
            for _ in 0..5 {
                o = o - normal(o) * head.at(o);
            }
            o = o - normal(o) * (0.035 * r);
            let on = |k: f64, rad: f64| self.at + (ax * (a * k).fcos() + d * (a * k).fsin()) * rad;
            let u = (b * 1.2).clamp(0.0, 1.0);
            let k = smoothstep(0.0, 1.0, u);
            let v = (6.0 * b - 5.0).clamp(0.0, 1.0);
            let bump = |x: f64, w: f64| (-(x / w) * (x / w)).fexp();
            // A soft roll of skin with the crease of the upper lid and a smaller one below.
            let roll = 0.075 * (std::f64::consts::PI * u).fsin() - 0.085 * bump(u - 0.52, 0.13) * (1.6 * s).clamp(0.0, 1.0) - 0.04 * bump(u - 0.45, 0.15) * (-s).clamp(0.0, 1.0);
            let mut p = o * (1.0 - k) + on(1.0, 1.125 * r) * k + ax * (r * roll);
            p = p * (1.0 - v) + on(0.95, r) * v;
            // Never under the skin of the head, or it would look through.
            let deep = head.at(p);
            let least = r * (0.05 * smoothstep(0.0, 0.5, b) - 0.035 * (1.0 - smoothstep(0.0, 0.2, b)));
            if deep < least && deep > -0.95 * r {
                p += normal(p) * (least - deep);
            }
            // Clear of the eyeball, open and shut.
            let w = hold(t, b);
            let rim = smoothstep(1.0, 0.84, b);
            let mut q = p - self.at;
            for _ in 0..6 {
                let shut = q * (1.0 - w[0] - w[1]) + turn(q, axes[0], full[0]) * w[0] + turn(q, axes[1], full[1]) * w[1];
                let near = shut.len().fmin(q.len());
                q = q * (1.0 + rim * (FREE * r / near.fmax(1e-9) - 1.0).fmax(0.0));
            }
            self.at + q
        };
        let mut mesh = PolyMesh::new();
        let mut weights = Vec::new();
        // The skin, then its back: from the rim close over the eyeball into the head.
        let back = 4usize;
        let total = rows + back;
        for j in 0..total {
            for i in 0..round {
                let t = i as f64 / round as f64;
                if j < rows {
                    let b = j as f64 / (rows - 1) as f64;
                    mesh.add_vert(place(t, b));
                    weights.push(hold(t, b));
                } else {
                    let k = (j - rows + 1) as f64 / back as f64;
                    let q = (place(t, 1.0 - k * 0.95) - self.at).normalized();
                    let deep = if k < 0.6 { 1.03 } else { 1.03 - 0.25 * (k - 0.6) / 0.4 };
                    mesh.add_vert(self.at + q * (deep * r));
                    weights.push(hold(t, 1.0 - k));
                }
            }
        }
        for j in 0..total {
            for i in 0..round {
                let at = |i: usize, j: usize| (j % total) * round + i % round;
                mesh.add_face(smallvec![at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)], op_id, Some(if j + 1 < rows { "lid" } else { "lid_back" }));
            }
        }
        mesh.ensure_outward_winding();
        mesh.attrs.touching = true;
        Ok(Lids { mesh, weights, bones: self.bones()? })
    }

    /// The two bones alone.
    pub fn bones(&self) -> Result<[LidBone; 2], String> {
        let Frame { ax, e2, .. } = self.frame()?;
        let (full, axis) = (self.shut(), e2.cross(ax));
        Ok([(axis, full[0]), (-axis, full[1])].map(|(x, a)| {
            let z = x.cross(ax);
            let m = [x, ax, z].map(|c| [c.x, c.y, c.z]);
            LidBone { head: self.at, tail: self.at + ax * self.r, roll: mat3_vec_to_roll(&m, ax).to_degrees(), axis: x, shut: a.to_degrees() }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::armature_blender::vec_roll_to_mat3;

    /// The x axis of the finished bone must be the hinge of the lid, wherever the eye looks,
    /// and the lids of one eye must turn about one line.
    #[test]
    fn the_bones_turn_about_the_hinge_for_every_look() {
        for look in [[0.9, -0.436, 0.0], [0.999, -0.02, 0.035], [-0.999, -0.02, 0.035], [0.988, 0.124, 0.091], [0.3, -0.9, 0.4], [-0.5, 0.6, -0.2]] {
            for tilt in [-0.2, 0.0, 0.1] {
                let eye = Eye {
                    at: Vec3::ZERO,
                    r: 5.0,
                    look: Vec3::from_array(look),
                    corner: Vec3::new(0.0, -1.0, tilt),
                    width: [1.12, 1.06],
                    height: [0.86, 0.78],
                    point: [1.1, 1.05],
                    reach: [1.6, 1.55, 1.45, 1.4],
                    meet: 0.35,
                };
                let bones = eye.bones().unwrap();
                for b in &bones {
                    let x = Vec3::from_array(vec_roll_to_mat3(b.tail - b.head, b.roll.to_radians())[0]);
                    assert!((x - b.axis).len() < 1e-6, "look {look:?} tilt {tilt}: x {x:?}, hinge {:?}", b.axis);
                }
                assert!((bones[0].axis + bones[1].axis).len() < 1e-9);
            }
        }
    }
}
