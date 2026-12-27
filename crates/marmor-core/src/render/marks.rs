//! What moves and holds a model, drawn over its picture (`iso+rig`): bones, the axes of joints and
//! sockets, each with its name. What lies behind the surface shows fainter.

use super::Framebuffer;
use crate::attributes::{bones, Bone};
use crate::fmath::Fmath;
use crate::instancing::{mat3_to_quat, quat_to_mat3, Trs};
use crate::math::Vec3;
use crate::rig::JointKind;
use crate::scene::Scene;

const BONE: [u8; 3] = [32, 104, 236];
const JOINT: [u8; 3] = [232, 112, 16];
const SOCKET: [u8; 3] = [204, 24, 142];

/// Lines and names in the space of the model.
#[derive(Debug, Clone, Default)]
pub struct Marks {
    lines: Vec<Line>,
    names: Vec<(Vec3, String, [u8; 3])>,
}

#[derive(Debug, Clone, Copy)]
struct Line {
    a: Vec3,
    b: Vec3,
    ink: [u8; 3],
    /// Width in pixels of a picture 512 px wide.
    wide: f32,
}

impl Marks {
    fn line(&mut self, a: Vec3, b: Vec3, ink: [u8; 3], wide: f32) {
        self.lines.push(Line { a, b, ink, wide });
    }

    fn arrow(&mut self, a: Vec3, b: Vec3, side: Vec3, ink: [u8; 3], wide: f32) {
        self.line(a, b, ink, wide);
        for s in [1.0, -1.0] {
            self.line(b, b + (a - b) * 0.28 + side * (0.14 * s * (b - a).len()), ink, wide);
        }
    }

    fn bone(&mut self, b: &Bone) {
        self.line(b.head, b.tail, BONE, 1.6);
        self.line(b.head, b.head, BONE, 5.0);
        self.names.push((b.head + (b.tail - b.head) * 0.5, b.name.clone(), BONE));
    }

    /// The same marks with every point put elsewhere.
    pub(crate) fn mapped(mut self, to: impl Fn(Vec3) -> Vec3) -> Self {
        self.lines.iter_mut().for_each(|l| (l.a, l.b) = (to(l.a), to(l.b)));
        self.names.iter_mut().for_each(|n| n.0 = to(n.0));
        self
    }

    /// What the legend says of the colours.
    pub(super) fn legend(&self) -> Vec<(Option<[f32; 3]>, String)> {
        let rows = [(BONE, "BONE"), (JOINT, "JOINT AXIS"), (SOCKET, "SOCKET  ARROW = FRONT")];
        let shown: Vec<_> = rows.into_iter().filter(|r| self.lines.iter().any(|l| l.ink == r.0)).map(|(c, t)| (Some(c.map(|v| v as f32 / 235.0)), t.to_string())).collect();
        if shown.is_empty() { vec![(None, "NO BONES, JOINTS OR SOCKETS".into())] } else { shown }
    }

    /// Draw over the part `vp` of the picture. `place` gives the pixel and the depth of a point;
    /// `scale` is the width of a line one pixel wide in a picture of 512.
    pub(super) fn draw(&self, fb: &mut Framebuffer, vp: (i32, i32, i32, i32), scale: f32, place: impl Fn(Vec3) -> Option<[f32; 3]>) {
        for l in &self.lines {
            if let (Some(a), Some(b)) = (place(l.a), place(l.b)) {
                stroke(fb, vp, a, b, l.ink, 0.5 * l.wide * scale);
            }
        }
        let mut taken: Vec<[i32; 4]> = Vec::new();
        let px = (scale.round() as i32).max(1);
        for (at, name, ink) in &self.names {
            let Some(p) = place(*at) else { continue };
            let text = name.to_uppercase();
            let (w, h) = (text.chars().count() as i32 * 4 * px + px, 7 * px);
            let (x, y, gap) = (p[0].round() as i32, p[1].round() as i32, 4 * px);
            // Beside the spot, on the first side with room; a name with no room is left out.
            let spots = [(x + gap, y - h - gap / 2), (x + gap, y + gap / 2), (x - gap - w, y - h - gap / 2), (x - gap - w, y + gap / 2)];
            let free = spots.into_iter().find(|&(l, t)| {
                l >= vp.0 && t >= vp.1 && l + w <= vp.2 && t + h <= vp.3 && !taken.iter().any(|k| l < k[2] && l + w > k[0] && t < k[3] && t + h > k[1])
            });
            let Some((l, t)) = free else { continue };
            taken.push([l, t, l + w, t + h]);
            for yy in t..t + h {
                for xx in l..l + w {
                    blend(fb, xx, yy, [250, 251, 253], 0.78);
                }
            }
            fb.draw_text(l + px, t + px, &text, px, *ink);
        }
    }
}

fn blend(fb: &mut Framebuffer, x: i32, y: i32, ink: [u8; 3], k: f32) {
    let i = (y as usize * fb.w + x as usize) * 3;
    for (c, v) in fb.rgb[i..i + 3].iter_mut().zip(ink) {
        *c = (*c as f32 + (v as f32 - *c as f32) * k).round() as u8;
    }
}

