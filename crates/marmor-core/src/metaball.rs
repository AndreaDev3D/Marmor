//! Metaballs (parity backlog C6): Blender's metaball field polygonised into a closed solid.
//!
//! Each element adds `stiffness * (1 - d^2 / r^2)^3` inside its radius (subtracts it when
//! negative), where `d` is the distance to the element's core: a point (ball), a segment
//! (capsule), a rectangle (plane), a box (cube), or a point with the distance scaled per axis
//! (ellipsoid) — Blender's `densfunc`. The surface is where the sum equals `threshold`. It is
//! polygonised with marching tetrahedra on a regular grid (six tetrahedra per cube along one
//! diagonal everywhere), which gives a closed, manifold triangle mesh without ambiguous cases.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::collections::HashMap;

/// Element core shapes (Blender's metaball types).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaShape {
    Ball,
    /// A segment along local X of half-length `size.x` (Blender "Capsule").
    Capsule,
    /// A rectangle in local XY of half-sizes `size.x`, `size.y`.
    Plane,
    /// A box of half-sizes `size`.
    Cube,
    /// A ball with its radius scaled by `size` per local axis.
    Ellipsoid,
}

impl MetaShape {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "ball" | "sphere" => Ok(Self::Ball),
            "capsule" | "tube" => Ok(Self::Capsule),
            "plane" => Ok(Self::Plane),
            "cube" | "box" => Ok(Self::Cube),
            "ellipsoid" => Ok(Self::Ellipsoid),
            other => Err(format!("unknown metaball shape '{other}' (ball, capsule, plane, cube, ellipsoid)")),
        }
    }
}

/// One metaball element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetaElem {
    pub shape: MetaShape,
    pub pos: Vec3,
    pub radius: f64,
    pub stiffness: f64,
    pub negative: bool,
    /// Half-sizes of the core (capsule x; plane x, y; cube x, y, z) or the axis scales of an
    /// ellipsoid.
    pub size: Vec3,
    /// Euler XYZ rotation in degrees, as `rot=` on parts.
    pub rot_deg: Vec3,
}

/// Grid budget: most grid cells in total.
const MAX_CELLS: usize = 4_000_000;

struct Prepared {
    e: MetaElem,
    /// World to local rotation (transpose of the element's rotation).
    inv: [[f64; 3]; 3],
    r2: f64,
}

impl Prepared {
    fn density(&self, p: Vec3) -> f64 {
        let mut d = (p - self.e.pos).mul_mat3(&self.inv);
        let s = self.e.size;
        let clamp = |v: f64, h: f64| if v > h { v - h } else if v < -h { v + h } else { 0.0 };
        match self.e.shape {
            MetaShape::Ball => {}
            MetaShape::Capsule => d.x = clamp(d.x, s.x),
            MetaShape::Plane => {
                d.x = clamp(d.x, s.x);
                d.y = clamp(d.y, s.y);
            }
            MetaShape::Cube => {
                d.x = clamp(d.x, s.x);
                d.y = clamp(d.y, s.y);
                d.z = clamp(d.z, s.z);
            }
            MetaShape::Ellipsoid => d = Vec3::new(d.x / s.x, d.y / s.y, d.z / s.z),
        }
        let q = 1.0 - d.len_sq() / self.r2;
        if q <= 0.0 {
            return 0.0;
        }
        let f = self.e.stiffness * q * q * q;
        if self.e.negative {
            -f
        } else {
            f
        }
    }

    /// World-space box that holds the element's influence.
    fn reach(&self) -> (Vec3, Vec3) {
        let s = self.e.size;
        let ext = match self.e.shape {
            MetaShape::Ball => 0.0,
            MetaShape::Capsule => s.x,
            MetaShape::Plane => s.x.fhypot(s.y),
            MetaShape::Cube => s.len(),
            MetaShape::Ellipsoid => 0.0,
        };
        let r = match self.e.shape {
            MetaShape::Ellipsoid => self.e.radius * s.x.fmax(s.y).fmax(s.z),
            _ => self.e.radius + ext,
        };
        let h = Vec3::new(r, r, r);
        (self.e.pos - h, self.e.pos + h)
    }
}

