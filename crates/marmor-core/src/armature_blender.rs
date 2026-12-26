//! Blender's Armature modifier (`armature_deform.cc`) with the pose evaluation and B-bones of
//! `armature.cc`: rest matrices from head, tail and roll, bone-local pose channels (location,
//! Euler XYZ rotation, scale), B-bone splines (segments, handles, ease, roll, curve, scale, straight
//! and curved vertex mapping), envelopes, the modifier's vertex-group mask, and the linear and
//! dual-quaternion mixers.

use crate::fmath::Fmath;
use crate::attributes::{self as at, Bone};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use serde::{Deserialize, Serialize};

/// 4x4 matrix in Blender's layout: `m[column][row]`, `m[3]` is the translation.
type M4 = [[f64; 4]; 4];
/// 3x3 matrix in Blender's layout: `m[column][row]`.
type M3 = [[f64; 3]; 3];

/// Blender's `MAX_BBONE_SUBDIV`.
pub const MAX_SEGMENTS: usize = 32;

/// B-bone handle type (Blender's Start / End Handle Type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HandleKind {
    /// The connected parent (start) or connected child (end).
    #[default]
    Auto,
    /// The handle bone's head (start) or tail (end) as an absolute position.
    Absolute,
    /// The handle bone's movement from its rest position, added to this bone's head / tail.
    Relative,
    /// The handle bone's direction.
    Tangent,
}

impl HandleKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "auto" => HandleKind::Auto,
            "absolute" => HandleKind::Absolute,
            "relative" => HandleKind::Relative,
            "tangent" => HandleKind::Tangent,
            o => return Err(format!("handle type must be \"auto\", \"absolute\", \"relative\" or \"tangent\" (got \"{o}\")")),
        })
    }
}

/// One B-bone handle: its type, the custom handle bone, and which of the handle bone's local
/// scales (X, Y, Z, and Y for the ease) multiply this end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Handle {
    pub kind: HandleKind,
    pub bone: Option<usize>,
    pub scale: [bool; 3],
    pub ease: bool,
}

/// B-bone shape values (Blender's Bendy Bones panel): the rest values live on the bone, the pose
/// values on the pose channel. Rolls in radians; curves are (X, Z) offsets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BBoneShape {
    pub ease: [f64; 2],
    pub roll: [f64; 2],
    pub curve_in: [f64; 2],
    pub curve_out: [f64; 2],
    pub scale_in: [f64; 3],
    pub scale_out: [f64; 3],
}

impl BBoneShape {
    /// A new bone's rest values (ease 1).
    pub const REST: BBoneShape = BBoneShape { ease: [1.0, 1.0], roll: [0.0; 2], curve_in: [0.0; 2], curve_out: [0.0; 2], scale_in: [1.0; 3], scale_out: [1.0; 3] };
    /// A pose channel's values (ease 0: added to the rest ease).
    pub const POSE: BBoneShape = BBoneShape { ease: [0.0, 0.0], roll: [0.0; 2], curve_in: [0.0; 2], curve_out: [0.0; 2], scale_in: [1.0; 3], scale_out: [1.0; 3] };
}

/// A bone's pending pose channel (Blender's pose bone): location, Euler XYZ rotation (degrees) and
/// scale in the bone's own axes, and the B-bone pose values. `pose()` evaluates and clears it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PoseChannel {
    pub loc: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
    pub bb: BBoneShape,
}

impl Default for PoseChannel {
    fn default() -> Self {
        PoseChannel { loc: [0.0; 3], rot: [0.0; 3], scale: [1.0; 3], bb: BBoneShape::POSE }
    }
}

/// Blender's bone settings beyond head, tail and parent, with Blender's defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoneExt {
    /// Roll in radians (Blender's edit-bone roll).
    pub roll: f64,
    /// Connected to the parent (head on the parent's tail): pose location is ignored and the
    /// parent is the automatic start handle.
    pub connected: bool,
    /// Blender's Deform checkbox.
    pub deform: bool,
    pub rad_head: f64,
    pub rad_tail: f64,
    /// Envelope distance.
    pub dist: f64,
    /// Envelope weight.
    pub weight: f64,
    /// Multiply Vertex Group by Envelope.
    pub env_multiply: bool,
    /// B-bone segments (1 = a plain bone).
    pub segments: usize,
    /// Curved vertex mapping (Straight when false).
    pub curved: bool,
    pub bb: BBoneShape,
    /// Inherit End Roll.
    pub end_roll_as_in: bool,
    /// Scale Easing.
    pub scale_easing: bool,
    pub handle_start: Handle,
    pub handle_end: Handle,
    pub pose: PoseChannel,
}

impl Default for BoneExt {
    fn default() -> Self {
        BoneExt {
            roll: 0.0,
            connected: false,
            deform: true,
            rad_head: 0.1,
            rad_tail: 0.05,
            dist: 0.25,
            weight: 1.0,
            env_multiply: false,
            segments: 1,
            curved: false,
            bb: BBoneShape::REST,
            end_roll_as_in: false,
            scale_easing: false,
            handle_start: Handle::default(),
            handle_end: Handle::default(),
            pose: PoseChannel::default(),
        }
    }
}

impl BoneExt {
    pub fn is_default(&self) -> bool {
        *self == BoneExt::default()
    }
}

// ---------------------------------------------------------------------------------------------
// Blender's matrix and rotation helpers (BLI_math_matrix / BLI_math_rotation), in f64
// ---------------------------------------------------------------------------------------------

const I4: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn v(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// `a * b` (Blender's `mul_m4_m4m4`).
fn mul4(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[k][j] * b[i][k]).sum()))
}

fn mul3(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[k][j] * b[i][k]).sum()))
}

fn col(m: &M4, i: usize) -> Vec3 {
    Vec3::new(m[i][0], m[i][1], m[i][2])
}

fn set_col(m: &mut M4, i: usize, c: Vec3) {
    m[i][0] = c.x;
    m[i][1] = c.y;
    m[i][2] = c.z;
}

fn m3_of(m: &M4) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| m[i][j]))
}

fn m4_from(m: &M3, pos: Vec3) -> M4 {
    let mut r = I4;
    for (rc, mc) in r.iter_mut().zip(m) {
        rc[..3].copy_from_slice(mc);
    }
    set_col(&mut r, 3, pos);
    r
}

/// Transform a point (`mul_v3_m4v3`).
fn tp(m: &M4, p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
    )
}

/// Transform a direction (`mul_v3_mat3_m4v3`).
fn tv(m: &M4, p: Vec3) -> Vec3 {
    Vec3::new(m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z, m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z, m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z)
}

