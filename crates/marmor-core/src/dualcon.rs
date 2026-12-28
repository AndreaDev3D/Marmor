// SPDX-FileCopyrightText: 2002-2023 Blender Authors
// SPDX-License-Identifier: GPL-2.0-or-later
//! Port of Blender's dual-contouring octree remesher (`intern/dualcon`, Blender v5.1.0), the
//! engine of the Remesh modifier's Blocks / Smooth / Sharp modes.
//!
//! The port keeps Blender's numeric types (int64 projections, `float` grid coordinates and QEF
//! data), traversal orders and output order. Blender's `MemoryAllocator` is emulated by one slot
//! arena per allocation size with the same LIFO free stacks, so node reuse is identical.
//! Sharp mode's `Eigen::JacobiSVD<Matrix3f>` is ported from the Eigen commit Blender 5.1 pins
//! (8a1083e9bf41).
#![expect(clippy::needless_range_loop, reason = "index loops mirror Blender's C++ loops one to one")]

use crate::fmath::Fmath;
use crate::dualcon_tables::MANIFOLD_TABLE;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::smallvec;
use std::collections::VecDeque;

/// Blender's `DualConMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualconMode {
    /// `DUALCON_CENTROID` (Remesh "Blocks").
    Centroid,
    /// `DUALCON_MASS_POINT` (Remesh "Smooth").
    MassPoint,
    /// `DUALCON_SHARP_FEATURES` (Remesh "Sharp").
    SharpFeatures,
}

/// Blender's `DualConInput`, with triangles given directly as vertex indices.
pub struct DualconInput<'a> {
    pub co: &'a [[f32; 3]],
    pub tris: &'a [[u32; 3]],
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/* ---------------------------------------------------------------------------------------------
 * Constants and tables (Projections.cpp, octree.cpp).
 * ------------------------------------------------------------------------------------------- */

const GRID_DIMENSION: i32 = 20;
const NUM_AXES: usize = 13;
const EDGE_FLOATS: usize = 4;
/// `Octree::use_manifold`, hard-wired to false in Blender's constructor.
const USE_MANIFOLD: bool = false;
const NONE: u32 = u32::MAX;

const VERTMAP: [[i32; 3]; 8] = [[0, 0, 0], [0, 0, 1], [0, 1, 0], [0, 1, 1], [1, 0, 0], [1, 0, 1], [1, 1, 0], [1, 1, 1]];
const EDGEMAP: [[usize; 2]; 12] =
    [[0, 4], [1, 5], [2, 6], [3, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 1], [2, 3], [4, 5], [6, 7]];
const FACE_MAP: [[usize; 4]; 6] = [[4, 8, 5, 9], [6, 10, 7, 11], [0, 8, 1, 10], [2, 9, 3, 11], [0, 4, 2, 6], [1, 5, 3, 7]];
const CELL_PROC_FACE_MASK: [[usize; 3]; 12] = [
    [0, 4, 0],
    [1, 5, 0],
    [2, 6, 0],
    [3, 7, 0],
    [0, 2, 1],
    [4, 6, 1],
    [1, 3, 1],
    [5, 7, 1],
    [0, 1, 2],
    [2, 3, 2],
    [4, 5, 2],
    [6, 7, 2],
];
const CELL_PROC_EDGE_MASK: [[usize; 5]; 6] =
    [[0, 1, 2, 3, 0], [4, 5, 6, 7, 0], [0, 4, 1, 5, 1], [2, 6, 3, 7, 1], [0, 2, 4, 6, 2], [1, 3, 5, 7, 2]];
const FACE_PROC_FACE_MASK: [[[usize; 3]; 4]; 3] = [
    [[4, 0, 0], [5, 1, 0], [6, 2, 0], [7, 3, 0]],
    [[2, 0, 1], [6, 4, 1], [3, 1, 1], [7, 5, 1]],
    [[1, 0, 2], [3, 2, 2], [5, 4, 2], [7, 6, 2]],
];
const FACE_PROC_EDGE_MASK: [[[usize; 6]; 4]; 3] = [
    [[1, 4, 0, 5, 1, 1], [1, 6, 2, 7, 3, 1], [0, 4, 6, 0, 2, 2], [0, 5, 7, 1, 3, 2]],
    [[0, 2, 3, 0, 1, 0], [0, 6, 7, 4, 5, 0], [1, 2, 0, 6, 4, 2], [1, 3, 1, 7, 5, 2]],
    [[1, 1, 0, 3, 2, 0], [1, 5, 4, 7, 6, 0], [0, 1, 5, 0, 4, 1], [0, 3, 7, 2, 6, 1]],
];
const EDGE_PROC_EDGE_MASK: [[[usize; 5]; 2]; 3] =
    [[[3, 2, 1, 0, 0], [7, 6, 5, 4, 0]], [[5, 1, 4, 0, 1], [7, 3, 6, 2, 1]], [[6, 4, 2, 0, 2], [7, 5, 3, 1, 2]]];
const PROCESS_EDGE_MASK: [[usize; 4]; 3] = [[3, 2, 1, 0], [7, 5, 6, 4], [11, 10, 9, 8]];
const DIR_CELL: [[[i32; 3]; 4]; 3] = [
    [[0, -1, -1], [0, -1, 0], [0, 0, -1], [0, 0, 0]],
    [[-1, 0, -1], [-1, 0, 0], [0, 0, -1], [0, 0, 0]],
    [[-1, -1, 0], [-1, 0, 0], [0, -1, 0], [0, 0, 0]],
];
const DIR_EDGE: [[usize; 4]; 3] = [[3, 2, 1, 0], [7, 6, 5, 4], [11, 10, 9, 8]];

/// `Octree::numEdgeTable` (built in `Octree::buildTable`).
const NUM_EDGE_TABLE: [usize; 8] = [0, 1, 1, 2, 1, 2, 2, 3];

/// `Octree::edgeCountTable` (built in `Octree::buildTable`).
fn edge_count_table(mask: u8, j: usize) -> usize {
    (mask & ((1u8 << j) - 1)).count_ones() as usize
}

/* ---------------------------------------------------------------------------------------------
 * Projections.cpp: CubeTriangleIsect.
 * ------------------------------------------------------------------------------------------- */

/// `TriangleProjection` (the inheritable part of `CubeTriangleIsect`).
struct TriangleProjection {
    tri_proj: [[i64; 2]; NUM_AXES],
    norm: [f64; 3],
}

/// `CubeProjection`.
#[derive(Clone, Copy, Default)]
struct CubeProjection {
    origin: i64,
    edges: [i64; 3],
    min: i64,
    max: i64,
}

/// `CubeTriangleIsect` (its `inherit` pointer is passed alongside).
#[derive(Clone, Copy)]
struct CubeTriangleIsect {
    cube_proj: [CubeProjection; NUM_AXES],
}

/// `crossProduct(int64_t ...)`.
fn cross_i64(a: [i64; 3], b: [i64; 3]) -> [i64; 3] {
    [
        a[1].wrapping_mul(b[2]).wrapping_sub(a[2].wrapping_mul(b[1])),
        a[2].wrapping_mul(b[0]).wrapping_sub(a[0].wrapping_mul(b[2])),
        a[0].wrapping_mul(b[1]).wrapping_sub(a[1].wrapping_mul(b[0])),
    ]
}

/// `dotProduct(int64_t ...)`.
fn dot_i64(a: [i64; 3], b: [i64; 3]) -> i64 {
    a[0].wrapping_mul(b[0]).wrapping_add(a[1].wrapping_mul(b[1])).wrapping_add(a[2].wrapping_mul(b[2]))
}

impl CubeTriangleIsect {
    /// `CubeTriangleIsect(int64_t cube[2][3], int64_t tri[3][3], ...)` with `create_projection_axes`.
    fn new(cube: [[i64; 3]; 2], tri: [[i64; 3]; 3]) -> (Self, TriangleProjection) {
        let mut axes = [[0i64; 3]; NUM_AXES];
        axes[0] = [1, 0, 0];
        axes[1] = [0, 1, 0];
        axes[2] = [0, 0, 1];
        let mut tri_edges = [[0i64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                tri_edges[i][j] = tri[(i + 1) % 3][j].wrapping_sub(tri[i][j]);
            }
        }
        axes[3] = cross_i64(tri_edges[0], tri_edges[1]);
        let mut ct = 4;
        for i in 0..3 {
            for j in 0..3 {
                axes[ct] = cross_i64(axes[j], tri_edges[i]);
                ct += 1;
            }
        }

        // Normalized face normal (double).
        let dedge1 = [
            tri[1][0] as f64 - tri[0][0] as f64,
            tri[1][1] as f64 - tri[0][1] as f64,
            tri[1][2] as f64 - tri[0][2] as f64,
        ];
        let dedge2 = [
            tri[2][0] as f64 - tri[1][0] as f64,
            tri[2][1] as f64 - tri[1][1] as f64,
            tri[2][2] as f64 - tri[1][2] as f64,
        ];
        let mut norm = [
            dedge1[1] * dedge2[2] - dedge1[2] * dedge2[1],
            dedge1[2] * dedge2[0] - dedge1[0] * dedge2[2],
            dedge1[0] * dedge2[1] - dedge1[1] * dedge2[0],
        ];
        let mut mag = norm[0] * norm[0] + norm[1] * norm[1] + norm[2] * norm[2];
        if mag > 0.0 {
            mag = mag.sqrt();
            norm[0] /= mag;
            norm[1] /= mag;
            norm[2] /= mag;
        }

        let mut cubeedge = [[0i64; 3]; 3];
        for i in 0..3 {
            cubeedge[i][i] = cube[1][i].wrapping_sub(cube[0][i]);
        }

        let mut cube_proj = [CubeProjection::default(); NUM_AXES];
        for axis in 0..NUM_AXES {
            let cp = &mut cube_proj[axis];
            cp.origin = dot_i64(axes[axis], cube[0]);
            for i in 0..3 {
                cp.edges[i] = dot_i64(axes[axis], cubeedge[i]);
            }
            let mut max = 0i64;
            let mut min = 0i64;
            for vm in &VERTMAP[1..] {
                let proj = (vm[0] as i64)
                    .wrapping_mul(cp.edges[0])
                    .wrapping_add((vm[1] as i64).wrapping_mul(cp.edges[1]))
                    .wrapping_add((vm[2] as i64).wrapping_mul(cp.edges[2]));
                max = max.max(proj);
                min = min.min(proj);
            }
            cp.min = min;
            cp.max = max;
        }

        let mut tri_proj = [[0i64; 2]; NUM_AXES];
        for axis in 0..NUM_AXES {
            let vts = [dot_i64(axes[axis], tri[0]), dot_i64(axes[axis], tri[1]), dot_i64(axes[axis], tri[2])];
            tri_proj[axis][0] = vts[0];
            tri_proj[axis][1] = vts[0];
            for &v in &vts[1..] {
                tri_proj[axis][0] = v.min(tri_proj[axis][0]);
                tri_proj[axis][1] = v.max(tri_proj[axis][1]);
            }
        }
        (Self { cube_proj }, TriangleProjection { tri_proj, norm })
    }

    /// `CubeTriangleIsect(CubeTriangleIsect *parent)`.
    fn from_parent(parent: &Self) -> Self {
        let mut cube_proj = parent.cube_proj;
        for cp in &mut cube_proj {
            for e in &mut cp.edges {
                *e >>= 1;
            }
            cp.min >>= 1;
            cp.max >>= 1;
        }
        Self { cube_proj }
    }

    /// `CubeTriangleIsect::getBoxMask`.
    fn get_box_mask(&self, inh: &TriangleProjection) -> u8 {
        let mut bmask = [[0i32; 2]; 3];
        let mut boxmask = 0u8;
        let child_len = self.cube_proj[0].edges[0] >> 1;
        for i in 0..3 {
            let mid = self.cube_proj[i].origin.wrapping_add(child_len);
            if mid >= inh.tri_proj[i][0] {
                bmask[i][0] = 1;
            }
            if mid < inh.tri_proj[i][1] {
                bmask[i][1] = 1;
            }
        }
        let mut ct = 0;
        for i in 0..2 {
            for j in 0..2 {
                for k in 0..2 {
                    boxmask |= ((bmask[0][i] & bmask[1][j] & bmask[2][k]) << ct) as u8;
                    ct += 1;
                }
            }
        }
        boxmask
    }

    /// `CubeTriangleIsect::shift`.
    fn shift(&mut self, off: [i32; 3]) {
        for cp in &mut self.cube_proj {
            let d = (off[0] as i64)
                .wrapping_mul(cp.edges[0])
                .wrapping_add((off[1] as i64).wrapping_mul(cp.edges[1]))
                .wrapping_add((off[2] as i64).wrapping_mul(cp.edges[2]));
            cp.origin = cp.origin.wrapping_add(d);
        }
    }

    /// `CubeTriangleIsect::isIntersecting`.
    fn is_intersecting(&self, inh: &TriangleProjection) -> bool {
        for i in 0..NUM_AXES {
            let proj0 = self.cube_proj[i].origin.wrapping_add(self.cube_proj[i].min);
            let proj1 = self.cube_proj[i].origin.wrapping_add(self.cube_proj[i].max);
            if proj0 > inh.tri_proj[i][1] || proj1 < inh.tri_proj[i][0] {
                return false;
            }
        }
        true
    }

    /// `CubeTriangleIsect::isIntersectingPrimary`.
    fn is_intersecting_primary(&self, inh: &TriangleProjection, edge_ind: usize) -> bool {
        for i in 0..NUM_AXES {
            let proj0 = self.cube_proj[i].origin;
            let proj1 = self.cube_proj[i].origin.wrapping_add(self.cube_proj[i].edges[edge_ind]);
            if proj0 < proj1 {
                if proj0 > inh.tri_proj[i][1] || proj1 < inh.tri_proj[i][0] {
                    return false;
                }
            } else if proj1 > inh.tri_proj[i][1] || proj0 < inh.tri_proj[i][0] {
                return false;
            }
        }
        true
    }

    /// `CubeTriangleIsect::getIntersectionPrimary`.
    fn get_intersection_primary(&self, inh: &TriangleProjection, edge_ind: usize) -> f32 {
        let i = 3;
        let proj0 = self.cube_proj[i].origin;
        let proj1 = self.cube_proj[i].origin.wrapping_add(self.cube_proj[i].edges[edge_ind]);
        let proj2 = inh.tri_proj[i][1];
        let d = proj1.wrapping_sub(proj0);
        let mut alpha: f64;
        if d == 0 {
            alpha = 0.5;
        } else {
            alpha = proj2.wrapping_sub(proj0) as f64 / d as f64;
            if !(0.0..=1.0).contains(&alpha) {
                alpha = 0.5;
            }
        }
        alpha as f32
    }
}

/* ---------------------------------------------------------------------------------------------
 * Eigen JacobiSVD<Matrix3f, ComputeFullU | ComputeFullV> (JacobiSVD.h, Jacobi.h).
 * ------------------------------------------------------------------------------------------- */

type M3 = [[f32; 3]; 3];

