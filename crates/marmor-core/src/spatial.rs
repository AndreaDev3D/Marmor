//! Spatial constraint & geometric inspection queries for LLM agents:
//! - `clearance(a, b)`: exact 3D minimum surface distance + collision/overlap detection
//! - `section_z(mesh, z)`: exact 2D horizontal cross-section area, perimeter, loop count, and bounds
//! - `align_mesh` & `place_on_mesh`: relational placement eliminating manual offset arithmetic.

use crate::fmath::Fmath;
use crate::hash::HashMap;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::f64::consts::PI;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClearanceReport {
    pub min_distance: f64,
    /// The parts share room. Parts that only touch do not: see `touching`.
    pub intersecting: bool,
    /// The surfaces meet, with no overlap deeper than 1/10,000 of the size of the pair.
    pub touching: bool,
    /// How far the deepest point of one part lies under the surface of the other (to about 5 %);
    /// 0 for parts that share no room.
    pub depth: f64,
    pub closest_a: [f64; 3],
    pub closest_b: [f64; 3],
    pub aabb_gap: [f64; 3],
}

impl ClearanceReport {
    pub fn summary(&self, a_name: &str, b_name: &str) -> String {
        if self.intersecting {
            format!(
                "clearance({a_name}, {b_name}): INTERSECTING depth={:.4} (min_dist=0.0000, aabb_gap=[{:.3},{:.3},{:.3}])",
                self.depth, self.aabb_gap[0], self.aabb_gap[1], self.aabb_gap[2]
            )
        } else if self.touching {
            let [x, y, z] = self.closest_a;
            format!("clearance({a_name}, {b_name}): CONTACT min_dist=0.0000 at=[{x:.3},{y:.3},{z:.3}] (they touch and do not overlap)")
        } else {
            format!(
                "clearance({a_name}, {b_name}): CLEAR min_dist={:.4} closest_a=[{:.3},{:.3},{:.3}] closest_b=[{:.3},{:.3},{:.3}]",
                self.min_distance,
                self.closest_a[0], self.closest_a[1], self.closest_a[2],
                self.closest_b[0], self.closest_b[1], self.closest_b[2],
            )
        }
    }
}

/// Lines a [`clearance_table`] shows.
const MAX_TABLE_ROWS: usize = 40;

/// Many pairs in one table: the overlaps first, the deepest on top, then the pairs that touch, then
/// the gaps, the smallest on top.
pub fn clearance_table(rows: &[(String, String, ClearanceReport)]) -> String {
    let mut order: Vec<&(String, String, ClearanceReport)> = rows.iter().collect();
    order.sort_by(|x, y| y.2.intersecting.cmp(&x.2.intersecting).then(y.2.depth.total_cmp(&x.2.depth)).then(y.2.touching.cmp(&x.2.touching)).then(x.2.min_distance.total_cmp(&y.2.min_distance)));
    let count = |f: fn(&ClearanceReport) -> bool| rows.iter().filter(|r| f(&r.2)).count();
    let (inside, touch) = (count(|r| r.intersecting), count(|r| r.touching));
    let mut text = format!("clearance of {} pairs: {inside} INTERSECTING, {touch} CONTACT, {} CLEAR", rows.len(), rows.len() - inside - touch);
    for (a, b, r) in order.iter().take(MAX_TABLE_ROWS) {
        text += &match (r.intersecting, r.touching) {
            (true, _) => format!("\n  {a} - {b}: INTERSECTING depth={:.4}", r.depth),
            (_, true) => format!("\n  {a} - {b}: CONTACT"),
            _ => format!("\n  {a} - {b}: {:.4}", r.min_distance),
        };
    }
    if let Some((_, _, next)) = order.get(MAX_TABLE_ROWS) {
        let kind = if next.intersecting { "less deep".into() } else if next.touching { "that touch or are farther apart".into() } else { format!("{:.4} or more apart", next.min_distance) };
        text += &format!("\n  +{} pairs {kind}", order.len() - MAX_TABLE_ROWS);
    }
    text
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectionReport {
    pub z: f64,
    pub area: f64,
    pub perimeter: f64,
    pub loops: usize,
    pub bbox_min: [f64; 2],
    pub bbox_max: [f64; 2],
    pub size: [f64; 2],
}

impl SectionReport {
    pub fn summary(&self, name: &str) -> String {
        format!(
            "section({name}, z={:.3}): loops={} area={:.4} perim={:.4} xy=[{:.3},{:.3}]..[{:.3},{:.3}] size=[{:.3},{:.3}]",
            self.z,
            self.loops,
            self.area,
            self.perimeter,
            self.bbox_min[0], self.bbox_min[1],
            self.bbox_max[0], self.bbox_max[1],
            self.size[0], self.size[1],
        )
    }
}

struct FastTri {
    v: [Vec3; 3],
    aabb: Aabb,
}

impl FastTri {
    fn new(v: [Vec3; 3]) -> Self {
        Self { v, aabb: Aabb { min: v[0].min(v[1]).min(v[2]), max: v[0].max(v[1]).max(v[2]) } }
    }
}

/// Unit normals, `None` for a triangle without area.
fn normals_of(tris: &[FastTri]) -> Vec<Option<Vec3>> {
    tris.iter()
        .map(|t| {
            let n = (t.v[1] - t.v[0]).cross(t.v[2] - t.v[0]);
            let l = n.len();
            (l > 1e-14).then(|| n * (1.0 / l))
        })
        .collect()
}

fn mesh_tris(m: &PolyMesh) -> Vec<FastTri> {
    let mut out = Vec::with_capacity(m.faces.len() * 2);
    for fi in 0..m.faces.len() {
        for [a, b, c] in m.triangulate_face(fi) {
            out.push(FastTri::new([m.verts[a], m.verts[b], m.verts[c]]));
        }
    }
    out
}

#[inline]
fn aabb_dist_sq(a: &Aabb, b: &Aabb) -> f64 {
    let dx = (a.min.x - b.max.x).fmax(b.min.x - a.max.x).fmax(0.0);
    let dy = (a.min.y - b.max.y).fmax(b.min.y - a.max.y).fmax(0.0);
    let dz = (a.min.z - b.max.z).fmax(b.min.z - a.max.z).fmax(0.0);
    dx * dx + dy * dy + dz * dz
}

/// Closest point on triangle `(a, b, c)` to point `p` (Ericson, Real-Time Collision Detection).
#[inline]
pub(crate) fn closest_pt_on_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

/// Closest pair of points between segments `(p1, q1)` and `(p2, q2)`.
#[inline]
fn closest_pts_seg_seg(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.len_sq();
    let e = d2.len_sq();
    let f = d2.dot(r);
    let (s, t) = if a <= 1e-14 && e <= 1e-14 {
        (0.0, 0.0)
    } else if a <= 1e-14 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-14 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom.abs() > 1e-14 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    (p1 + d1 * s, p2 + d2 * t)
}

/// A transverse segment can pierce the interior of a face with every vertex
/// and edge pair still a positive distance apart. Coplanar contact is already
/// covered by the vertex/face and edge/edge distance tests below.
fn piercing_point(edges: &[Vec3; 3], face: &[Vec3; 3]) -> Option<Vec3> {
    let normal = (face[1] - face[0]).cross(face[2] - face[0]);
    let heights = edges.map(|p| (p - face[0]).dot(normal));
    for i in 0..3 {
        let j = (i + 1) % 3;
        let (a, b) = (heights[i], heights[j]);
        if a == b || a.fmin(b) > 0.0 || a.fmax(b) < 0.0 {
            continue;
        }
        let p = edges[i].lerp(edges[j], a / (a - b));
        let inside = (0..3).all(|k| {
            let edge = face[(k + 1) % 3] - face[k];
            edge.cross(p - face[k]).dot(normal) >= 0.0
        });
        if inside {
            return Some(p);
        }
    }
    None
}

#[inline]
fn tri_tri_closest(t1: &[Vec3; 3], t2: &[Vec3; 3]) -> (f64, Vec3, Vec3) {
    let mut best_d2 = f64::INFINITY;
    let mut best_a = t1[0];
    let mut best_b = t2[0];

    // Vertex-to-triangle checks (6)
    for &p in t1 {
        let q = closest_pt_on_tri(p, t2[0], t2[1], t2[2]);
        let d2 = (p - q).len_sq();
        if d2 < best_d2 {
            best_d2 = d2;
            best_a = p;
            best_b = q;
        }
    }
    for &q in t2 {
        let p = closest_pt_on_tri(q, t1[0], t1[1], t1[2]);
        let d2 = (p - q).len_sq();
        if d2 < best_d2 {
            best_d2 = d2;
            best_a = p;
            best_b = q;
        }
    }
    // Edge-to-edge checks (9)
    for i in 0..3 {
        let a0 = t1[i];
        let a1 = t1[(i + 1) % 3];
        for j in 0..3 {
            let b0 = t2[j];
            let b1 = t2[(j + 1) % 3];
            let (p, q) = closest_pts_seg_seg(a0, a1, b0, b1);
            let d2 = (p - q).len_sq();
            if d2 < best_d2 {
                best_d2 = d2;
                best_a = p;
                best_b = q;
            }
        }
    }
    (best_d2, best_a, best_b)
}

/// How much of the view from `p` a triangle covers, negative when seen from behind.
fn solid_angle(t: &FastTri, p: Vec3) -> f64 {
    let a = t.v[0] - p;
    let b = t.v[1] - p;
    let c = t.v[2] - p;
    let la = a.len();
    let lb = b.len();
    let lc = c.len();
    let det = a.dot(b.cross(c));
    let denom = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    2.0 * det.fatan2(denom)
}

/// A mesh with everything a comparison with another one needs, made once: a body that lies near
/// hundreds of small parts is prepared one time, not hundreds of times.
pub(crate) struct Prepared<'a> {
    pub mesh: &'a PolyMesh,
    pub bb: Aabb,
    tris: Vec<FastTri>,
    bvh: SpatialBvh,
    winding: Vec<Dipole>,
    /// Unit normal of each triangle, `None` for one without area.
    normals: Vec<Option<Vec3>>,
    /// A vertex of every connected piece.
    seeds: Vec<Vec3>,
}