fn det3(m: &M3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[1][0] * (m[0][1] * m[2][2] - m[0][2] * m[2][1]) + m[2][0] * (m[0][1] * m[1][2] - m[0][2] * m[1][1])
}

fn inv3(m: &M3) -> M3 {
    let (c0, c1, c2) = (v(m[0]), v(m[1]), v(m[2]));
    let d = det3(m);
    let s = if d != 0.0 { 1.0 / d } else { 0.0 };
    // Rows of the inverse are the cross products of the columns.
    let (r0, r1, r2) = (c1.cross(c2) * s, c2.cross(c0) * s, c0.cross(c1) * s);
    [[r0.x, r1.x, r2.x], [r0.y, r1.y, r2.y], [r0.z, r1.z, r2.z]]
}

/// Inverse of an affine matrix (every matrix here is affine).
fn inv4(m: &M4) -> M4 {
    let a = inv3(&m3_of(m));
    let mut r = m4_from(&a, Vec3::ZERO);
    let t = tv(&r, col(m, 3));
    set_col(&mut r, 3, -t);
    r
}

/// Blender's `mat4_to_size`: the lengths of the three axes.
fn size4(m: &M4) -> [f64; 3] {
    [col(m, 0).len(), col(m, 1).len(), col(m, 2).len()]
}

/// Blender's `normalize_v3`: the vector scaled to length 1 and its old length (0 for tiny vectors).
fn normalize(a: Vec3) -> (Vec3, f64) {
    let d = a.len_sq();
    if d > 1.0e-35 {
        let l = d.sqrt();
        (a * (1.0 / l), l)
    } else {
        (Vec3::ZERO, 0.0)
    }
}

fn normalize4(m: &M4) -> M4 {
    let mut r = *m;
    for i in 0..3 {
        set_col(&mut r, i, normalize(col(m, i)).0);
    }
    r
}

fn scale_m4(s: [f64; 3]) -> M4 {
    let mut r = I4;
    r[0][0] = s[0];
    r[1][1] = s[1];
    r[2][2] = s[2];
    r
}

/// Blender's `eul_to_mat3` (Euler XYZ, radians).
fn euler_m3(e: [f64; 3]) -> M3 {
    let (si, ci) = e[0].fsin_cos();
    let (sj, cj) = e[1].fsin_cos();
    let (sh, ch) = e[2].fsin_cos();
    let (cc, cs, sc, ss) = (ci * ch, ci * sh, si * ch, si * sh);
    [[cj * ch, cj * sh, -sj], [sj * sc - cs, sj * ss + cc, cj * si], [sj * cc + ss, sj * cs - sc, cj * ci]]
}

/// Blender's `axis_angle_normalized_to_mat3`.
fn axis_angle_m3(n: Vec3, angle: f64) -> M3 {
    let (s, c) = angle.fsin_cos();
    let ico = 1.0 - c;
    let nsi = n * s;
    let (n00, n01, n11, n02, n12, n22) = (n.x * n.x * ico, n.x * n.y * ico, n.y * n.y * ico, n.x * n.z * ico, n.y * n.z * ico, n.z * n.z * ico);
    [[n00 + c, n01 + nsi.z, n02 - nsi.y], [n01 - nsi.z, n11 + c, n12 + nsi.x], [n02 + nsi.y, n12 - nsi.x, n22 + c]]
}

/// Blender's `vec_roll_to_mat3`: the bone frame whose Y axis is `vec`, rolled by `roll`.
pub fn vec_roll_to_mat3(vec: Vec3, roll: f64) -> [[f64; 3]; 3] {
    let (nor, _) = normalize(vec);
    let (x, y, z) = (nor.x, nor.y, nor.z);
    const SAFE: f64 = 6.1e-3;
    const CRITICAL: f64 = 2.5e-4;
    let mut theta = 1.0 + y;
    let theta_alt = x * x + z * z;
    let b: M3 = if theta > SAFE || theta_alt > CRITICAL * CRITICAL {
        if theta <= SAFE {
            theta = theta_alt * 0.5 + theta_alt * theta_alt * 0.125;
        }
        [[1.0 - x * x / theta, -x, -x * z / theta], [x, y, z], [-x * z / theta, -z, 1.0 - z * z / theta]]
    } else {
        [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]]
    };
    mul3(&axis_angle_m3(nor, roll), &b)
}

/// Blender's `mat3_normalized_to_quat_fast` after `mat3_to_quat`'s normalization and sign check.
fn m3_to_quat(m: &M3) -> [f64; 4] {
    let mut a: M3 = std::array::from_fn(|i| {
        let (c, _) = normalize(v(m[i]));
        [c.x, c.y, c.z]
    });
    let d = det3(&a);
    if !d.is_finite() {
        a = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    } else if d < 0.0 {
        a = a.map(|c| c.map(|x| -x));
    }
    let mut q = [0.0f64; 4];
    if a[2][2] < 0.0 {
        if a[0][0] > a[1][1] {
            let trace = 1.0 + a[0][0] - a[1][1] - a[2][2];
            let mut s = 2.0 * trace.sqrt();
            if a[1][2] < a[2][1] {
                s = -s;
            }
            q[1] = 0.25 * s;
            s = 1.0 / s;
            q[0] = (a[1][2] - a[2][1]) * s;
            q[2] = (a[0][1] + a[1][0]) * s;
            q[3] = (a[2][0] + a[0][2]) * s;
        } else {
            let trace = 1.0 - a[0][0] + a[1][1] - a[2][2];
            let mut s = 2.0 * trace.sqrt();
            if a[2][0] < a[0][2] {
                s = -s;
            }
            q[2] = 0.25 * s;
            s = 1.0 / s;
            q[0] = (a[2][0] - a[0][2]) * s;
            q[1] = (a[0][1] + a[1][0]) * s;
            q[3] = (a[1][2] + a[2][1]) * s;
        }
    } else if a[0][0] < -a[1][1] {
        let trace = 1.0 - a[0][0] - a[1][1] + a[2][2];
        let mut s = 2.0 * trace.sqrt();
        if a[0][1] < a[1][0] {
            s = -s;
        }
        q[3] = 0.25 * s;
        s = 1.0 / s;
        q[0] = (a[0][1] - a[1][0]) * s;
        q[1] = (a[2][0] + a[0][2]) * s;
        q[2] = (a[1][2] + a[2][1]) * s;
    } else {
        let trace = 1.0 + a[0][0] + a[1][1] + a[2][2];
        let mut s = 2.0 * trace.sqrt();
        q[0] = 0.25 * s;
        s = 1.0 / s;
        q[1] = (a[1][2] - a[2][1]) * s;
        q[2] = (a[2][0] - a[0][2]) * s;
        q[3] = (a[0][1] - a[1][0]) * s;
    }
    let l = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    if l > 0.0 { q.map(|x| x / l) } else { [1.0, 0.0, 0.0, 0.0] }
}

