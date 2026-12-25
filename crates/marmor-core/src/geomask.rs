//! Geometry masks for painting: distance to outward and inward edges, occlusion and thickness.
//!
//! Edges come from the angle between faces, so flat triangulation never counts. A rounded edge
//! (bevel) is a run of shallow edges on narrow faces; it counts by its radius: fully when the
//! radius is up to twice the mask width, not at all from eight times.

use crate::bvh::TriBvh;
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use std::collections::HashMap;

/// An edge at least this sharp counts whatever its faces' size.
const SHARP_DEG: f64 = 28.0;
/// Shallower angles are noise.
const FLAT_DEG: f64 = 1.5;

struct Seg {
    a: Vec3,
    b: Vec3,
    /// Mean outward normal of the two faces.
    n: Vec3,
    item: u32,
    convex: bool,
    /// Half the narrower of the two faces.
    half: f64,
    /// Bend radius of a rounded edge, 0 for a sharp one.
    radius: f64,
}

impl Seg {
    /// `(strength 0..1, slack)` for a mask `reach` wide. Points within the slack lie on a face so
    /// narrow that all of it belongs to the edge.
    fn at(&self, reach: f64) -> (f64, f64) {
        if self.radius > 0.0 {
            (1.0 - crate::paint::smoothstep(2.0 * reach, 8.0 * reach, self.radius), self.half.fmin(reach))
        } else {
            // A chamfer or a coarse bevel wears across its whole narrow face.
            (1.0, if self.half < reach { self.half } else { 0.0 })
        }
    }
}

/// Nearest sharp edges, within a fixed reach.
pub struct EdgeField {
    segs: Vec<Seg>,
    grid: HashMap<(i32, i32, i32), Vec<u32>>,
    cell: f64,
    reach: f64,
}

impl EdgeField {
    /// Collect the edges of `items`. `reach`: the largest distance that will be asked for (0: none).
    pub fn build(items: &[&PolyMesh], reach: f64) -> Self {
        let mut field = Self { segs: Vec::new(), grid: HashMap::new(), cell: 1.0, reach };
        if !(reach.is_finite() && reach > 0.0) {
            return field;
        }
        let mut bb = Aabb::empty();
        for (k, m) in items.iter().enumerate() {
            m.verts.iter().for_each(|&p| bb.include(p));
            field.collect(m, k as u32);
        }
        // A finer grid than this would cost more memory than it saves time.
        let widest = bb.size().x.fmax(bb.size().y).fmax(bb.size().z);
        field.cell = reach.fmax(widest / 256.0);
        for i in 0..field.segs.len() {
            field.insert(i);
        }
        field
    }

