//! Armature skinning (parity backlog D11, `armature` / `pose`): bones stored with a part's data layers, automatic
//! weights into one vertex group per bone, linear-blend skinning for `pose`, and the per-vertex
//! joints / weights the `.glb` exporter writes as a glTF skin.

use crate::fmath::Fmath;
use crate::attributes::{self as at, Bone};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::collections::{HashMap, HashSet};

/// Distance from `p` to the segment `a..b`.
fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 1e-300 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t - p).len()
}

/// Limit memory use. glTF joint indices can hold more bones.
pub const MAX_BONES: usize = 4096;

/// Check a bone list: unique names, finite points, parents listed before children.
pub fn check_bones(bones: &[Bone]) -> Result<(), String> {
    if bones.is_empty() {
        return Err("an armature needs at least one bone".into());
    }
    if bones.len() > MAX_BONES {
        return Err(format!("at most {MAX_BONES} bones"));
    }
    let mut names = HashSet::with_capacity(bones.len());
    for (i, b) in bones.iter().enumerate() {
        at::check_name(&b.name)?;
        if !names.insert(b.name.as_str()) {
            return Err(format!("bone '{}' is listed twice", b.name));
        }
        let length = (b.tail - b.head).len();
        if !length.is_finite() || length < 1e-9 {
            return Err(format!("bone '{}' needs finite, distinct head and tail", b.name));
        }
        if let Some(p) = b.parent {
            if p >= i {
                return Err(format!("bone '{}': its parent must be listed before it", b.name));
            }
        }
    }
    crate::armature_blender::check_ext(bones)
}

/// List children in bone order without recursion.
pub(crate) fn joint_children(bones: &[Bone], first: usize) -> Vec<Vec<usize>> {
    let mut children = vec![Vec::new(); bones.len()];
    for (i, bone) in bones.iter().enumerate() {
        if let Some(parent) = bone.parent {
            children[parent].push(first + i);
        }
    }
    children
}

// Create all groups when they fit. Otherwise skip missing groups.
// A vertex can still belong to a group with weight zero.
fn sparse_groups(mesh: &PolyMesh, bones: &[Bone]) -> bool {
    let count = bones.len() * 2;
    if count > at::MAX_LAYERS {
        return true;
    }
    let layers = at::layers(mesh);
    if layers.len() + count <= at::MAX_LAYERS {
        return false;
    }
    let names: HashSet<_> = bones.iter().map(|b| b.name.as_str()).collect();
    count + layers.iter().filter(|l| !names.contains(l.name.trim_end_matches("!m"))).count() > at::MAX_LAYERS
}

/// Keep existing weights. Add missing groups only if they all fit.
pub fn bind_groups(mesh: &mut PolyMesh, bones: &[Bone]) -> Result<(), String> {
    check_bones(bones)?;
    let sparse = sparse_groups(mesh, bones);
    let layers: HashMap<_, _> = at::layers(mesh).iter().map(|l| (l.name.as_str(), l)).collect();
    let mut needed = layers.len();
    let mut groups = Vec::new();
    for b in bones {
        if sparse && !layers.contains_key(b.name.as_str()) {
            continue;
        }
        for (name, ty) in [(&b.name, at::AttrType::Float), (&at::members_name(&b.name), at::AttrType::Bool)] {
            if let Some(l) = layers.get(name.as_str()) {
                if l.domain != at::Domain::Point || l.ty != ty {
                    return Err(format!("bone '{}': incompatible attribute '{name}'", b.name));
                }
            } else {
                needed += 1;
            }
        }
        groups.push(&b.name);
    }
    if needed > at::MAX_LAYERS {
        return Err(format!("active groups exceed the {} attribute layers per part", at::MAX_LAYERS));
    }
    for name in groups {
        crate::vgroups::ensure(mesh, name)?;
    }
    Ok(())
}