/// Blender's `quat_to_mat3`.
fn quat_m3(q: &[f64; 4]) -> M3 {
    let s = std::f64::consts::SQRT_2;
    let (q0, q1, q2, q3) = (s * q[0], s * q[1], s * q[2], s * q[3]);
    let (qda, qdb, qdc) = (q0 * q1, q0 * q2, q0 * q3);
    let (qaa, qab, qac) = (q1 * q1, q1 * q2, q1 * q3);
    let (qbb, qbc, qcc) = (q2 * q2, q2 * q3, q3 * q3);
    [[1.0 - qbb - qcc, qdc + qab, -qdb + qac], [-qdc + qab, 1.0 - qaa - qcc, qda + qbc], [qdb + qac, -qda + qbc, 1.0 - qaa - qbb]]
}

/// Blender's `mat3_vec_to_roll`: the twist of `mat` about `vec` relative to the zero-roll frame.
pub fn mat3_vec_to_roll(mat: &[[f64; 3]; 3], vec: Vec3) -> f64 {
    let vecmat = vec_roll_to_mat3(vec, 0.0);
    let rollmat = mul3(&inv3(&vecmat), mat);
    let mut q = m3_to_quat(&rollmat);
    if q[0] < 0.0 {
        q = q.map(|x| -x);
    }
    2.0 * q[2].fatan2(q[0])
}

/// Blender's `cubic_tangent_factor_circle_v3`.
fn tangent_circle_factor(a: Vec3, b: Vec3) -> f64 {
    let eps = 1e-5;
    let d = a.dot(b);
    if d > 1.0 - eps {
        return (1.0 / 3.0) * 0.75;
    }
    if d < -1.0 + eps {
        return 0.5;
    }
    let angle = d.facos() / 2.0;
    let (s, c) = angle.fsin_cos();
    ((1.0 - c) / (s * 2.0)) / s
}

/// Blender's `interpf(target, origin, fac)`.
fn interpf(target: f64, origin: f64, fac: f64) -> f64 {
    fac * target + (1.0 - fac) * origin
}

// ---------------------------------------------------------------------------------------------
// Dual quaternions (Blender's `DualQuat`)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct DualQuat {
    quat: [f64; 4],
    trans: [f64; 4],
    /// The scale part (`scale_weight != 0`).
    scale: Option<M4>,
}

impl DualQuat {
    const ZERO: DualQuat = DualQuat { quat: [0.0; 4], trans: [0.0; 4], scale: None };

    fn from_rt(r: &M4) -> ([f64; 4], [f64; 4]) {
        let q = m3_to_quat(&m3_of(r));
        let t = col(r, 3);
        let trans = [
            -0.5 * (t.x * q[1] + t.y * q[2] + t.z * q[3]),
            0.5 * (t.x * q[0] + t.y * q[3] - t.z * q[2]),
            0.5 * (-t.x * q[3] + t.y * q[0] + t.z * q[1]),
            0.5 * (t.x * q[2] - t.y * q[1] + t.z * q[0]),
        ];
        (q, trans)
    }
}

fn is_orthonormal(m: &M3) -> bool {
    let eps = 1.5 * f32::EPSILON as f64;
    let c = [v(m[0]), v(m[1]), v(m[2])];
    for i in 0..3 {
        for j in 0..i {
            if c[i].dot(c[j]).abs() > eps {
                return false;
            }
        }
    }
    c.iter().all(|x| (x.dot(*x) - 1.0).abs() <= eps)
}

/// Blender's `orthogonalize_m4(m, 1)`: keep the Y axis, make X and Z perpendicular to it.
fn orthogonalize_y(m: &M4) -> M4 {
    let s = size4(m);
    let y = normalize(col(m, 1)).0;
    let x0 = col(m, 0);
    let (z, x) = if y.dot(normalize(x0).0) < 1.0 {
        let z = normalize(x0.cross(y)).0;
        (z, y.cross(z))
    } else {
        let x = normalize(y.cross(col(m, 2))).0;
        (x.cross(y), x)
    };
    let mut r = *m;
    set_col(&mut r, 0, x * s[0]);
    set_col(&mut r, 1, y * s[1]);
    set_col(&mut r, 2, z * s[2]);
    r
}

/// Blender's `mat4_to_dquat(basemat, mat)`.
fn mat4_to_dquat(basemat: &M4, mat: &M4) -> DualQuat {
    let base_rs = mul4(mat, basemat);
    let s = size4(&base_rs);
    let ds = Vec3::new(s[0] - 1.0, s[1] - 1.0, s[2] - 1.0);
    let m3 = m3_of(mat);
    let f32e = 1e-4f64;
    let (r, scale) = if !is_orthonormal(&m3) || det3(&m3) < 0.0 || ds.len_sq() > f32e * f32e {
        let tmp = orthogonalize_y(&base_rs);
        let bq = m3_to_quat(&m3_of(&tmp));
        let mut base_r = m4_from(&quat_m3(&bq), Vec3::ZERO);
        set_col(&mut base_r, 3, col(&base_rs, 3));
        let baseinv = inv4(basemat);
        let r = mul4(&base_r, &baseinv);
        let sm = mul4(&inv4(&base_r), &base_rs);
        (r, Some(mul4(&mul4(basemat, &sm), &baseinv)))
    } else {
        (*mat, None)
    };
    let (quat, trans) = DualQuat::from_rt(&r);
    DualQuat { quat, trans, scale }
}

/// Blender's `add_weighted_dq_dq_pivot(.., compute_scale_matrix = false)`.
fn add_dq_pivot(sum: &mut DualQuat, dq: &DualQuat, pivot: Vec3, weight: f64) {
    let mut d = *dq;
    if let Some(s) = dq.scale {
        let dst = tp(&s, pivot) - pivot;
        let q = d.quat;
        d.trans[0] -= 0.5 * (q[1] * dst.x + q[2] * dst.y + q[3] * dst.z);
        d.trans[1] += 0.5 * (q[0] * dst.x + q[2] * dst.z - q[3] * dst.y);
        d.trans[2] += 0.5 * (q[0] * dst.y + q[3] * dst.x - q[1] * dst.z);
        d.trans[3] += 0.5 * (q[0] * dst.z + q[1] * dst.y - q[2] * dst.x);
        d.scale = None;
    }
    let w = if (0..4).map(|i| d.quat[i] * sum.quat[i]).sum::<f64>() < 0.0 { -weight } else { weight };
    for i in 0..4 {
        sum.quat[i] += w * d.quat[i];
        sum.trans[i] += w * d.trans[i];
    }
}