    fn collect(&mut self, m: &PolyMesh, item: u32) {
        let normals: Vec<Vec3> = (0..m.faces.len()).map(|f| m.face_normal(f)).collect();
        // (face, runs a -> b) of each edge, in face order.
        let mut edges: HashMap<(usize, usize), Vec<(usize, bool)>> = HashMap::with_capacity(m.faces.len() * 2);
        let mut order = Vec::new();
        for (fi, f) in m.faces.iter().enumerate() {
            for i in 0..f.verts.len() {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % f.verts.len()]);
                let e = edges.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    order.push((a.min(b), a.max(b)));
                    Vec::with_capacity(2)
                });
                e.push((fi, a < b));
            }
        }
        for key in order {
            let fs = &edges[&key];
            let (a, b) = (m.verts[key.0], m.verts[key.1]);
            let dir = (b - a).normalized();
            if dir.len_sq() < 0.5 {
                continue;
            }
            let (convex, n, half, radius) = match fs.as_slice() {
                [(f, _)] => (true, normals[*f], 0.0, 0.0),
                [(f, fwd), (g, _)] => {
                    let (n1, n2) = (normals[*f], normals[*g]);
                    let along = if *fwd { dir } else { -dir };
                    let turn = n1.cross(n2).dot(along);
                    let angle = turn.abs().fatan2(n1.dot(n2));
                    if angle < FLAT_DEG.to_radians() {
                        continue;
                    }
                    let width = |f: usize| m.faces[f].verts.iter().fold(0.0f64, |w, &v| w.fmax((m.verts[v] - a).cross(dir).len()));
                    let w = width(*f).fmin(width(*g));
                    (turn > 0.0, (n1 + n2).normalized(), w * 0.5, if angle >= SHARP_DEG.to_radians() { 0.0 } else { w / angle })
                }
                _ => continue,
            };
            let seg = Seg { a, b, n, item, convex, half, radius };
            if seg.at(self.reach).0 > 0.0 {
                self.segs.push(seg);
            }
        }
    }

    fn key(&self, p: Vec3) -> (i32, i32, i32) {
        let k = |v: f64| (v / self.cell).floor() as i32;
        (k(p.x), k(p.y), k(p.z))
    }

    /// File a segment in every cell within reach of it, so a lookup reads one cell.
    fn insert(&mut self, i: usize) {
        let (a, b, r) = (self.segs[i].a, self.segs[i].b, self.reach + self.segs[i].at(self.reach).1);
        let steps = ((b - a).len() / self.cell).ceil().fmax(1.0) as usize;
        for s in 0..steps {
            let (p, q) = (a.lerp(b, s as f64 / steps as f64), a.lerp(b, (s + 1) as f64 / steps as f64));
            let (lo, hi) = (self.key(p.min(q) - Vec3::splat(r)), self.key(p.max(q) + Vec3::splat(r)));
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        let v = self.grid.entry((x, y, z)).or_default();
                        if v.last() != Some(&(i as u32)) && !v.contains(&(i as u32)) {
                            v.push(i as u32);
                        }
                    }
                }
            }
        }
    }

    fn nearest(&self, p: Vec3, n: Vec3, item: u32, reach: f64, convex: bool) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        let Some(list) = self.grid.get(&self.key(p)) else { return best };
        let mut score = f64::INFINITY;
        for &i in list {
            let s = &self.segs[i as usize];
            // An edge on the far side of a thin plate does not wear this side.
            if s.item != item || s.convex != convex || s.n.dot(n) < 0.12 {
                continue;
            }
            // Measured with this mask's own reach: the field may be built for a much wider one.
            let (strength, slack) = s.at(reach);
            if strength <= 0.0 {
                continue;
            }
            let ab = s.b - s.a;
            let t = ((p - s.a).dot(ab) / ab.len_sq().fmax(1e-300)).clamp(0.0, 1.0);
            let d = ((p - s.a - ab * t).len() - slack).fmax(0.0);
            // A weak edge counts as if it were farther away.
            let k = d + (1.0 - strength) * reach;
            if k < score {
                score = k;
                best = (d, strength);
            }
        }
        best
    }

    /// `(distance, strength 0..1)` of the nearest outward edge (infinite beyond reach).
    pub fn convex(&self, p: Vec3, n: Vec3, item: u32, reach: f64) -> (f64, f64) {
        self.nearest(p, n, item, reach, true)
    }

    /// `(distance, strength 0..1)` of the nearest inward edge (infinite beyond reach).
    pub fn concave(&self, p: Vec3, n: Vec3, item: u32, reach: f64) -> (f64, f64) {
        self.nearest(p, n, item, reach, false)
    }

    pub fn len(&self) -> usize {
        self.segs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }
}

/// Two unit vectors across `n`.
pub(crate) fn basis(n: Vec3) -> (Vec3, Vec3) {
    let up = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let t = up.cross(n).normalized();
    (t, n.cross(t))
}

/// Van der Corput radical inverse in base 2.
fn radical(i: u32) -> f64 {
    i.reverse_bits() as f64 / 4_294_967_296.0
}

/// Share of the hemisphere above `p` blocked within `reach` (cosine weighted, near hits count
/// more). `turn` (0..1) rotates the ray pattern so neighbouring texels do not band.
pub fn occlusion(bvh: &TriBvh, p: Vec3, n: Vec3, reach: f64, rays: u32, turn: f64) -> f64 {
    let (t, b) = basis(n);
    let from = p + n * (reach * 1e-4);
    let mut sum = 0.0;
    for i in 0..rays {
        let u = (i as f64 + 0.5) / rays as f64;
        let phi = std::f64::consts::TAU * (radical(i) + turn);
        let (s, c) = phi.fsin_cos();
        let r = u.sqrt();
        let dir = t * (r * c) + b * (r * s) + n * (1.0 - u).fmax(0.0).sqrt();
        if let Some(h) = bvh.raycast(from, dir, None) {
            if h.t < reach {
                let k = 1.0 - h.t / reach;
                sum += k * (2.0 - k);
            }
        }
    }
    sum / rays.max(1) as f64
}

/// [`occlusion`] for a map that must look right around things that lie on the surface. `n` is the
/// shading normal and `ng` the face's own: rays below the face do not count. `None` when most of
/// the view is blocked closer than `gap` or from inside a solid: nobody can see that spot.
#[expect(clippy::too_many_arguments, reason = "a point, two normals and the ray settings")]
pub fn open_sky(bvh: &TriBvh, p: Vec3, n: Vec3, ng: Vec3, reach: f64, gap: f64, rays: u32, turn: f64) -> Option<f64> {
    let (t, b) = basis(n);
    let from = p + ng * (reach * 1e-4);
    let (mut sum, mut count, mut shut) = (0.0, 0u32, 0u32);
    // Every second ray first: when all of them reach the sky, the others would too.
    for i in (0..rays).step_by(2).chain((1..rays).step_by(2)) {
        if i == 1 && count >= 4 && sum == 0.0 {
            return Some(0.0);
        }
        let u = (i as f64 + 0.5) / rays as f64;
        let (s, c) = (std::f64::consts::TAU * (radical(i) + turn)).fsin_cos();
        let r = u.sqrt();
        let dir = t * (r * c) + b * (r * s) + n * (1.0 - u).fmax(0.0).sqrt();
        if dir.dot(ng) <= 1e-6 {
            continue;
        }
        count += 1;
        if let Some(h) = bvh.raycast_range(from, dir, 1e-7, reach, None) {
            shut += u32::from(h.t < gap || h.normal.dot(dir) > 0.0);
            let k = 1.0 - h.t / reach;
            sum += k * (2.0 - k);
        }
    }
    (count > 0 && shut as f64 <= count as f64 * 0.6).then_some(sum / count as f64)
}