/// `Eigen::JacobiRotation<float>`.
#[derive(Clone, Copy)]
struct JacobiRotation {
    c: f32,
    s: f32,
}

impl JacobiRotation {
    /// `JacobiRotation::transpose`.
    fn transpose(self) -> Self {
        Self { c: self.c, s: -self.s }
    }

    /// `JacobiRotation::operator*`.
    fn mul(self, o: Self) -> Self {
        Self { c: self.c * o.c - self.s * o.s, s: self.c * o.s + self.s * o.c }
    }

    /// `JacobiRotation::makeJacobi(x, y, z)` for reals.
    fn make_jacobi(x: f32, y: f32, z: f32) -> Self {
        let deno = 2.0f32 * y.abs();
        if deno < f32::MIN_POSITIVE {
            return Self { c: 1.0, s: 0.0 };
        }
        let tau = (x - z) / deno;
        let w = (tau * tau + 1.0).sqrt();
        let t = if tau > 0.0 { 1.0 / (tau + w) } else { 1.0 / (tau - w) };
        let sign_t: f32 = if t > 0.0 { 1.0 } else { -1.0 };
        let n = 1.0 / (t * t + 1.0).sqrt();
        Self { c: n, s: -sign_t * (y / y.abs()) * t.abs() * n }
    }
}

/// `internal::apply_rotation_in_the_plane` (scalar path) on a pair of values.
#[inline]
fn rot_pair(x: &mut f32, y: &mut f32, c: f32, s: f32) {
    let xi = *x;
    let yi = *y;
    *x = c * xi + s * yi;
    *y = -s * xi + c * yi;
}

/// `MatrixBase::applyOnTheLeft(p, q, j)` on a 3x3 matrix (rows p and q).
fn apply_on_the_left(m: &mut M3, p: usize, q: usize, j: JacobiRotation) {
    if j.c == 1.0 && j.s == 0.0 {
        return;
    }
    for i in 0..3 {
        let (mut x, mut y) = (m[p][i], m[q][i]);
        rot_pair(&mut x, &mut y, j.c, j.s);
        m[p][i] = x;
        m[q][i] = y;
    }
}

/// `MatrixBase::applyOnTheRight(p, q, j)` on a 3x3 matrix (columns p and q, rotation `j^T`).
fn apply_on_the_right(m: &mut M3, p: usize, q: usize, j: JacobiRotation) {
    let jt = j.transpose();
    if jt.c == 1.0 && jt.s == 0.0 {
        return;
    }
    for i in 0..3 {
        let (mut x, mut y) = (m[i][p], m[i][q]);
        rot_pair(&mut x, &mut y, jt.c, jt.s);
        m[i][p] = x;
        m[i][q] = y;
    }
}

/// `internal::real_2x2_jacobi_svd`: returns `(j_left, j_right)`.
fn real_2x2_jacobi_svd(w: &M3, p: usize, q: usize) -> (JacobiRotation, JacobiRotation) {
    let mut m = [[w[p][p], w[p][q]], [w[q][p], w[q][q]]];
    let t = m[0][0] + m[1][1];
    let d = m[1][0] - m[0][1];
    let rot1 = if d.abs() < f32::MIN_POSITIVE {
        JacobiRotation { c: 1.0, s: 0.0 }
    } else {
        let u = t / d;
        let tmp = (1.0 + u * u).sqrt();
        JacobiRotation { c: u / tmp, s: 1.0 / tmp }
    };
    // m.applyOnTheLeft(0, 1, rot1)
    if !(rot1.c == 1.0 && rot1.s == 0.0) {
        for i in 0..2 {
            let (mut x, mut y) = (m[0][i], m[1][i]);
            rot_pair(&mut x, &mut y, rot1.c, rot1.s);
            m[0][i] = x;
            m[1][i] = y;
        }
    }
    let j_right = JacobiRotation::make_jacobi(m[0][0], m[0][1], m[1][1]);
    let j_left = rot1.mul(j_right.transpose());
    (j_left, j_right)
}

/// `JacobiSVD<Matrix3f, ComputeFullU | ComputeFullV>::compute_impl`: returns `(U, singular values, V)`.
fn jacobi_svd3(a: &M3) -> (M3, [f32; 3], M3) {
    let precision = 2.0f32 * f32::EPSILON;
    let consider_as_zero = f32::MIN_POSITIVE;

    // maxCoeff<PropagateNaN>() of |a|.
    let mut scale = 0.0f32;
    let mut has_nan = false;
    for row in a {
        for &v in row {
            if v.is_nan() {
                has_nan = true;
            }
            if v.abs() > scale {
                scale = v.abs();
            }
        }
    }
    if has_nan || !scale.is_finite() {
        // InvalidInput: singular values zeroed, U and V left uncomputed (zero here).
        return ([[0.0; 3]; 3], [0.0; 3], [[0.0; 3]; 3]);
    }
    if scale == 0.0 {
        scale = 1.0;
    }

    let mut w = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            w[r][c] = a[r][c] / scale;
        }
    }
    let mut u = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut v = u;

    let mut max_diag = w[0][0].abs();
    for i in 1..3 {
        let d = w[i][i].abs();
        if d > max_diag {
            max_diag = d;
        }
    }

    let maxi = |a: f32, b: f32| if a < b { b } else { a };
    let mut finished = false;
    while !finished {
        finished = true;
        for p in 1..3 {
            for q in 0..p {
                let threshold = maxi(consider_as_zero, precision * max_diag);
                if w[p][q].abs() > threshold || w[q][p].abs() > threshold {
                    finished = false;
                    let (j_left, j_right) = real_2x2_jacobi_svd(&w, p, q);
                    apply_on_the_left(&mut w, p, q, j_left);
                    apply_on_the_right(&mut u, p, q, j_left.transpose());
                    apply_on_the_right(&mut w, p, q, j_right);
                    apply_on_the_right(&mut v, p, q, j_right);
                    max_diag = maxi(max_diag, maxi(w[p][p].abs(), w[q][q].abs()));
                }
            }
        }
    }

    let mut sv = [0.0f32; 3];
    for i in 0..3 {
        let a = w[i][i];
        sv[i] = a.abs();
        if a < 0.0 {
            for r in 0..3 {
                u[r][i] = -u[r][i];
            }
        }
    }
    for s in &mut sv {
        *s *= scale;
    }

    // Sort in descending order (maxCoeff(&pos) keeps the first maximum).
    for i in 0..3 {
        let mut pos = 0;
        let mut maxv = sv[i];
        for k in 1..(3 - i) {
            if sv[i + k] > maxv {
                maxv = sv[i + k];
                pos = k;
            }
        }
        if maxv == 0.0 {
            break;
        }
        if pos != 0 {
            pos += i;
            sv.swap(i, pos);
            for r in 0..3 {
                u[r].swap(i, pos);
                v[r].swap(i, pos);
            }
        }
    }
    (u, sv, v)
}

/// `pseudoInverse` (octree.cpp): `V * diag(1/s or 0) * U^T`, with Eigen's unrolled sum order.
fn pseudo_inverse(a: &M3, tolerance: f32) -> M3 {
    let (u, sv, v) = jacobi_svd3(a);
    let mut d = [0.0f32; 3];
    for i in 0..3 {
        d[i] = if sv[i].abs() > tolerance { 1.0 / sv[i] } else { 0.0 };
    }
    let mut r = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let e0 = (v[i][0] * d[0]) * u[j][0];
            let e1 = (v[i][1] * d[1]) * u[j][1];
            let e2 = (v[i][2] * d[2]) * u[j][2];
            r[i][j] = e0 + (e1 + e2);
        }
    }
    r
}

/// `solve_least_squares` (octree.cpp).
fn solve_least_squares(half_a: &[f32; 6], b: &[f32; 3], midpoint: &[f32; 3]) -> [f32; 3] {
    let a = [
        [half_a[0], half_a[1], half_a[2]],
        [half_a[1], half_a[3], half_a[4]],
        [half_a[2], half_a[4], half_a[5]],
    ];
    let pinv = pseudo_inverse(&a, 0.1);
    let nmp = [-midpoint[0], -midpoint[1], -midpoint[2]];
    let mut b2 = [0.0f32; 3];
    for i in 0..3 {
        b2[i] = b[i] + (a[i][0] * nmp[0] + (a[i][1] * nmp[1] + a[i][2] * nmp[2]));
    }
    let mut r = [0.0f32; 3];
    for i in 0..3 {
        r[i] = (pinv[i][0] * b2[0] + (pinv[i][1] * b2[1] + pinv[i][2] * b2[2])) + midpoint[i];
    }
    r
}

/// `mass_point` (octree.cpp).
fn mass_point(mp: &mut [f32; 3], pts: &[[f32; 3]; 12], parity: &[bool; 12]) {
    let mut ec = 0;
    for i in 0..12 {
        if parity[i] {
            mp[0] += pts[i][0];
            mp[1] += pts[i][1];
            mp[2] += pts[i][2];
            ec += 1;
        }
    }
    if ec == 0 {
        return;
    }
    mp[0] /= ec as f32;
    mp[1] /= ec as f32;
    mp[2] /= ec as f32;
}

/// `minimize` (octree.cpp).
fn minimize(rvalue: &mut [f32; 3], mp: &mut [f32; 3], pts: &[[f32; 3]; 12], norms: &[[f32; 3]; 12], parity: &[bool; 12]) {
    let mut ata = [0.0f32; 6];
    let mut atb = [0.0f32; 3];
    let mut ec = 0;
    for i in 0..12 {
        if parity[i] {
            let n = norms[i];
            let p = pts[i];
            ata[0] += n[0] * n[0];
            ata[1] += n[0] * n[1];
            ata[2] += n[0] * n[2];
            ata[3] += n[1] * n[1];
            ata[4] += n[1] * n[2];
            ata[5] += n[2] * n[2];
            let pn = p[0] * n[0] + p[1] * n[1] + p[2] * n[2];
            atb[0] += n[0] * pn;
            atb[1] += n[1] * pn;
            atb[2] += n[2] * pn;
            mp[0] += p[0];
            mp[1] += p[1];
            mp[2] += p[2];
            ec += 1;
        }
    }
    if ec == 0 {
        return;
    }
    mp[0] /= ec as f32;
    mp[1] /= ec as f32;
    mp[2] /= ec as f32;
    *rvalue = solve_least_squares(&ata, &atb, mp);
}

/* ---------------------------------------------------------------------------------------------
 * Octree nodes (octree.h) and the MemoryAllocator emulation.
 * ------------------------------------------------------------------------------------------- */

/// `LeafNode` (bit fields as plain fields, `edge_intersections` sized for 3 edges).
#[derive(Clone, Copy, Default)]
struct Leaf {
    edge_parity: u16,
    primary_edge_intersections: u8,
    in_process: u8,
    /// `char signs`, treated as unsigned (Blender builds with unsigned `char`).
    signs: u8,
    minimizer_index: i32,
    flood_fill: u16,
    edge_intersections: [f32; 3 * EDGE_FLOATS],
}

/// `InternalNode` (children stored in an 8-slot array, packed by child count as in Blender).
#[derive(Clone, Copy)]
struct Internal {
    has_child_bitfield: u8,
    child_is_leaf_bitfield: u8,
    children: [u32; 8],
}

impl Default for Internal {
    fn default() -> Self {
        Self { has_child_bitfield: 0, child_is_leaf_bitfield: 0, children: [NONE; 8] }
    }
}

/// `PathElement`.
#[derive(Clone, Copy)]
struct PathElement {
    pos: [i32; 3],
    next: u32,
}

/// `PathList`.
#[derive(Clone, Copy)]
struct PathList {
    head: u32,
    tail: u32,
    length: i32,
    next: u32,
}

impl Default for PathList {
    fn default() -> Self {
        Self { head: NONE, tail: NONE, length: 0, next: NONE }
    }
}

/// `class Octree`.
struct Octree {
    internals: Vec<Internal>,
    internal_free: [Vec<u32>; 9],
    leaves: Vec<Leaf>,
    leaf_free: [Vec<u32>; 4],
    root: u32,

    dimen: i32,
    mindimen: i32,
    minshift: i32,
    max_depth: i32,
    origin: [f32; 3],
    range: f32,

    num_rings: i32,
    tot_ring_lengths: i32,
    max_ring_length: i32,

    use_flood_fill: bool,
    thresh: f32,
    hermite_num: f32,
    mode: DualconMode,

    elems: Vec<PathElement>,
    lists: Vec<PathList>,

    out_verts: Vec<[f32; 3]>,
    out_quads: Vec<[u32; 4]>,
}

impl Octree {
    /// `Octree::Octree`.
    fn new(origin: [f32; 3], range: f32, flood_fill: bool, mode: DualconMode, depth: i32, threshold: f32, sharpness: f32) -> Self {
        let dimen = 1 << GRID_DIMENSION;
        let mut o = Self {
            internals: Vec::new(),
            internal_free: Default::default(),
            leaves: Vec::new(),
            leaf_free: Default::default(),
            root: NONE,
            dimen,
            mindimen: dimen >> depth,
            minshift: GRID_DIMENSION - depth,
            max_depth: depth,
            origin,
            range,
            num_rings: 0,
            tot_ring_lengths: 0,
            max_ring_length: 0,
            use_flood_fill: flood_fill,
            thresh: threshold,
            hermite_num: sharpness,
            mode,
            elems: Vec::new(),
            lists: Vec::new(),
            out_verts: Vec::new(),
            out_quads: Vec::new(),
        };
        o.root = o.create_internal(0);
        o
    }

    /* ---- MemoryAllocator emulation: one LIFO free stack per allocation size. ---- */

    /// `Octree::createInternal`.
    fn create_internal(&mut self, length: usize) -> u32 {
        let id = match self.internal_free[length].pop() {
            Some(id) => id,
            None => {
                self.internals.push(Internal::default());
                (self.internals.len() - 1) as u32
            }
        };
        let n = &mut self.internals[id as usize];
        n.has_child_bitfield = 0;
        n.child_is_leaf_bitfield = 0;
        id
    }

    /// `Octree::createLeaf`.
    fn create_leaf(&mut self, length: usize) -> u32 {
        let id = match self.leaf_free[length].pop() {
            Some(id) => id,
            None => {
                self.leaves.push(Leaf::default());
                (self.leaves.len() - 1) as u32
            }
        };
        let l = &mut self.leaves[id as usize];
        l.edge_parity = 0;
        l.primary_edge_intersections = 0;
        l.signs = 0;
        id
    }

    /// `Octree::removeInternal`.
    fn remove_internal(&mut self, num: usize, node: u32) {
        self.internal_free[num].push(node);
    }

    /// `Octree::removeLeaf`.
    fn remove_leaf(&mut self, num: usize, leaf: u32) {
        self.leaf_free[num].push(leaf);
    }

    /// `*nleaf = *leaf` (header only; the flexible edge array is not copied).
    fn copy_leaf_header(&mut self, dst: u32, src: u32) {
        let s = self.leaves[src as usize];
        let d = &mut self.leaves[dst as usize];
        d.edge_parity = s.edge_parity;
        d.primary_edge_intersections = s.primary_edge_intersections;
        d.in_process = s.in_process;
        d.signs = s.signs;
        d.minimizer_index = s.minimizer_index;
        d.flood_fill = s.flood_fill;
    }

