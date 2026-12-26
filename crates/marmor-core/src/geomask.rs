//! Geometry masks for painting: distance to outward and inward edges, occlusion and thickness.
//!
//! Edges come from the angle between faces, so flat triangulation never counts. A rounded edge
//! (bevel) is a run of shallow edges on narrow faces; it counts by its radius: fully when the
//! radius is up to twice the mask width, not at all from eight times.

use crate::bvh::TriBvh;
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::hash::HashMap;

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

/// What a lookup needs of an edge, for one reach.
struct Near {
    a: Vec3,
    ab: Vec3,
    n: Vec3,
    strength: f64,
    slack: f64,
}

/// The edges of one kind for lookups of one reach.
struct Grid {
    reach: f64,
    convex: bool,
    segs: Vec<Near>,
    /// Per grid cell and item ([`Grid::key`]): a run of `list`, the edges within reach of the cell.
    cells: HashMap<u64, (u32, u32)>,
    list: Vec<u32>,
    origin: Vec3,
    cell: f64,
}

/// Nearest sharp edges, for the kinds and reaches named when it is built.
pub struct EdgeField {
    grids: Vec<Grid>,
}

impl EdgeField {
    /// Collect the edges of `items`. `wanted`: every `(reach, convex)` that will be asked for.
    pub fn build(items: &[&PolyMesh], wanted: &[(f64, bool)]) -> Self {
        let mut asked: Vec<(f64, bool)> = wanted.iter().copied().filter(|w| w.0.is_finite() && w.0 > 0.0).collect();
        asked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        asked.dedup();
        let Some(&(widest_reach, _)) = asked.last() else { return Self { grids: Vec::new() } };
        let mut bb = Aabb::empty();
        items.iter().for_each(|m| m.verts.iter().for_each(|&p| bb.include(p)));
        let segs = crate::par::each(items.len(), |k| collect(items[k], k as u32, widest_reach));
        // A finer grid than this would cost more memory than it saves time.
        let widest = bb.size().x.fmax(bb.size().y).fmax(bb.size().z);
        Self { grids: crate::par::each(asked.len(), |i| Grid::build(segs.iter().flatten(), asked[i], bb.min, (2.0 * asked[i].0).fmax(widest / 256.0))) }
    }

    fn nearest(&self, p: Vec3, n: Vec3, item: u32, reach: f64, convex: bool) -> (f64, f64) {
        let grid = self.grids.iter().find(|g| g.reach == reach && g.convex == convex);
        grid.map_or((f64::INFINITY, 0.0), |g| g.nearest(p, n, item))
    }

    /// `(distance, strength 0..1)` of the nearest outward edge (infinite beyond reach). `reach` must
    /// be one that the field was built for.
    pub fn convex(&self, p: Vec3, n: Vec3, item: u32, reach: f64) -> (f64, f64) {
        self.nearest(p, n, item, reach, true)
    }

    /// `(distance, strength 0..1)` of the nearest inward edge (infinite beyond reach).
    pub fn concave(&self, p: Vec3, n: Vec3, item: u32, reach: f64) -> (f64, f64) {
        self.nearest(p, n, item, reach, false)
    }
}

/// The edges of a part that count for masks up to `reach` wide.
fn collect(m: &PolyMesh, item: u32, reach: f64) -> Vec<Seg> {
    let mut segs = Vec::new();
    let normals: Vec<Vec3> = (0..m.faces.len()).map(|f| m.face_normal(f)).collect();
    // (face, runs a -> b) of each edge, in face order.
    let mut edges: HashMap<(usize, usize), Vec<(usize, bool)>> = crate::hash::map_for(m.faces.len() * 2);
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
        if seg.at(reach).0 > 0.0 {
            segs.push(seg);
        }
    }
    segs
}