impl<'a> Prepared<'a> {
    pub fn new(mesh: &'a PolyMesh) -> Self {
        let tris = mesh_tris(mesh);
        let bvh = SpatialBvh::build(&tris);
        Self { mesh, bb: mesh.aabb(), winding: bvh.dipoles(&tris), bvh, normals: normals_of(&tris), seeds: component_seeds(mesh), tris }
    }

    /// The number of triangles.
    pub fn size(&self) -> usize {
        self.tris.len()
    }

    /// The part turned or shifted as a whole. Its triangles stay side by side, so the tree stays and
    /// only its boxes are measured again; `mesh` stays the one before the move.
    pub fn moved(&self, to: impl Fn(Vec3) -> Vec3) -> Self {
        let tris: Vec<FastTri> = self.tris.iter().map(|t| FastTri::new(t.v.map(&to))).collect();
        let mut bvh = self.bvh.clone();
        bvh.fit(&tris);
        let mut bb = Aabb::empty();
        self.mesh.verts.iter().for_each(|&p| bb.include(to(p)));
        Self { mesh: self.mesh, bb, winding: bvh.dipoles(&tris), bvh, normals: normals_of(&tris), seeds: self.seeds.iter().map(|&p| to(p)).collect(), tris }
    }

    /// Is the point inside, by how much of the view from it the surface fills?
    fn contains(&self, p: Vec3) -> bool {
        let mut sum = 0.0;
        let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
        if !self.bvh.nodes.is_empty() {
            stack.push(0);
        }
        while let Some(ni) = stack.pop() {
            let (node, far) = (&self.bvh.nodes[ni as usize], &self.winding[ni as usize]);
            let d = far.center - p;
            let l2 = d.len_sq();
            if l2 > far.reach_sq {
                sum += far.area.dot(d) / (l2 * l2.sqrt());
            } else if node.count > 0 {
                let s = node.left as usize;
                sum += self.bvh.indices[s..s + node.count as usize].iter().map(|&i| solid_angle(&self.tris[i as usize], p)).sum::<f64>();
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        (sum / (4.0 * PI)).abs() > 0.5
    }

    /// With disjoint surfaces, one point of each connected piece answers for all of it.
    fn holds_a_piece_of(&self, other: &Prepared) -> bool {
        other.seeds.iter().any(|&p| self.bb.overlaps(&Aabb { min: p, max: p }, 0.0) && self.contains(p))
    }

    /// Raises `best` to the depth of the point of `probe`'s surface that lies deepest under the
    /// surface of this solid.
    ///
    /// The depth of a point changes by no more than the way it moves, so a triangle whose middle
    /// lies `d` deep holds nothing deeper than `d` plus its reach: only triangles that can still
    /// beat the best are cut in four and looked at again.
    fn deepest(&self, probe: &Prepared, best: &mut f64) {
        const LOOKS: usize = 1000;
        // Nothing in the box lies deeper than its distance from the sides of the box.
        let by_box = |v: &[Vec3; 3]| {
            let most = |f: fn(Vec3) -> f64| {
                let (lo, hi) = (f(self.bb.min), f(self.bb.max));
                let far = |d: [f64; 3]| d[0].fmax(d[1]).fmax(d[2]);
                far(v.map(|p| f(p) - lo)).fmin(far(v.map(|p| hi - f(p))))
            };
            most(|p| p.x).fmin(most(|p| p.y)).fmin(most(|p| p.z))
        };
        let least = 1e-5 * self.bb.size().len().fmin(probe.bb.size().len());
        let mut patches: Vec<(f64, [Vec3; 3])> = probe.tris.iter().map(|t| (by_box(&t.v), t.v)).collect();
        let mut looks = 0;
        while !patches.is_empty() {
            patches.retain(|p| p.0 > *best * 1.05 + least);
            patches.sort_by(|x, y| y.0.total_cmp(&x.0));
            let mut next = Vec::new();
            for (most, v) in patches {
                if most <= *best * 1.05 + least {
                    break;
                }
                if looks == LOOKS {
                    return;
                }
                looks += 1;
                let middle = (v[0] + v[1] + v[2]) * (1.0 / 3.0);
                let d = self.bvh.distance_sq(&self.tris, middle).sqrt();
                let depth = if self.contains(middle) { d } else { -d };
                *best = best.fmax(depth);
                let [ab, bc, ca] = [(v[0] + v[1]) * 0.5, (v[1] + v[2]) * 0.5, (v[2] + v[0]) * 0.5];
                for part in [[v[0], ab, ca], [ab, v[1], bc], [ca, bc, v[2]], [ab, bc, ca]] {
                    let reach = part.iter().fold(0.0f64, |r, p| r.fmax((*p - middle).len()));
                    next.push((by_box(&part).fmin(depth + reach), part));
                }
            }
            patches = next;
        }
    }
}

/// What a branch of the tree looks like from afar: its triangles as one patch (Barill and others,
/// "Fast Winding Numbers for Soups and Clouds"). Around a closed solid the exact sum is a whole
/// number and the patches are off by a few hundredths, so the answer inside or outside is the same.
struct Dipole {
    /// Sum of the triangles' areas along their normals.
    area: Vec3,
    center: Vec3,
    /// Squared distance from which the patch may stand for its triangles.
    reach_sq: f64,
}

#[derive(Clone)]
struct SpatialBvhNode {
    aabb: Aabb,
    left: u32,
    right: u32,
    count: u32,
}

/// Compact flat binary AABB-BVH for O(log N) closest-surface, point-distance, and overlap queries.
#[derive(Clone)]
struct SpatialBvh {
    nodes: Vec<SpatialBvhNode>,
    indices: Vec<u32>,
}

impl SpatialBvh {
    fn build(tris: &[FastTri]) -> Self {
        let n = tris.len();
        if n == 0 {
            return Self {
                nodes: Vec::new(),
                indices: Vec::new(),
            };
        }
        let mut indices: Vec<u32> = (0..n as u32).collect();
        let mut nodes = Vec::with_capacity(n / 2 + 2);
        Self::build_rec(tris, &mut indices, &mut nodes, 0, n);
        Self { nodes, indices }
    }

    fn build_rec(
        tris: &[FastTri],
        indices: &mut [u32],
        nodes: &mut Vec<SpatialBvhNode>,
        start: usize,
        end: usize,
    ) -> u32 {
        let mut aabb = Aabb::empty();
        let mut cmin = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut cmax = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &idx in &indices[start..end] {
            let t = &tris[idx as usize];
            aabb.min = aabb.min.min(t.aabb.min);
            aabb.max = aabb.max.max(t.aabb.max);
            let c = (t.aabb.min + t.aabb.max) * 0.5;
            cmin = cmin.min(c);
            cmax = cmax.max(c);
        }
        let count = end - start;
        let node_idx = nodes.len() as u32;
        nodes.push(SpatialBvhNode {
            aabb,
            left: start as u32,
            right: 0,
            count: count as u32,
        });
        if count <= 8 {
            return node_idx;
        }
        let ext = cmax - cmin;
        let axis = if ext.x >= ext.y && ext.x >= ext.z {
            0
        } else if ext.y >= ext.z {
            1
        } else {
            2
        };
        let mid = start + count / 2;
        indices[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            let ta = &tris[a as usize].aabb;
            let tb = &tris[b as usize].aabb;
            let (va, vb) = match axis {
                0 => (ta.min.x + ta.max.x, tb.min.x + tb.max.x),
                1 => (ta.min.y + ta.max.y, tb.min.y + tb.max.y),
                _ => (ta.min.z + ta.max.z, tb.min.z + tb.max.z),
            };
            va.total_cmp(&vb).then_with(|| a.cmp(&b))
        });
        let left = Self::build_rec(tris, indices, nodes, start, mid);
        let right = Self::build_rec(tris, indices, nodes, mid, end);
        nodes[node_idx as usize].left = left;
        nodes[node_idx as usize].right = right;
        nodes[node_idx as usize].count = 0;
        node_idx
    }

    /// Measure the boxes of the tree again after its triangles have moved.
    fn fit(&mut self, tris: &[FastTri]) {
        // Children come after their parent.
        for k in (0..self.nodes.len()).rev() {
            let (n, mut b) = (&self.nodes[k], Aabb::empty());
            if n.count > 0 {
                let s = n.left as usize;
                self.indices[s..s + n.count as usize].iter().map(|&i| &tris[i as usize].aabb).for_each(|t| (b.min, b.max) = (b.min.min(t.min), b.max.max(t.max)));
            } else {
                [n.left, n.right].map(|c| &self.nodes[c as usize].aabb).iter().for_each(|t| (b.min, b.max) = (b.min.min(t.min), b.max.max(t.max)));
            }
            self.nodes[k].aabb = b;
        }
    }

    /// Branch-and-bound closest triangle search against `ta`, updating `best` in place.
    /// Returns `true` if exact contact (`d2 == 0.0`) is found.
    fn closest_to_tri(&self, tris_b: &[FastTri], ta: &FastTri, best: &mut (f64, Vec3, Vec3)) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let root_d2 = aabb_dist_sq(&ta.aabb, &self.nodes[0].aabb);
        if root_d2 >= best.0 {
            return false;
        }
        let mut stack: SmallVec<[(u32, f64); 64]> = SmallVec::new();
        stack.push((0, root_d2));
        while let Some((ni, node_d2)) = stack.pop() {
            if node_d2 >= best.0 {
                continue;
            }
            let node = &self.nodes[ni as usize];
            if node.count > 0 {
                let s = node.left as usize;
                let e = s + node.count as usize;
                for &bi in &self.indices[s..e] {
                    let tb = &tris_b[bi as usize];
                    let lb = aabb_dist_sq(&ta.aabb, &tb.aabb);
                    if lb >= best.0 {
                        continue;
                    }
                    if lb == 0.0 {
                        if let Some(p) = piercing_point(&ta.v, &tb.v).or_else(|| piercing_point(&tb.v, &ta.v)) {
                            *best = (0.0, p, p);
                            return true;
                        }
                    }
                    let cand = tri_tri_closest(&ta.v, &tb.v);
                    if cand.0 < best.0 {
                        *best = cand;
                        if best.0 == 0.0 {
                            return true;
                        }
                    }
                }
            } else {
                let dl = aabb_dist_sq(&ta.aabb, &self.nodes[node.left as usize].aabb);
                let dr = aabb_dist_sq(&ta.aabb, &self.nodes[node.right as usize].aabb);
                // Push farther child first so closer child pops first and tightens `best.0` immediately.
                if dl <= dr {
                    if dr < best.0 {
                        stack.push((node.right, dr));
                    }
                    if dl < best.0 {
                        stack.push((node.left, dl));
                    }
                } else {
                    if dl < best.0 {
                        stack.push((node.left, dl));
                    }
                    if dr < best.0 {
                        stack.push((node.right, dr));
                    }
                }
            }
        }
        false
    }