    /// `*npar = *par` (bit fields only).
    fn copy_internal_header(&mut self, dst: u32, src: u32) {
        let s = self.internals[src as usize];
        let d = &mut self.internals[dst as usize];
        d.has_child_bitfield = s.has_child_bitfield;
        d.child_is_leaf_bitfield = s.child_is_leaf_bitfield;
    }

    /* ---- InternalNode accessors. ---- */

    fn has_child(&self, n: u32, index: usize) -> bool {
        (self.internals[n as usize].has_child_bitfield >> index) & 1 != 0
    }

    fn is_child_leaf(&self, n: u32, index: usize) -> bool {
        (self.internals[n as usize].child_is_leaf_bitfield >> index) & 1 != 0
    }

    fn num_children(&self, n: u32) -> usize {
        self.internals[n as usize].has_child_bitfield.count_ones() as usize
    }

    fn child_count(&self, n: u32, index: usize) -> usize {
        (self.internals[n as usize].has_child_bitfield & ((1u16 << index) - 1) as u8).count_ones() as usize
    }

    /// `InternalNode::get_child`; NONE where Blender would read past the node's child array.
    fn child(&self, n: u32, count: usize) -> u32 {
        if count < self.num_children(n) {
            self.internals[n as usize].children[count]
        } else {
            NONE
        }
    }

    fn set_child(&mut self, n: u32, count: usize, c: u32) {
        self.internals[n as usize].children[count] = c;
    }

    fn set_internal_child(&mut self, n: u32, index: usize, count: usize, c: u32) {
        self.set_child(n, count, c);
        self.internals[n as usize].has_child_bitfield |= 1 << index;
    }

    fn set_leaf_child(&mut self, n: u32, index: usize, count: usize, c: u32) {
        self.set_child(n, count, c);
        let node = &mut self.internals[n as usize];
        node.has_child_bitfield |= 1 << index;
        node.child_is_leaf_bitfield |= 1 << index;
    }

    /// `InternalNode::fill_children`.
    fn fill_children(&self, n: u32) -> ([u32; 8], [bool; 8]) {
        let mut chd = [NONE; 8];
        let mut leaf = [false; 8];
        let mut count = 0;
        for i in 0..8 {
            leaf[i] = self.is_child_leaf(n, i);
            if self.has_child(n, i) {
                chd[i] = self.child(n, count);
                count += 1;
            } else {
                chd[i] = NONE;
                leaf[i] = false;
            }
        }
        (chd, leaf)
    }

    /// `chd[i] = has_child(i) ? get_child(get_child_count(i)) : nullptr` for all i.
    fn children_of(&self, n: u32) -> [u32; 8] {
        let mut chd = [NONE; 8];
        for i in 0..8 {
            if self.has_child(n, i) {
                chd[i] = self.child(n, self.child_count(n, i));
            }
        }
        chd
    }

    /* ---- LeafNode accessors. ---- */

    fn get_sign(&self, l: u32, index: usize) -> i32 {
        ((self.leaves[l as usize].signs >> index) & 1) as i32
    }

    fn get_edge_parity(&self, l: u32, index: usize) -> bool {
        (self.leaves[l as usize].edge_parity >> index) & 1 != 0
    }

    fn get_face_edge_num(&self, l: u32, index: usize) -> i32 {
        FACE_MAP[index].iter().map(|&e| self.get_edge_parity(l, e) as i32).sum()
    }

    fn get_face_parity(&self, l: u32, index: usize) -> bool {
        self.get_face_edge_num(l, index) & 1 != 0
    }

    fn flip_edge(&mut self, l: u32, index: usize) {
        self.leaves[l as usize].edge_parity ^= 1 << index;
    }

    fn set_edge(&mut self, l: u32, index: usize) {
        self.leaves[l as usize].edge_parity |= 1 << index;
    }

    fn set_in_process(&mut self, l: u32, eind: usize) {
        self.leaves[l as usize].flood_fill |= 1 << eind;
    }

    fn set_out_process(&mut self, l: u32, eind: usize) {
        self.leaves[l as usize].flood_fill &= !(1 << eind);
    }

    fn is_in_process(&self, l: u32, eind: usize) -> bool {
        (self.leaves[l as usize].flood_fill >> eind) & 1 != 0
    }

    fn get_stored_edges_parity(&self, l: u32, pindex: usize) -> bool {
        (self.leaves[l as usize].primary_edge_intersections >> pindex) & 1 != 0
    }

    fn get_primal_edges_mask2(&self, l: u32) -> u8 {
        let ep = self.leaves[l as usize].edge_parity;
        ((ep & 0x1) | ((ep & 0x10) >> 3) | ((ep & 0x100) >> 6)) as u8
    }

    fn get_edge_count(&self, l: u32, index: usize) -> usize {
        edge_count_table(self.leaves[l as usize].primary_edge_intersections, index)
    }

    fn get_num_edges(&self, l: u32) -> usize {
        NUM_EDGE_TABLE[self.leaves[l as usize].primary_edge_intersections as usize]
    }

    fn get_minimizer_index(&self, l: u32) -> i32 {
        self.leaves[l as usize].minimizer_index
    }

    /// `Octree::generateSigns`.
    fn generate_signs(&mut self, l: u32, table: &[u8], start: i32) {
        let leaf = &mut self.leaves[l as usize];
        leaf.signs = table[leaf.edge_parity as usize];
        if (start ^ leaf.signs as i32) & 1 != 0 {
            leaf.signs = !leaf.signs;
        }
    }

    /// `Octree::flipEdge(LeafNode *leaf, int index, float alpha)`.
    fn flip_edge_alpha(&mut self, mut leaf: u32, index: usize, alpha: f32) -> u32 {
        self.flip_edge(leaf, index);
        if index & 3 == 0 {
            let ind = index / 4;
            if self.get_edge_parity(leaf, index) && !self.get_stored_edges_parity(leaf, ind) {
                let num = self.get_num_edges(leaf) + 1;
                self.leaves[leaf as usize].primary_edge_intersections |= 1 << ind;
                let count = self.get_edge_count(leaf, ind);
                let nleaf = self.create_leaf(num);
                self.copy_leaf_header(nleaf, leaf);
                // setEdgeOffset
                {
                    let pts = &mut self.leaves[nleaf as usize].edge_intersections;
                    pts[EDGE_FLOATS * count] = alpha;
                    pts[EDGE_FLOATS * count + 1] = 0.0;
                    pts[EDGE_FLOATS * count + 2] = 0.0;
                    pts[EDGE_FLOATS * count + 3] = 0.0;
                }
                if num > 1 {
                    for i in 0..count {
                        for j in 0..EDGE_FLOATS {
                            let v = self.leaves[leaf as usize].edge_intersections[i * EDGE_FLOATS + j];
                            self.leaves[nleaf as usize].edge_intersections[i * EDGE_FLOATS + j] = v;
                        }
                    }
                    for i in (count + 1)..num {
                        for j in 0..EDGE_FLOATS {
                            let v = self.leaves[leaf as usize].edge_intersections[(i - 1) * EDGE_FLOATS + j];
                            self.leaves[nleaf as usize].edge_intersections[i * EDGE_FLOATS + j] = v;
                        }
                    }
                }
                self.remove_leaf(num - 1, leaf);
                leaf = nleaf;
            }
        }
        leaf
    }

    /// `Octree::updateEdgeOffsetsNormals`.
    #[expect(clippy::too_many_arguments, reason = "mirrors Blender's Octree::updateEdgeOffsetsNormals")]
    fn update_edge_offsets_normals(
        &mut self,
        leaf: u32,
        oldlen: usize,
        newlen: usize,
        offs: &[f32; 3],
        a: &[f32; 3],
        b: &[f32; 3],
        c: &[f32; 3],
    ) -> u32 {
        let nleaf = self.create_leaf(newlen);
        self.copy_leaf_header(nleaf, leaf);
        let pts = &mut self.leaves[nleaf as usize].edge_intersections;
        for i in 0..newlen {
            pts[i * 4] = offs[i];
            pts[i * 4 + 1] = a[i];
            pts[i * 4 + 2] = b[i];
            pts[i * 4 + 3] = c[i];
        }
        self.remove_leaf(oldlen, leaf);
        nleaf
    }

    /* ---- Locating nodes (octree.h). ---- */

    /// `Octree::locateLeaf(const int st[3])`.
    fn locate_leaf(&self, st: [i32; 3]) -> u32 {
        let mut node = self.root;
        let mut i = GRID_DIMENSION - 1;
        while i > GRID_DIMENSION - self.max_depth - 1 {
            if node == NONE {
                return NONE;
            }
            let index = ((((st[0] >> i) & 1) << 2) | (((st[1] >> i) & 1) << 1) | ((st[2] >> i) & 1)) as usize;
            node = self.child(node, self.child_count(node, index));
            i -= 1;
        }
        node
    }

    /// `Octree::locateLeafCheck`.
    fn locate_leaf_check(&self, st: [i32; 3]) -> u32 {
        let mut node = self.root;
        let mut i = GRID_DIMENSION - 1;
        while i > GRID_DIMENSION - self.max_depth - 1 {
            if node == NONE {
                return NONE;
            }
            let index = ((((st[0] >> i) & 1) << 2) | (((st[1] >> i) & 1) << 1) | ((st[2] >> i) & 1)) as usize;
            if !self.has_child(node, index) {
                return NONE;
            }
            node = self.child(node, self.child_count(node, index));
            i -= 1;
        }
        node
    }

    fn octant(st: [i32; 3], i: i32) -> usize {
        (if st[0] & i != 0 { 4 } else { 0 }) | (if st[1] & i != 0 { 2 } else { 0 }) | (if st[2] & i != 0 { 1 } else { 0 })
    }

    /// `Octree::locateLeaf(InternalNode *parent, int len, const int st[3])`.
    fn locate_leaf_in(&self, parent: u32, len: i32, st: [i32; 3]) -> u32 {
        let mut node = parent;
        let mut i = len / 2;
        while i >= self.mindimen {
            if node == NONE {
                return NONE;
            }
            let index = Self::octant(st, i);
            node = self.child(node, self.child_count(node, index));
            i >>= 1;
        }
        node
    }

    /// `Octree::locateParent(int len, const int st[3], int &count)`.
    fn locate_parent_root(&self, len: i32, st: [i32; 3]) -> Option<(u32, usize)> {
        let mut node = self.root;
        let mut pre = NONE;
        let mut index = 0;
        let mut i = self.dimen / 2;
        while i >= len {
            if node == NONE {
                return None;
            }
            index = Self::octant(st, i);
            pre = node;
            node = self.child(node, self.child_count(node, index));
            i >>= 1;
        }
        if pre == NONE {
            return None;
        }
        Some((pre, self.child_count(pre, index)))
    }

    /// `Octree::locateParent(InternalNode *parent, int len, const int st[3], int &count)`.
    fn locate_parent_in(&self, parent: u32, len: i32, st: [i32; 3]) -> Option<(u32, usize)> {
        let mut node = parent;
        let mut pre = NONE;
        let mut index = 0;
        let mut i = len / 2;
        while i >= self.mindimen {
            if node == NONE {
                return None;
            }
            index = Self::octant(st, i);
            pre = node;
            node = self.child(node, self.child_count(node, index));
            i >>= 1;
        }
        if pre == NONE {
            return None;
        }
        Some((pre, self.child_count(pre, index)))
    }

    /// `Octree::updateParent(InternalNode *node, int len, int st[3], LeafNode *leaf)`.
    fn update_parent_leaf(&mut self, node: u32, len: i32, st: [i32; 3], leaf: u32) {
        if let Some((parent, count)) = self.locate_parent_in(node, len, st) {
            self.set_child(parent, count, leaf);
        }
    }

    /// `Octree::updateParent(InternalNode *node, int len, int st[3])`.
    fn update_parent_internal(&mut self, node: u32, len: i32, st: [i32; 3]) {
        if len == self.dimen {
            self.root = node;
            return;
        }
        if let Some((parent, count)) = self.locate_parent_root(len, st) {
            self.set_child(parent, count, node);
        }
    }

    /// `Octree::addChild`.
    fn add_child(&mut self, node: u32, index: usize, child: u32, a_leaf: bool) -> u32 {
        let num = self.num_children(node);
        let rnode = self.create_internal(num + 1);
        let mut count1 = 0;
        let mut count2 = 0;
        for i in 0..8 {
            if i == index {
                if a_leaf {
                    self.set_leaf_child(rnode, i, count2, child);
                } else {
                    self.set_internal_child(rnode, i, count2, child);
                }
                count2 += 1;
            } else if self.has_child(node, i) {
                let c = self.internals[node as usize].children[count1];
                if self.is_child_leaf(node, i) {
                    self.set_leaf_child(rnode, i, count2, c);
                } else {
                    self.set_internal_child(rnode, i, count2, c);
                }
                count1 += 1;
                count2 += 1;
            }
        }
        self.remove_internal(num, node);
        rnode
    }

    /// `Octree::addLeafChild` / `Octree::addInternalChild`.
    fn add_child_at(&mut self, par: u32, index: usize, count: usize, child: u32, is_leaf: bool) -> u32 {
        let num = self.num_children(par) + 1;
        let npar = self.create_internal(num);
        self.copy_internal_header(npar, par);
        if num == 1 {
            if is_leaf {
                self.set_leaf_child(npar, index, 0, child);
            } else {
                self.set_internal_child(npar, index, 0, child);
            }
        } else {
            for i in 0..count {
                let c = self.internals[par as usize].children[i];
                self.set_child(npar, i, c);
            }
            if is_leaf {
                self.set_leaf_child(npar, index, count, child);
            } else {
                self.set_internal_child(npar, index, count, child);
            }
            for i in (count + 1)..num {
                let c = self.internals[par as usize].children[i - 1];
                self.set_child(npar, i, c);
            }
        }
        self.remove_internal(num - 1, par);
        npar
    }

    /* ---- Scan conversion (octree.cpp). ---- */

    /// `Octree::scanConvert`.
    fn scan_convert(&mut self, tris: &[[[f32; 3]; 3]]) {
        // addAllTriangles
        for (count, t) in tris.iter().enumerate() {
            self.add_triangle_root(*t, count);
        }
        // resetMinimalEdges
        self.cell_proc_parity(self.root, false);
        self.prepare_primal_edges_mask(self.root);

        self.trace();
        let tnum_rings = self.num_rings;
        self.trace();
        self.num_rings = tnum_rings;

        self.build_signs();

        if self.use_flood_fill {
            self.flood_fill();
            self.build_signs();
        }

        self.write_out();
    }