// Build new groups separately so a failed bind keeps the old weights.
fn replace_weights<T>(
    mesh: &mut PolyMesh,
    bones: &[Bone],
    write: impl FnOnce(&mut PolyMesh, bool) -> Result<T, String>,
) -> Result<T, String> {
    check_bones(bones)?;
    check_pair_budget(mesh, bones)?;
    let names: HashSet<_> = bones.iter().map(|b| b.name.as_str()).collect();
    for l in at::layers(mesh) {
        if names.contains(l.name.as_str()) && l.role != at::Role::VertexGroup {
            return Err(format!("bone '{}': automatic weights would replace a {} layer; rename the bone", l.name, l.ty.name()));
        }
    }
    let sparse = sparse_groups(mesh, bones);
    let valid = at::valid(mesh);
    let topo = mesh.attrs.topo;
    let original = std::mem::take(&mut mesh.attrs.layers);
    let result = write(mesh, sparse);
    let generated = std::mem::replace(&mut mesh.attrs.layers, original);
    mesh.attrs.topo = topo;
    let value = result?;
    let keep = |l: &at::Layer| valid && !names.contains(l.name.trim_end_matches("!m"));
    if mesh.attrs.layers.iter().filter(|l| keep(l)).count() + generated.len() > at::MAX_LAYERS {
        return Err(format!("active groups exceed the {} attribute layers per part", at::MAX_LAYERS));
    }
    mesh.attrs.layers.retain(keep);
    at::refresh(mesh);
    mesh.attrs.layers.extend(generated);
    Ok(value)
}

// Limit work for solvers that visit every bone for each vertex.
// The old layer limit allowed at most 128 bones.
pub(crate) fn check_pair_budget(mesh: &PolyMesh, bones: &[Bone]) -> Result<(), String> {
    const MAX_PAIRS: usize = 8 * 1024 * 1024;
    if bones.len() > at::MAX_LAYERS / 2 && mesh.verts.len().saturating_mul(bones.len()) > MAX_PAIRS {
        return Err(format!("exceeds {MAX_PAIRS} bone-vertex pairs; use weights=\"none\" and paint groups instead of automatic weights or envelopes"));
    }
    Ok(())
}

fn write_group(mesh: &mut PolyMesh, bone: &Bone, sparse: bool, weights: impl Iterator<Item = (usize, f64)>) -> Result<(), String> {
    let mut weights = weights.peekable();
    if sparse && weights.peek().is_none() {
        return Ok(());
    }
    if mesh.attrs.layers.len() + 2 > at::MAX_LAYERS {
        return Err(format!("bone '{}': active groups exceed the {} attribute layers per part", bone.name, at::MAX_LAYERS));
    }
    let mut g = crate::vgroups::Group::open(mesh, &bone.name)?;
    for (i, w) in weights {
        g.set(i, w);
    }
    g.write(mesh);
    Ok(())
}

/// Keep the four strongest weights. Break ties in bone order.
/// A vertex on a bone follows only the first matching bone.
pub fn auto_weights(mesh: &mut PolyMesh, bones: &[Bone], falloff: f64) -> Result<(), String> {
    replace_weights(mesh, bones, |mesh, sparse| {
        let mut groups = vec![Vec::new(); bones.len()];
        for (i, &p) in mesh.verts.iter().enumerate() {
            let mut best = [(0.0, 0); 4];
            for (k, b) in bones.iter().enumerate() {
                let d = seg_dist(p, b.head, b.tail);
                if d < 1e-9 {
                    best = [(1.0, k), (0.0, 0), (0.0, 0), (0.0, 0)];
                    break;
                }
                let w = d.fpowf(-falloff);
                if w > best[3].0 {
                    let j = best.partition_point(|&(x, _)| x >= w);
                    best[j..].rotate_right(1);
                    best[j] = (w, k);
                }
            }
            let sum: f64 = best.iter().map(|r| r.0).sum();
            if !sum.is_finite() || sum <= 0.0 {
                return Err(format!("cannot normalize automatic weights for vertex {i}"));
            }
            for (w, k) in best {
                if w > 0.0 {
                    groups[k].push((i, w / sum));
                }
            }
        }
        for (bone, group) in bones.iter().zip(groups) {
            write_group(mesh, bone, sparse, group.into_iter())?;
        }
        Ok(())
    })
}