    /// One [`Dipole`] per node.
    fn dipoles(&self, tris: &[FastTri]) -> Vec<Dipole> {
        const FAR: f64 = 3.0;
        // Children come after their parent: from the back, both are ready when the parent is summed.
        let mut sums = vec![(Vec3::ZERO, Vec3::ZERO, 0.0f64); self.nodes.len()];
        for k in (0..self.nodes.len()).rev() {
            let n = &self.nodes[k];
            let mut s = (Vec3::ZERO, Vec3::ZERO, 0.0);
            if n.count > 0 {
                for &i in &self.indices[n.left as usize..(n.left + n.count) as usize] {
                    let v = &tris[i as usize].v;
                    let area = (v[1] - v[0]).cross(v[2] - v[0]) * 0.5;
                    let size = area.len();
                    s = (s.0 + area, s.1 + (v[0] + v[1] + v[2]) * (size / 3.0), s.2 + size);
                }
            } else {
                for c in [n.left, n.right] {
                    let c = &sums[c as usize];
                    s = (s.0 + c.0, s.1 + c.1, s.2 + c.2);
                }
            }
            sums[k] = s;
        }
        self.nodes
            .iter()
            .zip(sums)
            .map(|(n, (area, at, size))| {
                let center = if size > 0.0 { at * (1.0 / size) } else { (n.aabb.min + n.aabb.max) * 0.5 };
                let corner = (n.aabb.max - center).max(center - n.aabb.min);
                Dipole { area, center, reach_sq: FAR * FAR * corner.len_sq() }
            })
            .collect()
    }