    /// `Octree::addTriangle(Triangle *trian, int triind)`.
    fn add_triangle_root(&mut self, mut vt: [[f32; 3]; 3], _triind: usize) {
        let dimen_f = self.dimen as f32;
        for i in 0..3 {
            for j in 0..3 {
                vt[i][j] = dimen_f * (vt[i][j] - self.origin[j]) / self.range;
            }
        }
        let d = self.dimen as i64;
        let cube = [[0i64, 0, 0], [d, d, d]];
        let mut trig = [[0i64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                trig[i][j] = vt[i][j] as i64;
            }
        }
        let (proj, inherit) = CubeTriangleIsect::new(cube, trig);
        self.root = self.add_triangle(self.root, &proj, &inherit, self.max_depth);
    }

    /// `Octree::addTriangle(InternalNode *node, CubeTriangleIsect *p, int height)`.
    fn add_triangle(&mut self, mut node: u32, p: &CubeTriangleIsect, inh: &TriangleProjection, height: i32) -> u32 {
        const VERTDIFF: [[i32; 3]; 8] =
            [[0, 0, 0], [0, 0, 1], [0, 1, -1], [0, 0, 1], [1, -1, -1], [0, 0, 1], [0, 1, -1], [0, 0, 1]];
        let boxmask = p.get_box_mask(inh);
        let mut subp = CubeTriangleIsect::from_parent(p);
        let mut count = 0;
        let mut tempdiff = [0i32; 3];
        for i in 0..8 {
            tempdiff[0] += VERTDIFF[i][0];
            tempdiff[1] += VERTDIFF[i][1];
            tempdiff[2] += VERTDIFF[i][2];

            if boxmask & (1 << i) != 0 {
                subp.shift(tempdiff);
                tempdiff = [0; 3];

                if subp.is_intersecting(inh) {
                    if !self.has_child(node, i) {
                        if height == 1 {
                            let l = self.create_leaf(0);
                            node = self.add_child_at(node, i, count, l, true);
                        } else {
                            let n = self.create_internal(0);
                            node = self.add_child_at(node, i, count, n, false);
                        }
                    }
                    let chd = self.internals[node as usize].children[count];
                    if self.is_child_leaf(node, i) {
                        let nl = self.update_cell(chd, &subp, inh);
                        self.set_child(node, count, nl);
                    } else {
                        let nn = self.add_triangle(chd, &subp, inh, height - 1);
                        self.set_child(node, count, nn);
                    }
                }
            }

            if self.has_child(node, i) {
                count += 1;
            }
        }
        node
    }

    /// `Octree::updateCell`.
    fn update_cell(&mut self, mut node: u32, p: &CubeTriangleIsect, inh: &TriangleProjection) -> u32 {
        const MASK: [usize; 3] = [0, 4, 8];
        let mut oldc = 0;
        let mut newc = 0;
        let mut offs = [0.0f32; 3];
        let mut a = [0.0f32; 3];
        let mut b = [0.0f32; 3];
        let mut c = [0.0f32; 3];
        for i in 0..3 {
            if !self.get_edge_parity(node, MASK[i]) {
                if p.is_intersecting_primary(inh, i) {
                    self.set_edge(node, MASK[i]);
                    offs[newc] = p.get_intersection_primary(inh, i);
                    a[newc] = inh.norm[0] as f32;
                    b[newc] = inh.norm[1] as f32;
                    c[newc] = inh.norm[2] as f32;
                    newc += 1;
                }
            } else {
                // getEdgeOffsetNormal
                let pts = &self.leaves[node as usize].edge_intersections;
                a[newc] = pts[4 * oldc + 1];
                b[newc] = pts[4 * oldc + 2];
                c[newc] = pts[4 * oldc + 3];
                offs[newc] = pts[4 * oldc];
                oldc += 1;
                newc += 1;
            }
        }
        if newc > oldc {
            node = self.update_edge_offsets_normals(node, oldc, newc, &offs, &a, &b, &c);
        }
        node
    }

    /// `Octree::preparePrimalEdgesMask`.
    fn prepare_primal_edges_mask(&mut self, node: u32) {
        let mut count = 0;
        for i in 0..8 {
            if self.has_child(node, i) {
                let c = self.internals[node as usize].children[count];
                if self.is_child_leaf(node, i) {
                    // createPrimalEdgesMask
                    let m = self.get_primal_edges_mask2(c);
                    self.leaves[c as usize].primary_edge_intersections = m;
                } else {
                    self.prepare_primal_edges_mask(c);
                }
                count += 1;
            }
        }
    }

    /* ---- Hole patching (octree.cpp: trace / findPaths / combinePaths / patch). ---- */

    fn new_elem(&mut self, pos: [i32; 3], next: u32) -> u32 {
        self.elems.push(PathElement { pos, next });
        (self.elems.len() - 1) as u32
    }

    fn new_list(&mut self, l: PathList) -> u32 {
        self.lists.push(l);
        (self.lists.len() - 1) as u32
    }

    fn pos(&self, e: u32) -> [i32; 3] {
        self.elems[e as usize].pos
    }

    fn enext(&self, e: u32) -> u32 {
        self.elems[e as usize].next
    }

    /// `Octree::isEqual`.
    fn is_equal(&self, e1: u32, e2: u32) -> bool {
        self.pos(e1) == self.pos(e2)
    }

    /// `Octree::trace()`.
    fn trace(&mut self) {
        self.num_rings = 0;
        self.tot_ring_lengths = 0;
        self.max_ring_length = 0;
        let mut chdpath = NONE;
        self.root = self.trace_node(self.root, [0; 3], self.dimen, self.max_depth, &mut chdpath);
    }

    /// `Octree::trace(Node *newnode, int *st, int len, int depth, PathList *&paths)`.
    fn trace_node(&mut self, mut newnode: u32, st: [i32; 3], mut len: i32, depth: i32, paths: &mut u32) -> u32 {
        len >>= 1;
        let mut chdpaths = [NONE; 8];
        let mut nst = [[0i32; 3]; 8];

        let (chd, _) = self.fill_children(newnode);
        for i in 0..8 {
            for j in 0..3 {
                nst[i][j] = st[j] + len * VERTMAP[i][j];
            }
            if chd[i] == NONE || self.is_child_leaf(newnode, i) {
                chdpaths[i] = NONE;
            } else {
                let mut p = NONE;
                self.trace_node(chd[i], nst[i], len, depth - 1, &mut p);
                chdpaths[i] = p;
            }
        }

        // Connectors on the faces.
        let mut conn = [NONE; 12];
        let (chd, chdleaf) = self.fill_children(newnode);
        let df = [depth - 1, depth - 1];
        for i in 0..12 {
            let c = [CELL_PROC_FACE_MASK[i][0], CELL_PROC_FACE_MASK[i][1]];
            let lf = [chdleaf[c[0]], chdleaf[c[1]]];
            let nf = [chd[c[0]], chd[c[1]]];
            let nstf = [nst[c[0]], nst[c[1]]];
            conn[i] = NONE;
            self.find_paths(nf, lf, df, nstf, depth - 1, CELL_PROC_FACE_MASK[i][2], &mut conn[i]);
        }

        // Connect paths.
        let mut rings = NONE;
        let mut c0 = chdpaths[0];
        let mut c2 = chdpaths[2];
        let mut c4 = chdpaths[4];
        let mut c6 = chdpaths[6];
        self.combine_paths(&mut c0, chdpaths[1], conn[8], &mut rings);
        self.combine_paths(&mut c2, chdpaths[3], conn[9], &mut rings);
        self.combine_paths(&mut c4, chdpaths[5], conn[10], &mut rings);
        self.combine_paths(&mut c6, chdpaths[7], conn[11], &mut rings);

        self.combine_paths(&mut c0, c2, conn[4], &mut rings);
        self.combine_paths(&mut c4, c6, conn[5], &mut rings);
        self.combine_paths(&mut c0, NONE, conn[6], &mut rings);
        self.combine_paths(&mut c4, NONE, conn[7], &mut rings);

        self.combine_paths(&mut c0, c4, conn[0], &mut rings);
        self.combine_paths(&mut c0, NONE, conn[1], &mut rings);
        self.combine_paths(&mut c0, NONE, conn[2], &mut rings);
        self.combine_paths(&mut c0, NONE, conn[3], &mut rings);

        if rings != NONE {
            let mut trings = rings;
            while trings != NONE {
                let l = self.lists[trings as usize];
                self.num_rings += 1;
                self.tot_ring_lengths += l.length;
                self.max_ring_length = l.length.max(self.max_ring_length);
                trings = l.next;
            }
            newnode = self.patch(newnode, st, len << 1, rings);
        }

        *paths = c0;
        newnode
    }

    /// `Octree::findPaths`.
    #[expect(clippy::too_many_arguments, reason = "mirrors Blender's Octree::findPaths")]
    fn find_paths(
        &mut self,
        node: [u32; 2],
        leaf: [bool; 2],
        depth: [i32; 2],
        st: [[i32; 3]; 2],
        maxdep: i32,
        dir: usize,
        paths: &mut u32,
    ) {
        if node[0] == NONE || node[1] == NONE {
            return;
        }
        if !(leaf[0] && leaf[1]) {
            let mut chd = [[NONE; 8]; 2];
            let mut chdleaf = [[false; 8]; 2];
            let mut nst = [[[0i32; 3]; 8]; 2];
            for j in 0..2 {
                if !leaf[j] {
                    let (c, l) = self.fill_children(node[j]);
                    chd[j] = c;
                    chdleaf[j] = l;
                    let len = self.dimen >> (self.max_depth - depth[j] + 1);
                    for i in 0..8 {
                        for k in 0..3 {
                            nst[j][i][k] = st[j][k] + len * VERTMAP[i][k];
                        }
                    }
                }
            }
            for i in 0..4 {
                let c = [FACE_PROC_FACE_MASK[dir][i][0], FACE_PROC_FACE_MASK[dir][i][1]];
                let mut nf = [NONE; 2];
                let mut lf = [false; 2];
                let mut df = [0; 2];
                let mut nstf = [[0; 3]; 2];
                for j in 0..2 {
                    if leaf[j] {
                        lf[j] = leaf[j];
                        nf[j] = node[j];
                        df[j] = depth[j];
                        nstf[j] = st[j];
                    } else {
                        lf[j] = chdleaf[j][c[j]];
                        nf[j] = chd[j][c[j]];
                        df[j] = depth[j] - 1;
                        nstf[j] = nst[j][c[j]];
                    }
                }
                self.find_paths(nf, lf, df, nstf, maxdep - 1, FACE_PROC_FACE_MASK[dir][i][2], paths);
            }
        } else {
            let ind = if depth[0] == maxdep { 0 } else { 1 };
            let fcind = 2 * dir + (1 - ind);
            if self.get_face_parity(node[ind], fcind) {
                let ele2 = self.new_elem(st[1], NONE);
                let ele1 = self.new_elem(st[0], ele2);
                let lst = self.new_list(PathList { head: ele1, tail: ele2, length: 2, next: *paths });
                *paths = lst;
            }
        }
    }

    /// `Octree::combinePaths`.
    fn combine_paths(&mut self, list1: &mut u32, mut list2: u32, paths: u32, rings: &mut u32) {
        let mut nlist = NONE;
        let mut tpaths = paths;
        while tpaths != NONE {
            let mut singlist = tpaths;
            tpaths = self.lists[tpaths as usize].next;
            self.lists[singlist as usize].next = NONE;

            // Look for hookup in list1, list2, nlist.
            for which in 0..3 {
                let head: &mut u32 = match which {
                    0 => &mut *list1,
                    1 => &mut list2,
                    _ => &mut nlist,
                };
                let mut tlist = *head;
                let mut pre = NONE;
                while tlist != NONE {
                    let templist = self.combine_single_path(head, pre, &mut tlist, &mut singlist);
                    if templist != NONE {
                        singlist = templist;
                        continue;
                    }
                    pre = tlist;
                    tlist = self.lists[tlist as usize].next;
                }
            }

            // Add to nlist or rings.
            let sl = self.lists[singlist as usize];
            if self.is_equal(sl.head, sl.tail) {
                let temp = sl.head;
                let nhead = self.enext(temp);
                let l = &mut self.lists[singlist as usize];
                l.head = nhead;
                l.length -= 1;
                let tail = l.tail;
                self.elems[tail as usize].next = nhead;
                self.lists[singlist as usize].next = *rings;
                *rings = singlist;
            } else {
                self.lists[singlist as usize].next = nlist;
                nlist = singlist;
            }
        }

        // Append list2 and nlist to the end of list1.
        let mut tlist = *list1;
        if tlist != NONE {
            while self.lists[tlist as usize].next != NONE {
                tlist = self.lists[tlist as usize].next;
            }
            self.lists[tlist as usize].next = list2;
        } else {
            tlist = list2;
            *list1 = list2;
        }
        if tlist != NONE {
            while self.lists[tlist as usize].next != NONE {
                tlist = self.lists[tlist as usize].next;
            }
            self.lists[tlist as usize].next = nlist;
        } else {
            *list1 = nlist;
        }
    }

    /// Reverses the element chain of a `PathList` (the two loops in `combineSinglePath`).
    fn reverse_list(&mut self, l: u32) {
        let mut prev = self.lists[l as usize].head;
        let mut next = self.enext(prev);
        self.elems[prev as usize].next = NONE;
        while next != NONE {
            let tnext = self.enext(next);
            self.elems[next as usize].next = prev;
            prev = next;
            next = tnext;
        }
        let pl = &mut self.lists[l as usize];
        pl.tail = pl.head;
        pl.head = prev;
    }

    /// `Octree::combineSinglePath(head1, pre1, list1, head2 = list2 = single, pre2 = nullptr)`.
    fn combine_single_path(&mut self, head1: &mut u32, pre1: u32, list1: &mut u32, single: &mut u32) -> u32 {
        let l1 = *list1;
        let l2 = *single;
        {
            let a = self.lists[l1 as usize];
            let b = self.lists[l2 as usize];
            if self.is_equal(a.head, b.head) || self.is_equal(a.tail, b.tail) {
                if a.length < b.length {
                    self.reverse_list(l1);
                } else {
                    self.reverse_list(l2);
                }
            }
        }
        let a = self.lists[l1 as usize];
        let b = self.lists[l2 as usize];
        let nl = if self.is_equal(a.head, b.tail) {
            let temp = self.enext(a.head);
            self.elems[b.tail as usize].next = temp;
            self.new_list(PathList { head: b.head, tail: a.tail, length: a.length + b.length - 1, next: NONE })
        } else if self.is_equal(a.tail, b.head) {
            let temp = self.enext(b.head);
            self.elems[a.tail as usize].next = temp;
            self.new_list(PathList { head: a.head, tail: b.tail, length: a.length + b.length - 1, next: NONE })
        } else {
            return NONE;
        };
        // deletePath(head1, pre1, list1)
        *list1 = self.lists[l1 as usize].next;
        if pre1 == NONE {
            *head1 = *list1;
        } else {
            self.lists[pre1 as usize].next = *list1;
        }
        // deletePath(head2, nullptr, list2)
        *single = self.lists[l2 as usize].next;
        nl
    }