/// Blender's `normalize_dq` + `mul_v3m3_dq` (no scale part: the pivot form drops it).
fn dq_apply(dq: &DualQuat, total: f64, p: Vec3) -> Vec3 {
    let s = 1.0 / total;
    let [w, x, y, z] = dq.quat.map(|c| c * s);
    let [t0, t1, t2, t3] = dq.trans.map(|c| c * s);
    let mut len2 = w * w + x * x + y * y + z * z;
    if len2 > 0.0 {
        len2 = 1.0 / len2;
    }
    let r = Vec3::new(
        (w * w + x * x - y * y - z * z) * p.x + 2.0 * (x * y - w * z) * p.y + 2.0 * (x * z + w * y) * p.z,
        2.0 * (x * y + w * z) * p.x + (w * w + y * y - x * x - z * z) * p.y + 2.0 * (y * z - w * x) * p.z,
        2.0 * (x * z - w * y) * p.x + 2.0 * (y * z + w * x) * p.y + (w * w + z * z - x * x - y * y) * p.z,
    );
    let t = Vec3::new(
        2.0 * (-t0 * x + w * t1 - t2 * z + y * t3),
        2.0 * (-t0 * y + t1 * z - x * t3 + w * t2),
        2.0 * (-t0 * z + x * t2 + w * t3 - t1 * y),
    );
    (r + t) * len2
}

// ---------------------------------------------------------------------------------------------
// Pose evaluation
// ---------------------------------------------------------------------------------------------

/// Rest matrix of each bone (Blender's `arm_mat`): the roll frame along head -> tail at the head.
fn arm_mats(bones: &[Bone]) -> Vec<M4> {
    bones.iter().map(|b| m4_from(&vec_roll_to_mat3(b.tail - b.head, b.ext.roll), b.head)).collect()
}

/// Blender's `BKE_pchan_to_mat4`: rotation times scale, plus the location unless connected.
fn chan_local(b: &Bone) -> M4 {
    let p = &b.ext.pose;
    let r = euler_m3(p.rot.map(f64::to_radians));
    let s: M3 = [[p.scale[0], 0.0, 0.0], [0.0, p.scale[1], 0.0], [0.0, 0.0, p.scale[2]]];
    let loc = if b.ext.connected { Vec3::ZERO } else { v(p.loc) };
    m4_from(&mul3(&r, &s), loc)
}

/// The evaluated armature: rest, pose and deform matrices, dual quaternions and B-bone caches.
struct Evaluated {
    arm: Vec<M4>,
    pose: Vec<M4>,
    /// Blender's deform `chan_mat` = `pose_mat * arm_mat^-1`.
    chan: Vec<M4>,
    len: Vec<f64>,
    dq: Vec<DualQuat>,
    bb: Vec<Option<BBoneCache>>,
    last_child: Vec<Option<usize>>,
}

struct BBoneCache {
    /// `segments + 2` matrices: the inverse rest matrix, then one per segment joint.
    deform: Vec<M4>,
    dqs: Vec<DualQuat>,
    curved: Option<Curved>,
}

struct Curved {
    normal: Vec<Vec3>,
    offset: Vec<f64>,
    depth_scale: Vec<f64>,
    arc_recip: f64,
}

/// Blender's `BBoneSplineParameters`.
#[derive(Default)]
struct Params {
    segments: usize,
    length: f64,
    do_scale: bool,
    scale: [f64; 3],
    use_prev: bool,
    use_next: bool,
    prev_bbone: bool,
    next_bbone: bool,
    prev_h: Vec3Z,
    next_h: Vec3Z,
    prev_mat: Option<M4>,
    next_mat: Option<M4>,
    ease1: f64,
    ease2: f64,
    roll1: f64,
    roll2: f64,
    scale_in: [f64; 3],
    scale_out: [f64; 3],
    curve_in_x: f64,
    curve_in_z: f64,
    curve_out_x: f64,
    curve_out_z: f64,
}

#[derive(Clone, Copy)]
struct Vec3Z(Vec3);

impl Default for Vec3Z {
    fn default() -> Self {
        Vec3Z(Vec3::ZERO)
    }
}

/// Blender's `BKE_pchan_bbone_handles_get`.
fn handles_get(bones: &[Bone], k: usize, last_child: Option<usize>) -> (Option<usize>, Option<usize>) {
    let b = &bones[k];
    let prev = match b.ext.handle_start.kind {
        HandleKind::Auto => {
            if b.ext.connected {
                b.parent
            } else {
                None
            }
        }
        _ => b.ext.handle_start.bone,
    };
    let next = match b.ext.handle_end.kind {
        // The last connected child (Blender's `pchan->child`).
        HandleKind::Auto => last_child,
        _ => b.ext.handle_end.bone,
    };
    (prev, next)
}

impl Evaluated {
    fn new(bones: &[Bone], extra_world_rot: &[Option<[[f64; 3]; 3]>]) -> Evaluated {
        let arm = arm_mats(bones);
        let mut pose: Vec<M4> = Vec::with_capacity(bones.len());
        for (k, b) in bones.iter().enumerate() {
            let mut local = chan_local(b);
            if let Some(r) = extra_world_rot.get(k).copied().flatten() {
                // A world-axis rotation about the head: A^T R A in the bone's axes.
                let a = m3_of(&arm[k]);
                let at3 = inv3(&a);
                let w = m4_from(&mul3(&at3, &mul3(&r, &a)), Vec3::ZERO);
                local = mul4(&w, &local);
            }
            let pm = match b.parent {
                Some(p) => mul4(&mul4(&mul4(&pose[p], &inv4(&arm[p])), &arm[k]), &local),
                None => mul4(&arm[k], &local),
            };
            pose.push(pm);
        }
        let chan: Vec<M4> = pose.iter().zip(&arm).map(|(p, a)| mul4(p, &inv4(a))).collect();
        let len: Vec<f64> = bones.iter().map(|b| (b.tail - b.head).len()).collect();
        let dq: Vec<DualQuat> = chan.iter().zip(&arm).map(|(c, a)| mat4_to_dquat(a, c)).collect();
        let mut last_child = vec![None; bones.len()];
        for (i, b) in bones.iter().enumerate() {
            if let (Some(p), true) = (b.parent, b.ext.connected) {
                last_child[p] = Some(i);
            }
        }
        let mut ev = Evaluated { arm, pose, chan, len, dq, bb: Vec::new(), last_child };
        ev.bb = (0..bones.len()).map(|k| if bones[k].ext.segments > 1 { Some(ev.bbone_cache(bones, k)) } else { None }).collect();
        ev
    }