    fn query_overlap(&self, q: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        if self.nodes.is_empty() || aabb_dist_sq(q, &self.nodes[0].aabb) > 0.0 {
            return;
        }
        let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
        stack.push(0);
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if aabb_dist_sq(q, &node.aabb) > 0.0 {
                continue;
            }
            if node.count > 0 {
                let s = node.left as usize;
                let e = s + node.count as usize;
                out.extend_from_slice(&self.indices[s..e]);
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
    }

    /// Squared distance from a point to the closest triangle.
    fn distance_sq(&self, tris: &[FastTri], p: Vec3) -> f64 {
        self.nearest(tris, p).0
    }

    /// The closest triangle to a point: its squared distance, its number and the place on it.
    fn nearest(&self, tris: &[FastTri], p: Vec3) -> (f64, usize, Vec3) {
        let point = Aabb { min: p, max: p };
        let mut best = (f64::INFINITY, 0, Vec3::ZERO);
        let mut stack: SmallVec<[(u32, f64); 64]> = SmallVec::new();
        if let Some(root) = self.nodes.first() {
            stack.push((0, aabb_dist_sq(&point, &root.aabb)));
        }
        while let Some((ni, d2)) = stack.pop() {
            if d2 >= best.0 {
                continue;
            }
            let node = &self.nodes[ni as usize];
            if node.count > 0 {
                let s = node.left as usize;
                for &i in &self.indices[s..s + node.count as usize] {
                    let t = &tris[i as usize];
                    if aabb_dist_sq(&point, &t.aabb) < best.0 {
                        let on = closest_pt_on_tri(p, t.v[0], t.v[1], t.v[2]);
                        let d2 = (on - p).len_sq();
                        if d2 < best.0 {
                            best = (d2, i as usize, on);
                        }
                    }
                }
            } else {
                let [l, r] = [node.left, node.right].map(|k| (k, aabb_dist_sq(&point, &self.nodes[k as usize].aabb)));
                // The nearer branch is looked at first.
                stack.extend(if l.1 <= r.1 { [r, l] } else { [l, r] });
            }
        }
        best
    }

    /// Returns `true` if point `p` is within `<= max_d2` squared distance of any triangle in `tris`.
    fn point_within_dist_sq(&self, tris: &[FastTri], p: Vec3, max_d2: f64) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let pbb = Aabb { min: p, max: p };
        if aabb_dist_sq(&pbb, &self.nodes[0].aabb) > max_d2 {
            return false;
        }
        let mut stack: SmallVec<[u32; 64]> = SmallVec::new();
        stack.push(0);
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if aabb_dist_sq(&pbb, &node.aabb) > max_d2 {
                continue;
            }
            if node.count > 0 {
                let s = node.left as usize;
                let e = s + node.count as usize;
                for &ti in &self.indices[s..e] {
                    let t = &tris[ti as usize];
                    if aabb_dist_sq(&pbb, &t.aabb) > max_d2 {
                        continue;
                    }
                    let q = closest_pt_on_tri(p, t.v[0], t.v[1], t.v[2]);
                    if (p - q).len_sq() <= max_d2 {
                        return true;
                    }
                }
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        false
    }
}

fn closest_surfaces_with_bvh(
    a: &[FastTri],
    b: &[FastTri],
    bvh_b: Option<&SpatialBvh>,
    bounds_b: &Aabb,
) -> (f64, Vec3, Vec3) {
    if a.is_empty() || b.is_empty() {
        return (f64::INFINITY, Vec3::ZERO, Vec3::ZERO);
    }
    if let Some(bvh) = bvh_b {
        // Order triangles of `a` by lower-bound distance to `bounds_b` so the tightest bound is found immediately.
        let mut order: Vec<(f64, u32)> = Vec::with_capacity(a.len());
        for (i, ta) in a.iter().enumerate() {
            order.push((aabb_dist_sq(&ta.aabb, bounds_b), i as u32));
        }
        order.sort_unstable_by(|x, y| x.0.total_cmp(&y.0));
        let mut best = (f64::INFINITY, Vec3::ZERO, Vec3::ZERO);
        for &(lb, ai) in &order {
            if lb >= best.0 {
                break;
            }
            if bvh.closest_to_tri(b, &a[ai as usize], &mut best) {
                return best;
            }
        }
        return best;
    }
    let mut best = (f64::INFINITY, Vec3::ZERO, Vec3::ZERO);
    for ta in a {
        if aabb_dist_sq(&ta.aabb, bounds_b) >= best.0 {
            continue;
        }
        for tb in b {
            let lower_bound = aabb_dist_sq(&ta.aabb, &tb.aabb);
            if lower_bound >= best.0 {
                continue;
            }
            if lower_bound == 0.0 {
                if let Some(p) = piercing_point(&ta.v, &tb.v).or_else(|| piercing_point(&tb.v, &ta.v)) {
                    return (0.0, p, p);
                }
            }
            let candidate = tri_tri_closest(&ta.v, &tb.v);
            if candidate.0 < best.0 {
                best = candidate;
                if best.0 == 0.0 {
                    return best;
                }
            }
        }
    }
    best
}

fn closest_surfaces(a: &[FastTri], b: &[FastTri], bounds_b: &Aabb) -> (f64, Vec3, Vec3) {
    if b.len() > 24 && a.len() > 8 {
        let bvh_b = SpatialBvh::build(b);
        closest_surfaces_with_bvh(a, b, Some(&bvh_b), bounds_b)
    } else {
        closest_surfaces_with_bvh(a, b, None, bounds_b)
    }
}

/// A vertex of every connected piece of the mesh.
fn component_seeds(mesh: &PolyMesh) -> Vec<Vec3> {
    use crate::invariants::{dsu_find, dsu_union};
    let mut parents: Vec<u32> = (0..mesh.verts.len() as u32).collect();
    for face in &mesh.faces {
        for pair in face.verts.windows(2) {
            dsu_union(&mut parents, pair[0] as u32, pair[1] as u32);
        }
    }
    let mut checked = vec![false; parents.len()];
    let mut seeds = Vec::new();
    for face in &mesh.faces {
        let Some(&vertex) = face.verts.first() else { continue };
        let id = dsu_find(&mut parents, vertex as u32) as usize;
        if !std::mem::replace(&mut checked[id], true) {
            seeds.push(mesh.verts[vertex]);
        }
    }
    seeds
}

/// How deep two parts reach into each other: how far the deepest point of one lies under the surface
/// of the other, to about 5 %.
pub(crate) fn overlap_depth(a: &Prepared, b: &Prepared) -> f64 {
    overlap_deeper_than(a, b, 0.0)
}

/// [`overlap_depth`], which is asked only whether it is more than `floor`: `floor` when it is not.
fn overlap_deeper_than(a: &Prepared, b: &Prepared, floor: f64) -> f64 {
    let mut best = floor;
    for (solid, probe) in [(b, a), (a, b)] {
        if !solid.mesh.surface {
            solid.deepest(probe, &mut best);
        }
    }
    // Of two copies in the same place neither has a face under the other's: the room they share counts.
    if !(a.mesh.surface || b.mesh.surface) {
        let middle = (a.bb.min.max(b.bb.min) + a.bb.max.min(b.bb.max)) * 0.5;
        if a.contains(middle) && b.contains(middle) {
            best = best.fmax(a.bvh.distance_sq(&a.tris, middle).fmin(b.bvh.distance_sq(&b.tris, middle)).sqrt());
        }
    }
    best
}

/// Minimum surface distance with contact and solid containment detection.
pub fn clearance(a: &PolyMesh, b: &PolyMesh) -> ClearanceReport {
    clearance_prepared(&Prepared::new(a), &Prepared::new(b))
}

/// [`clearance`] for many pairs of a list of parts.
pub fn clearances(parts: &[&PolyMesh], pairs: &[(usize, usize)]) -> Vec<ClearanceReport> {
    let ready = crate::par::each(parts.len(), |i| Prepared::new(parts[i]));
    crate::par::each(pairs.len(), |k| clearance_prepared(&ready[pairs[k].0], &ready[pairs[k].1]))
}

pub(crate) fn clearance_prepared(a: &Prepared, b: &Prepared) -> ClearanceReport {
    let (bba, bbb) = (a.bb, b.bb);
    let gap = [
        (bba.min.x - bbb.max.x).fmax(bbb.min.x - bba.max.x),
        (bba.min.y - bbb.max.y).fmax(bbb.min.y - bba.max.y),
        (bba.min.z - bbb.max.z).fmax(bbb.min.z - bba.max.z),
    ];
    let tree = (b.tris.len() > 24 && a.tris.len() > 8).then_some(&b.bvh);
    let (d2, pa, pb) = closest_surfaces_with_bvh(&a.tris, &b.tris, tree, &bbb);
    let scale = bba.size().len().fmax(bbb.size().len()).fmax(1e-12);
    let contact_eps = (1e-5 * scale).fmin(1e-5);
    let contact_eps2 = contact_eps * contact_eps;
    let meet = d2 < contact_eps2;
    let intersecting = if meet {
        share_room(a, b)
    } else {
        d2.is_finite() && bba.overlaps(&bbb, 0.0) && (b.holds_a_piece_of(a) || a.holds_a_piece_of(b))
    };
    ClearanceReport {
        min_distance: if intersecting || meet { 0.0 } else { d2.sqrt() },
        intersecting,
        touching: meet && !intersecting,
        depth: if intersecting { overlap_depth(a, b) } else { 0.0 },
        closest_a: pa.to_array(),
        closest_b: pb.to_array(),
        aabb_gap: gap,
    }
}

/// The gap between two parts and the two points where it is smallest; 0 when one holds a piece of
/// the other.
pub(crate) fn gap_between(a: &Prepared, b: &Prepared) -> (f64, Vec3, Vec3) {
    let tree = (b.tris.len() > 24 && a.tris.len() > 8).then_some(&b.bvh);
    let (d2, pa, pb) = closest_surfaces_with_bvh(&a.tris, &b.tris, tree, &b.bb);
    let holds = |x: &Prepared, y: &Prepared| !x.mesh.surface && x.holds_a_piece_of(y);
    let inside = d2 > 0.0 && a.bb.overlaps(&b.bb, 0.0) && (holds(a, b) || holds(b, a));
    (if inside { 0.0 } else { d2.sqrt() }, pa, pb)
}

/// Closest distance between the faces of two meshes (no inside/outside test, so it suits open
/// surfaces; `0` when the faces touch or cross).
pub fn face_distance(a: &PolyMesh, b: &PolyMesh) -> f64 {
    let tris_a = mesh_tris(a);
    let tris_b = mesh_tris(b);
    closest_surfaces(&tris_a, &tris_b, &b.aabb()).0.sqrt()
}

/// Pairwise assembly contact classification for Layer A deterministic critique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContactKind {
    Intersecting,
    FlushContact,
    NearGap,
    Disjoint,
}

impl ContactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intersecting => "INTERSECTING",
            Self::FlushContact => "CONTACT",
            Self::NearGap => "NEAR_GAP",
            Self::Disjoint => "DISJOINT",
        }
    }
}

/// Pairwise contact entry between two named parts in a scene.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartContact {
    pub a: String,
    pub b: String,
    pub kind: ContactKind,
    pub min_distance: f64,
    /// How deep they reach into each other (see [`ClearanceReport::depth`]).
    #[serde(default)]
    pub depth: f64,
}

/// Returns an inward-side witness point along an edge of `edges` if that edge strictly pierces
/// the interior of `face` (rejecting coplanar or boundary-edge grazes such as a flush pin in a bore).
fn strict_piercing_witness(edges: &[Vec3; 3], face: &[Vec3; 3], eps: f64, nudge: f64) -> Option<Vec3> {
    let normal = (face[1] - face[0]).cross(face[2] - face[0]);
    let nlen = normal.len();
    if nlen < 1e-14 {
        return None;
    }
    let n_hat = normal * (1.0 / nlen);
    let heights = edges.map(|p| (p - face[0]).dot(n_hat));
    for i in 0..3 {
        let j = (i + 1) % 3;
        let (a, b) = (heights[i], heights[j]);
        if a.fmin(b) > -eps || a.fmax(b) < eps {
            continue;
        }
        let p = edges[i].lerp(edges[j], a / (a - b));
        let strictly_inside = (0..3).all(|k| {
            let e = face[(k + 1) % 3] - face[k];
            let elen = e.len();
            elen > 1e-14 && e.cross(p - face[k]).dot(n_hat) > eps * elen
        });
        if strictly_inside {
            // Step from `p` along the piercing segment into the inward (-n_hat) half-space of `face`.
            let inward_end = if a < 0.0 { edges[i] } else { edges[j] };
            let dir = inward_end - p;
            let dlen = dir.len();
            if dlen > 1e-12 {
                let step = nudge.fmin(0.5 * dlen);
                return Some(p + dir * (step / dlen));
            }
        }
    }
    None
}