    /// `Octree::patch`.
    fn patch(&mut self, mut newnode: u32, st: [i32; 3], mut len: i32, rings: u32) -> u32 {
        if len == self.mindimen {
            // Blender: "Error! should have no list by now." followed by exit(0).
            return newnode;
        }
        let mut xlists = [NONE; 2];
        let mut ylists = [NONE; 4];
        let mut zlists = [NONE; 8];
        {
            let (a, b) = xlists.split_at_mut(1);
            newnode = self.patch_split(newnode, st, len, rings, 0, &mut a[0], &mut b[0]);
        }
        for k in 0..2 {
            let (a, b) = ylists[2 * k..2 * k + 2].split_at_mut(1);
            newnode = self.patch_split(newnode, st, len, xlists[k], 1, &mut a[0], &mut b[0]);
        }
        for k in 0..4 {
            let (a, b) = zlists[2 * k..2 * k + 2].split_at_mut(1);
            newnode = self.patch_split(newnode, st, len, ylists[k], 2, &mut a[0], &mut b[0]);
        }

        len >>= 1;
        let mut count = 0;
        for i in 0..8 {
            if zlists[i] != NONE {
                let nori = [st[0] + len * VERTMAP[i][0], st[1] + len * VERTMAP[i][1], st[2] + len * VERTMAP[i][2]];
                let c = self.child(newnode, count);
                if c != NONE {
                    self.patch(c, nori, len, zlists[i]);
                }
            }
            if self.has_child(newnode, i) {
                count += 1;
            }
        }
        newnode
    }

    /// `Octree::patchSplit`.
    #[expect(clippy::too_many_arguments, reason = "mirrors Blender's Octree::patchSplit")]
    fn patch_split(
        &mut self,
        mut newnode: u32,
        st: [i32; 3],
        len: i32,
        mut rings: u32,
        dir: usize,
        nrings1: &mut u32,
        nrings2: &mut u32,
    ) -> u32 {
        *nrings1 = NONE;
        *nrings2 = NONE;
        while rings != NONE {
            let head = self.lists[rings as usize].head;
            newnode = self.patch_split_single(newnode, st, len, head, dir, nrings1, nrings2);
            rings = self.lists[rings as usize].next;
        }
        newnode
    }

    /// `Octree::patchSplitSingle`.
    #[expect(clippy::too_many_arguments, reason = "mirrors Blender's Octree::patchSplitSingle")]
    fn patch_split_single(
        &mut self,
        mut newnode: u32,
        st: [i32; 3],
        len: i32,
        head: u32,
        dir: usize,
        nrings1: &mut u32,
        nrings2: &mut u32,
    ) -> u32 {
        if head == NONE {
            return newnode;
        }
        let (side, mut pre1, mut pre2) = self.find_pair(head, st[dir] + len / 2, dir);
        if side != 0 {
            let nring = self.new_list(PathList { head, ..PathList::default() });
            if side == -1 {
                self.lists[nring as usize].next = *nrings1;
                *nrings1 = nring;
            } else {
                self.lists[nring as usize].next = *nrings2;
                *nrings2 = nring;
            }
        } else {
            let nxt1 = self.enext(pre1);
            let nxt2 = self.enext(pre2);
            self.elems[pre1 as usize].next = nxt2;
            self.elems[pre2 as usize].next = nxt1;

            newnode = self.connect_face(newnode, st, len, dir, pre1, pre2);

            if self.is_equal(pre1, self.enext(pre1)) {
                if pre1 == self.enext(pre1) {
                    pre1 = NONE;
                } else {
                    let temp = self.enext(pre1);
                    self.elems[pre1 as usize].next = self.enext(temp);
                }
            }
            if self.is_equal(pre2, self.enext(pre2)) {
                if pre2 == self.enext(pre2) {
                    pre2 = NONE;
                } else {
                    let temp = self.enext(pre2);
                    self.elems[pre2 as usize].next = self.enext(temp);
                }
            }

            self.compress_ring(&mut pre1);
            self.compress_ring(&mut pre2);

            newnode = self.patch_split_single(newnode, st, len, pre1, dir, nrings1, nrings2);
            newnode = self.patch_split_single(newnode, st, len, pre2, dir, nrings1, nrings2);
        }
        newnode
    }

    /// `Octree::getSide`.
    fn get_side(&self, e: u32, pos: i32, dir: usize) -> i32 {
        if self.pos(e)[dir] < pos {
            -1
        } else {
            1
        }
    }

    /// `Octree::findPair`: returns `(side, pre1, pre2)`.
    fn find_pair(&self, head: u32, pos: i32, dir: usize) -> (i32, u32, u32) {
        let mut side = self.get_side(head, pos, dir);
        let mut cur = head;
        let anchor = cur;
        let mut ppre1 = cur;
        cur = self.enext(cur);
        while cur != anchor && self.get_side(cur, pos, dir) == side {
            ppre1 = cur;
            cur = self.enext(cur);
        }
        if cur == anchor {
            return (side, NONE, NONE);
        }
        side = self.get_side(cur, pos, dir);
        let mut ppre2 = cur;
        cur = self.enext(cur);
        while self.get_side(cur, pos, dir) == side {
            ppre2 = cur;
            cur = self.enext(cur);
        }
        if side == -1 {
            std::mem::swap(&mut ppre1, &mut ppre2);
        }
        (0, ppre1, ppre2)
    }

    /// `Octree::compressRing`.
    fn compress_ring(&mut self, ring: &mut u32) {
        if *ring == NONE {
            return;
        }
        let mut cur = self.enext(self.enext(*ring));
        let mut pre = self.enext(*ring);
        let mut prepre = *ring;
        let mut anchor = prepre;
        loop {
            while self.is_equal(cur, prepre) {
                if cur == prepre {
                    anchor = NONE;
                    break;
                }
                self.elems[prepre as usize].next = self.enext(cur);
                pre = self.enext(prepre);
                cur = self.enext(pre);
                anchor = prepre;
            }
            if anchor == NONE {
                break;
            }
            prepre = pre;
            pre = cur;
            cur = self.enext(cur);
            if prepre == anchor {
                break;
            }
        }
        *ring = anchor;
    }

    /// `Octree::getEdgeIntersectionByIndex(int st[3], int index, float pt[3], int check)` with check = 1.
    fn get_edge_intersection_by_index_check(&self, st: [i32; 3], index: usize) -> Option<[f32; 3]> {
        let leaf = self.locate_leaf_check(st);
        if leaf != NONE && self.get_stored_edges_parity(leaf, index) {
            let off = self.leaves[leaf as usize].edge_intersections[4 * self.get_edge_count(leaf, index)];
            let mut pt = [st[0] as f32, st[1] as f32, st[2] as f32];
            pt[index] += off * self.mindimen as f32;
            return Some(pt);
        }
        None
    }

    /// `Octree::getFacePoint`: returns `(x, y, p, q)`.
    fn get_face_point(&self, leaf: u32, dir: usize) -> (i32, i32, f32, f32) {
        let lpos = self.pos(leaf);
        let mut avg = [0.0f32; 3];
        let mut num = 0;
        for i in 0..4 {
            let edgeind = FACE_MAP[dir * 2][i];
            let mut nst = [0i32; 3];
            for j in 0..3 {
                nst[j] = lpos[j] + self.mindimen * VERTMAP[EDGEMAP[edgeind][0]][j];
            }
            if let Some(off) = self.get_edge_intersection_by_index_check(nst, edgeind / 4) {
                avg[0] += off[0];
                avg[1] += off[1];
                avg[2] += off[2];
                num += 1;
            }
        }
        if num == 0 {
            avg = [lpos[0] as f32, lpos[1] as f32, lpos[2] as f32];
        } else {
            avg[0] /= num as f32;
            avg[1] /= num as f32;
            avg[2] /= num as f32;
        }
        let xdir = (dir + 1) % 3;
        let ydir = (dir + 2) % 3;
        let xf = avg[xdir];
        let yf = avg[ydir];
        let x = lpos[xdir] >> self.minshift;
        let y = lpos[ydir] >> self.minshift;
        let p = (xf - lpos[xdir] as f32) / self.mindimen as f32;
        let q = (yf - lpos[ydir] as f32) / self.mindimen as f32;
        (x, y, p, q)
    }

    /// `Octree::connectFace`.
    fn connect_face(&mut self, mut newnode: u32, st: [i32; 3], len: i32, dir: usize, f1: u32, f2: u32) -> u32 {
        let pos = st[dir] + len / 2;
        let xdir = (dir + 1) % 3;
        let ydir = (dir + 2) % 3;

        let f2n = self.enext(f2);
        let (x1, y1, p1, q1) = self.get_face_point(f2n, dir);
        let (x2, y2, p2, q2) = self.get_face_point(f2, dir);

        let dx = x2 as f32 + p2 - x1 as f32 - p1;
        let dy = y2 as f32 + q2 - y1 as f32 - q1;

        // Adapted Bresenham line drawing.
        let mut rx = p1;
        let mut ry = q1;
        let mut incx = 1;
        let mut incy = 1;
        let mut lx = x1;
        let mut ly = y1;
        let mut hx = x2;
        let mut hy = y2;
        if x2 < x1 {
            incx = -1;
            rx = 1.0 - rx;
            lx = x2;
            hx = x1;
        }
        if y2 < y1 {
            incy = -1;
            ry = 1.0 - ry;
            ly = y2;
            hy = y1;
        }
        let sx = dx * incx as f32;
        let sy = dy * incy as f32;

        let mut ori = [0i32; 3];
        ori[dir] = pos / self.mindimen;
        ori[xdir] = x1;
        ori[ydir] = y1;

        let mut cur_ele_n = f1;
        let mut cur_ele_p = f2n;
        let mut node_n = NONE;
        let mut node_p = NONE;
        let mut cur_n = self.locate_leaf_in(newnode, len, self.pos(f1));
        let mut cur_p = self.locate_leaf_in(newnode, len, self.pos(f2n));
        if cur_n == NONE || cur_p == NONE {
            // Blender: exit(0).
            return newnode;
        }
        let mut st_n = [0i32; 3];
        let mut st_p = [0i32; 3];
        let mut len_n = 0;
        let mut len_p = 0;

        while ori[xdir] != x2 || ori[ydir] != y2 {
            let (choice, next) = if sy * (1.0 - rx) > sx * (1.0 - ry) {
                let next = ori[ydir] + incy;
                if next < ly || next > hy {
                    (4, ori[xdir] + incx)
                } else {
                    (1, next)
                }
            } else {
                let next = ori[xdir] + incx;
                if next < lx || next > hx {
                    (3, ori[ydir] + incy)
                } else {
                    (2, next)
                }
            };

            let walkdir: usize;
            let inc: i32;
            let alpha: f32;
            if choice & 1 != 0 {
                ori[ydir] = next;
                if choice == 1 {
                    rx += if sy == 0.0 { 0.0 } else { (1.0 - ry) * sx / sy };
                    ry = 0.0;
                }
                walkdir = 2;
                inc = incy;
                alpha = if x2 < x1 { 1.0 - rx } else { rx };
            } else {
                ori[xdir] = next;
                if choice == 2 {
                    ry += if sx == 0.0 { 0.0 } else { (1.0 - rx) * sy / sx };
                    rx = 0.0;
                }
                walkdir = 1;
                inc = incx;
                alpha = if y2 < y1 { 1.0 - ry } else { ry };
            }

            let nori = [ori[0] * self.mindimen, ori[1] * self.mindimen, ori[2] * self.mindimen];

            // Locate the current cells on both sides.
            newnode = self.locate_cell(newnode, st, len, nori, dir, 1, &mut node_n, &mut st_n, &mut len_n);
            newnode = self.locate_cell(newnode, st, len, nori, dir, 0, &mut node_p, &mut st_p, &mut len_p);

            self.update_parent_internal(newnode, len, st);

            // Add the cells to the rings and fill in the patch.
            if self.pos(cur_ele_n) != st_n {
                let nx = self.enext(cur_ele_n);
                let new_ele_n = if self.pos(nx) != st_n {
                    let e = self.new_elem(st_n, nx);
                    self.elems[cur_ele_n as usize].next = e;
                    e
                } else {
                    nx
                };
                cur_n = self.patch_adjacent(
                    newnode,
                    len,
                    self.pos(cur_ele_n),
                    cur_n,
                    self.pos(new_ele_n),
                    node_n,
                    walkdir,
                    inc,
                    dir,
                    1,
                    alpha,
                );
                cur_ele_n = new_ele_n;
            }

            if self.pos(cur_ele_p) != st_p {
                let new_ele_p = if self.pos(f2) != st_p {
                    let e = self.new_elem(st_p, cur_ele_p);
                    self.elems[f2 as usize].next = e;
                    e
                } else {
                    f2
                };
                cur_p = self.patch_adjacent(
                    newnode,
                    len,
                    self.pos(cur_ele_p),
                    cur_p,
                    self.pos(new_ele_p),
                    node_p,
                    walkdir,
                    inc,
                    dir,
                    0,
                    alpha,
                );
                cur_ele_p = new_ele_p;
            }
        }
        newnode
    }

    /// `Octree::patchAdjacent`.
    #[expect(clippy::too_many_arguments, reason = "mirrors Blender's Octree::patchAdjacent")]
    fn patch_adjacent(
        &mut self,
        node: u32,
        len: i32,
        st1: [i32; 3],
        leaf1: u32,
        st2: [i32; 3],
        leaf2: u32,
        walkdir: usize,
        inc: i32,
        dir: usize,
        side: i32,
        alpha: f32,
    ) -> u32 {
        if leaf1 == NONE || leaf2 == NONE {
            return leaf2;
        }
        let edgedir = ((dir + (3 - walkdir)) % 3) as i32;
        let incdir = ((dir + walkdir) % 3) as i32;
        let dir = dir as i32;
        let ind1 = if edgedir == 1 { (dir + 3 - edgedir) % 3 - 1 } else { 2 - (dir + 3 - edgedir) % 3 };
        let ind2 = if edgedir == 1 { (incdir + 3 - edgedir) % 3 - 1 } else { 2 - (incdir + 3 - edgedir) % 3 };

        let eind1 = ((edgedir << 2) | (side << ind1) | ((if inc > 0 { 1 } else { 0 }) << ind2)) as usize;
        let eind2 = ((edgedir << 2) | (side << ind1) | ((if inc > 0 { 0 } else { 1 }) << ind2)) as usize;

        let nleaf1 = self.flip_edge_alpha(leaf1, eind1, alpha);
        let nleaf2 = self.flip_edge_alpha(leaf2, eind2, alpha);

        self.update_parent_leaf(node, len, st1, nleaf1);
        self.update_parent_leaf(node, len, st2, nleaf2);
        nleaf2
    }