fn transpose(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut t = [[0.0; 3]; 3];
    for (i, row) in m.iter().enumerate() {
        for (j, v) in row.iter().enumerate() {
            t[j][i] = *v;
        }
    }
    t
}

/// Polygonise the metaball field into a closed solid. `cell` is the grid spacing (Blender's
/// resolution); 0 picks one from the elements (the smallest radius / 4, within the budget).
pub fn make_metaball(elems: &[MetaElem], threshold: f64, cell: f64, op_id: u32) -> Result<PolyMesh, String> {
    if elems.is_empty() {
        return Err("metaball: needs at least one element".into());
    }
    if elems.len() > 1024 {
        return Err("metaball: more than 1024 elements".into());
    }
    if !threshold.is_finite() || threshold <= 0.0 {
        return Err(format!("metaball: threshold must be > 0 (got {threshold})"));
    }
    let mut prep = Vec::with_capacity(elems.len());
    for (i, e) in elems.iter().enumerate() {
        let finite = e.pos.is_finite() && e.size.is_finite() && e.rot_deg.is_finite() && e.radius.is_finite() && e.stiffness.is_finite();
        if !finite || e.radius <= 0.0 || e.stiffness <= 0.0 {
            return Err(format!("metaball: element {i} needs a finite position, radius > 0 and stiffness > 0"));
        }
        if e.size.x < 0.0 || e.size.y < 0.0 || e.size.z < 0.0 || (e.shape == MetaShape::Ellipsoid && e.size.x.fmin(e.size.y).fmin(e.size.z) <= 0.0) {
            return Err(format!("metaball: element {i} has a negative size (ellipsoid scales must be > 0)"));
        }
        let rot = Vec3::euler_xyz_deg_matrix(e.rot_deg.x, e.rot_deg.y, e.rot_deg.z);
        // `mul_mat3` applies the matrix as rotate_deg does; its transpose undoes it.
        prep.push(Prepared { e: *e, inv: transpose(rot), r2: e.radius * e.radius });
    }
    // The solid can only be where positive elements reach.
    let (mut lo, mut hi) = (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in prep.iter().filter(|p| !p.e.negative) {
        let (a, b) = p.reach();
        lo = lo.min(a);
        hi = hi.max(b);
    }
    if !lo.is_finite() {
        return Err("metaball: only negative elements; nothing to show".into());
    }
    let span = hi - lo;
    let longest = span.x.fmax(span.y).fmax(span.z);
    let min_r = prep.iter().filter(|p| !p.e.negative).map(|p| p.e.radius).fold(f64::INFINITY, f64::fmin);
    let h = if cell.is_finite() && cell > 0.0 { cell } else { (min_r / 8.0).fmax(longest / 1024.0) };
    // One empty cell of margin all round keeps the surface closed.
    let origin = lo - Vec3::new(h, h, h);
    let dims = |s: f64| (s / h).ceil() as usize + 2;
    let (nx, ny, nz) = (dims(span.x), dims(span.y), dims(span.z));
    if nx * ny * nz > MAX_CELLS {
        let h2 = h * ((nx * ny * nz) as f64 / MAX_CELLS as f64).fcbrt() * 1.01;
        return make_metaball(elems, threshold, h2, op_id);
    }
    let (px, py) = (nx + 1, ny + 1);
    let gidx = |x: usize, y: usize, z: usize| (z * py + y) * px + x;
    let gpos = |x: usize, y: usize, z: usize| origin + Vec3::new(x as f64 * h, y as f64 * h, z as f64 * h);
    let mut field = vec![-threshold; px * py * (nz + 1)];
    // Each element only adds inside its reach box.
    let cell_of = |v: f64, o: f64, n: usize| -> usize { (((v - o) / h).floor().fmax(0.0) as usize).min(n) };
    for e in &prep {
        let (a, b) = e.reach();
        let (x0, x1) = (cell_of(a.x, origin.x, nx), (cell_of(b.x, origin.x, nx) + 1).min(nx));
        let (y0, y1) = (cell_of(a.y, origin.y, ny), (cell_of(b.y, origin.y, ny) + 1).min(ny));
        let (z0, z1) = (cell_of(a.z, origin.z, nz), (cell_of(b.z, origin.z, nz) + 1).min(nz));
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    field[gidx(x, y, z)] += e.density(gpos(x, y, z));
                }
            }
        }
    }
    let inside = |v: f64| v > 0.0;
    if !field.iter().any(|&v| inside(v)) {
        return Err(format!(
            "metaball: the field never reaches threshold {threshold} (raise stiffness, lower the threshold or move elements closer)"
        ));
    }

    let mut m = PolyMesh::new();
    let mut edge_vert: HashMap<(usize, usize), usize> = HashMap::new();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    // Cube corner c = x + 2y + 4z; six tetrahedra around the 0-7 diagonal.
    const TETS: [[usize; 4]; 6] = [[0, 1, 3, 7], [0, 3, 2, 7], [0, 2, 6, 7], [0, 6, 4, 7], [0, 4, 5, 7], [0, 5, 1, 7]];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let corner = |c: usize| gidx(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1));
                let ids: [usize; 8] = std::array::from_fn(corner);
                let any_in = ids.iter().any(|&i| inside(field[i]));
                let any_out = ids.iter().any(|&i| !inside(field[i]));
                if !(any_in && any_out) {
                    continue;
                }
                for t in TETS {
                    let v: [usize; 4] = [ids[t[0]], ids[t[1]], ids[t[2]], ids[t[3]]];
                    let ins: Vec<usize> = v.iter().copied().filter(|&i| inside(field[i])).collect();
                    let outs: Vec<usize> = v.iter().copied().filter(|&i| !inside(field[i])).collect();
                    if ins.is_empty() || outs.is_empty() {
                        continue;
                    }
                    let mut pt = |a: usize, b: usize, m: &mut PolyMesh| -> usize {
                        let k = if a < b { (a, b) } else { (b, a) };
                        *edge_vert.entry(k).or_insert_with(|| {
                            let (fa, fb) = (field[k.0], field[k.1]);
                            let t = (fa / (fa - fb)).clamp(0.02, 0.98);
                            let pos_of = |g: usize| {
                                let xx = g % px;
                                let yy = (g / px) % py;
                                let zz = g / (px * py);
                                gpos(xx, yy, zz)
                            };
                            m.add_vert(pos_of(k.0).lerp(pos_of(k.1), t))
                        })
                    };
                    let pts: Vec<usize> = match (ins.len(), outs.len()) {
                        (1, 3) => outs.iter().map(|&o| pt(ins[0], o, &mut m)).collect(),
                        (3, 1) => ins.iter().map(|&i| pt(i, outs[0], &mut m)).collect(),
                        _ => vec![pt(ins[0], outs[0], &mut m), pt(ins[0], outs[1], &mut m), pt(ins[1], outs[1], &mut m), pt(ins[1], outs[0], &mut m)],
                    };
                    let centre = |list: &[usize]| {
                        list.iter().fold(Vec3::ZERO, |acc, &g| {
                            let (xx, yy, zz) = (g % px, (g / px) % py, g / (px * py));
                            acc + gpos(xx, yy, zz)
                        }) / list.len() as f64
                    };
                    let outward = centre(&outs) - centre(&ins);
                    let mut emit = |a: usize, b: usize, c: usize| {
                        let n = (m.verts[b] - m.verts[a]).cross(m.verts[c] - m.verts[a]);
                        if n.dot(outward) >= 0.0 {
                            tris.push([a, b, c]);
                        } else {
                            tris.push([a, c, b]);
                        }
                    };
                    emit(pts[0], pts[1], pts[2]);
                    if pts.len() == 4 {
                        emit(pts[0], pts[2], pts[3]);
                    }
                }
            }
        }
    }
    for [a, b, c] in tris {
        if a != b && b != c && a != c {
            m.add_face(smallvec::SmallVec::<[usize; 4]>::from_slice(&[a, b, c]), op_id, Some("metaball"));
        }
    }
    Ok(m)
}
