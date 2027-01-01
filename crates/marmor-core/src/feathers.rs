//! Feathers: one of them modelled barb by barb to be photographed onto a trim sheet, and rows of
//! cards that wear these pictures, laid along a wing and hung on its bones.
//!
//! A wing of real feathers has thousands of barbs. A game shows a few pictures of single feathers
//! on bent cards that lie over each other like tiles.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::noise::random;
use smallvec::smallvec;

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// One feather, flat, from the tip of its quill at x = 0 to its end at x = `length`, seen from +z.
/// The front vane lies at +y.
#[derive(Clone, Debug)]
pub struct Feather {
    pub length: f64,
    /// Width of the front and of the rear vane.
    pub width: [f64; 2],
    /// 0: a point, 1: a broad round end.
    pub tip: f64,
    /// Share of the length that is bare quill.
    pub quill: f64,
    /// Share of the length above the quill that is loose down.
    pub down: f64,
    /// Barbs on each side.
    pub barbs: usize,
    /// How far a barb runs forwards, in widths of its vane.
    pub lean: f64,
    /// Places where the vane has come apart.
    pub splits: usize,
    /// Sideways bend of the whole feather, as a share of its length; towards the front vane.
    pub bend: f64,
    /// Width of the shaft at the quill.
    pub shaft: f64,
    pub seed: f64,
}

impl Feather {
    /// Width of a vane at `s` (0 quill tip .. 1 end), as a share of its full width.
    fn outline(&self, s: f64) -> f64 {
        let t = ((s - self.quill) / (1.0 - self.quill)).clamp(0.0, 1.0);
        let end = mix(0.75, 0.16, self.tip);
        let close = if t > 1.0 - end { let k = (t - 1.0 + end) / end; (1.0 - k.fpowf(mix(1.5, 2.2, self.tip))).fmax(0.0).fpowf(mix(0.9, 0.5, self.tip)) } else { 1.0 };
        mix(0.55, 1.0, smooth(0.0, 0.3, t)) * close
    }