/// What [`has_deep_penetration`] found between two parts.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Penetration {
    None,
    Deep,
    /// No point inside both parts, but a face of one part (`true`: of `a`) stepped inward by the
    /// probe depth left that part and landed inside the other: that part is a sliver thinner
    /// than the step where it lies against the other (a cut leaving a wedge of a few hundredths
    /// of a millimetre). Point: the face's centroid.
    Thin(Vec3, bool),
}

fn has_deep_penetration(a: &Prepared, b: &Prepared, scale: f64) -> Penetration {
    let eps = (1e-4 * scale).fmax(1e-9);
    let nudge = (2e-4 * scale).fmax(1e-7);
    let min_clear_sq = (eps * 0.25) * (eps * 0.25);
    let is_strictly_inside = |p: Vec3, dst: &Prepared| -> bool {
        dst.bb.overlaps(&Aabb { min: p, max: p }, 0.0) && dst.contains(p) && !dst.bvh.point_within_dist_sq(&dst.tris, p, min_clear_sq)
    };

    // 1. BVH-accelerated overlap: only test triangle pairs whose AABBs actually touch.
    let mut cands: Vec<u32> = Vec::with_capacity(32);
    for ta in &a.tris {
        if aabb_dist_sq(&ta.aabb, &b.bb) > 0.0 {
            continue;
        }
        b.bvh.query_overlap(&ta.aabb, &mut cands);
        for &bi in &cands {
            let tb = &b.tris[bi as usize];
            if aabb_dist_sq(&ta.aabb, &tb.aabb) > 0.0 {
                continue;
            }
            if let Some(q) = strict_piercing_witness(&ta.v, &tb.v, eps, nudge) {
                if is_strictly_inside(q, b) {
                    return Penetration::Deep;
                }
            }
            if let Some(q) = strict_piercing_witness(&tb.v, &ta.v, eps, nudge) {
                if is_strictly_inside(q, a) {
                    return Penetration::Deep;
                }
            }
        }
    }
    // 2. Check whether any inward-nudged face centroid of A is strictly inside B (catches full
    // containment). The stepped point must still be inside its own part: where the part is thinner
    // than the step, the point has left it through the opposite face, and landing in the other part
    // says only that a sliver of this one lies against it (reported as thin, not as overlap).
    let mut thin: Option<(Vec3, bool)> = None;
    let mut check_centroids = |src: &Prepared, dst: &Prepared, src_is_a: bool| -> bool {
        for t in &src.tris {
            if aabb_dist_sq(&t.aabb, &dst.bb) > 0.0 {
                continue;
            }
            let c = (t.v[0] + t.v[1] + t.v[2]) * (1.0 / 3.0);
            let n = (t.v[1] - t.v[0]).cross(t.v[2] - t.v[0]);
            let nl = n.len();
            if nl < 1e-14 {
                continue;
            }
            // Step in no further than half the triangle's inradius: from a sliver along an edge
            // (a groove wall's top row meeting a sloped surface), a full step leaves its own part
            // through the neighbouring face and lands in a part that only touches it there.
            let perimeter = (t.v[1] - t.v[0]).len() + (t.v[2] - t.v[1]).len() + (t.v[0] - t.v[2]).len();
            let p_in = c - n * (nudge.fmin(0.5 * nl / perimeter) / nl);
            if is_strictly_inside(p_in, dst) {
                if src.bb.overlaps(&Aabb { min: p_in, max: p_in }, 0.0) && src.contains(p_in) {
                    return true;
                }
                if thin.is_none() {
                    thin = Some((c, src_is_a));
                }
            }
        }
        false
    };
    if check_centroids(a, b, true) || check_centroids(b, a, false) {
        return Penetration::Deep;
    }
    match thin {
        Some((p, is_a)) => Penetration::Thin(p, is_a),
        None => Penetration::None,
    }
}

/// The line longer than `eps` along which two triangles pass through each other, with corners
/// further than `eps` on both sides of either.
fn crossing_line(a: &[Vec3; 3], b: &[Vec3; 3], eps: f64) -> Option<[Vec3; 2]> {
    let normal = |t: &[Vec3; 3]| {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        (n.len() > 1e-14).then(|| n.normalized())
    };
    let (na, nb) = (normal(a)?, normal(b)?);
    let line = na.cross(nb);
    if line.len() < 1e-6 {
        return None;
    }
    let line = line.normalized();
    // Where the triangle meets the other's plane, as a stretch of that line.
    let stretch = |t: &[Vec3; 3], n: Vec3, on: Vec3| {
        let h = t.map(|p| (p - on).dot(n));
        if h.iter().copied().fold(f64::INFINITY, f64::fmin) > -eps || h.iter().copied().fold(f64::NEG_INFINITY, f64::fmax) < eps {
            return None;
        }
        let (mut lo, mut hi, mut on) = (f64::INFINITY, f64::NEG_INFINITY, Vec3::ZERO);
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if (h[i] < 0.0) != (h[j] < 0.0) {
                on = t[i].lerp(t[j], h[i] / (h[i] - h[j]));
                (lo, hi) = (lo.fmin(on.dot(line)), hi.fmax(on.dot(line)));
            }
        }
        Some((lo, hi, on - line * on.dot(line)))
    };
    let (p, q) = (stretch(a, nb, b[0])?, stretch(b, na, a[0])?);
    let (lo, hi) = (p.0.fmax(q.0), p.1.fmin(q.1));
    (hi - lo > eps).then(|| [p.2 + line * lo, p.2 + line * hi])
}

/// Do two solids cross where both are thinner than 1/1,000 of their size? Such an overlap is nowhere
/// deep. Panels that meet at less than 30 degrees do not count: so do the facets of round parts that
/// fit into each other.
fn panels_cross(a: &Prepared, b: &Prepared, scale: f64) -> bool {
    let thin = 1e-3 * scale;
    let mut near: Vec<u32> = Vec::new();
    // Is the other side of the part so close behind this point of a face?
    let panel = |p: &Prepared, n: Vec3, at: Vec3| {
        let (r, mut near) = (Vec3::new(thin, thin, thin), Vec::new());
        p.bvh.query_overlap(&Aabb { min: at - r, max: at + r }, &mut near);
        near.iter().any(|&i| {
            let v = &p.tris[i as usize].v;
            let to = closest_pt_on_tri(at, v[0], v[1], v[2]) - at;
            p.normals[i as usize].is_some_and(|m| m.dot(n) < -0.5) && to.len() < thin && to.dot(n) < 0.0
        })
    };
    // Where the edges of a panel lie inside the other one, no face of it reaches through: then the
    // panel itself does, on both sides of the other's face with the normal `m`.
    let goes_on = |p: &Prepared, n: Vec3, m: Vec3, at: Vec3| {
        let across = m - n * m.dot(n);
        let step = across * (2.0 * thin / across.len_sq());
        [step, step * -1.0].iter().all(|&s| p.bvh.point_within_dist_sq(&p.tris, at + s, 0.25 * thin * thin))
    };
    a.tris.iter().enumerate().filter(|(_, t)| t.aabb.overlaps(&b.bb, 0.0)).any(|(k, t)| {
        b.bvh.query_overlap(&t.aabb, &mut near);
        near.iter().map(|&i| i as usize).any(|i| {
            let (Some(n), Some(m)) = (a.normals[k], b.normals[i]) else { return false };
            n.cross(m).len() > 0.5
                && crossing_line(&t.v, &b.tris[i].v, 0.1 * thin).is_some_and(|[p, q]| {
                    let at = p.lerp(q, 0.5);
                    panel(a, n, at) && panel(b, m, at) && (crossing_line(&t.v, &b.tris[i].v, thin).is_some() || goes_on(a, n, m, at) && goes_on(b, m, n, at))
                })
        })
    })
}

/// A sheet as a net: which corners its triangles share, where it ends and how sharply it bends.
struct Net {
    /// The corners of each triangle as numbers of `points`.
    corners: Vec<[u32; 3]>,
    points: Vec<Vec3>,
    /// Bit `k`: the edge from corner `k` to the next is a border of the sheet.
    ends: Vec<u8>,
    end_points: Vec<bool>,
    /// How far each triangle may lie from the smooth surface it stands for, to be on the safe side.
    bend: Vec<f64>,
    /// The pieces that hang together by edges of two triangles: their triangles, and whether all of these face the same side.
    pieces: Vec<(Vec<u32>, bool)>,
}