/// Rotation matrix (rows) from Euler XYZ degrees (applied X, then Y, then Z).
pub fn euler_rows(deg: Vec3) -> [Vec3; 3] {
    let (sx, cx) = deg.x.to_radians().fsin_cos();
    let (sy, cy) = deg.y.to_radians().fsin_cos();
    let (sz, cz) = deg.z.to_radians().fsin_cos();
    // R = Rz * Ry * Rx
    [
        Vec3::new(cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx),
        Vec3::new(sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx),
        Vec3::new(-sy, cy * sx, cy * cx),
    ]
}

fn comp(v: Vec3, i: usize) -> f64 {
    match i {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// A rigid transform: `p -> rows * p + t`.
#[derive(Debug, Clone, Copy)]
pub struct Rigid {
    pub rows: [Vec3; 3],
    pub t: Vec3,
}

impl Rigid {
    pub const IDENTITY: Rigid = Rigid { rows: [Vec3::X, Vec3::Y, Vec3::Z], t: Vec3::ZERO };
    pub fn apply(&self, p: Vec3) -> Vec3 {
        Vec3::new(self.rows[0].dot(p), self.rows[1].dot(p), self.rows[2].dot(p)) + self.t
    }
    pub fn then(&self, outer: &Rigid) -> Rigid {
        // outer(self(p)) = Ro (Rs p + ts) + to
        let col = |i: usize| Vec3::new(comp(self.rows[0], i), comp(self.rows[1], i), comp(self.rows[2], i));
        let r = |i: usize| Vec3::new(outer.rows[i].dot(col(0)), outer.rows[i].dot(col(1)), outer.rows[i].dot(col(2)));
        Rigid { rows: [r(0), r(1), r(2)], t: outer.apply(self.t) }
    }
    /// Rotation `rows` about the point `c`.
    pub fn about(rows: [Vec3; 3], c: Vec3) -> Rigid {
        let r = Rigid { rows, t: Vec3::ZERO };
        Rigid { rows, t: c - r.apply(c) }
    }
}

/// Blender's envelope distance factor (`distfactor_to_bone`): 1 inside the capsule whose radius
/// runs from `rad_head` to `rad_tail`, falling as `1 - (d/dist)^2` over the `dist` beyond it, 0 past.
pub fn envelope_factor(p: Vec3, head: Vec3, tail: Vec3, rad_head: f64, rad_tail: f64, dist: f64) -> f64 {
    let falloff = |d2: f64, r: f64| -> f64 {
        if d2 < r * r {
            return 1.0;
        }
        if dist == 0.0 || d2 >= (r + dist) * (r + dist) {
            return 0.0;
        }
        let de = d2.sqrt() - r;
        1.0 - de * de / (dist * dist)
    };
    let ax = tail - head;
    let len = ax.len();
    let axis = if len > 0.0 { ax * (1.0 / len) } else { ax };
    let h = (p - head).dot(axis);
    if h < 0.0 {
        falloff((p - head).len_sq(), rad_head)
    } else if h > len {
        falloff((p - tail).len_sq(), rad_tail)
    } else {
        let d2 = (p - head).len_sq() - h * h;
        let r = if len != 0.0 { rad_head + (rad_tail - rad_head) * (h / len) } else { rad_head };
        falloff(d2, r)
    }
}

/// Blender's "With Envelope Weights" parenting: every vertex goes into the group of each bone
/// whose envelope reaches it, with the (unnormalized) envelope factor as its weight; groups of the
/// same names are replaced. `rad_head`, `rad_tail`, `dist` are Blender's bone defaults
/// (0.1, 0.05, 0.25) unless given.
pub fn envelope_weights(mesh: &mut PolyMesh, bones: &[Bone], rad_head: f64, rad_tail: f64, dist: f64) -> Result<(), String> {
    if [rad_head, rad_tail, dist].iter().any(|x| !x.is_finite() || *x < 0.0) {
        return Err("envelope radii and distance must be finite and nonnegative".into());
    }
    replace_weights(mesh, bones, |mesh, sparse| {
        let mut group = Vec::new();
        for b in bones {
            for (i, p) in mesh.verts.iter().enumerate() {
                let f = envelope_factor(*p, b.head, b.tail, rad_head, rad_tail, dist);
                if f != 0.0 {
                    group.push((i, f));
                }
            }
            write_group(mesh, b, sparse, group.drain(..))?;
        }
        Ok(())
    })
}

/// Closest point to `p` on the segment `a..b`.
fn seg_closest(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 1e-300 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    a + ab * t
}

/// Cotangent of the angle at `v1` in the triangle `v1 v2 v3` (Blender's `cotangent_tri_weight_v3`).
fn cot_at(v1: Vec3, v2: Vec3, v3: Vec3) -> f64 {
    let (a, b) = (v2 - v1, v3 - v1);
    let c = a.cross(b).len();
    if c > f32::EPSILON as f64 { a.dot(b) / c } else { 0.0 }
}

fn angle_at(v1: Vec3, v2: Vec3, v3: Vec3) -> f64 {
    let (a, b) = ((v2 - v1).normalized(), (v3 - v1).normalized());
    a.dot(b).clamp(-1.0, 1.0).facos()
}

/// Blender's "With Automatic Weights" (bone heat, Baran and Popovic 2007, as in Blender's
/// `heat_bone_weighting`): for each bone, solve the heat equilibrium `(-L + H) w = H p` on the
/// triangulated surface, where every vertex is heated by the bone(s) nearest to it (distance to
/// the bone segment, lengthened when the vertex normal points away, and only when the segment is
/// visible from the vertex). Weights below 0.025 are dropped and 0.025..0.05 fade (Blender's
/// limit). Groups named after the bones are replaced. Returns a warning when a bone could not be
/// solved.
pub fn heat_weights(mesh: &mut PolyMesh, bones: &[Bone]) -> Result<Option<String>, String> {
    replace_weights(mesh, bones, |mesh, sparse| solve_heat(mesh, bones, sparse))
}

fn solve_heat(mesh: &mut PolyMesh, bones: &[Bone], sparse: bool) -> Result<Option<String>, String> {
    let n = mesh.verts.len();
    let v = mesh.verts.clone();
    // Triangles as Blender tessellates polygons for the Laplacian (fan from the first corner).
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for f in &mesh.faces {
        let vs = &f.verts;
        if vs.len() == 4 {
            tris.push([vs[0], vs[1], vs[2]]);
            tris.push([vs[0], vs[2], vs[3]]);
        } else {
            for k in 1..vs.len().saturating_sub(1) {
                tris.push([vs[0], vs[k], vs[k + 1]]);
            }
        }
    }
    if tris.is_empty() {
        return Err("bone heat needs faces".into());
    }
    // Vertex normals: sum of unit triangle normals.
    let mut vn = vec![Vec3::ZERO; n];
    for t in &tris {
        let nn = (v[t[1]] - v[t[0]]).cross(v[t[2]] - v[t[0]]).normalized();
        for &i in t {
            vn[i] += nn;
        }
    }
    let vn: Vec<Vec3> = vn.into_iter().map(|x| if x.len_sq() > 0.0 { x.normalized() } else { x }).collect();
    let used: Vec<bool> = {
        let mut u = vec![false; n];
        for t in &tris {
            for &i in t {
                u[i] = true;
            }
        }
        u
    };
    // Visibility: no triangle facing the ray between the vertex and the bone point.
    let bvh = crate::bvh::TriBvh::build(mesh);
    let visible = |i: usize, b: &Bone| -> bool {
        if !used[i] {
            return true;
        }
        let end = seg_closest(v[i], b.head, b.tail);
        let mut d = end - v[i];
        let start = v[i] + d * 1e-5;
        d = d * (1.0 - 2e-5);
        let len = d.len();
        if len <= 0.0 {
            return true;
        }
        let dir = d * (1.0 / len);
        let mut bb = crate::math::Aabb::empty();
        bb.include(start);
        bb.include(start + d);
        let mut cand = Vec::new();
        bvh.query_aabb(&bb, 1e-9, &mut cand);
        for &ti in &cand {
            let t = &bvh.tris()[ti];
            let (e1, e2) = (t.v1 - t.v0, t.v2 - t.v0);
            let pv = dir.cross(e2);
            let det = e1.dot(pv);
            if det.abs() < 1e-14 {
                continue;
            }
            let inv = 1.0 / det;
            let tv = start - t.v0;
            let uu = tv.dot(pv) * inv;
            if !(0.0..=1.0).contains(&uu) {
                continue;
            }
            let qv = tv.cross(e1);
            let vv = dir.dot(qv) * inv;
            if vv < 0.0 || uu + vv > 1.0 {
                continue;
            }
            let dist = e2.dot(qv) * inv;
            if dist >= 0.0 && dist < len && e1.cross(e2).normalized().dot(dir) < -1e-5 {
                return false;
            }
        }
        true
    };
    let src_dist = |i: usize, b: &Bone| -> f64 {
        let c = seg_closest(v[i], b.head, b.tail);
        let d = v[i] - c;
        let dist = d.len();
        let dn = if dist > 0.0 { d * (1.0 / dist) } else { d };
        dist / (0.5 * (dn.dot(vn[i]) + 1.001))
    };
    // H, p and the closest-bone sets.
    let mut h = vec![0.0f64; n];
    let mut pv = vec![0.0f64; n];
    let mut closest: Vec<Vec<bool>> = vec![vec![false; bones.len()]; n];
    for i in 0..n {
        let ds: Vec<f64> = bones.iter().map(|b| src_dist(i, b)).collect();
        let mind = ds.iter().cloned().fold(1e10f64, f64::fmin);
        let mut num = 0;
        for (j, b) in bones.iter().enumerate() {
            if ds[j] <= mind * (1.0 + 1e-4) && visible(i, b) {
                closest[i][j] = true;
                num += 1;
            }
        }
        pv[i] = if num > 0 { 1.0 / num as f64 } else { 0.0 };
        h[i] = if num > 0 { num as f64 / mind.fmax(1e-4).powi(2) } else { 0.0 };
    }
    // Cotangent Laplacian with Blender's area weights.
    let mut ecount: std::collections::HashMap<(usize, usize), f64> = std::collections::HashMap::new();
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    for t in &tris {
        for k in 0..3 {
            *ecount.entry(key(t[k], t[(k + 1) % 3])).or_insert(0.0) += 1.0;
        }
    }
    let mut varea = vec![0.0f64; n];
    for t in &tris {
        let (i1, i2, i3) = (t[0], t[1], t[2]);
        let (v1, v2, v3) = (v[i1], v[i2], v[i3]);
        let (t1, t2, t3) = (cot_at(v1, v2, v3), cot_at(v2, v3, v1), cot_at(v3, v1, v2));
        let ob = if angle_at(v1, v2, v3) > 90f64.to_radians() {
            1
        } else if angle_at(v2, v1, v3) > 90f64.to_radians() {
            2
        } else if angle_at(v3, v1, v2) > 90f64.to_radians() {
            3
        } else {
            0
        };
        if ob > 0 {
            let area = 0.5 * (v2 - v1).cross(v3 - v1).len();
            varea[i1] += if ob == 1 { area } else { area * 0.5 };
            varea[i2] += if ob == 2 { area } else { area * 0.5 };
            varea[i3] += if ob == 3 { area } else { area * 0.5 };
        } else {
            let (l1, l2, l3) = ((v3 - v2).len_sq(), (v3 - v1).len_sq(), (v2 - v1).len_sq());
            let (a1, a2, a3) = (t1 * l1, t2 * l2, t3 * l3);
            varea[i1] += (a2 + a3) * 0.25;
            varea[i2] += (a1 + a3) * 0.25;
            varea[i3] += (a1 + a2) * 0.25;
        }
    }
    for a in varea.iter_mut() {
        if *a != 0.0 {
            *a = 0.5 / *a;
        }
    }
    // Symmetric form: row i of Blender's system divided by its area factor.
    let mut rows: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    let mut diag = vec![0.0f64; n];
    for t in &tris {
        let (i1, i2, i3) = (t[0], t[1], t[2]);
        let (v1, v2, v3) = (v[i1], v[i2], v[i3]);
        let t1 = cot_at(v1, v2, v3) / ecount[&key(i2, i3)];
        let t2 = cot_at(v2, v3, v1) / ecount[&key(i3, i1)];
        let t3 = cot_at(v3, v1, v2) / ecount[&key(i1, i2)];
        diag[i1] += t2 + t3;
        diag[i2] += t1 + t3;
        diag[i3] += t1 + t2;
        rows[i1].push((i2, -t3));
        rows[i2].push((i1, -t3));
        rows[i2].push((i3, -t1));
        rows[i3].push((i2, -t1));
        rows[i3].push((i1, -t2));
        rows[i1].push((i3, -t2));
    }
    let active: Vec<bool> = (0..n).map(|i| varea[i] != 0.0).collect();
    for i in 0..n {
        if active[i] {
            diag[i] += h[i] / varea[i];
        }
    }
    let mut warning = None;
    for (j, b) in bones.iter().enumerate() {
        let mut rhs = vec![0.0f64; n];
        for i in 0..n {
            if closest[i][j] {
                rhs[i] = if active[i] { h[i] * pv[i] / varea[i] } else { 0.0 };
            }
        }
        let sol = cg_solve(&rows, &diag, &active, &rhs);
        let mut w: Vec<f64> = vec![0.0; n];
        match sol {
            Some(x) => {
                for i in 0..n {
                    w[i] = if active[i] { x[i] } else if closest[i][j] && h[i] > 0.0 { pv[i] } else { 0.0 };
                }
            }
            None => {
                warning.get_or_insert_with(|| "bone heat: no solution for one or more bones".to_string());
            }
        }
        let group = w.into_iter().enumerate().filter_map(|(i, x)| {
            let weight = if x < 0.025 {
                return None;
            } else if x < 0.05 {
                (x - 0.025) / (0.05 - 0.025) * 0.05
            } else {
                x
            };
            (weight > 0.0).then_some((i, weight))
        });
        write_group(mesh, b, sparse, group)?;
    }
    Ok(warning)
}

/// Jacobi-preconditioned conjugate gradients on the rows marked `active` (a symmetric matrix
/// given as off-diagonal `rows` plus `diag`). `None` when it does not converge.
fn cg_solve(rows: &[Vec<(usize, f64)>], diag: &[f64], active: &[bool], b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    let mul = |x: &[f64], y: &mut [f64]| {
        for i in 0..n {
            if !active[i] {
                y[i] = 0.0;
                continue;
            }
            let mut s = diag[i] * x[i];
            for &(j, a) in &rows[i] {
                if active[j] {
                    s += a * x[j];
                }
            }
            y[i] = s;
        }
    };
    let pre: Vec<f64> = (0..n).map(|i| if active[i] && diag[i] > 0.0 { 1.0 / diag[i] } else { 0.0 }).collect();
    let mut x = vec![0.0; n];
    let mut r: Vec<f64> = (0..n).map(|i| if active[i] { b[i] } else { 0.0 }).collect();
    let bn = r.iter().map(|v| v * v).sum::<f64>().sqrt();
    if bn == 0.0 {
        return Some(x);
    }
    let mut z: Vec<f64> = (0..n).map(|i| r[i] * pre[i]).collect();
    let mut p = z.clone();
    let mut rz: f64 = (0..n).map(|i| r[i] * z[i]).sum();
    let mut ap = vec![0.0; n];
    for _ in 0..(20 * n).max(200) {
        mul(&p, &mut ap);
        let pap: f64 = (0..n).map(|i| p[i] * ap[i]).sum();
        if pap <= 0.0 || !pap.is_finite() {
            return None;
        }
        let alpha = rz / pap;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        let rn = r.iter().map(|v| v * v).sum::<f64>().sqrt();
        if rn <= 1e-13 * bn {
            return Some(x);
        }
        for i in 0..n {
            z[i] = r[i] * pre[i];
        }
        let rz2: f64 = (0..n).map(|i| r[i] * z[i]).sum();
        let beta = rz2 / rz;
        rz = rz2;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
    }
    Some(x)
}

/// Skinning: each vertex moves by the bones of the vertex groups named after them (Blender's
/// Armature modifier with Vertex Groups), linear blend or, with `preserve_volume`, dual
/// quaternions (Blender's Preserve Volume). `rot` adds world-axis Euler XYZ rotations (degrees)
/// about the bones' heads on top of their pose channels. Bones move to their posed places.
pub fn pose(mesh: &PolyMesh, rot: &[(String, Vec3)]) -> Result<PolyMesh, String> {
    pose_with(mesh, rot, false)
}

/// [`pose`] with Blender's Preserve Volume (dual quaternion skinning) switchable.
pub fn pose_with(mesh: &PolyMesh, rot: &[(String, Vec3)], preserve_volume: bool) -> Result<PolyMesh, String> {
    let opts = crate::armature_blender::ArmatureOptions { preserve_volume, world_rot: rot.to_vec(), ..crate::armature_blender::ArmatureOptions::blender() };
    crate::armature_blender::armature_deform(mesh, &opts)
}

/// Per-vertex glTF skin attributes: `JOINTS_0` indices and `WEIGHTS_0` weights.
pub type SkinData = (Vec<[u16; 4]>, Vec<[f32; 4]>);

/// A bone's weights and optional group membership.
/// Read the layers once so missing groups do not trigger repeated topology checks.
pub(crate) struct BoneGroup<'a> {
    pub index: usize,
    pub weights: &'a [f32],
    pub members: Option<&'a [f32]>,
}

pub(crate) fn bone_groups(mesh: &PolyMesh) -> Result<Vec<BoneGroup<'_>>, String> {
    let layers: HashMap<_, _> = at::layers(mesh).iter().map(|l| (l.name.as_str(), l)).collect();
    let mut groups = Vec::new();
    for (index, b) in at::bones(mesh).iter().enumerate() {
        let Some(l) = layers.get(b.name.as_str()) else { continue };
        if l.domain != at::Domain::Point || l.ty != at::AttrType::Float || l.data.len() != mesh.verts.len()
            || l.data.iter().any(|w| !(0.0..=1.0).contains(w))
        {
            return Err(format!("bone '{}': expected one finite weight in 0..1 per vertex", b.name));
        }
        let members = if let Some(m) = layers.get(at::members_name(&b.name).as_str()) {
            if m.domain != at::Domain::Point || m.ty != at::AttrType::Bool || m.data.len() != mesh.verts.len()
                || m.data.iter().zip(&l.data).any(|(&flag, &w)| !flag.is_finite() || (flag <= 0.5 && w > 0.0))
            {
                return Err(format!("bone '{}': invalid group membership; assign weights with vgroup()", b.name));
            }
            Some(m.data.as_slice())
        } else {
            None
        };
        groups.push(BoneGroup { index, weights: &l.data, members });
    }
    Ok(groups)
}