    /// `Octree::locateCell`.
    #[expect(clippy::too_many_arguments, reason = "mirrors Blender's Octree::locateCell")]
    fn locate_cell(
        &mut self,
        mut node: u32,
        st: [i32; 3],
        mut len: i32,
        ori: [i32; 3],
        dir: usize,
        side: i32,
        rleaf: &mut u32,
        rst: &mut [i32; 3],
        rlen: &mut i32,
    ) -> u32 {
        len >>= 1;
        let mut ind = 0usize;
        for i in 0..3 {
            ind <<= 1;
            if i == dir && side == 1 {
                ind |= if ori[i] <= st[i] + len { 0 } else { 1 };
            } else {
                ind |= if ori[i] < st[i] + len { 0 } else { 1 };
            }
        }
        *rst = [st[0] + VERTMAP[ind][0] * len, st[1] + VERTMAP[ind][1] * len, st[2] + VERTMAP[ind][2] * len];

        if self.has_child(node, ind) {
            let count = self.child_count(node, ind);
            let chd = self.child(node, count);
            if chd == NONE {
                return node;
            }
            if self.is_child_leaf(node, ind) {
                *rleaf = chd;
                *rlen = len;
            } else {
                let sub_st = *rst;
                let nc = self.locate_cell(chd, sub_st, len, ori, dir, side, rleaf, rst, rlen);
                self.set_child(node, count, nc);
            }
        } else if len == self.mindimen {
            let chd = self.create_leaf(0);
            node = self.add_child(node, ind, chd, true);
            *rleaf = chd;
            *rlen = len;
        } else {
            let chd = self.create_internal(0);
            let sub_st = *rst;
            let nc = self.locate_cell(chd, sub_st, len, ori, dir, side, rleaf, rst, rlen);
            node = self.add_child(node, ind, nc, false);
        }
        node
    }

    /* ---- Signs (octree.cpp: buildSigns). ---- */

    /// `Octree::buildSigns()`.
    fn build_signs(&mut self) {
        let mut table = vec![0u8; 1 << 12];
        for i in 0..256usize {
            let mut ind = 0usize;
            for j in (0..12).rev() {
                ind <<= 1;
                if ((i >> EDGEMAP[j][0]) & 1) ^ ((i >> EDGEMAP[j][1]) & 1) != 0 {
                    ind |= 1;
                }
            }
            table[ind] = i as u8;
        }
        let mut cube = [0i32; 8];
        self.build_signs_node(&table, self.root, false, 1, &mut cube);
    }

    /// `Octree::buildSigns(unsigned char table[], Node *node, int isLeaf, int sg, int rvalue[8])`.
    fn build_signs_node(&mut self, table: &[u8], node: u32, is_leaf: bool, sg: i32, rvalue: &mut [i32; 8]) {
        if node == NONE {
            *rvalue = [sg; 8];
            return;
        }
        if !is_leaf {
            let (chd, leaf) = self.fill_children(node);
            rvalue[0] = sg;
            let mut oris = [0i32; 8];
            self.build_signs_node(table, chd[0], leaf[0], sg, &mut oris);
            let mut cube = [0i32; 8];
            for i in 1..8 {
                self.build_signs_node(table, chd[i], leaf[i], oris[i], &mut cube);
                rvalue[i] = cube[i];
            }
        } else {
            self.generate_signs(node, table, sg);
            for i in 0..8 {
                rvalue[i] = self.get_sign(node, i);
            }
        }
    }

    /* ---- Removing disconnected components (octree.cpp: floodFill). ---- */

    /// `Octree::floodFill()`.
    fn flood_fill(&mut self) {
        self.clear_process_bits(self.root, self.max_depth);
        let mut threshold = self.flood_fill_node(self.root, [0; 3], self.dimen, self.max_depth, 0);
        threshold = (threshold as f32 * self.thresh) as i32;
        self.clear_process_bits(self.root, self.max_depth);
        self.flood_fill_node(self.root, [0; 3], self.dimen, self.max_depth, threshold);
    }

    /// `Octree::clearProcessBits`.
    fn clear_process_bits(&mut self, node: u32, height: i32) {
        if height == 0 {
            for i in 0..12 {
                self.set_out_process(node, i);
            }
        } else {
            let mut count = 0;
            for i in 0..8 {
                if self.has_child(node, i) {
                    let c = self.internals[node as usize].children[count];
                    self.clear_process_bits(c, height - 1);
                    count += 1;
                }
            }
        }
    }

    /// `Octree::setInProcessAll`.
    fn set_in_process_all(&mut self, st: [i32; 3], dir: usize) {
        for i in 0..4 {
            let nst = [
                st[0] + DIR_CELL[dir][i][0] * self.mindimen,
                st[1] + DIR_CELL[dir][i][1] * self.mindimen,
                st[2] + DIR_CELL[dir][i][2] * self.mindimen,
            ];
            let eind = DIR_EDGE[dir][i];
            let cell = self.locate_leaf_check(nst);
            if cell != NONE {
                self.set_in_process(cell, eind);
            }
        }
    }

    /// `Octree::flipParityAll`.
    fn flip_parity_all(&mut self, st: [i32; 3], dir: usize) {
        for i in 0..4 {
            let nst = [
                st[0] + DIR_CELL[dir][i][0] * self.mindimen,
                st[1] + DIR_CELL[dir][i][1] * self.mindimen,
                st[2] + DIR_CELL[dir][i][2] * self.mindimen,
            ];
            let eind = DIR_EDGE[dir][i];
            let cell = self.locate_leaf(nst);
            if cell != NONE {
                self.flip_edge(cell, eind);
            }
        }
    }

    /// `Octree::floodFill(LeafNode *leaf, const int st[3], int len, int height, int threshold)`.
    fn flood_fill_leaf(&mut self, leaf: u32, st: [i32; 3], len: i32, threshold: i32) -> i32 {
        const FC_CELLS: [usize; 4] = [1, 0, 1, 0];
        const FC_EDGES: [[[usize; 3]; 4]; 3] = [
            [[9, 2, 11], [8, 1, 10], [5, 1, 7], [4, 2, 6]],
            [[10, 6, 11], [8, 5, 9], [1, 5, 3], [0, 6, 2]],
            [[6, 10, 7], [4, 9, 5], [2, 9, 3], [0, 10, 1]],
        ];
        let mut maxtotal = 0;
        for i in 0..12 {
            let par = self.get_edge_parity(leaf, i);
            let inp = self.is_in_process(leaf, i);
            if !(par && !inp) {
                continue;
            }
            let mut queue: VecDeque<([i32; 3], usize)> = VecDeque::new();
            let mut total = 1;

            let mst = [
                st[0] + VERTMAP[EDGEMAP[i][0]][0] * len,
                st[1] + VERTMAP[EDGEMAP[i][0]][1] * len,
                st[2] + VERTMAP[EDGEMAP[i][0]][2] * len,
            ];
            let mdir = i / 4;
            self.set_in_process_all(mst, mdir);
            queue.push_back((mst, mdir));

            // Measuring pass.
            while let Some((nst, dir)) = queue.pop_front() {
                let Some((cst, cs)) = self.flood_cells(nst, dir, len) else {
                    continue;
                };
                let s = self.get_sign(cs[0], 0);
                for find in 0..4 {
                    let cind = FC_CELLS[find];
                    let mut found = None;
                    if s == 0 {
                        for eind in 0..3 {
                            let edge = FC_EDGES[dir][find][eind];
                            if self.get_edge_parity(cs[cind], edge) {
                                found = Some(edge);
                                break;
                            }
                        }
                    } else {
                        for eind in (0..3).rev() {
                            let edge = FC_EDGES[dir][find][eind];
                            if self.get_edge_parity(cs[cind], edge) {
                                found = Some(edge);
                                break;
                            }
                        }
                    }
                    if let Some(edge) = found {
                        let est = [
                            cst[cind][0] + VERTMAP[EDGEMAP[edge][0]][0] * len,
                            cst[cind][1] + VERTMAP[EDGEMAP[edge][0]][1] * len,
                            cst[cind][2] + VERTMAP[EDGEMAP[edge][0]][2] * len,
                        ];
                        let edir = edge / 4;
                        if !self.is_in_process(cs[cind], edge) {
                            self.set_in_process_all(est, edir);
                            queue.push_back((est, edir));
                            total += 1;
                        }
                    }
                }
            }

            if threshold == 0 {
                maxtotal = total.max(maxtotal);
                continue;
            }
            if total >= threshold {
                continue;
            }

            // Removal pass.
            self.flip_parity_all(mst, mdir);
            queue.push_back((mst, mdir));
            while let Some((nst, dir)) = queue.pop_front() {
                let Some((cst, cs)) = self.flood_cells(nst, dir, len) else {
                    continue;
                };
                let s = self.get_sign(cs[0], 0);
                for find in 0..4 {
                    let cind = FC_CELLS[find];
                    let mut found = None;
                    if s == 0 {
                        for eind in 0..3 {
                            let edge = FC_EDGES[dir][find][eind];
                            if self.is_in_process(cs[cind], edge) {
                                found = Some(edge);
                                break;
                            }
                        }
                    } else {
                        for eind in (0..3).rev() {
                            let edge = FC_EDGES[dir][find][eind];
                            if self.is_in_process(cs[cind], edge) {
                                found = Some(edge);
                                break;
                            }
                        }
                    }
                    if let Some(edge) = found {
                        let est = [
                            cst[cind][0] + VERTMAP[EDGEMAP[edge][0]][0] * len,
                            cst[cind][1] + VERTMAP[EDGEMAP[edge][0]][1] * len,
                            cst[cind][2] + VERTMAP[EDGEMAP[edge][0]][2] * len,
                        ];
                        let edir = edge / 4;
                        if self.get_edge_parity(cs[cind], edge) {
                            self.flip_parity_all(est, edir);
                            queue.push_back((est, edir));
                            // Blender also increments `total` here; it is not read again.
                        }
                    }
                }
            }
        }
        maxtotal
    }

    /// The two cells `cst[2]` / `cs[2]` beside a queued edge in `floodFill`.
    fn flood_cells(&self, nst: [i32; 3], dir: usize, len: i32) -> Option<([[i32; 3]; 2], [u32; 2])> {
        let st_mask = [[0, -len, -len], [-len, 0, -len], [-len, -len, 0]];
        let mut cst = [[0i32; 3]; 2];
        for j in 0..3 {
            cst[0][j] = nst[j];
            cst[1][j] = nst[j] + st_mask[dir][j];
        }
        let cs = [self.locate_leaf(cst[0]), self.locate_leaf(cst[1])];
        if cs[0] == NONE || cs[1] == NONE {
            return None;
        }
        Some((cst, cs))
    }

    /// `Octree::floodFill(Node *node, int st[3], int len, int height, int threshold)`.
    fn flood_fill_node(&mut self, node: u32, st: [i32; 3], mut len: i32, height: i32, threshold: i32) -> i32 {
        let mut maxtotal = 0;
        if height == 0 {
            maxtotal = self.flood_fill_leaf(node, st, len, threshold);
        } else {
            let mut count = 0;
            len >>= 1;
            for i in 0..8 {
                if self.has_child(node, i) {
                    let nst = [st[0] + VERTMAP[i][0] * len, st[1] + VERTMAP[i][1] * len, st[2] + VERTMAP[i][2] * len];
                    let c = self.internals[node as usize].children[count];
                    let d = self.flood_fill_node(c, nst, len, height - 1, threshold);
                    maxtotal = d.max(maxtotal);
                    count += 1;
                }
            }
        }
        maxtotal
    }

    /* ---- Output (octree.cpp: writeOut). ---- */

    /// `Octree::writeOut`.
    fn write_out(&mut self) {
        let mut num_quads = 0;
        let mut num_vertices = 0;
        let mut num_edges = 0;
        self.count_intersection(self.root, self.max_depth, &mut num_quads, &mut num_vertices, &mut num_edges);
        self.out_verts = Vec::with_capacity(num_vertices.max(0) as usize);
        self.out_quads = Vec::with_capacity(num_quads.max(0) as usize);
        let mut offset = 0;
        self.generate_minimizer(self.root, [0; 3], self.dimen, self.max_depth, &mut offset);
        self.cell_proc_contour(self.root, false);
    }

    /// `Octree::countIntersection`.
    fn count_intersection(&self, node: u32, height: i32, nedge: &mut i32, ncell: &mut i32, nface: &mut i32) {
        if height > 0 {
            let total = self.num_children(node);
            for i in 0..total {
                let c = self.internals[node as usize].children[i];
                self.count_intersection(c, height - 1, nedge, ncell, nface);
            }
        } else {
            *nedge += NUM_EDGE_TABLE[self.get_primal_edges_mask2(node) as usize] as i32;
            let smask = self.leaves[node as usize].signs as usize;
            if USE_MANIFOLD {
                *ncell += MANIFOLD_TABLE[smask].comps;
            } else if smask > 0 && smask < 255 {
                *ncell += 1;
            }
            for i in 0..3 {
                if self.get_face_edge_num(node, i * 2) != 0 {
                    *nface += 1;
                }
            }
        }
    }

    /// `Octree::fillEdgeIntersections(leaf, st, len, pts, norms, parity)`.
    fn fill_edge_intersections(&self, leaf: u32, st: [i32; 3], len: i32) -> ([[f32; 3]; 12], [[f32; 3]; 12], [bool; 12]) {
        let mut pts = [[0.0f32; 3]; 12];
        let mut norms = [[0.0f32; 3]; 12];
        let mut parity = [false; 12];

        // getEdgeIntersectionByIndex(leaf, index, st, len, pt, nm)
        let get = |o: &Self, l: u32, index: usize, st: [i32; 3]| -> ([f32; 3], [f32; 3]) {
            let count = o.get_edge_count(l, index);
            let e = &o.leaves[l as usize].edge_intersections;
            let off = e[4 * count];
            let mut pt = [st[0] as f32, st[1] as f32, st[2] as f32];
            pt[index] += off * len as f32;
            (pt, [e[4 * count + 1], e[4 * count + 2], e[4 * count + 3]])
        };

        const PMASK: [usize; 3] = [0, 4, 8];
        for i in 0..3 {
            if self.get_stored_edges_parity(leaf, i) {
                let (p, n) = get(self, leaf, i, st);
                pts[PMASK[i]] = p;
                norms[PMASK[i]] = n;
                parity[PMASK[i]] = true;
            }
        }

        const FMASK: [[usize; 2]; 3] = [[6, 10], [2, 9], [1, 5]];
        const FEMASK: [[usize; 2]; 3] = [[1, 2], [0, 2], [0, 1]];
        for i in 0..3 {
            let mut nst = st;
            nst[i] += len;
            let node = self.locate_leaf_check(nst);
            if node == NONE {
                continue;
            }
            let e1 = self.get_stored_edges_parity(node, FEMASK[i][0]);
            let e2 = self.get_stored_edges_parity(node, FEMASK[i][1]);
            if e1 {
                let (p, n) = get(self, node, FEMASK[i][0], nst);
                pts[FMASK[i][0]] = p;
                norms[FMASK[i][0]] = n;
                parity[FMASK[i][0]] = true;
            }
            if e2 {
                let (p, n) = get(self, node, FEMASK[i][1], nst);
                pts[FMASK[i][1]] = p;
                norms[FMASK[i][1]] = n;
                parity[FMASK[i][1]] = true;
            }
        }

        const EMASK: [usize; 3] = [3, 7, 11];
        const EEMASK: [usize; 3] = [0, 1, 2];
        for i in 0..3 {
            let mut nst = [st[0] + len, st[1] + len, st[2] + len];
            nst[i] -= len;
            let node = self.locate_leaf_check(nst);
            if node == NONE {
                continue;
            }
            if self.get_stored_edges_parity(node, EEMASK[i]) {
                let (p, n) = get(self, node, EEMASK[i], nst);
                pts[EMASK[i]] = p;
                norms[EMASK[i]] = n;
                parity[EMASK[i]] = true;
            }
        }
        (pts, norms, parity)
    }