impl Net {
    fn new(p: &Prepared) -> Self {
        let mut ids: HashMap<[u64; 3], u32> = crate::hash::map_for(p.tris.len());
        let mut points = Vec::new();
        let mut id = |v: Vec3| {
            // Adding zero makes one of the two zeros.
            *ids.entry([v.x + 0.0, v.y + 0.0, v.z + 0.0].map(f64::to_bits)).or_insert_with(|| {
                points.push(v);
                points.len() as u32 - 1
            })
        };
        let corners: Vec<[u32; 3]> = p.tris.iter().map(|t| t.v.map(&mut id)).collect();
        // The triangles at each edge, and which of their edges it is.
        type Beside = SmallVec<[(u32, u8); 2]>;
        let mut edges: HashMap<(u32, u32), Beside> = crate::hash::map_for(corners.len() * 2);
        for (t, c) in corners.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (c[k], c[(k + 1) % 3]);
                edges.entry((a.min(b), a.max(b))).or_default().push((t as u32, k as u8));
            }
        }
        let mut net = Net { ends: vec![0; corners.len()], end_points: vec![false; points.len()], bend: vec![0.0; corners.len()], pieces: Vec::new(), corners, points };
        use crate::invariants::{dsu_find, dsu_union};
        let (mut joined, mut turned): (Vec<u32>, Vec<u32>) = ((0..net.corners.len() as u32).collect(), Vec::new());
        for (&(a, b), on) in &edges {
            let &[(t, k), (u, j)] = on.as_slice() else {
                for &(t, k) in on {
                    net.ends[t as usize] |= 1 << k;
                }
                (net.end_points[a as usize], net.end_points[b as usize]) = (true, true);
                continue;
            };
            dsu_union(&mut joined, t, u);
            if net.corners[t as usize][k as usize] == net.corners[u as usize][j as usize] {
                turned.push(t);
            }
            if let (Some(n), Some(m)) = (p.normals[t as usize], p.normals[u as usize]) {
                let angle = (n - m).len();
                for t in [t, u] {
                    let v = &p.tris[t as usize].v;
                    let longest = (0..3).map(|k| (v[(k + 1) % 3] - v[k]).len()).fold(0.0, f64::fmax);
                    let bend = &mut net.bend[t as usize];
                    *bend = bend.fmax(angle * longest * 0.5);
                }
            }
        }
        let mut number = vec![u32::MAX; joined.len()];
        for t in 0..joined.len() as u32 {
            let k = &mut number[dsu_find(&mut joined, t) as usize];
            if *k == u32::MAX {
                *k = net.pieces.len() as u32;
                net.pieces.push((Vec::new(), true));
            }
            net.pieces[*k as usize].0.push(t);
        }
        for t in turned {
            net.pieces[number[dsu_find(&mut joined, t) as usize] as usize].1 = false;
        }
        net
    }
}

/// Does the sheet `a` pass from one side of the sheet `b` to the other, at however shallow an angle
/// and with however small faces? Then a zone of it that lies on `b`, within `eps`, has neighbours on
/// both sides. Sheets that only meet, or stand for the same curved surface, have none. Each connected
/// piece of `b` is judged by itself: what fits between two layers is above the one and below the other.
fn passes_through(a: &Prepared, na: &Net, b: &Prepared, nb: &Net, eps: f64) -> bool {
    let mut bend = vec![0.0f64; na.points.len()];
    for (c, &k) in na.corners.iter().zip(&na.bend) {
        c.iter().for_each(|&v| bend[v as usize] = bend[v as usize].fmax(k));
    }
    let most = bend.iter().copied().fold(0.0, f64::fmax);
    let (mut near, mut slot) = (Vec::new(), vec![0u32; na.points.len()]);
    nb.pieces.iter().filter(|p| p.1).any(|(piece, _)| {
        // The triangles of `a` within reach of the piece, their points, and the place of each of these.
        let mut bb = Aabb::empty();
        for t in piece.iter().map(|&t| &b.tris[t as usize].aabb) {
            bb.include(t.min);
            bb.include(t.max);
        }
        let reach = eps + piece.iter().map(|&t| nb.bend[t as usize]).fold(0.0, f64::fmax);
        let pad = Vec3::splat(reach + most);
        a.bvh.query_overlap(&Aabb { min: bb.min - pad, max: bb.max + pad }, &mut near);
        near.retain(|&t| {
            let own = na.corners[t as usize].iter().map(|&v| bend[v as usize]).fold(0.0, f64::fmax);
            a.tris[t as usize].aabb.overlaps(&bb, reach + own)
        });
        let mut points: Vec<u32> = near.iter().flat_map(|&t| na.corners[t as usize]).collect();
        points.sort_unstable();
        points.dedup();
        points.iter().enumerate().for_each(|(i, &v)| slot[v as usize] = i as u32);
        let faces: Vec<[u32; 3]> = near.iter().map(|&t| na.corners[t as usize].map(|v| slot[v as usize])).collect();
        !faces.is_empty() && crosses_piece(na, &points, &faces, &bend, b, nb, piece, eps)
    })
}

/// [`passes_through`] for one connected piece of `b`, and the `faces` of the sheet `na` near it: each
/// corner is the place of its point in `points`.
#[expect(clippy::too_many_arguments, reason = "two sheets, the part of each that counts, and what is measured on them")]
fn crosses_piece(na: &Net, points: &[u32], faces: &[[u32; 3]], bend: &[f64], b: &Prepared, nb: &Net, piece: &[u32], eps: f64) -> bool {
    let own: Option<(Vec<FastTri>, SpatialBvh)> = (piece.len() < b.tris.len()).then(|| {
        let tris: Vec<FastTri> = piece.iter().map(|&t| FastTri::new(b.tris[t as usize].v)).collect();
        let bvh = SpatialBvh::build(&tris);
        (tris, bvh)
    });
    let (tris, bvh) = own.as_ref().map_or((&b.tris, &b.bvh), |(t, v)| (t, v));
    // 0 on the piece, 1 and -1 off it, `None` past its border or at a sharp fold.
    let side = |i: usize| -> Option<i8> {
        let (p, bend) = (na.points[points[i] as usize], bend[points[i] as usize]);
        let (d2, t, on) = bvh.nearest(tris, p);
        let t = *piece.get(t)? as usize;
        let n = b.normals[t]?;
        let (v, c) = (&b.tris[t].v, &nb.corners[t]);
        let past = (0..3).any(|k| {
            let (from, way) = (v[k], v[(k + 1) % 3] - v[k]);
            let along = ((on - from).dot(way) / way.len_sq()).clamp(0.0, 1.0);
            let (edge, corner) = (nb.ends[t] & 1 << k != 0, nb.end_points[c[k] as usize]);
            edge && (from + way * along - on).len() < 1e-3 * eps || corner && (from - on).len() < 1e-3 * eps
        });
        let (d, h) = (d2.sqrt(), (p - on).dot(n));
        match (past, d <= eps + bend + nb.bend[t]) {
            (true, _) => None,
            (_, true) => Some(0),
            _ if h.abs() < 0.5 * d => None,
            _ => Some(if h > 0.0 { 1 } else { -1 }),
        }
    };
    let sides: Vec<Option<i8>> = crate::par::runs(points.len(), 256, |r| r.map(side).collect::<Vec<_>>()).concat();
    use crate::invariants::{dsu_find, dsu_union};
    let mut zones: Vec<u32> = (0..points.len() as u32).collect();
    let edges = || faces.iter().flat_map(|c| [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])]);
    for (v, w) in edges().filter(|&(v, w)| sides[v as usize] == Some(0) && sides[w as usize] == Some(0)) {
        dsu_union(&mut zones, v, w);
    }
    let mut beside = vec![0u8; zones.len()];
    edges().flat_map(|(v, w)| [(v, w), (w, v)]).any(|(v, w)| match (sides[v as usize], sides[w as usize]) {
        (Some(0), Some(s)) if s != 0 => {
            let zone = dsu_find(&mut zones, v) as usize;
            beside[zone] |= if s > 0 { 1 } else { 2 };
            beside[zone] == 3
        }
        _ => false,
    })
}