/// Count vertices whose GLB weights will differ from the stored groups.
pub(crate) fn skin_warnings(mesh: &PolyMesh, name: &str, warnings: &mut Vec<String>) {
    if at::bones(mesh).is_empty() {
        return;
    }
    let groups = match bone_groups(mesh) {
        Ok(groups) => groups,
        Err(e) => {
            warnings.push(format!("part '{name}': {e}"));
            return;
        }
    };
    let mut counts = vec![0u16; mesh.verts.len()];
    for group in groups {
        for (n, &w) in counts.iter_mut().zip(group.weights) {
            *n = n.saturating_add(u16::from(w > 0.0));
        }
    }
    let over = counts.iter().filter(|&&n| n > 4).count();
    let empty = counts.iter().filter(|&&n| n == 0).count();
    if over > 0 {
        warnings.push(format!("part '{name}': GLB keeps only the four strongest weights on {over} vertices and renormalizes them"));
    }
    if empty > 0 {
        warnings.push(format!("part '{name}': GLB assigns {empty} unweighted vertices to joint 0"));
    }
}

/// Return up to four normalized weights per vertex, or None for a missing or invalid rig.
/// Use the GLB writer to get a validation error.
pub fn joints_weights(mesh: &PolyMesh) -> Option<SkinData> {
    checked_joints_weights(mesh).ok().flatten()
}