    pub fn mesh(&self, op_id: u32) -> Result<PolyMesh, String> {
        let sizes = [self.length, self.width[0], self.width[1], self.shaft];
        if sizes.iter().any(|v| !(v.is_finite() && *v > 0.0)) {
            return Err("length, width and shaft must be > 0".into());
        }
        let shares = [("tip", self.tip, 1.0), ("quill", self.quill, 0.8), ("down", self.down, 1.0)];
        if let Some((n, _, m)) = shares.iter().find(|s| !(0.0..=s.2).contains(&s.1)) {
            return Err(format!("{n} must be 0..{m}"));
        }
        let mut m = PolyMesh::new();
        m.surface = true;
        let l = self.length;
        let rnd = |k: f64| random(k * 7.31 + self.seed * 131.7 + 0.37);
        let bow = |x: f64, y: f64| {
            let t = (x / l).fmax(0.0);
            y + self.bend * l * t * t
        };
        let half = |x: f64| self.shaft * 0.5 * mix(1.0, 0.12, (x / l).clamp(0.0, 1.0).fpowf(0.8));
        // The vanes: roofs of three points across, each lying over the next one towards the quill.
        let rows = 9usize;
        let from = self.quill * l;
        let pitch = (l - from) / self.barbs as f64;
        for (side, w) in [(1.0, self.width[0]), (-1.0, self.width[1])] {
            let gaps: Vec<(f64, f64)> = (0..self.splits).map(|k| {
                let q = (k as f64 + 0.15 + 0.7 * rnd(k as f64 + 40.0 * side)) / self.splits as f64;
                (from + (l - from) * mix(self.down.fmin(0.5) + 0.1, 0.86, q), 0.5 + 0.8 * rnd(k as f64 + 9.0 + 40.0 * side))
            }).collect();
            for i in 0..self.barbs {
                let x0 = from + pitch * i as f64;
                let u = (x0 - from) / (l - from);
                let loose = 1.0 - smooth(self.down * 0.6, self.down * 1.05 + 1e-6, u);
                let r = |k: f64| rnd(i as f64 * 3.7 + k + 500.0 * side) - 0.5;
                let reach = w * (1.0 + 0.03 * r(1.0) + loose * (0.25 + 0.7 * r(2.0)));
                let lean = self.lean * mix(1.0, 0.45 + 0.5 * r(3.0), loose);
                let first = m.verts.len();
                for j in 0..rows {
                    let t = j as f64 / (rows - 1) as f64;
                    let mut x = x0 + lean * w * t.fpowf(1.25) * mix(1.0, 0.7, smooth(0.8, 1.0, u));
                    for &(g, open) in &gaps {
                        let d = x0 - g;
                        x += d.signum() * open * w * 0.13 * t * t * (-d.abs() / (w * 0.35)).fexp() * (1.0 - loose);
                    }
                    x += loose * w * 0.12 * (t * 5.0 + 6.0 * r(4.0)).fsin() * t;
                    let base = half(x0) * 0.7;
                    let y = base + (reach * self.outline((x / l).fmin(1.0)) - base).fmax(pitch * 0.2) * t;
                    // Across the barb: along the shaft at its root, closer together at its end.
                    let wide = pitch * mix(1.25, 0.3, loose) * mix(1.0, mix(0.55, 0.35, loose), t);
                    let lift = self.shaft * (0.10 + 0.05 * r(5.0)) * (1.0 - 0.6 * t);
                    for (o, z) in [(-0.5, 0.0), (0.1, 1.0), (0.5, 0.35)] {
                        // Near the end the barbs crowd together and none passes it.
                        let (px, near) = (x + o * wide, 0.04 * l);
                        let px = if px > l - near { l - near * ((l - near - px) / near).fexp() } else { px };
                        m.add_vert(Vec3::new(px, bow(px, side * y), lift * z + self.shaft * 0.05 * loose * r(6.0)));
                    }
                }
                for j in 0..rows - 1 {
                    for o in 0..2 {
                        let (a, b) = (first + j * 3 + o, first + (j + 1) * 3 + o);
                        let f = if side > 0.0 { smallvec![a, a + 1, b + 1, b] } else { smallvec![a, b, b + 1, a + 1] };
                        m.add_face(f, op_id, Some(if loose > 0.5 { "down" } else if side > 0.0 { "vane_front" } else { "vane_rear" }));
                    }
                }
            }
        }
        // The shaft: half a tube, thinner and flatter to the end.
        let (n, first) = (48usize, m.verts.len());
        for i in 0..=n {
            let x = l * i as f64 / n as f64;
            let h = half(x) * if i == 0 { 0.4 } else { 1.0 };
            for k in 0..5 {
                let a = std::f64::consts::PI * k as f64 / 4.0;
                m.add_vert(Vec3::new(x, bow(x, -a.fcos() * h), a.fsin() * h * 0.9 + self.shaft * 0.02));
            }
        }
        for i in 0..n {
            for k in 0..4 {
                let (a, b) = (first + i * 5 + k, first + (i + 1) * 5 + k);
                m.add_face(smallvec![a, b, b + 1, a + 1], op_id, Some("shaft"));
            }
        }
        Ok(m)
    }
}

/// A place on the row: root, direction, length and width of the feather that stands there.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub root: Vec3,
    pub dir: Vec3,
    /// The side the feather shows upwards: away from the body it lies on.
    pub up: Vec3,
    pub length: f64,
    pub width: f64,
}

/// Where on the sheet a feather lies: u from quill to tip, v from the rear to the front vane.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub u: [f64; 2],
    pub v: [f64; 2],
}

#[derive(Clone, Debug)]
pub struct Row {
    pub keys: Vec<Key>,
    pub count: usize,
    /// Height of the arch across a feather, as a share of its width.
    pub cup: f64,
    /// How far the tip hangs below the line of the quill, as a share of the length.
    pub droop: f64,
    /// Roll about the quill in degrees: positive lifts the front vane.
    pub roll: f64,
    /// Step along `up` from one feather to the next.
    pub stack: f64,
    /// Rows along and columns across a card.
    pub segs: [usize; 2],
    /// Width at the quill and at the tip, as a share of the card.
    pub taper: [f64; 2],
    /// Every feather differs by this share in length and by as many degrees x 20 in direction.
    pub vary: f64,
    pub seed: f64,
    /// Pictures of the upper side, taken in turn, and of the underside (none: one card for both).
    pub cells: Vec<Cell>,
    pub under: Vec<Cell>,
    /// The key bone `k` stands at key `k * (keys - 1) / (bones - 1)`.
    pub bones: usize,
}

/// The cards, and for every point its place on the row: a bone and the share of the next one.
pub struct Cards {
    pub mesh: PolyMesh,
    pub weights: Vec<(usize, f64)>,
}

fn curve(p: [f64; 4], t: f64) -> f64 {
    // Catmull-Rom: through every key, without corners.
    let [a, b, c, d] = p;
    0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t)
}