/// Do two parts whose surfaces meet overlap, or do they only touch? The measure is that of
/// [`classify_contact`], and a part thinner than that measure overlaps where it lies deeper than
/// that; a sheet without thickness overlaps what it cuts through or lies in.
fn share_room(a: &Prepared, b: &Prepared) -> bool {
    let mut both = a.bb;
    both.include(b.bb.min);
    both.include(b.bb.max);
    let scale = both.size().len().fmax(1e-9);
    if !(a.mesh.surface || b.mesh.surface) {
        if overlap_deeper_than(a, b, 1e-4 * scale) > 1e-4 * scale {
            return true;
        }
        let deep = |k: fn(Vec3) -> f64| k(a.bb.max).fmin(k(b.bb.max)) - k(a.bb.min).fmax(k(b.bb.min)) > 1e-4 * scale;
        return deep(|v| v.x) && deep(|v| v.y) && deep(|v| v.z) && has_deep_penetration(a, b, scale) == Penetration::Deep || panels_cross(a, b, scale);
    }
    let eps = (1e-4 * scale).fmax(1e-9);
    let mut near: Vec<u32> = Vec::new();
    let cuts = a.tris.iter().any(|t| {
        b.bvh.query_overlap(&t.aabb, &mut near);
        near.iter().map(|&i| &b.tris[i as usize].v).any(|u| strict_piercing_witness(&t.v, u, eps, eps).or_else(|| strict_piercing_witness(u, &t.v, eps, eps)).is_some())
    });
    // Sheets may cross right along their edges. Then they still cross when one is shifted a little,
    // to either side, and at the same place. Two that only meet come apart on one of them, and one
    // that fits between two walls crosses the one here and the other there.
    let mut crossings = |by: Vec3| -> Vec<[Vec3; 2]> {
        let mut out = Vec::new();
        for t in &a.tris {
            let moved = t.v.map(|p| p + by);
            b.bvh.query_overlap(&Aabb { min: t.aabb.min + by, max: t.aabb.max + by }, &mut near);
            out.extend(near.iter().filter_map(|&i| crossing_line(&moved, &b.tris[i as usize].v, eps)));
        }
        out
    };
    let aside = Vec3::new(4.9, 3.1, 5.7) * eps;
    let close = 3.0 * aside.len();
    // Do two lines run side by side for longer than they were shifted?
    let along = |p: &[Vec3; 2], q: &[Vec3; 2]| {
        let way = (p[1] - p[0]).normalized();
        let (lo, hi) = ((q[0] - p[0]).dot(way), (q[1] - p[0]).dot(way));
        let (from, to) = (lo.fmin(hi).fmax(0.0), lo.fmax(hi).fmin((p[1] - p[0]).len()));
        let at = |k: f64| q[0].lerp(q[1], (k - lo) / (hi - lo));
        to - from > close && [from, to].into_iter().all(|k| (p[0] + way * k - at(k)).len() < close)
    };
    let cuts = cuts || {
        let one = crossings(aside);
        !one.is_empty() && crossings(aside * -1.0).iter().any(|q| one.iter().any(|p| along(p, q)))
    };
    let within = |sheet: &Prepared, solid: &Prepared| {
        !solid.mesh.surface && sheet.tris.iter().map(|t| (t.v[0] + t.v[1] + t.v[2]) * (1.0 / 3.0)).any(|p| {
            solid.bb.overlaps(&Aabb { min: p, max: p }, 0.0) && solid.contains(p) && !solid.bvh.point_within_dist_sq(&solid.tris, p, eps * eps)
        })
    };
    if cuts || within(a, b) || within(b, a) {
        return true;
    }
    a.mesh.surface && b.mesh.surface && {
        let (na, nb) = (Net::new(a), Net::new(b));
        passes_through(a, &na, b, &nb, eps) || passes_through(b, &nb, a, &na, eps)
    }
}

/// Classify pairwise contact between `a` and `b` using scale-invariant grazing ratio
/// (`0 < min_dist < grazing_ratio * pair_diag`) and deep-penetration vs flush-contact disambiguation.
pub fn classify_contact(a: &PolyMesh, b: &PolyMesh, grazing_ratio: f64) -> (ContactKind, f64) {
    let (kind, d, _) = classify_contact_with_slivers(a, b, grazing_ratio);
    (kind, d)
}

/// A sliver of one part, thinner than the probe step `depth`, lying against another part (see
/// [`classify_contact_with_slivers`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactSliver {
    /// `true`: the sliver is part of `a`; `false`: of `b`.
    pub in_a: bool,
    /// The centroid of the sliver face the probe started from.
    pub at: Vec3,
    /// The probe step (2e-4 of the pair's size): the sliver is thinner than this there.
    pub depth: f64,
}

/// [`classify_contact`], plus a sliver one part leaves against the other: two parts in contact
/// where a face of one, stepped inward, leaves its own part and lands inside the other. That is
/// a wall thinner than the step (a cut that leaves a wedge 0.15 mm thick against the tool's
/// neighbour), not an overlap; the contact is then `FlushContact`.
pub fn classify_contact_with_slivers(a: &PolyMesh, b: &PolyMesh, grazing_ratio: f64) -> (ContactKind, f64, Option<ContactSliver>) {
    match apart(&a.aabb(), &b.aabb(), grazing_ratio) {
        Some(gap) => (ContactKind::Disjoint, gap, None),
        None => classify_prepared(&Prepared::new(a), &Prepared::new(b), grazing_ratio),
    }
}

/// The gap between two boxes when it alone says that the parts do not come near each other.
pub(crate) fn apart(bba: &Aabb, bbb: &Aabb, grazing_ratio: f64) -> Option<f64> {
    if !bba.is_valid() || !bbb.is_valid() {
        return Some(f64::INFINITY);
    }
    let mut union_bb = *bba;
    union_bb.include(bbb.min);
    union_bb.include(bbb.max);
    let grazing_max = grazing_ratio * union_bb.size().len().fmax(1e-9);
    let d2 = aabb_dist_sq(bba, bbb);
    (d2 > grazing_max * grazing_max).then(|| d2.sqrt())
}

/// [`classify_contact_with_slivers`] for two parts that are not [`apart`].
pub(crate) fn classify_prepared(a: &Prepared, b: &Prepared, grazing_ratio: f64) -> (ContactKind, f64, Option<ContactSliver>) {
    let (bba, bbb) = (a.bb, b.bb);
    if !bba.is_valid() || !bbb.is_valid() {
        return (ContactKind::Disjoint, f64::INFINITY, None);
    }
    let mut union_bb = bba;
    union_bb.include(bbb.min);
    union_bb.include(bbb.max);
    let scale = union_bb.size().len().fmax(1e-9);
    let grazing_max = grazing_ratio * scale;

    let tree = (b.tris.len() > 24 && a.tris.len() > 8).then_some(&b.bvh);
    let (d2, _, _) = closest_surfaces_with_bvh(&a.tris, &b.tris, tree, &bbb);
    let cscale = bba.size().len().fmax(bbb.size().len()).fmax(1e-12);
    let contact_eps = (1e-5 * cscale).fmin(1e-5);
    let intersecting = d2 < contact_eps * contact_eps
        || (d2.is_finite() && bba.overlaps(&bbb, 0.0) && (b.holds_a_piece_of(a) || a.holds_a_piece_of(b)));

    if !intersecting {
        let min_dist = d2.sqrt();
        if min_dist > 0.0 && min_dist < grazing_max {
            return (ContactKind::NearGap, min_dist, None);
        }
        return (ContactKind::Disjoint, min_dist, None);
    }

    // Disambiguate flush mating contact vs volumetric interpenetration:
    // if AABBs overlap by <= 1e-4*scale along any axis, the parts only touch along a plane.
    let ov_x = bba.max.x.fmin(bbb.max.x) - bba.min.x.fmax(bbb.min.x);
    let ov_y = bba.max.y.fmin(bbb.max.y) - bba.min.y.fmax(bbb.min.y);
    let ov_z = bba.max.z.fmin(bbb.max.z) - bba.min.z.fmax(bbb.min.z);
    let flush_eps = 1e-4 * scale;
    let flush = ov_x <= flush_eps || ov_y <= flush_eps || ov_z <= flush_eps;
    match if flush { Penetration::None } else { has_deep_penetration(a, b, scale) } {
        Penetration::Deep => (ContactKind::Intersecting, 0.0, None),
        _ if panels_cross(a, b, scale) => (ContactKind::Intersecting, 0.0, None),
        Penetration::Thin(at, in_a) => (ContactKind::FlushContact, 0.0, Some(ContactSliver { in_a, at, depth: (2e-4 * scale).fmax(1e-7) })),
        Penetration::None => (ContactKind::FlushContact, 0.0, None),
    }
}

/// Coincident surface area between two parts: `(same_facing, opposite_facing)`.
///
/// Two triangles count when they are parallel (within ~1.8°), lie within `plane_tol` of the same
/// plane and overlap once projected onto it. Same-facing overlap is z-fighting: both surfaces are
/// visible and the renderer flickers between them. Opposite-facing overlap is a flush face-to-face
/// mate, normally hidden inside the assembly.
pub fn coplanar_overlap_area(a: &PolyMesh, b: &PolyMesh, plane_tol: f64) -> (f64, f64) {
    coplanar_overlap_prepared(&Prepared::new(a), &Prepared::new(b), plane_tol)
}

pub(crate) fn coplanar_overlap_prepared(a: &Prepared, b: &Prepared, plane_tol: f64) -> (f64, f64) {
    if !a.bb.is_valid() || !b.bb.is_valid() || !a.bb.overlaps(&b.bb, plane_tol) {
        return (0.0, 0.0);
    }
    let pad = Vec3::new(plane_tol, plane_tol, plane_tol);
    const PARALLEL_COS: f64 = 0.9995;
    let (mut same, mut opp) = (0.0, 0.0);
    let mut cands: Vec<u32> = Vec::with_capacity(32);
    for (ta, na) in a.tris.iter().zip(&a.normals) {
        if !ta.aabb.overlaps(&b.bb, plane_tol) {
            continue;
        }
        let Some(na) = *na else { continue };
        let q = Aabb { min: ta.aabb.min - pad, max: ta.aabb.max + pad };
        b.bvh.query_overlap(&q, &mut cands);
        for &bi in &cands {
            let tb = &b.tris[bi as usize];
            let Some(nb) = b.normals[bi as usize] else { continue };
            let c = na.dot(nb);
            if c.abs() < PARALLEL_COS {
                continue;
            }
            if tb.v.iter().any(|p| (*p - ta.v[0]).dot(na).abs() > plane_tol) {
                continue;
            }
            let ov = projected_tri_overlap(&ta.v, &tb.v, na);
            if c > 0.0 {
                same += ov;
            } else {
                opp += ov;
            }
        }
    }
    (same, opp)
}