pub(crate) fn checked_joints_weights(mesh: &PolyMesh) -> Result<Option<SkinData>, String> {
    let bones = at::bones(mesh);
    if bones.is_empty() {
        return Ok(None);
    }
    check_bones(bones)?;
    let groups = bone_groups(mesh)?;
    let mut j = Vec::with_capacity(mesh.verts.len());
    let mut w = Vec::with_capacity(mesh.verts.len());
    let mut v = Vec::new();
    for i in 0..mesh.verts.len() {
        v.clear();
        for g in &groups {
            let weight = g.weights[i];
            if weight > 0.0 {
                v.push((weight as f64, g.index));
            }
        }
        v.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        v.truncate(4);
        let sum: f64 = v.iter().map(|x| x.0).sum();
        let mut jj = [0u16; 4];
        let mut ww = [0f32; 4];
        if sum <= 0.0 {
            // Unweighted: follow the root bone.
            ww[0] = 1.0;
        } else {
            for (s, (x, k)) in v.iter().enumerate() {
                jj[s] = *k as u16;
                ww[s] = (*x / sum) as f32;
            }
        }
        j.push(jj);
        w.push(ww);
    }
    Ok(Some((j, w)))
}

/// When `to` is an affine image of `from` (a move, rotation, scale or mirror of the whole
/// part), the map `(rows, t)`; `None` otherwise or when it is the identity.
pub fn fit_affine(from: &[Vec3], to: &[Vec3]) -> Option<Rigid> {
    if from.len() != to.len() || from.len() < 4 {
        return None;
    }
    let v0 = 0usize;
    let far = |pts: &[usize], f: &dyn Fn(Vec3) -> f64| -> usize {
        (0..from.len()).filter(|i| !pts.contains(i)).max_by(|&a, &b| f(from[a]).total_cmp(&f(from[b]))).unwrap_or(0)
    };
    let v1 = far(&[v0], &|p| (p - from[v0]).len());
    let a = from[v1] - from[v0];
    let v2 = far(&[v0, v1], &|p| a.cross(p - from[v0]).len());
    let n = a.cross(from[v2] - from[v0]);
    let v3 = far(&[v0, v1, v2], &|p| n.dot(p - from[v0]).abs());
    let e = [from[v1] - from[v0], from[v2] - from[v0], from[v3] - from[v0]];
    let f = [to[v1] - to[v0], to[v2] - to[v0], to[v3] - to[v0]];
    let size = e[0].len().fmax(1e-12);
    if n.dot(e[2]).abs() < 1e-9 * size * size * size {
        return None; // flat part: the fit is not determined
    }
    let det = e[0].dot(e[1].cross(e[2]));
    let inv = [e[1].cross(e[2]) * (1.0 / det), e[2].cross(e[0]) * (1.0 / det), e[0].cross(e[1]) * (1.0 / det)];
    let row = |i: usize| inv[0] * comp(f[0], i) + inv[1] * comp(f[1], i) + inv[2] * comp(f[2], i);
    let rows = [row(0), row(1), row(2)];
    let m0 = Rigid { rows, t: Vec3::ZERO };
    let t = to[v0] - m0.apply(from[v0]);
    let m = Rigid { rows, t };
    let tol = 1e-9 * size.fmax(1.0);
    if from.iter().zip(to).any(|(p, q)| (m.apply(*p) - *q).len() > tol) {
        return None;
    }
    let ident = (rows[0] - Vec3::X).len() + (rows[1] - Vec3::Y).len() + (rows[2] - Vec3::Z).len() + t.len() < 1e-12;
    if ident { None } else { Some(m) }
}