/// A line with round ends, `half` its width.
fn stroke(fb: &mut Framebuffer, vp: (i32, i32, i32, i32), a: [f32; 3], b: [f32; 3], ink: [u8; 3], half: f32) {
    let lo = |k: usize, m: i32| ((a[k].fmin(b[k]) - half - 1.0).floor() as i32).max(m);
    let hi = |k: usize, m: i32| ((a[k].fmax(b[k]) + half + 1.0).ceil() as i32).min(m - 1);
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).fmax(1e-12);
    for y in lo(1, vp.1)..=hi(1, vp.3) {
        for x in lo(0, vp.0)..=hi(0, vp.2) {
            let (px, py) = (x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]);
            let t = ((px * d[0] + py * d[1]) / len).clamp(0.0, 1.0);
            let away = (px - d[0] * t).fhypot(py - d[1] * t);
            let cover = (half + 0.5 - away).clamp(0.0, 1.0);
            if cover > 0.0 {
                let behind = a[2] + (b[2] - a[2]) * t > fb.zbuf[y as usize * fb.w + x as usize] + 2e-3;
                blend(fb, x, y, ink, cover * if behind { 0.5 } else { 0.96 });
            }
        }
    }
}

/// Any direction at a right angle to `axis`.
fn beside(axis: Vec3) -> Vec3 {
    let other = if axis.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    axis.cross(other).normalized()
}

impl Scene {
    /// Bones, joints and sockets of one part, or of the whole scene.
    pub fn marks(&self, part: Option<&str>) -> Marks {
        let mut out = Marks::default();
        let names: Vec<String> = self.part_names().into_iter().filter(|n| part.is_none_or(|p| p == n)).collect();
        let (mut lo, mut hi) = (Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY));
        let mut seen: Vec<&[Bone]> = Vec::new();
        for m in names.iter().filter_map(|n| self.get_part(n).ok()) {
            let bb = m.aabb();
            (lo, hi) = (lo.min(bb.min), hi.max(bb.max));
            // Parts that share a skeleton show it once.
            let b = bones(m);
            if !b.is_empty() && !seen.contains(&b) {
                b.iter().for_each(|b| out.bone(b));
                seen.push(b);
            }
        }
        let size = if lo.x <= hi.x { (hi - lo).len() } else { 1.0 };
        for (n, r) in self.part_rigs().iter().filter(|(n, _)| names.contains(n)) {
            let (Some(j), Ok(m)) = (r.joint.filter(|j| j.kind != JointKind::Fixed), self.get_part(n)) else { continue };
            let at = r.pivot.unwrap_or(Vec3::ZERO);
            let bb = m.aabb();
            let along = |p: Vec3| (p - at).dot(j.axis);
            // The axis reaches a little past the part.
            let ends = (0..8).map(|i| along(Vec3::new([bb.min.x, bb.max.x][i & 1], [bb.min.y, bb.max.y][i >> 1 & 1], [bb.min.z, bb.max.z][i >> 2])));
            let (near, far) = ends.fold((0.0f64, 0.0f64), |(a, b), t| (a.fmin(t), b.fmax(t)));
            let more = size * 0.03;
            out.line(at + j.axis * (near - more), at + j.axis * (far + more), JOINT, 1.4);
            out.line(at, at, JOINT, 6.0);
            let reach = bb.center() - at;
            let side = reach - j.axis * reach.dot(j.axis);
            let side = if side.len() > size * 1e-3 { side } else { beside(j.axis) * (size * 0.05) };
            match (j.kind, j.limits) {
                (JointKind::Prismatic, l) => {
                    let (a, b) = l.unwrap_or((0.0, size * 0.1));
                    let from = at + side.normalized() * (size * 0.015);
                    out.arrow(from + j.axis * a, from + j.axis * b, side.normalized(), JOINT, 1.6);
                }
                (_, Some((a, b))) => {
                    // The way its middle swings between the limits.
                    let point = |deg: f64| {
                        let (s, c) = deg.to_radians().fsin_cos();
                        at + side * c + j.axis.cross(side) * s
                    };
                    let steps = (((b - a) / 6.0).ceil() as usize).clamp(1, 60);
                    let step = |i: usize| point(a + (b - a) * i as f64 / steps as f64);
                    (0..steps).for_each(|i| out.line(step(i), step(i + 1), JOINT, 1.2));
                    [a, b].into_iter().filter(|_| b - a < 359.0).for_each(|e| out.line(at, point(e), JOINT, 0.8));
                }
                _ => {}
            }
            out.names.push((at, n.clone(), JOINT));
        }
        for s in self.sockets.iter().filter(|s| part.is_none() || s.part.as_deref() == part) {
            let (at, front, up) = (s.at(), s.front(), s.up());
            let long = size * 0.09;
            out.arrow(at, at + front * long, front.cross(up), SOCKET, 1.8);
            out.line(at, at + up * (long * 0.45), SOCKET, 1.2);
            out.line(at, at, SOCKET, 6.0);
            out.names.push((at, s.name.clone(), SOCKET));
        }
        out
    }
}

/// `place`, which may turn and stretch, put before the turn and place of a socket.
pub(crate) fn moved(place: &Trs, m: &[[f64; 3]; 3], at: Vec3) -> Trs {
    let r = quat_to_mat3(place.rotation);
    let col = |k: usize| Vec3::new(r[0][k], r[1][k], r[2][k]).mul_mat3(m);
    let x = col(0).normalized();
    let z = (col(2) - x * col(2).dot(x)).normalized();
    let y = z.cross(x);
    Trs { translation: at.to_array(), rotation: mat3_to_quat(&[[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]]), scale: place.scale }
}