/// Overlap area of two (near-)coplanar triangles, clipped in the plane with normal `n`.
fn projected_tri_overlap(a: &[Vec3; 3], b: &[Vec3; 3], n: Vec3) -> f64 {
    // Project onto the two axes other than the dominant normal component, then scale the area
    // back up by 1/|n_dominant| to measure it in the plane.
    let ax = if n.x.abs() >= n.y.abs() && n.x.abs() >= n.z.abs() {
        0
    } else if n.y.abs() >= n.z.abs() {
        1
    } else {
        2
    };
    let p2 = |p: &Vec3| -> (f64, f64) {
        match ax {
            0 => (p.y, p.z),
            1 => (p.z, p.x),
            _ => (p.x, p.y),
        }
    };
    let signed = |t: &[(f64, f64)]| -> f64 {
        let mut s = 0.0;
        for k in 0..t.len() {
            let (x0, y0) = t[k];
            let (x1, y1) = t[(k + 1) % t.len()];
            s += x0 * y1 - x1 * y0;
        }
        0.5 * s
    };
    let mut pa: Vec<(f64, f64)> = a.iter().map(p2).collect();
    let mut pb: Vec<(f64, f64)> = b.iter().map(p2).collect();
    if signed(&pa) < 0.0 {
        pa.reverse();
    }
    if signed(&pb) < 0.0 {
        pb.reverse();
    }
    // Sutherland–Hodgman: clip `pa` by each edge of counter-clockwise `pb`.
    let mut poly = pa;
    for k in 0..3 {
        if poly.is_empty() {
            break;
        }
        let (c, d) = (pb[k], pb[(k + 1) % 3]);
        let side = |p: (f64, f64)| (d.0 - c.0) * (p.1 - c.1) - (d.1 - c.1) * (p.0 - c.0);
        let input = std::mem::take(&mut poly);
        for m in 0..input.len() {
            let p = input[(m + input.len() - 1) % input.len()];
            let q = input[m];
            let (sp, sq) = (side(p), side(q));
            if sq >= 0.0 {
                if sp < 0.0 {
                    let t = sp / (sp - sq);
                    poly.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
                }
                poly.push(q);
            } else if sp >= 0.0 {
                let t = sp / (sp - sq);
                poly.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
    }
    if poly.len() < 3 {
        return 0.0;
    }
    let dom = match ax {
        0 => n.x.abs(),
        1 => n.y.abs(),
        _ => n.z.abs(),
    };
    signed(&poly).abs() / dom.fmax(1e-12)
}

/// Exact 2D horizontal cross-section query at elevation `Z = z`.
pub fn section_z(mesh: &PolyMesh, z: f64) -> SectionReport {
    // Use exact half-open [z, +inf) vertex classification so horizontal faces at exact z
    // do not double-count cross-section edges.
    let mut segs: Vec<((f64, f64), (f64, f64))> = Vec::new();
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for fi in 0..mesh.faces.len() {
        for [ia, ib, ic] in mesh.triangulate_face(fi) {
            let v = [mesh.verts[ia], mesh.verts[ib], mesh.verts[ic]];
            let d = [v[0].z - z, v[1].z - z, v[2].z - z];
            // Strictly above (>= 0) vs strictly below (< 0)
            let above = [d[0] >= 0.0, d[1] >= 0.0, d[2] >= 0.0];
            let cnt = above.iter().filter(|&&b| b).count();
            if cnt == 0 || cnt == 3 {
                continue;
            }
            let mut pts: [(f64, f64); 2] = [(0.0, 0.0); 2];
            let mut k = 0;
            for i in 0..3 {
                let j = (i + 1) % 3;
                if above[i] != above[j] {
                    let t = d[i] / (d[i] - d[j]);
                    let p = v[i].lerp(v[j], t);
                    if k < 2 {
                        pts[k] = (p.x, p.y);
                        k += 1;
                    }
                }
            }
            if k == 2 {
                let len = (pts[1].0 - pts[0].0).fhypot(pts[1].1 - pts[0].1);
                if len > 1e-9 {
                    // Orient segment so interior of solid is to the LEFT (CCW outer, CW hole)
                    let n = (v[1] - v[0]).cross(v[2] - v[0]);
                    let seg_dx = pts[1].0 - pts[0].0;
                    let seg_dy = pts[1].1 - pts[0].1;
                    // Outward 2D normal of CCW segment (dx, dy) is (dy, -dx)
                    let oriented = if seg_dy * n.x - seg_dx * n.y >= 0.0 {
                        (pts[0], pts[1])
                    } else {
                        (pts[1], pts[0])
                    };
                    for &(x, y) in &[oriented.0, oriented.1] {
                        min_x = min_x.fmin(x);
                        min_y = min_y.fmin(y);
                        max_x = max_x.fmax(x);
                        max_y = max_y.fmax(y);
                    }
                    segs.push(oriented);
                }
            }
        }
    }

    if segs.is_empty() {
        return SectionReport {
            z,
            area: 0.0,
            perimeter: 0.0,
            loops: 0,
            bbox_min: [0.0, 0.0],
            bbox_max: [0.0, 0.0],
            size: [0.0, 0.0],
        };
    }

    let mut area2 = 0.0f64;
    let mut perimeter = 0.0f64;
    for &(a, b) in &segs {
        area2 += a.0 * b.1 - b.0 * a.1;
        perimeter += (b.0 - a.0).fhypot(b.1 - a.1);
    }

    // Count connected closed loops via endpoint adjacency
    let mut used = vec![false; segs.len()];
    let mut loops = 0usize;
    let tol2 = 1e-8;
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        loops += 1;
        used[start] = true;
        let mut cur = segs[start].1;
        let origin = segs[start].0;
        for _ in 0..segs.len() {
            if (cur.0 - origin.0).powi(2) + (cur.1 - origin.1).powi(2) < tol2 {
                break;
            }
            let mut next_idx = None;
            let mut best_d2 = 1e-4;
            for j in 0..segs.len() {
                if used[j] {
                    continue;
                }
                let d2 = (segs[j].0 .0 - cur.0).powi(2) + (segs[j].0 .1 - cur.1).powi(2);
                if d2 < best_d2 {
                    best_d2 = d2;
                    next_idx = Some(j);
                }
            }
            if let Some(ni) = next_idx {
                used[ni] = true;
                cur = segs[ni].1;
            } else {
                break;
            }
        }
    }

    SectionReport {
        z,
        area: 0.5 * area2.abs(),
        perimeter,
        loops,
        bbox_min: [min_x, min_y],
        bbox_max: [max_x, max_y],
        size: [max_x - min_x, max_y - min_y],
    }
}

/// Align `mesh`'s `min`, `center`, or `max` coordinate along `axis` ('x'|'y'|'z') to `target`.
pub fn align_mesh(mesh: &mut PolyMesh, axis: char, mode: &str, target: f64) -> Result<(), String> {
    let bb = mesh.aabb();
    if !bb.is_valid() {
        return Ok(());
    }
    let (mn, mx) = match axis.to_ascii_lowercase() {
        'x' => (bb.min.x, bb.max.x),
        'y' => (bb.min.y, bb.max.y),
        'z' => (bb.min.z, bb.max.z),
        _ => return Err(format!("invalid align axis '{axis}' (use x, y, z)")),
    };
    let cur = match mode.to_lowercase().as_str() {
        "min" | "bottom" | "left" | "front" | "lo" => mn,
        "max" | "top" | "right" | "back" | "hi" => mx,
        "center" | "mid" | "middle" => 0.5 * (mn + mx),
        _ => return Err(format!("invalid align mode '{mode}' (use min, center, max)")),
    };
    let delta = target - cur;
    match axis.to_ascii_lowercase() {
        'x' => mesh.translate(Vec3::new(delta, 0.0, 0.0)),
        'y' => mesh.translate(Vec3::new(0.0, delta, 0.0)),
        _ => mesh.translate(Vec3::new(0.0, 0.0, delta)),
    }
    Ok(())
}

/// Place `mesh` directly on top of `base` (`mesh.min.z = base.max.z + gap`).
pub fn place_on_mesh(mesh: &mut PolyMesh, base: &PolyMesh, gap: f64) {
    let bb_base = base.aabb();
    let bb_m = mesh.aabb();
    if bb_base.is_valid() && bb_m.is_valid() {
        mesh.translate(Vec3::new(0.0, 0.0, (bb_base.max.z + gap) - bb_m.min.z));
    }
}