/// Mean distance through the material behind `p`, up to `reach`, as a share of `reach`.
pub fn thickness(bvh: &TriBvh, p: Vec3, n: Vec3, reach: f64, rays: u32, turn: f64) -> f64 {
    let (t, b) = basis(n);
    let from = p - n * (reach * 1e-4);
    let mut sum = 0.0;
    for i in 0..rays {
        let u = (i as f64 + 0.5) / rays as f64 * 0.5;
        let (s, c) = (std::f64::consts::TAU * (radical(i) + turn)).fsin_cos();
        let r = u.sqrt();
        let dir = t * (r * c) + b * (r * s) - n * (1.0 - u).sqrt();
        sum += bvh.raycast(from, dir, None).map_or(reach, |h| h.t.fmin(reach));
    }
    sum / (rays.max(1) as f64 * reach.fmax(1e-300))
}

/// How far each vertex stands above the surface averaged over about `reach`, as a fraction of
/// `reach`: positive on ridges, negative in creases. The average is the surface after diffusing its
/// points over that distance; a mesh coarser than `reach` has no relief at that size. The part's
/// own roundness does not count: diffusion lifts an evenly curved surface by an amount that goes
/// with the square of the distance, so a quarter of the lift over twice the distance is taken off.
pub fn relief(m: &PolyMesh, reach: f64) -> Vec<f32> {
    let n = m.verts.len();
    let mut out = vec![0.0f32; n];
    if reach.is_nan() || reach <= 0.0 || n == 0 {
        return out;
    }
    // Neighbours along the edges, each once, in one list.
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(m.faces.len() * 8);
    for f in &m.faces {
        for (i, &a) in f.verts.iter().enumerate() {
            let b = f.verts[(i + 1) % f.verts.len()];
            pairs.push((a as u32, b as u32));
            pairs.push((b as u32, a as u32));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    let mut start = vec![0usize; n + 1];
    pairs.iter().for_each(|p| start[p.0 as usize + 1] += 1);
    (0..n).for_each(|i| start[i + 1] += start[i]);
    let around = |v: usize| pairs[start[v]..start[v + 1]].iter().map(|p| p.1 as usize);
    // Mean square edge length round each vertex: one full step spreads a point that far.
    let spread: Vec<f64> = (0..n).map(|v| around(v).map(|u| (m.verts[u] - m.verts[v]).len_sq()).sum::<f64>() / around(v).count().max(1) as f64).collect();
    let mut sorted: Vec<f64> = spread.iter().copied().filter(|x| *x > 0.0).collect();
    if sorted.is_empty() {
        return out;
    }
    sorted.sort_by(f64::total_cmp);
    let usual = sorted[sorted.len() / 2];
    let steps = (reach * reach / (0.5 * usual)).ceil().clamp(1.0, 256.0);
    let share: Vec<f64> = spread.iter().map(|s| if *s > 0.0 { (reach * reach / (steps * s)).fmin(0.5) } else { 0.0 }).collect();
    let mut p = m.verts.clone();
    let mut next = p.clone();
    let mut near = Vec::new();
    for step in 0..steps as usize * 4 {
        if step == steps as usize {
            near.clone_from(&p);
        }
        for v in 0..n {
            if share[v] > 0.0 {
                let mean = around(v).fold(Vec3::ZERO, |a, u| a + p[u]) / (start[v + 1] - start[v]) as f64;
                next[v] = p[v] + (mean - p[v]) * share[v];
            }
        }
        std::mem::swap(&mut p, &mut next);
    }
    let mut normal = vec![Vec3::ZERO; n];
    for f in &m.faces {
        let c = f.verts.iter().fold(Vec3::ZERO, |a, &v| a + m.verts[v]) / f.verts.len().max(1) as f64;
        let k = f.verts.len();
        let area = (0..k).fold(Vec3::ZERO, |a, i| a + (m.verts[f.verts[i]] - c).cross(m.verts[f.verts[(i + 1) % k]] - c));
        f.verts.iter().for_each(|&v| normal[v] += area);
    }
    for v in 0..n {
        let (at, up) = (m.verts[v], normal[v].normalized());
        let (near, far) = ((at - near[v]).dot(up), (at - p[v]).dot(up));
        out[v] = ((near - far * 0.25) * (4.0 / 3.0) / reach) as f32;
    }
    out
}