impl Row {
    fn key(&self, s: f64) -> Key {
        let n = self.keys.len();
        if n == 1 {
            return self.keys[0];
        }
        let x = s.clamp(0.0, 1.0) * (n - 1) as f64;
        let i = (x.floor() as usize).min(n - 2);
        let t = x - i as f64;
        let k = |o: isize| self.keys[(i as isize + o).clamp(0, n as isize - 1) as usize];
        let ks = [k(-1), k(0), k(1), k(2)];
        let f = |g: fn(&Key) -> f64| curve([g(&ks[0]), g(&ks[1]), g(&ks[2]), g(&ks[3])], t);
        Key {
            root: Vec3::new(f(|k| k.root.x), f(|k| k.root.y), f(|k| k.root.z)),
            dir: Vec3::new(f(|k| k.dir.x), f(|k| k.dir.y), f(|k| k.dir.z)),
            up: Vec3::new(f(|k| k.up.x), f(|k| k.up.y), f(|k| k.up.z)),
            length: f(|k| k.length),
            width: f(|k| k.width),
        }
    }

    pub fn cards(&self, op_id: u32) -> Result<Cards, String> {
        if self.keys.is_empty() || self.count == 0 || self.cells.is_empty() {
            return Err("needs a key, a feather and a picture".into());
        }
        if self.keys.iter().any(|k| !(k.length > 0.0 && k.width > 0.0 && k.dir.len() > 1e-9)) {
            return Err("every key needs a direction, a length > 0 and a width > 0".into());
        }
        let (rows, cols) = (self.segs[0], self.segs[1]);
        let mut mesh = PolyMesh::new();
        mesh.surface = true;
        let mut weights = Vec::new();
        for i in 0..self.count {
            let s = if self.count == 1 { 0.5 } else { i as f64 / (self.count - 1) as f64 };
            let k = self.key(s);
            let rnd = |o: f64| (random(i as f64 * 5.13 + o + self.seed * 77.7) - 0.5) * 2.0 * self.vary;
            let length = k.length * (1.0 + rnd(1.0));
            let mut dir = k.dir.normalized();
            let side = dir.cross(k.up);
            if side.len() < 1e-6 {
                return Err("a feather points along up; give another up=".into());
            }
            dir = (dir + side.normalized() * (rnd(2.0) * 0.35)).normalized();
            // The front vane looks to the end of the row: to the tip of the wing.
            let end = |s: f64| { let k = self.key(s); k.root + k.dir.normalized() * k.length };
            let ahead = end(s + 0.02) - end(s - 0.02);
            let left = k.up.cross(dir).normalized();
            let up = dir.cross(left);
            let hand = if left.dot(ahead) < -1e-9 { -1.0 } else { 1.0 };
            let side = left * hand;
            let a = (self.roll + rnd(3.0) * 20.0).to_radians();
            let (side, up) = (side * a.fcos() + up * a.fsin(), up * a.fcos() - side * a.fsin());
            let root = k.root + k.up.normalized() * (self.stack * i as f64);
            let bone = if self.bones > 1 {
                let x = s * (self.bones - 1) as f64;
                let b = (x.floor() as usize).min(self.bones - 2);
                (b, x - b as f64)
            } else {
                (0, 0.0)
            };
            let faces = if self.under.is_empty() { 1 } else { 2 };
            for back in 0..faces {
                let cells = if back == 0 { &self.cells } else { &self.under };
                let c = cells[i % cells.len()];
                let first = mesh.verts.len();
                for r in 0..=rows {
                    let t = r as f64 / rows as f64;
                    let wide = mix(self.taper[0], 1.0, smooth(0.0, 0.35, t)) * mix(1.0, self.taper[1], smooth(0.6, 1.0, t));
                    for q in 0..=cols {
                        let x = (q as f64 / cols as f64 - 0.5) * wide;
                        let arch = self.cup * k.width * (0.25 * wide * wide - x * x) * 4.0 - self.droop * length * t * t;
                        // The two sides of a feather lie a hair apart, or both would be seen at once.
                        mesh.add_vert(root + dir * (length * t) + side * (x * k.width) + up * (arch - 0.01 * k.width * back as f64));
                        weights.push(bone);
                    }
                }
                for r in 0..rows {
                    for q in 0..cols {
                        let at = |r: usize, q: usize| first + r * (cols + 1) + q;
                        let mut v = [(r, q), (r, q + 1), (r + 1, q + 1), (r + 1, q)];
                        if (back == 0) == (hand > 0.0) {
                            v.reverse();
                        }
                        let f = mesh.faces.len();
                        mesh.add_face(smallvec![at(v[0].0, v[0].1), at(v[1].0, v[1].1), at(v[2].0, v[2].1), at(v[3].0, v[3].1)], op_id, Some(if back == 0 { "feather" } else { "feather_under" }));
                        mesh.faces[f].uvs = v.iter().map(|&(r, q)| {
                            let t = r as f64 / rows as f64;
                            let wide = mix(self.taper[0], 1.0, smooth(0.0, 0.35, t)) * mix(1.0, self.taper[1], smooth(0.6, 1.0, t));
                            let x = (q as f64 / cols as f64 - 0.5) * wide + 0.5;
                            [mix(c.u[0], c.u[1], t) as f32, mix(c.v[0], c.v[1], x) as f32]
                        }).collect();
                    }
                }
            }
        }
        mesh.own_uvs = true;
        mesh.attrs.touching = true;
        Ok(Cards { mesh, weights })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Feather {
        Feather { length: 1.0, width: [0.06, 0.12], tip: 0.5, quill: 0.12, down: 0.12, barbs: 90, lean: 1.0, splits: 3, bend: 0.0, shaft: 0.02, seed: 1.0 }
    }

    #[test]
    fn a_feather_keeps_its_length_and_the_width_of_its_vanes() {
        let b = plain().mesh(1).expect("feather").aabb();
        assert!((b.max.x - 1.0).abs() < 1e-9 && b.min.x.abs() < 1e-9, "{b:?}");
        assert!((0.055..0.085).contains(&b.max.y) && (-0.17..-0.11).contains(&b.min.y), "{b:?}");
        for f in [plain(), Feather { tip: 0.0, splits: 0, bend: -0.1, ..plain() }, Feather { tip: 1.0, down: 0.8, barbs: 300, ..plain() }] {
            assert!(crate::invariants::MeshInvariants::compute(&f.mesh(1).expect("feather")).is_valid_surface());
        }
        assert!(Feather { tip: 2.0, ..plain() }.mesh(1).is_err());
    }

    fn row() -> Row {
        let key = |x: f64| Key { root: Vec3::new(x, 0.0, 0.0), dir: Vec3::Y, up: Vec3::Z, length: 1.0 + x, width: 0.3 };
        Row { keys: vec![key(0.0), key(1.0)], count: 5, cup: 0.0, droop: 0.0, roll: 0.0, stack: 0.01, segs: [4, 2], taper: [1.0, 1.0], vary: 0.0, seed: 0.0, cells: vec![Cell { u: [0.0, 0.5], v: [0.25, 0.75] }], under: vec![], bones: 3 }
    }

    #[test]
    fn a_row_runs_from_key_to_key_and_every_feather_is_stiff() {
        let c = row().cards(1).expect("row");
        assert_eq!((c.mesh.verts.len(), c.mesh.faces.len()), (5 * 15, 5 * 8));
        let b = c.mesh.aabb();
        assert!((b.max.y - 2.0).abs() < 1e-9 && (b.max.z - 0.04).abs() < 1e-9, "{b:?}");
        assert!(c.weights.chunks(15).all(|w| w.iter().all(|x| x == &w[0])));
        assert_eq!((c.weights[0], c.weights[2 * 15], c.weights[4 * 15]), ((0, 0.0), (1, 0.0), (1, 1.0)));
        // Upwards, and the tip of the picture at the tip of the feather.
        assert!(c.mesh.face_normal(0).z > 0.99);
        let f = &c.mesh.faces[7];
        let far = f.verts.iter().zip(&f.uvs).max_by(|a, b| c.mesh.verts[*a.0].y.total_cmp(&c.mesh.verts[*b.0].y)).expect("point");
        assert!((far.1[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn every_key_may_look_its_own_way() {
        let mut r = row();
        r.keys[1].up = Vec3::X;
        let c = r.cards(1).expect("row");
        assert!(c.mesh.face_normal(0).z > 0.99 && c.mesh.face_normal(39).x > 0.99);
        let n = c.mesh.face_normal(20);
        assert!((n.x - n.z).abs() < 1e-9 && n.x > 0.7, "{n:?}");
    }

    #[test]
    fn an_underside_faces_down() {
        let c = Row { under: vec![Cell { u: [0.5, 1.0], v: [0.0, 1.0] }], ..row() }.cards(1).expect("row");
        assert_eq!(c.mesh.faces.len(), 80);
        assert!(c.mesh.face_normal(8).z < -0.99 && c.mesh.faces[8].has_tag("feather_under"));
    }
}