    fn pose_head(&self, k: usize) -> Vec3 {
        col(&self.pose[k], 3)
    }

    fn pose_tail(&self, k: usize) -> Vec3 {
        self.pose_head(k) + col(&self.pose[k], 1) * self.len[k]
    }

    /// Blender's `BKE_pchan_bbone_spline_params_get`.
    fn params(&self, bones: &[Bone], k: usize, rest: bool) -> Params {
        let b = &bones[k];
        let e = &b.ext;
        let mut p = Params { segments: e.segments, length: self.len[k], scale: [1.0; 3], ..Default::default() };
        if !rest {
            let s = size4(&self.pose[k]);
            if (s[0] - s[1]).abs() > 1e-6 || (s[1] - s[2]).abs() > 1e-6 {
                p.do_scale = true;
                p.scale = s;
            }
        }
        let (prev, next) = handles_get(bones, k, self.last_child[k]);
        let imat = if rest {
            inv4(&self.arm[k])
        } else if p.do_scale {
            inv4(&normalize4(&self.pose[k]))
        } else {
            inv4(&self.pose[k])
        };
        let mut prev_scale = [1.0; 3];
        let mut next_scale = [1.0; 3];
        let (pose_head, pose_tail) = (self.pose_head(k), self.pose_tail(k));
        if let Some(pv) = prev {
            p.use_prev = true;
            let h1 = match e.handle_start.kind {
                HandleKind::Relative => {
                    if rest {
                        None
                    } else {
                        Some(pose_head - (self.pose_head(pv) - bones[pv].head))
                    }
                }
                HandleKind::Tangent => {
                    if rest {
                        Some(b.head - (bones[pv].tail - bones[pv].head))
                    } else {
                        Some(pose_head - (self.pose_tail(pv) - self.pose_head(pv)))
                    }
                }
                _ => {
                    p.prev_bbone = bones[pv].ext.segments > 1;
                    Some(if rest { bones[pv].head } else { self.pose_head(pv) })
                }
            };
            p.prev_h = Vec3Z(h1.map_or(Vec3::ZERO, |h| tp(&imat, h)));
            if !p.prev_bbone {
                p.prev_mat = Some(mul4(&imat, if rest { &self.arm[pv] } else { &self.pose[pv] }));
                let h = &e.handle_start;
                if (h.scale.iter().any(|&x| x) || h.ease) && !rest {
                    prev_scale = bones[pv].ext.pose.scale.map(f64::abs);
                }
            }
        }
        if let Some(nx) = next {
            p.use_next = true;
            let h2 = match e.handle_end.kind {
                HandleKind::Relative => {
                    if rest {
                        None
                    } else {
                        Some(pose_tail + (self.pose_head(nx) - bones[nx].head))
                    }
                }
                HandleKind::Tangent => {
                    if rest {
                        Some(b.tail + (bones[nx].tail - bones[nx].head))
                    } else {
                        Some(pose_tail + (self.pose_tail(nx) - self.pose_head(nx)))
                    }
                }
                _ => {
                    p.next_bbone = bones[nx].ext.segments > 1;
                    Some(if rest { bones[nx].tail } else { self.pose_tail(nx) })
                }
            };
            p.next_h = Vec3Z(h2.map_or(Vec3::new(0.0, p.length, 0.0), |h| tp(&imat, h)));
            p.next_mat = Some(mul4(&imat, if rest { &self.arm[nx] } else { &self.pose[nx] }));
            let h = &e.handle_end;
            if (h.scale.iter().any(|&x| x) || h.ease) && !rest {
                next_scale = bones[nx].ext.pose.scale.map(f64::abs);
            }
        }
        let pc = &e.pose.bb;
        let add = |r: f64, q: f64| if rest { r } else { r + q };
        p.ease1 = add(e.bb.ease[0], pc.ease[0]);
        p.ease2 = add(e.bb.ease[1], pc.ease[1]);
        p.roll1 = add(e.bb.roll[0], pc.roll[0]);
        p.roll2 = add(e.bb.roll[1], pc.roll[1]);
        if e.end_roll_as_in {
            if let Some(pv) = prev {
                p.roll1 += bones[pv].ext.bb.roll[1];
                if !rest {
                    p.roll1 += bones[pv].ext.pose.bb.roll[1];
                }
            }
        }
        p.scale_in = e.bb.scale_in;
        p.scale_out = e.bb.scale_out;
        if !rest {
            for i in 0..3 {
                p.scale_in[i] *= pc.scale_in[i];
                p.scale_out[i] *= pc.scale_out[i];
            }
        }
        p.curve_in_x = add(e.bb.curve_in[0], pc.curve_in[0]);
        p.curve_in_z = add(e.bb.curve_in[1], pc.curve_in[1]);
        p.curve_out_x = add(e.bb.curve_out[0], pc.curve_out[0]);
        p.curve_out_z = add(e.bb.curve_out[1], pc.curve_out[1]);
        if e.scale_easing {
            p.ease1 *= p.scale_in[1];
            p.curve_in_x *= p.scale_in[1];
            p.curve_in_z *= p.scale_in[1];
            p.ease2 *= p.scale_out[1];
            p.curve_out_x *= p.scale_out[1];
            p.curve_out_z *= p.scale_out[1];
        }
        let (hs, he) = (&e.handle_start, &e.handle_end);
        for i in 0..3 {
            if hs.scale[i] {
                p.scale_in[i] *= prev_scale[i];
            }
            if he.scale[i] {
                p.scale_out[i] *= next_scale[i];
            }
        }
        if hs.ease {
            p.ease1 *= prev_scale[1];
            p.curve_in_x *= prev_scale[1];
            p.curve_in_z *= prev_scale[1];
        }
        if he.ease {
            p.ease2 *= next_scale[1];
            p.curve_out_x *= next_scale[1];
            p.curve_out_z *= next_scale[1];
        }
        p
    }