    /// `Octree::computeMinimizer`.
    fn compute_minimizer(&self, leaf: u32, st: [i32; 3], len: i32, rvalue: &mut [f32; 3]) {
        let (pts, norms, parity) = self.fill_edge_intersections(leaf, st, len);
        match self.mode {
            DualconMode::Centroid => {
                rvalue[0] = st[0] as f32 + (len / 2) as f32;
                rvalue[1] = st[1] as f32 + (len / 2) as f32;
                rvalue[2] = st[2] as f32 + (len / 2) as f32;
            }
            DualconMode::MassPoint => {
                *rvalue = [0.0; 3];
                mass_point(rvalue, &pts, &parity);
            }
            DualconMode::SharpFeatures => {
                let mut mp = [0.0f32; 3];
                minimize(rvalue, &mut mp, &pts, &norms, &parity);
                let nh1 = self.hermite_num * len as f32;
                let nh2 = (1.0 + self.hermite_num) * len as f32;
                let s = [st[0] as f32, st[1] as f32, st[2] as f32];
                if rvalue[0] < s[0] - nh1
                    || rvalue[1] < s[1] - nh1
                    || rvalue[2] < s[2] - nh1
                    || rvalue[0] > s[0] + nh2
                    || rvalue[1] > s[1] + nh2
                    || rvalue[2] > s[2] + nh2
                {
                    *rvalue = mp;
                }
            }
        }
    }

    /// `Octree::generateMinimizer`.
    fn generate_minimizer(&mut self, node: u32, st: [i32; 3], mut len: i32, height: i32, offset: &mut i32) {
        if height == 0 {
            let mut rvalue = [st[0] as f32 + (len / 2) as f32, st[1] as f32 + (len / 2) as f32, st[2] as f32 + (len / 2) as f32];
            self.compute_minimizer(node, st, len, &mut rvalue);
            let dimen_f = self.dimen as f32;
            for j in 0..3 {
                rvalue[j] = rvalue[j] * self.range / dimen_f + self.origin[j];
            }
            let smask = self.leaves[node as usize].signs as usize;
            let mut mult = 0;
            if USE_MANIFOLD {
                mult = MANIFOLD_TABLE[smask].comps;
            } else if smask > 0 && smask < 255 {
                mult = 1;
            }
            for _ in 0..mult {
                self.out_verts.push(rvalue);
            }
            self.leaves[node as usize].minimizer_index = *offset;
            *offset += mult;
        } else {
            let mut count = 0;
            len >>= 1;
            for i in 0..8 {
                if self.has_child(node, i) {
                    let nst = [st[0] + VERTMAP[i][0] * len, st[1] + VERTMAP[i][1] * len, st[2] + VERTMAP[i][2] * len];
                    let c = self.internals[node as usize].children[count];
                    self.generate_minimizer(c, nst, len, height - 1, offset);
                    count += 1;
                }
            }
        }
    }

    /// `Octree::processEdgeWrite` (the `use_manifold` branch emits nothing and is omitted).
    fn process_edge_write(&mut self, node: [u32; 4], dir: usize) {
        let i = 3;
        if self.get_edge_parity(node[i], PROCESS_EDGE_MASK[dir][i]) {
            let edgeind = PROCESS_EDGE_MASK[dir][i];
            let flip = self.get_sign(node[i], EDGEMAP[edgeind][1]) > 0;
            if !USE_MANIFOLD {
                let ind = if flip {
                    [
                        self.get_minimizer_index(node[2]),
                        self.get_minimizer_index(node[3]),
                        self.get_minimizer_index(node[1]),
                        self.get_minimizer_index(node[0]),
                    ]
                } else {
                    [
                        self.get_minimizer_index(node[0]),
                        self.get_minimizer_index(node[1]),
                        self.get_minimizer_index(node[3]),
                        self.get_minimizer_index(node[2]),
                    ]
                };
                self.out_quads.push([ind[0] as u32, ind[1] as u32, ind[2] as u32, ind[3] as u32]);
            }
        }
    }

    /// `Octree::edgeProcContour`.
    fn edge_proc_contour(&mut self, node: [u32; 4], leaf: [bool; 4], dir: usize) {
        if node.contains(&NONE) {
            return;
        }
        if leaf.iter().all(|&l| l) {
            self.process_edge_write(node, dir);
        } else {
            let mut chd = [[NONE; 8]; 4];
            for j in 0..4 {
                if !leaf[j] {
                    chd[j] = self.children_of(node[j]);
                }
            }
            for i in 0..2 {
                let c = EDGE_PROC_EDGE_MASK[dir][i];
                let mut ne = [NONE; 4];
                let mut le = [false; 4];
                for j in 0..4 {
                    if leaf[j] {
                        le[j] = leaf[j];
                        ne[j] = node[j];
                    } else {
                        le[j] = self.is_child_leaf(node[j], c[j]);
                        ne[j] = chd[j][c[j]];
                    }
                }
                self.edge_proc_contour(ne, le, EDGE_PROC_EDGE_MASK[dir][i][4]);
            }
        }
    }

    /// `Octree::faceProcContour`.
    fn face_proc_contour(&mut self, node: [u32; 2], leaf: [bool; 2], dir: usize) {
        if node[0] == NONE || node[1] == NONE {
            return;
        }
        if !(leaf[0] && leaf[1]) {
            let mut chd = [[NONE; 8]; 2];
            for j in 0..2 {
                if !leaf[j] {
                    chd[j] = self.children_of(node[j]);
                }
            }
            for i in 0..4 {
                let c = [FACE_PROC_FACE_MASK[dir][i][0], FACE_PROC_FACE_MASK[dir][i][1]];
                let mut nf = [NONE; 2];
                let mut lf = [false; 2];
                for j in 0..2 {
                    if leaf[j] {
                        lf[j] = leaf[j];
                        nf[j] = node[j];
                    } else {
                        lf[j] = self.is_child_leaf(node[j], c[j]);
                        nf[j] = chd[j][c[j]];
                    }
                }
                self.face_proc_contour(nf, lf, FACE_PROC_FACE_MASK[dir][i][2]);
            }
            const ORDERS: [[usize; 4]; 2] = [[0, 0, 1, 1], [0, 1, 0, 1]];
            for i in 0..4 {
                let m = FACE_PROC_EDGE_MASK[dir][i];
                let c = [m[1], m[2], m[3], m[4]];
                let order = ORDERS[m[0]];
                let mut ne = [NONE; 4];
                let mut le = [false; 4];
                for j in 0..4 {
                    if leaf[order[j]] {
                        le[j] = leaf[order[j]];
                        ne[j] = node[order[j]];
                    } else {
                        le[j] = self.is_child_leaf(node[order[j]], c[j]);
                        ne[j] = chd[order[j]][c[j]];
                    }
                }
                self.edge_proc_contour(ne, le, m[5]);
            }
        }
    }

    /// `Octree::cellProcContour`.
    fn cell_proc_contour(&mut self, node: u32, leaf: bool) {
        if node == NONE || leaf {
            return;
        }
        let chd = self.children_of(node);
        for i in 0..8 {
            let l = self.is_child_leaf(node, i);
            self.cell_proc_contour(chd[i], l);
        }
        for i in 0..12 {
            let c = [CELL_PROC_FACE_MASK[i][0], CELL_PROC_FACE_MASK[i][1]];
            let lf = [self.is_child_leaf(node, c[0]), self.is_child_leaf(node, c[1])];
            let nf = [chd[c[0]], chd[c[1]]];
            self.face_proc_contour(nf, lf, CELL_PROC_FACE_MASK[i][2]);
        }
        for i in 0..6 {
            let m = CELL_PROC_EDGE_MASK[i];
            let mut ne = [NONE; 4];
            let mut le = [false; 4];
            for j in 0..4 {
                le[j] = self.is_child_leaf(node, m[j]);
                ne[j] = chd[m[j]];
            }
            self.edge_proc_contour(ne, le, m[4]);
        }
    }

    /* ---- Edge parity propagation (octree.cpp: cellProcParity, resetMinimalEdges). ---- */

    /// `Octree::processEdgeParity`.
    fn process_edge_parity(&mut self, node: [u32; 4], dir: usize) {
        let mut con = false;
        for i in 0..4 {
            if self.get_edge_parity(node[i], PROCESS_EDGE_MASK[dir][i]) {
                con = true;
                break;
            }
        }
        if con {
            for i in 0..4 {
                self.set_edge(node[i], PROCESS_EDGE_MASK[dir][i]);
            }
        }
    }

    /// `Octree::edgeProcParity`.
    fn edge_proc_parity(&mut self, node: [u32; 4], leaf: [bool; 4], dir: usize) {
        if node.contains(&NONE) {
            return;
        }
        if leaf.iter().all(|&l| l) {
            self.process_edge_parity(node, dir);
        } else {
            let mut chd = [[NONE; 8]; 4];
            for j in 0..4 {
                if !leaf[j] {
                    chd[j] = self.children_of(node[j]);
                }
            }
            for i in 0..2 {
                let c = EDGE_PROC_EDGE_MASK[dir][i];
                let mut ne = [NONE; 4];
                let mut le = [false; 4];
                for j in 0..4 {
                    if leaf[j] {
                        le[j] = leaf[j];
                        ne[j] = node[j];
                    } else {
                        le[j] = self.is_child_leaf(node[j], c[j]);
                        ne[j] = chd[j][c[j]];
                    }
                }
                self.edge_proc_parity(ne, le, EDGE_PROC_EDGE_MASK[dir][i][4]);
            }
        }
    }

    /// `Octree::faceProcParity`.
    fn face_proc_parity(&mut self, node: [u32; 2], leaf: [bool; 2], dir: usize) {
        if node[0] == NONE || node[1] == NONE {
            return;
        }
        if !(leaf[0] && leaf[1]) {
            let mut chd = [[NONE; 8]; 2];
            for j in 0..2 {
                if !leaf[j] {
                    chd[j] = self.children_of(node[j]);
                }
            }
            for i in 0..4 {
                let c = [FACE_PROC_FACE_MASK[dir][i][0], FACE_PROC_FACE_MASK[dir][i][1]];
                let mut nf = [NONE; 2];
                let mut lf = [false; 2];
                for j in 0..2 {
                    if leaf[j] {
                        lf[j] = leaf[j];
                        nf[j] = node[j];
                    } else {
                        lf[j] = self.is_child_leaf(node[j], c[j]);
                        nf[j] = chd[j][c[j]];
                    }
                }
                self.face_proc_parity(nf, lf, FACE_PROC_FACE_MASK[dir][i][2]);
            }
            const ORDERS: [[usize; 4]; 2] = [[0, 0, 1, 1], [0, 1, 0, 1]];
            for i in 0..4 {
                let m = FACE_PROC_EDGE_MASK[dir][i];
                let c = [m[1], m[2], m[3], m[4]];
                let order = ORDERS[m[0]];
                let mut ne = [NONE; 4];
                let mut le = [false; 4];
                for j in 0..4 {
                    if leaf[order[j]] {
                        le[j] = leaf[order[j]];
                        ne[j] = node[order[j]];
                    } else {
                        le[j] = self.is_child_leaf(node[order[j]], c[j]);
                        ne[j] = chd[order[j]][c[j]];
                    }
                }
                self.edge_proc_parity(ne, le, m[5]);
            }
        }
    }

    /// `Octree::cellProcParity`.
    fn cell_proc_parity(&mut self, node: u32, leaf: bool) {
        if node == NONE || leaf {
            return;
        }
        let chd = self.children_of(node);
        for i in 0..8 {
            let l = self.is_child_leaf(node, i);
            self.cell_proc_parity(chd[i], l);
        }
        for i in 0..12 {
            let c = [CELL_PROC_FACE_MASK[i][0], CELL_PROC_FACE_MASK[i][1]];
            let lf = [self.is_child_leaf(node, c[0]), self.is_child_leaf(node, c[1])];
            let nf = [chd[c[0]], chd[c[1]]];
            self.face_proc_parity(nf, lf, CELL_PROC_FACE_MASK[i][2]);
        }
        for i in 0..6 {
            let m = CELL_PROC_EDGE_MASK[i];
            let mut ne = [NONE; 4];
            let mut le = [false; 4];
            for j in 0..4 {
                le[j] = self.is_child_leaf(node, m[j]);
                ne[j] = chd[m[j]];
            }
            self.edge_proc_parity(ne, le, m[4]);
        }
    }
}

/* ---------------------------------------------------------------------------------------------
 * dualcon_c_api.cpp: DualConInputReader and dualcon().
 * ------------------------------------------------------------------------------------------- */

/// `DualConInputReader::reset`: returns `(origin, maxsize)` as `getBoundingBox` reports them.
fn reader_bounds(input_min: [f32; 3], input_max: [f32; 3], scale: f32) -> ([f32; 3], f32) {
    let mut min = input_min;
    let mut max = input_max;
    let mut maxsize = 0.0f32;
    for i in 0..3 {
        let d = max[i] - min[i];
        maxsize = if d < maxsize { maxsize } else { d };
    }
    // Blender quirk: max[i] is recomputed from the already updated min[i] (max is unused later).
    for i in 0..3 {
        min[i] = (max[i] + min[i]) / 2.0 - maxsize / 2.0;
        max[i] = (max[i] + min[i]) / 2.0 + maxsize / 2.0;
    }
    let _ = max;
    for m in &mut min {
        *m -= maxsize * (1.0 / scale - 1.0) / 2.0;
    }
    maxsize *= 1.0 / scale;
    (min, maxsize)
}

/// Blender's `dualcon()`: returns the output vertices and quads in Blender's order.
///
/// Inputs Blender would crash or hang on return an empty result instead: depth outside
/// `1..=20` (the grid has 2^20 cells per axis), a zero or non-finite grid size, and
/// triangle indices outside `co`.
pub fn dualcon(
    input: &DualconInput,
    flood_fill: bool,
    mode: DualconMode,
    threshold: f32,
    hermite_num: f32,
    scale: f32,
    depth: i32,
) -> (Vec<[f32; 3]>, Vec<[u32; 4]>) {
    if !(1..=GRID_DIMENSION).contains(&depth) {
        return (Vec::new(), Vec::new());
    }
    let (origin, range) = reader_bounds(input.min, input.max, scale);
    if !(range > 0.0 && range.is_finite()) || origin.iter().any(|v| !v.is_finite()) {
        return (Vec::new(), Vec::new());
    }

    // DualConInputReader::getNextTriangle: skips triangles with a NaN coordinate.
    let mut tris: Vec<[[f32; 3]; 3]> = Vec::with_capacity(input.tris.len());
    for t in input.tris {
        let (Some(&a), Some(&b), Some(&c)) =
            (input.co.get(t[0] as usize), input.co.get(t[1] as usize), input.co.get(t[2] as usize))
        else {
            continue;
        };
        let vt = [a, b, c];
        if vt.iter().any(|co| co.iter().any(|v| v.is_nan())) {
            continue;
        }
        tris.push(vt);
    }

    let mut o = Octree::new(origin, range, flood_fill, mode, depth, threshold, hermite_num);
    o.scan_convert(&tris);
    (o.out_verts, o.out_quads)
}