impl Grid {
    fn build<'a>(all: impl Iterator<Item = &'a Seg>, (reach, convex): (f64, bool), low: Vec3, cell: f64) -> Self {
        // No edge reaches farther than twice `reach` beyond the parts, which is at most a cell.
        let mut g = Grid { reach, convex, segs: Vec::new(), cells: HashMap::default(), list: Vec::new(), origin: low - Vec3::splat(3.0 * cell), cell };
        let mut items = Vec::new();
        for s in all.filter(|s| s.convex == convex) {
            // Measured with this mask's own reach: another one may be much wider.
            let (strength, slack) = s.at(reach);
            if strength > 0.0 {
                g.segs.push(Near { a: s.a, ab: s.b - s.a, n: s.n, strength, slack });
                items.push(s.item);
            }
        }
        // Every edge is filed in all cells within reach of it, so a lookup reads one cell.
        let mut filed: Vec<(u64, u32)> = crate::par::runs(g.segs.len(), 256, |run| {
            let mut out = Vec::new();
            for i in run {
                let s = &g.segs[i];
                let first = out.len();
                let r = Vec3::splat(reach + s.slack);
                let steps = (s.ab.len() / cell).ceil().fmax(1.0) as usize;
                for k in 0..steps {
                    let (p, q) = (s.a + s.ab * (k as f64 / steps as f64), s.a + s.ab * ((k + 1) as f64 / steps as f64));
                    let (lo, hi) = (g.at(p.min(q) - r), g.at(p.max(q) + r));
                    for x in lo[0]..=hi[0] {
                        for y in lo[1]..=hi[1] {
                            for z in lo[2]..=hi[2] {
                                out.extend(Self::key([x, y, z], items[i]).map(|k| (k, i as u32)));
                            }
                        }
                    }
                }
                // Neighbouring steps share cells.
                out[first..].sort_unstable();
                let mut kept = first;
                for j in first..out.len() {
                    if j == first || out[j] != out[kept - 1] {
                        out[kept] = out[j];
                        kept += 1;
                    }
                }
                out.truncate(kept);
            }
            out
        })
        .concat();
        crate::par::sort(&mut filed);
        for run in filed.chunk_by(|a, b| a.0 == b.0) {
            g.cells.insert(run[0].0, (g.list.len() as u32, run.len() as u32));
            g.list.extend(run.iter().map(|e| e.1));
        }
        g
    }

    /// The cell that holds a point.
    fn at(&self, p: Vec3) -> [i64; 3] {
        let q = p - self.origin;
        [q.x, q.y, q.z].map(|v| crate::noise::floor_cell(v / self.cell).1)
    }

    /// A cell and an item in one number; `None` outside the grid.
    fn key(c: [i64; 3], item: u32) -> Option<u64> {
        let fits = c.iter().all(|v| (0..4096).contains(v));
        fits.then(|| (c[0] as u64) << 52 | (c[1] as u64) << 40 | (c[2] as u64) << 28 | u64::from(item & 0x0fff_ffff))
    }

    fn nearest(&self, p: Vec3, n: Vec3, item: u32) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        let Some(&(first, count)) = Self::key(self.at(p), item).and_then(|k| self.cells.get(&k)) else { return best };
        let mut score = f64::INFINITY;
        for &i in &self.list[first as usize..(first + count) as usize] {
            let s = &self.segs[i as usize];
            // An edge on the far side of a thin plate does not wear this side.
            if s.n.dot(n) < 0.12 {
                continue;
            }
            let t = ((p - s.a).dot(s.ab) / s.ab.len_sq().fmax(1e-300)).clamp(0.0, 1.0);
            let d = ((p - s.a - s.ab * t).len() - s.slack).fmax(0.0);
            // A weak edge counts as if it were farther away.
            let k = d + (1.0 - s.strength) * self.reach;
            if d < self.reach && k < score {
                score = k;
                best = (d, s.strength);
            }
        }
        best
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
        if let Some(h) = bvh.raycast_range(from, dir, 1e-7, reach, None) {
            let k = 1.0 - h.t / reach;
            sum += k * (2.0 - k);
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
        sum += bvh.raycast_range(from, dir, 1e-7, reach, None).map_or(reach, |h| h.t);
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