    /// Blender's `BKE_pchan_bbone_segments_cache_compute`.
    fn bbone_cache(&self, bones: &[Bone], k: usize) -> BBoneCache {
        let pose_m = spline(&mut self.params(bones, k, false));
        let rest_m = spline(&mut self.params(bones, k, true));
        let segments = rest_m.len() - 1;
        let arm = &self.arm[k];
        let inv_arm = inv4(arm);
        let mut deform = vec![inv_arm];
        let mut dqs = Vec::with_capacity(segments + 1);
        for (pm, rm) in pose_m.iter().zip(&rest_m) {
            let m = mul4(&mul4(&mul4(&mul4(&self.chan[k], arm), pm), &inv4(rm)), &inv_arm);
            let base = normalize4(&mul4(arm, rm));
            dqs.push(mat4_to_dquat(&base, &m));
            deform.push(m);
        }
        let curved = bones[k].ext.curved.then(|| {
            let point: Vec<Vec3> = rest_m.iter().map(|m| tp(arm, col(m, 3))).collect();
            let normal: Vec<Vec3> = rest_m.iter().map(|m| normalize(tv(arm, col(m, 1))).0).collect();
            let offset: Vec<f64> = point.iter().zip(&normal).map(|(p, n)| p.dot(*n)).collect();
            let arc: f64 = point.windows(2).map(|w| (w[1] - w[0]).len()).sum();
            let bsp_depth = ((segments + 2) as f64).flog2().ceil() as usize;
            let straight = (point[0] - point[segments]).len();
            let max_depth_scale = segments as f64 * (straight / arc) * 0.222;
            let scale_factor = max_depth_scale.fmax(1.0).fpowf(1.0 / (bsp_depth as f64 - 1.0));
            let mut depth_scale = vec![0.0; segments + 1];
            depth_scale[0] = segments as f64 / max_depth_scale;
            for i in 1..bsp_depth.min(segments + 1) {
                depth_scale[i] = depth_scale[i - 1] * scale_factor;
            }
            Curved { normal, offset, depth_scale, arc_recip: 1.0 / arc }
        });
        BBoneCache { deform, dqs, curved }
    }

    /// Blender's `BKE_pchan_bbone_deform_segment_index`: segment and blend for a rest point.
    fn segment_index(&self, k: usize, c: &BBoneCache, co: Vec3) -> (usize, f64) {
        let segments = c.deform.len() - 2;
        let head_tail = match &c.curved {
            None => tp(&c.deform[0], co).y / self.len[k],
            Some(cv) => {
                let dist_to = |i: usize| co.dot(cv.normal[i]) - cv.offset[i];
                let mut dist = vec![0.0; segments + 1];
                let mut stack: Vec<usize> = Vec::new();
                let (mut start, mut end, mut bias) = (-1i64, segments as i64 + 1, 0i64);
                while end - start > 1 {
                    let mid = (start + end + bias) / 2;
                    let d = dist_to(mid as usize);
                    stack.push(mid as usize);
                    dist[mid as usize] = d;
                    if d < 0.0 {
                        end = mid;
                        bias = 1;
                    } else {
                        start = mid;
                        bias = 0;
                    }
                }
                let seg = 1.0 / segments as f64;
                let mut ht = if end <= 0 {
                    0.0
                } else if start >= segments as i64 {
                    1.0
                } else {
                    let (d1, d2) = (dist[start as usize].abs(), dist[end as usize].abs());
                    seg * (start as f64 + d1 / (d1 + d2))
                };
                for (i, &bi) in stack.iter().enumerate().rev() {
                    let boundary_pos = bi as f64 * seg;
                    let point_dist = dist[bi] * cv.arc_recip;
                    let pd_abs = point_dist.abs();
                    let mapped = (ht - boundary_pos).abs();
                    let slope_gap = mapped - pd_abs;
                    if slope_gap <= 0.0 {
                        continue;
                    }
                    let dist_coeff = 1.0 - pd_abs * cv.depth_scale[i];
                    if dist_coeff <= 0.0 {
                        continue;
                    }
                    let scaled_gap = slope_gap * 3.0;
                    let slope_coeff = scaled_gap / (scaled_gap + pd_abs);
                    let smooth = dist_coeff * dist_coeff * 8.0 / (7.0 * dist_coeff + 1.0);
                    ht = interpf(boundary_pos + point_dist, ht, slope_coeff * smooth);
                }
                ht
            }
        };
        let pre = head_tail.clamp(0.0, 1.0) * segments as f64;
        let index = (pre.floor() as i64).clamp(0, segments as i64 - 1) as usize;
        let blend = (pre - index as f64).clamp(0.0, 1.0);
        (index, blend)
    }
}