/// Blender's Remesh modifier (octree modes) on a Marmor mesh.
#[expect(clippy::too_many_arguments, reason = "mirrors the Remesh modifier's settings")]
pub fn remesh_octree(
    mesh: &PolyMesh,
    mode: DualconMode,
    depth: i32,
    scale: f32,
    threshold: f32,
    hermite_num: f32,
    flood_fill: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    remesh_octree_report(mesh, mode, depth, scale, threshold, hermite_num, flood_fill, op_id).map(|r| r.mesh)
}

/// [`remesh_octree`]'s result with what Marmor changed in Blender's output.
#[derive(Debug, Clone)]
pub struct OctreeRemesh {
    pub mesh: PolyMesh,
    /// Vertices added where cells touch only along an edge or at a corner.
    pub split_vertices: usize,
    /// Sharp mode: vertices moved to the Smooth placement because Blender's sharp placement makes
    /// the surface pass through itself there (0 when it does not).
    pub smoothed_vertices: usize,
}

/// [`remesh_octree`] with the report.
#[expect(clippy::too_many_arguments, reason = "mirrors the Remesh modifier's settings")]
pub fn remesh_octree_report(
    mesh: &PolyMesh,
    mode: DualconMode,
    depth: i32,
    scale: f32,
    threshold: f32,
    hermite_num: f32,
    flood_fill: bool,
    op_id: u32,
) -> Result<OctreeRemesh, String> {
    if mesh.verts.is_empty() || mesh.faces.is_empty() {
        return Err("remesh: the mesh is empty".into());
    }
    if !(1..=24).contains(&depth) {
        return Err(format!("remesh: octree depth must be in 1..=24 (got {depth})"));
    }
    if depth > GRID_DIMENSION {
        return Err(format!(
            "remesh: octree depth {depth} exceeds dualcon's 2^{GRID_DIMENSION} grid; use a depth of at most {GRID_DIMENSION}"
        ));
    }
    if !(scale > 0.0 && scale.is_finite()) {
        return Err(format!("remesh: scale must be > 0 (got {scale})"));
    }

    if mesh.faces.iter().any(|f| f.verts.iter().any(|&i| i >= mesh.verts.len())) {
        return Err("remesh: a face references a missing vertex".into());
    }

    let co: Vec<[f32; 3]> = mesh.verts.iter().map(|v| [v.x as f32, v.y as f32, v.z as f32]).collect();

    // Blender's corner triangles, face by face.
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let v = &f.verts;
        match v.len() {
            0..=2 => {}
            3 => tris.push([v[0] as u32, v[1] as u32, v[2] as u32]),
            4 => {
                // mesh_calc_tessellation_for_face_impl: 0-2 split, flipped to 1-3 when
                // is_quad_flip_v3_first_third_fast (a concave or bow-tie quad).
                let q = [v[0] as u32, v[1] as u32, v[2] as u32, v[3] as u32];
                if quad_flip_first_third(co[v[0]], co[v[1]], co[v[2]], co[v[3]]) {
                    tris.push([q[0], q[1], q[3]]);
                    tris.push([q[1], q[2], q[3]]);
                } else {
                    tris.push([q[0], q[1], q[2]]);
                    tris.push([q[0], q[2], q[3]]);
                }
            }
            _ => {
                let pts: Vec<Vec3> = v.iter().map(|&i| mesh.verts[i]).collect();
                for t in crate::tri_methods::tessellate_face(mesh.face_normal(fi), &pts) {
                    tris.push([v[t[0]] as u32, v[t[1]] as u32, v[t[2]] as u32]);
                }
            }
        }
    }

    // Mesh::bounds_min_max over the float positions.
    let mut min = co[0];
    let mut max = co[0];
    for p in &co {
        for k in 0..3 {
            min[k] = min[k].fmin(p[k]);
            max[k] = max[k].fmax(p[k]);
        }
    }

    let input = DualconInput { co: &co, tris: &tris, min, max };
    let (verts, quads) = dualcon(&input, flood_fill, mode, threshold, hermite_num, scale, depth);
    if quads.is_empty() {
        return Err("remesh: nothing to mesh at this resolution; raise depth".into());
    }

    let mut out = PolyMesh::new();
    for v in &verts {
        out.verts.push(Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64));
    }
    for q in &quads {
        out.add_face(smallvec![q[0] as usize, q[1] as usize, q[2] as usize, q[3] as usize], op_id, Some("remesh"));
    }
    out.materials = mesh.materials.clone();
    // The quads are the same in every mode (only the vertex placement differs), so pinches are
    // paired on the Blocks placement (cell centres), where the quads around an edge are exact.
    let guide = if mode == DualconMode::Centroid || !has_crowded_edge(&out) {
        None
    } else {
        Some(dualcon(&input, flood_fill, DualconMode::Centroid, threshold, hermite_num, scale, depth).0)
    };
    let copies = split_pinches(&mut out, guide.as_deref());
    let split_vertices = copies.len();
    // Sharp mode: where the feature points of neighbouring cells cross (Blender's output then
    // passes through itself, typically at those pinches), the vertices there take the Smooth
    // placement; if that is not enough, every vertex does.
    let mut smoothed_vertices = 0;
    if mode == DualconMode::SharpFeatures {
        use crate::boolean::{check_self_intersections, OverlapCheck, SELF_INTERSECTION_BUDGET};
        if matches!(check_self_intersections(&out, SELF_INTERSECTION_BUDGET), OverlapCheck::Overlap) {
            let mass = dualcon(&input, flood_fill, DualconMode::MassPoint, threshold, hermite_num, scale, depth).0;
            let at = |i: usize| -> Vec3 {
                let o = copies.iter().find(|&&(_, c)| c == i).map_or(i, |&(o, _)| o);
                Vec3::new(f64::from(mass[o][0]), f64::from(mass[o][1]), f64::from(mass[o][2]))
            };
            // Grow the smoothed set ring by ring from the pinches (up to 4 rings), then all.
            let mut adj: Vec<Vec<usize>> = vec![Vec::new(); out.verts.len()];
            for f in &out.faces {
                for (i, &v) in f.verts.iter().enumerate() {
                    adj[v].push(f.verts[(i + 1) % f.verts.len()]);
                    adj[v].push(f.verts[(i + f.verts.len() - 1) % f.verts.len()]);
                }
            }
            let mut on = vec![false; out.verts.len()];
            for &(o, c) in &copies {
                on[o] = true;
                on[c] = true;
            }
            let mut clear = false;
            for ring in 0..=4 {
                if ring > 0 {
                    let grow: Vec<usize> = (0..on.len()).filter(|&i| on[i]).flat_map(|i| adj[i].clone()).collect();
                    for i in grow {
                        on[i] = true;
                    }
                }
                if !on.iter().any(|&b| b) {
                    break;
                }
                for (i, v) in out.verts.iter_mut().enumerate() {
                    if on[i] {
                        *v = at(i);
                    }
                }
                smoothed_vertices = on.iter().filter(|&&b| b).count();
                if !matches!(check_self_intersections(&out, SELF_INTERSECTION_BUDGET), OverlapCheck::Overlap) {
                    clear = true;
                    break;
                }
            }
            if !clear {
                for (i, v) in out.verts.iter_mut().enumerate() {
                    *v = at(i);
                }
                smoothed_vertices = out.verts.len();
            }
        }
    }
    Ok(OctreeRemesh { mesh: out, split_vertices, smoothed_vertices })
}

/// Pairs the faces round an edge that more than two share, so that each pair wraps the inside of one
/// solid. `around`: the angle of each face counter-clockwise about the edge, whether it runs along
/// the edge (then its inside lies before it, else behind it), and the face. Where two solids lie
/// flush their faces have one angle: the one ends there, then the other begins. Faces without a
/// partner are the rims of open skins.
fn wedges(mut around: Vec<(f64, bool, usize)>) -> Vec<(usize, usize)> {
    const FLUSH: f64 = 1e-3;
    around.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.2.cmp(&y.2)));
    let k = around.len();
    let gap = |i: usize| around[i].0 - if i == 0 { around[k - 1].0 - std::f64::consts::TAU } else { around[i - 1].0 };
    let widest = (0..k).max_by(|&i, &j| gap(i).total_cmp(&gap(j)).then(j.cmp(&i))).unwrap_or(0);
    let flush: Vec<bool> = (0..k).map(|i| i != widest && gap(i) < FLUSH).collect();
    let mut order: Vec<usize> = (0..k).map(|i| (widest + i) % k).collect();
    order.chunk_by_mut(|_, &j| flush[j]).for_each(|run| run.sort_by_key(|&i| !around[i].1));
    let (mut open, mut early, mut pairs) = (Vec::new(), Vec::new(), Vec::new());
    for i in order {
        let (_, ends, face) = around[i];
        match (ends, open.last()) {
            (false, _) => open.push(face),
            (true, Some(_)) => pairs.extend(open.pop().map(|o| (o, face))),
            (true, None) => early.push(face),
        }
    }
    pairs.extend(early.into_iter().map_while(|face| open.pop().map(|o| (o, face))));
    pairs
}

/// Blender's dualcon runs without its manifold table, so two inside cells that touch only along
/// an edge or at a corner share that edge (4 quads) or vertex in the output. Marmor's parts must be
/// valid solids: each such edge's quads are paired around it so that every pair wraps one solid's
/// side, and each vertex gets one copy per fan of faces so joined. Faces and positions stay
/// Blender's; only the shared vertices are duplicated (the two pieces touch with no gap).
/// The same takes solids apart that lay flush in a file and were welded.
/// Returns the (original, copy) pairs of the vertices added.
pub fn split_pinches(m: &mut PolyMesh, guide: Option<&[[f32; 3]]>) -> Vec<(usize, usize)> {
    use crate::hash::HashMap;
    let pos: Vec<Vec3> = match guide {
        Some(g) if g.len() == m.verts.len() => g.iter().map(|p| Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))).collect(),
        _ => m.verts.clone(),
    };
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut edges: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            edges.entry(key(f.verts[i], f.verts[(i + 1) % n])).or_default().push(fi);
        }
    }
    // Pair the faces around every edge used more than twice.
    let mut partner: HashMap<((usize, usize), usize), usize> = HashMap::default();
    let mut crowded: Vec<(&(usize, usize), &Vec<usize>)> = edges.iter().filter(|(_, fs)| fs.len() > 2).collect();
    crowded.sort();
    for (&(a, b), fs) in crowded {
        let (pa, pb) = (pos[a], pos[b]);
        let u = (pb - pa).normalized();
        let e1 = if u.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
        let e1 = (e1 - u * e1.dot(u)).normalized();
        let e2 = u.cross(e1);
        let around = fs
            .iter()
            .map(|&fi| {
                let f = &m.faces[fi].verts;
                let w = f.iter().fold(Vec3::ZERO, |s, &v| s + pos[v]) / f.len() as f64 - pa;
                let along = (0..f.len()).any(|i| (f[i], f[(i + 1) % f.len()]) == (a, b));
                (w.dot(e2).fatan2(w.dot(e1)), along, fi)
            })
            .collect();
        for (f0, f1) in wedges(around) {
            partner.insert(((a, b), f0), f1);
            partner.insert(((a, b), f1), f0);
        }
    }
    // Per vertex: faces joined across a shared edge at that vertex form one fan. Topology is read
    // from the faces as dualcon gave them; copies only replace the vertex being split.
    let orig: Vec<smallvec::SmallVec<[usize; 4]>> = m.faces.iter().map(|f| f.verts.clone()).collect();
    let mut vfaces: Vec<Vec<usize>> = vec![Vec::new(); m.verts.len()];
    for (fi, f) in m.faces.iter().enumerate() {
        for &v in &f.verts {
            vfaces[v].push(fi);
        }
    }
    let mut added = Vec::new();
    for v in 0..vfaces.len() {
        let fs = std::mem::take(&mut vfaces[v]);
        if fs.len() < 2 {
            continue;
        }
        let mut parent: Vec<usize> = (0..fs.len()).collect();
        fn find(p: &mut [usize], i: usize) -> usize {
            let mut r = i;
            while p[r] != r {
                r = p[r];
            }
            p[i] = r;
            r
        }
        let slot = |fi: usize| fs.iter().position(|&g| g == fi);
        for (si, &fi) in fs.iter().enumerate() {
            let f = &orig[fi];
            let n = f.len();
            let Some(c) = f.iter().position(|&x| x == v) else { continue };
            for w in [f[(c + 1) % n], f[(c + n - 1) % n]] {
                let e = key(v, w);
                let on = &edges[&e];
                let joined: Vec<usize> = if on.len() == 2 {
                    on.iter().copied().filter(|&g| g != fi).collect()
                } else {
                    partner.get(&(e, fi)).copied().into_iter().collect()
                };
                for g in joined {
                    if let Some(sj) = slot(g) {
                        let (ra, rb) = (find(&mut parent, si), find(&mut parent, sj));
                        parent[ra] = rb;
                    }
                }
            }
        }
        let roots: Vec<usize> = (0..fs.len()).map(|i| find(&mut parent, i)).collect();
        let first = roots[0];
        let mut copy_of: Vec<(usize, usize)> = Vec::new();
        for (si, &fi) in fs.iter().enumerate() {
            let r = roots[si];
            if r == first {
                continue;
            }
            let nv = match copy_of.iter().find(|(rr, _)| *rr == r) {
                Some(&(_, nv)) => nv,
                None => {
                    m.verts.push(m.verts[v]);
                    added.push((v, m.verts.len() - 1));
                    copy_of.push((r, m.verts.len() - 1));
                    m.verts.len() - 1
                }
            };
            for x in m.faces[fi].verts.iter_mut() {
                if *x == v {
                    *x = nv;
                }
            }
        }
    }
    added
}

/// True when an edge of `m` is used by more than two faces.
fn has_crowded_edge(m: &PolyMesh) -> bool {
    let mut seen: crate::hash::HashMap<(usize, usize), u8> = crate::hash::HashMap::default();
    for f in &m.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            let c = seen.entry((a.min(b), a.max(b))).or_insert(0);
            *c += 1;
            if *c > 2 {
                return true;
            }
        }
    }
    false
}

/// Blender's `is_quad_flip_v3_first_third_fast` (float): true when the quad's 0-2 split would give
/// folded triangles, so `corner_tris` splits it on 1-3 instead.
pub fn quad_flip_first_third(v1: [f32; 3], v2: [f32; 3], v3: [f32; 3], v4: [f32; 3]) -> bool {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let (d12, d13, d14) = (sub(v2, v1), sub(v3, v1), sub(v4, v1));
    let (a, b) = (cross(d12, d13), cross(d14, d13));
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] > 0.0
}