/// Blender's `BKE_pchan_bbone_handles_compute(.., ease = true, offsets = true)`.
fn handles_compute(p: &Params) -> (Vec3, f64, Vec3, f64) {
    let mut length = p.length;
    let epsilon = 1e-5 * length;
    if p.do_scale {
        length *= p.scale[1];
    }
    let (mut roll1, mut roll2) = (0.0, 0.0);
    let mut h1 = if p.use_prev {
        let mut h = p.prev_h.0;
        if p.prev_bbone {
            h.y -= length;
        }
        let (n, l) = normalize(h);
        let h = if l < epsilon { Vec3::new(0.0, 1.0, 0.0) } else { -n };
        if !p.prev_bbone {
            if let Some(m) = &p.prev_mat {
                roll1 = mat3_vec_to_roll(&m3_of(m), h);
            }
        }
        h
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let mut h2 = if p.use_next {
        let mut h = p.next_h.0;
        if !p.next_bbone {
            h.y -= length;
        }
        let (n, l) = normalize(h);
        let h = if l < epsilon { Vec3::new(0.0, 1.0, 0.0) } else { n };
        if let Some(m) = &p.next_mat {
            roll2 = mat3_vec_to_roll(&m3_of(m), h);
        }
        h
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let circle = length * (tangent_circle_factor(h1, h2) / 0.75);
    h1 = h1 * (p.ease1 * circle);
    h2 = h2 * (-p.ease2 * circle);
    roll1 += p.roll1;
    roll2 += p.roll2;
    let (xc, zc) = if p.do_scale { (p.scale[0], p.scale[2]) } else { (1.0, 1.0) };
    h1.x += p.curve_in_x * xc;
    h1.z += p.curve_in_z * zc;
    h2.x += p.curve_out_x * xc;
    h2.z += p.curve_out_z * zc;
    (h1, roll1, h2, roll2)
}

fn bezier(c: &[Vec3; 4], t: f64) -> (Vec3, Vec3) {
    let l1 = [c[0].lerp(c[1], t), c[1].lerp(c[2], t), c[2].lerp(c[3], t)];
    let l2 = [l1[0].lerp(l1[1], t), l1[1].lerp(l1[2], t)];
    let tangent = l2[1] - l2[0];
    (l2[0] + tangent * t, tangent)
}

/// Blender's `equalize_cubic_bezier`.
fn equalize(c: &[Vec3; 4], temp: usize, fin: usize, scales: &[f64]) -> Vec<f64> {
    let coords: Vec<Vec3> = (0..=temp).map(|i| bezier(c, i as f64 / temp as f64).0).collect();
    let mut pdist = vec![0.0; temp + 1];
    for i in 0..temp {
        pdist[i + 1] = pdist[i] + (coords[i + 1] - coords[i]).len();
    }
    let sum: f64 = scales[..fin].iter().sum();
    let step = pdist[temp] / sum;
    let mut out = vec![0.0; fin + 1];
    let (mut dist, mut nr) = (0.0, 1usize);
    for i in 1..=fin {
        dist += scales[i - 1] * step;
        while nr < temp && dist >= pdist[nr] {
            nr += 1;
        }
        let fac = (pdist[nr] - dist) / (pdist[nr] - pdist[nr - 1]);
        out[i] = (nr as f64 - fac) / temp as f64;
    }
    out[fin] = 1.0;
    out
}

/// Blender's `ease_handle_axis`.
fn ease_axis(d1: Vec3, d2: Vec3) -> Vec3 {
    let gap = 0.1;
    let len2 = d2.len_sq();
    if len2 == 0.0 {
        return d1;
    }
    let ratio = d1.len_sq() / len2;
    if ratio < gap * gap { d1 + d2 * (gap - ratio.sqrt()) } else { d1 }
}

/// Blender's `BKE_pchan_bbone_spline_compute(.., for_deform = true)`: `segments + 1` matrices in
/// the bone's space.
fn spline(p: &mut Params) -> Vec<M4> {
    let mut length = p.length;
    let (sm0, sm1) = if p.do_scale {
        length *= p.scale[1];
        let s1 = scale_m4(p.scale);
        (inv4(&s1), s1)
    } else {
        (I4, I4)
    };
    let (h1, roll1, h2, roll2) = handles_compute(p);
    p.segments = p.segments.min(MAX_SEGMENTS);
    let c3 = Vec3::new(0.0, length, 0.0);
    let c = [Vec3::ZERO, h1, c3 + h2, c3];
    p.scale_in[1] = p.scale_in[1].fmax(0.0001);
    p.scale_out[1] = p.scale_out[1].fmax(0.0001);
    let (lin, lout) = (p.scale_in[1].fln(), p.scale_out[1].fln());
    let n = p.segments;
    let scales: Vec<f64> = (0..n).map(|i| interpf(lout, lin, i as f64 / (n - 1) as f64).fexp()).collect();
    let pts = equalize(&c, MAX_SEGMENTS, n, &scales);
    let make = |pos: Vec3, axis: Vec3, roll: f64, sx: f64, sz: f64| -> M4 {
        let mut r = m4_from(&vec_roll_to_mat3(axis, roll), pos);
        if p.do_scale {
            r = mul4(&mul4(&sm0, &r), &sm1);
        }
        let (cx, cz) = (col(&r, 0) * sx, col(&r, 2) * sz);
        set_col(&mut r, 0, cx);
        set_col(&mut r, 2, cz);
        r
    };
    let d1 = [c[1] - c[0], c[2] - c[1], c[3] - c[2]];
    let d2 = [d1[1] - d1[0], d1[2] - d1[1]];
    let mut out = Vec::with_capacity(n + 1);
    out.push(make(c[0], ease_axis(d1[0], d2[0]), roll1, p.scale_in[0], p.scale_in[2]));
    for (a, &t) in pts.iter().enumerate().take(n).skip(1) {
        let (cur, axis) = bezier(&c, t);
        let fac = a as f64 / n as f64;
        out.push(make(cur, axis, interpf(roll2, roll1, fac), interpf(p.scale_out[0], p.scale_in[0], fac), interpf(p.scale_out[2], p.scale_in[2], fac)));
    }
    out.push(make(c[3], ease_axis(d1[2], -d2[1]), roll2, p.scale_out[0], p.scale_out[2]));
    out
}

// ---------------------------------------------------------------------------------------------
// The modifier
// ---------------------------------------------------------------------------------------------

/// Blender's envelope distance factor (`distfactor_to_bone`).
pub fn distfactor(p: Vec3, head: Vec3, tail: Vec3, rad_head: f64, rad_tail: f64, dist: f64) -> f64 {
    crate::armature::envelope_factor(p, head, tail, rad_head, rad_tail, dist)
}

/// The Armature modifier's options (Blender's defaults: vertex groups on, envelopes off).
#[derive(Debug, Clone, Default)]
pub struct ArmatureOptions {
    /// Preserve Volume (dual quaternions).
    pub preserve_volume: bool,
    /// Bind to Vertex Groups (Blender's default true; `Default` here is false, use [`ArmatureOptions::blender`]).
    pub vertex_groups: bool,
    /// Bind to Bone Envelopes.
    pub envelopes: bool,
    /// The modifier's Vertex Group (the deformation's strength) and its invert toggle.
    pub mask: Option<String>,
    pub invert: bool,
    /// Extra world-axis rotations about the head (Euler XYZ degrees) by bone name, applied on top
    /// of the pose channels (Marmor's `pose("bone", (rx, ry, rz))`).
    pub world_rot: Vec<(String, Vec3)>,
}

impl ArmatureOptions {
    pub fn blender() -> Self {
        ArmatureOptions { vertex_groups: true, ..Default::default() }
    }
}

struct Mixer {
    dqs: bool,
    delta: Vec3,
    dq: DualQuat,
}

impl Mixer {
    fn add(&mut self, m: &M4, dq: &DualQuat, co: Vec3, w: f64) {
        if self.dqs {
            add_dq_pivot(&mut self.dq, dq, co, w);
        } else {
            self.delta += (tp(m, co) - co) * w;
        }
    }
}

/// Blender's `pchan_bone_deform` / `b_bone_deform`.
fn bone_deform(ev: &Evaluated, k: usize, co: Vec3, w: f64, mx: &mut Mixer) {
    match &ev.bb[k] {
        Some(c) => {
            let (i, blend) = ev.segment_index(k, c, co);
            mx.add(&c.deform[i + 1], &c.dqs[i], co, w * (1.0 - blend));
            mx.add(&c.deform[i + 2], &c.dqs[i + 1], co, w * blend);
        }
        None => mx.add(&ev.chan[k], &ev.dq[k], co, w),
    }
}

/// Blender's Armature modifier on `mesh` with the bones' pending pose channels (plus
/// `opts.world_rot`): every vertex moves by the bones of the vertex groups named after them and,
/// when enabled, by the envelopes of every deforming bone when no group moved it. The bones become
/// the posed bones (the pose is applied as the new rest) and their pose channels are cleared.
pub fn armature_deform(mesh: &PolyMesh, opts: &ArmatureOptions) -> Result<PolyMesh, String> {
    let bones = at::bones(mesh);
    if bones.is_empty() {
        return Err("the part has no armature (armature(bones=[...]) first)".into());
    }
    crate::armature::check_bones(bones)?;
    if opts.envelopes {
        crate::armature::check_pair_budget(mesh, bones)?;
    }
    let mut extra: Vec<Option<[[f64; 3]; 3]>> = vec![None; bones.len()];
    let indices: std::collections::HashMap<_, _> = bones.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    for (name, e) in &opts.world_rot {
        let Some(&k) = indices.get(name.as_str()) else {
            let have: Vec<&str> = bones.iter().map(|b| b.name.as_str()).collect();
            return Err(format!("no bone '{name}' (bones: {})", have.join(", ")));
        };
        if !e.is_finite() {
            return Err(format!("bone '{name}': rotation must be finite"));
        }
        let r = euler_m3([e.x.to_radians(), e.y.to_radians(), e.z.to_radians()]);
        extra[k] = Some(match extra[k] {
            Some(prev) => mul3(&r, &prev),
            None => r,
        });
    }
    let ev = Evaluated::new(bones, &extra);
    let mask: Option<Vec<f64>> = match &opts.mask {
        None => None,
        Some(g) => Some(crate::vgroups::members(mesh, g).map(|_| at::point_weights(mesh, g).unwrap_or_default()).ok_or_else(|| format!("no vertex group '{g}'"))?),
    };
    // Blender keeps a connected joint's radius in one place: the parent's tail radius is the
    // (last) connected child's head radius.
    let mut rad_tail: Vec<f64> = bones.iter().map(|b| b.ext.rad_tail).collect();
    for b in bones {
        if let (Some(p), true) = (b.parent, b.ext.connected) {
            rad_tail[p] = b.ext.rad_head;
        }
    }
    let mut groups = if opts.vertex_groups { crate::armature::bone_groups(mesh)? } else { Vec::new() };
    groups.retain(|g| bones[g.index].ext.deform);
    let mut out = mesh.clone();
    for (i, p) in out.verts.iter_mut().enumerate() {
        let mut arm_w = 1.0;
        if let Some(m) = &mask {
            let w = m.get(i).copied().unwrap_or(0.0);
            arm_w = if opts.invert { 1.0 - w } else { w };
            if arm_w == 0.0 {
                continue;
            }
        }
        let co = *p;
        let mut mx = Mixer { dqs: opts.preserve_volume, delta: Vec3::ZERO, dq: DualQuat::ZERO };
        let mut contrib = 0.0;
        let mut deformed = false;
        for g in &groups {
            let k = g.index;
            let mut wt = g.weights[i] as f64;
            if !g.members.map_or(wt > 0.0, |m| m[i] > 0.5) {
                continue;
            }
            let b = &bones[k];
            if b.ext.env_multiply {
                wt *= distfactor(co, b.head, b.tail, b.ext.rad_head, rad_tail[k], b.ext.dist);
            }
            if wt != 0.0 {
                bone_deform(&ev, k, co, wt, &mut mx);
                contrib += wt;
            }
            deformed = true;
        }
        if !deformed && opts.envelopes {
            for (k, b) in bones.iter().enumerate() {
                if !b.ext.deform || b.ext.weight == 0.0 {
                    continue;
                }
                let f = distfactor(co, b.head, b.tail, b.ext.rad_head, rad_tail[k], b.ext.dist);
                if f == 0.0 {
                    continue;
                }
                let wt = f * b.ext.weight;
                bone_deform(&ev, k, co, wt, &mut mx);
                contrib += wt;
            }
        }
        if contrib > 1e-4 {
            let d = if opts.preserve_volume { (dq_apply(&mx.dq, contrib, co) - co) * arm_w } else { mx.delta * (arm_w / contrib) };
            *p = co + d;
        }
    }
    let posed: Vec<Bone> = bones
        .iter()
        .enumerate()
        .map(|(k, b)| {
            let pm = normalize4(&ev.pose[k]);
            let head = ev.pose_head(k);
            let tail = ev.pose_tail(k);
            let mut ext = b.ext.clone();
            ext.roll = mat3_vec_to_roll(&m3_of(&pm), col(&pm, 1));
            ext.pose = PoseChannel::default();
            Bone { name: b.name.clone(), head, tail, parent: b.parent, ext }
        })
        .collect();
    crate::armature::check_bones(&posed)?;
    at::set_bones(&mut out, posed);
    Ok(out)
}

/// The bone after an affine map of the whole part: head and tail mapped, roll recomputed from
/// the mapped rest frame.
pub fn map_bone(b: &mut Bone, rows: &[Vec3; 3], t: Vec3) {
    let f = |p: Vec3| Vec3::new(rows[0].dot(p), rows[1].dot(p), rows[2].dot(p));
    let frame = vec_roll_to_mat3(b.tail - b.head, b.ext.roll);
    let mapped: M3 = std::array::from_fn(|i| {
        let c = f(v(frame[i]));
        [c.x, c.y, c.z]
    });
    b.head = f(b.head) + t;
    b.tail = f(b.tail) + t;
    b.ext.roll = mat3_vec_to_roll(&mapped, b.tail - b.head);
}

/// Check the Blender settings of a bone list (handle bones, segments, envelope values).
pub fn check_ext(bones: &[Bone]) -> Result<(), String> {
    for (k, b) in bones.iter().enumerate() {
        let e = &b.ext;
        if !(1..=MAX_SEGMENTS).contains(&e.segments) {
            return Err(format!("bone '{}': segments must be 1..{MAX_SEGMENTS}", b.name));
        }
        for h in [&e.handle_start, &e.handle_end] {
            if let Some(j) = h.bone {
                if j >= bones.len() || j == k {
                    return Err(format!("bone '{}': the handle bone must be another bone", b.name));
                }
            }
        }
        if e.rad_head < 0.0 || e.rad_tail < 0.0 || e.dist < 0.0 {
            return Err(format!("bone '{}': envelope radii and distance must be >= 0", b.name));
        }
        let nums = [e.roll, e.rad_head, e.rad_tail, e.dist, e.weight];
        let shapes = [&e.bb, &e.pose.bb];
        let finite = nums.iter().all(|x| x.is_finite())
            && shapes.iter().all(|s| s.ease.iter().chain(&s.roll).chain(&s.curve_in).chain(&s.curve_out).chain(&s.scale_in).chain(&s.scale_out).all(|x| x.is_finite()))
            && e.pose.loc.iter().chain(&e.pose.rot).chain(&e.pose.scale).all(|x| x.is_finite());
        if !finite {
            return Err(format!("bone '{}': values must be finite", b.name));
        }
    }
    Ok(())
}
