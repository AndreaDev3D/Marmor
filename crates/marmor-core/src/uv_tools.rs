//! UV editor tools that work without a viewport (Blender's UV editor and mesh UV operators):
//! reset, rotate / reverse corner UVs, remove a UV map, align rotation, randomize transform,
//! align / straighten, weld, merge by distance, snap, pin, copy mirrored faces, arrange islands,
//! stitch, island transforms and the overlap query.
//!
//! Every tool works on the active UV map (`Face::uvs`) of the selected faces (all faces when no
//! selection is given) and never moves a vertex. Islands are [`crate::marks::uv_islands`]
//! (faces joined across edges whose UVs agree), in order of their smallest face index, so the
//! results do not depend on hash order.

use crate::fmath::Fmath;
use crate::attributes::{self as at, AttrType, Domain, Role};
use crate::marks;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::hash::HashSet;
use std::collections::{BTreeMap, BTreeSet};

/// Name of the corner bool layer holding the UV pins (`uv_pin`).
pub const PIN_LAYER: &str = "uv_pin";

fn has_uvs(mesh: &PolyMesh, f: usize) -> bool {
    let face = &mesh.faces[f];
    !face.uvs.is_empty() && face.uvs.len() == face.verts.len()
}

fn require(mesh: &PolyMesh, what: &str) -> Result<(), String> {
    if (0..mesh.faces.len()).any(|f| has_uvs(mesh, f)) {
        Ok(())
    } else {
        Err(format!("{what}: the part has no UVs (unwrap or project first)"))
    }
}

/// The selected faces with UVs (all faces with UVs when `faces` is `None`), ascending.
fn selected(mesh: &PolyMesh, faces: Option<&[usize]>) -> Vec<usize> {
    let mut v: Vec<usize> = match faces {
        Some(f) => f.iter().copied().filter(|&f| f < mesh.faces.len() && has_uvs(mesh, f)).collect(),
        None => (0..mesh.faces.len()).filter(|&f| has_uvs(mesh, f)).collect(),
    };
    v.sort_unstable();
    v.dedup();
    v
}

/// UV islands touching the selection (Blender works on islands with a selected face).
fn selected_islands(mesh: &PolyMesh, sel: &[usize]) -> Vec<Vec<usize>> {
    let s: HashSet<usize> = sel.iter().copied().collect();
    marks::uv_islands(mesh).into_iter().filter(|isl| isl.iter().any(|f| s.contains(f))).collect()
}

fn uv(mesh: &PolyMesh, f: usize, c: usize) -> [f64; 2] {
    let q = mesh.faces[f].uvs[c];
    [f64::from(q[0]), f64::from(q[1])]
}

fn set_uv(mesh: &mut PolyMesh, f: usize, c: usize, q: [f64; 2]) {
    mesh.faces[f].uvs[c] = [q[0] as f32, q[1] as f32];
}

fn bounds(mesh: &PolyMesh, faces: &[usize]) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for &f in faces {
        for c in 0..mesh.faces[f].uvs.len() {
            let q = uv(mesh, f, c);
            b[0] = b[0].fmin(q[0]);
            b[1] = b[1].fmin(q[1]);
            b[2] = b[2].fmax(q[0]);
            b[3] = b[3].fmax(q[1]);
        }
    }
    b
}

// ---------------------------------------------------------------------------------------------
// Reset, rotate / reverse, remove map
// ---------------------------------------------------------------------------------------------

/// `uv_reset(faces=)` (Blender's Reset): each face fills the unit square on its own: a quad
/// (0,0) (1,0) (1,1) (0,1), a triangle (0,0) (1,0) (1,1), an n-gon the circle of radius 0.5
/// round (0.5, 0.5) starting at the top. Faces without UVs get them.
pub fn reset(mesh: &mut PolyMesh, faces: Option<&[usize]>) -> usize {
    let list: Vec<usize> = match faces {
        Some(f) => f.to_vec(),
        None => (0..mesh.faces.len()).collect(),
    };
    for &f in &list {
        let n = mesh.faces[f].verts.len();
        mesh.faces[f].uvs = match n {
            3 => vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            4 => vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            _ => (0..n)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / n as f64;
                    [(0.5 + 0.5 * a.fsin()) as f32, (0.5 + 0.5 * a.fcos()) as f32]
                })
                .collect(),
        };
    }
    list.len()
}

/// `uvs_rotate(faces=, ccw=false)` (Blender's Rotate UVs): the UVs move one corner along the
/// face; clockwise corner k takes the UV of corner k-1, counter-clockwise of corner k+1.
pub fn rotate_corners(mesh: &mut PolyMesh, faces: Option<&[usize]>, ccw: bool) -> Result<usize, String> {
    require(mesh, "uvs_rotate")?;
    let sel = selected(mesh, faces);
    for &f in &sel {
        let u = &mut mesh.faces[f].uvs;
        if ccw {
            u.rotate_left(1);
        } else {
            u.rotate_right(1);
        }
    }
    Ok(sel.len())
}

/// `uvs_reverse(faces=)` (Blender's Reverse UVs): corner k takes the UV of corner n-1-k.
pub fn reverse_corners(mesh: &mut PolyMesh, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uvs_reverse")?;
    let sel = selected(mesh, faces);
    for &f in &sel {
        mesh.faces[f].uvs.reverse();
    }
    Ok(sel.len())
}

// ---------------------------------------------------------------------------------------------
// Align rotation, randomize (Blender's uvcalc_transform.py)
// ---------------------------------------------------------------------------------------------

/// Method of [`align_rotation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignRotation {
    Auto,
    Edge,
    Geometry,
}

impl AlignRotation {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "edge" => Ok(Self::Edge),
            "geometry" => Ok(Self::Geometry),
            o => Err(format!("unknown method '{o}' (use \"auto\", \"edge\" or \"geometry\")")),
        }
    }
}

/// Rotate `faces` (one island) by `angle` about the centre of its UV bounds, with Blender's
/// aspect handling (`aspect_y` = image width / height).
fn rotate_island(mesh: &mut PolyMesh, faces: &[usize], angle: f64, aspect_y: f64) {
    let b = bounds(mesh, faces);
    let (mu, mv) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let (c, s) = (angle.fcos(), angle.fsin());
    let du = mu - c * mu + s / aspect_y * mv;
    let dv = mv - s * aspect_y * mu - c * mv;
    for &f in faces {
        for k in 0..mesh.faces[f].uvs.len() {
            let p = uv(mesh, f, k);
            set_uv(mesh, f, k, [c * p[0] - s / aspect_y * p[1] + du, s * aspect_y * p[0] + c * p[1] + dv]);
        }
    }
}

/// `align_rotation(method="auto"|"edge"|"geometry", axis="x", faces=, edges=, aspect=1)`
/// (Blender's Align Rotation, a port of its script): per island, `auto` makes the UV edges
/// line up with the axes (mean of 4 x edge angle), `edge` the selected edges with V, `geometry`
/// the island's U and V directions on the model so that `axis` runs along V.
pub fn align_rotation(
    mesh: &mut PolyMesh,
    method: AlignRotation,
    axis: usize,
    faces: Option<&[usize]>,
    edges: Option<&HashSet<(usize, usize)>>,
    aspect_y: f64,
) -> Result<usize, String> {
    require(mesh, "align_rotation")?;
    let sel = selected(mesh, faces);
    let mut changed = 0;
    for isl in selected_islands(mesh, &sel) {
        let angle = match method {
            AlignRotation::Auto => {
                let (mut su, mut sv) = (0.0, 0.0);
                for &f in &isl {
                    let n = mesh.faces[f].uvs.len();
                    let mut prev = uv(mesh, f, n - 1);
                    for k in 0..n {
                        let q = uv(mesh, f, k);
                        let a = 4.0 * (q[1] - prev[1]).fatan2((q[0] - prev[0]) * aspect_y);
                        su += a.fcos();
                        sv += a.fsin();
                        prev = q;
                    }
                }
                -sv.fatan2(su) / 4.0
            }
            AlignRotation::Edge => {
                let Some(edges) = edges else { return Err("align_rotation(method=\"edge\") needs edges=".into()) };
                let (mut su, mut sv) = (0.0, 0.0);
                for &f in &isl {
                    let fv = &mesh.faces[f].verts;
                    let n = fv.len();
                    for k in 0..n {
                        let (a, b) = (fv[(k + n - 1) % n], fv[k]);
                        if !edges.contains(&(a.min(b), a.max(b))) {
                            continue;
                        }
                        let (p, q) = (uv(mesh, f, (k + n - 1) % n), uv(mesh, f, k));
                        let ang = 2.0 * (q[1] - p[1]).fatan2((q[0] - p[0]) * aspect_y);
                        su += ang.fcos();
                        sv += ang.fsin();
                    }
                }
                -(-sv).fatan2(-su) / 2.0
            }
            AlignRotation::Geometry => {
                let (mut cu, mut cv) = (Vec3::ZERO, Vec3::ZERO);
                for &f in &isl {
                    let fv = mesh.faces[f].verts.clone();
                    for fan in 2..fv.len() {
                        let (u0, u1, u2) = (uv(mesh, f, 0), uv(mesh, f, fan - 1), uv(mesh, f, fan));
                        let d0 = [(u1[0] - u0[0]) * aspect_y, u1[1] - u0[1]];
                        let d1 = [(u2[0] - u0[0]) * aspect_y, u2[1] - u0[1]];
                        // Matrix rows d0, d1; mathutils' invert_safe leaves a singular one as is.
                        let det = d0[0] * d1[1] - d0[1] * d1[0];
                        let m = if det.abs() > 1e-30 {
                            [[d1[1] / det, -d0[1] / det], [-d1[0] / det, d0[0] / det]]
                        } else {
                            [[d0[0], d0[1]], [d1[0], d1[1]]]
                        };
                        let c0 = mesh.verts[fv[fan - 1]] - mesh.verts[fv[0]];
                        let c1 = mesh.verts[fv[fan]] - mesh.verts[fv[0]];
                        let w = c0.cross(c1).len();
                        cu += (c0 * m[0][0] + c1 * m[0][1]) * w;
                        cv += (c0 * m[1][0] + c1 * m[1][1]) * w;
                    }
                }
                let (a, b) = (cu.to_array()[axis], cv.to_array()[axis]);
                a.fatan2(b)
            }
        };
        if angle == 0.0 {
            continue;
        }
        rotate_island(mesh, &isl, angle, aspect_y);
        changed += 1;
    }
    Ok(changed)
}

/// Python's `random` (MT19937, `random.seed(int)`, `random.random()`), so seeds give the same
/// values as Blender's Randomize script.
struct PyRandom {
    mt: [u32; 624],
    i: usize,
}

impl PyRandom {
    fn new(seed: u64) -> Self {
        let mut r = Self { mt: [0; 624], i: 624 };
        r.init_genrand(19_650_218);
        // init_by_array with the 32-bit words of |seed| (at least one word).
        let mut key: Vec<u32> = Vec::new();
        let mut s = seed;
        loop {
            key.push((s & 0xffff_ffff) as u32);
            s >>= 32;
            if s == 0 {
                break;
            }
        }
        let (mut i, mut j) = (1usize, 0usize);
        let n = 624usize;
        let mut k = n.max(key.len());
        while k > 0 {
            let prev = r.mt[i - 1] ^ (r.mt[i - 1] >> 30);
            r.mt[i] = (r.mt[i] ^ prev.wrapping_mul(1_664_525)).wrapping_add(key[j]).wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= n {
                r.mt[0] = r.mt[n - 1];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
            k -= 1;
        }
        k = n - 1;
        while k > 0 {
            let prev = r.mt[i - 1] ^ (r.mt[i - 1] >> 30);
            r.mt[i] = (r.mt[i] ^ prev.wrapping_mul(1_566_083_941)).wrapping_sub(i as u32);
            i += 1;
            if i >= n {
                r.mt[0] = r.mt[n - 1];
                i = 1;
            }
            k -= 1;
        }
        r.mt[0] = 0x8000_0000;
        r.i = n;
        r
    }
    fn init_genrand(&mut self, s: u32) {
        self.mt[0] = s;
        for i in 1..624 {
            let prev = self.mt[i - 1] ^ (self.mt[i - 1] >> 30);
            self.mt[i] = 1_812_433_253u32.wrapping_mul(prev).wrapping_add(i as u32);
        }
        self.i = 624;
    }
    fn next_u32(&mut self) -> u32 {
        if self.i >= 624 {
            for k in 0..624 {
                let y = (self.mt[k] & 0x8000_0000) | (self.mt[(k + 1) % 624] & 0x7fff_ffff);
                let mut v = self.mt[(k + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_b0df;
                }
                self.mt[k] = v;
            }
            self.i = 0;
        }
        let mut y = self.mt[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }
    fn random(&mut self) -> f64 {
        let a = f64::from(self.next_u32() >> 5);
        let b = f64::from(self.next_u32() >> 6);
        (a * 67_108_864.0 + b) / 9_007_199_254_740_992.0
    }
}

/// Options of [`randomize`] (Blender's Randomize; `None` turns a part off).
#[derive(Clone, Debug)]
pub struct RandomizeOptions {
    pub seed: u64,
    pub loc: Option<(f64, f64)>,
    pub rot: Option<f64>,
    pub scale: Option<(f64, f64)>,
    pub scale_even: bool,
}

/// `uv_randomize(seed=0, loc=(0,0), rot=0, scale=(1,1), scale_even=false, faces=)`: each island
/// gets a random offset, rotation and scale about its bounds centre, drawn exactly as Blender's
/// script does (Python's generator seeded with seed + the island's smallest face index), so
/// the same seed gives the same result as in Blender on the same mesh.
pub fn randomize(mesh: &mut PolyMesh, o: &RandomizeOptions, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uv_randomize")?;
    let sel = selected(mesh, faces);
    let islands = selected_islands(mesh, &sel);
    for isl in &islands {
        let entropy = isl.iter().copied().min().unwrap_or(0) as u64;
        let mut r = PyRandom::new(o.seed + entropy);
        let (mut ou, mut ov, mut ang, mut su, mut sv) = (r.random(), r.random(), r.random(), r.random(), r.random());
        match o.loc {
            Some((lu, lv)) => {
                ou *= lu;
                ov *= lv;
            }
            None => {
                ou = 0.0;
                ov = 0.0;
            }
        }
        ang = match o.rot {
            Some(rt) => ang * rt,
            None => 0.0,
        };
        match o.scale {
            Some((a, b)) => {
                su = su * (2.0 * a - 2.0) + 2.0 - a;
                sv = sv * (2.0 * b - 2.0) + 2.0 - b;
            }
            None => {
                su = 1.0;
                sv = 1.0;
            }
        }
        if o.scale_even {
            sv = su;
        }
        let t = [[su * ang.fcos(), -sv * ang.fsin(), ou], [su * ang.fsin(), sv * ang.fcos(), ov]];
        let b = bounds(mesh, isl);
        let (mu, mv) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        let du = t[0][2] + mu - t[0][0] * mu - t[0][1] * mv;
        let dv = t[1][2] + mv - t[1][0] * mu - t[1][1] * mv;
        for &f in isl {
            for k in 0..mesh.faces[f].uvs.len() {
                let p = uv(mesh, f, k);
                set_uv(mesh, f, k, [t[0][0] * p[0] + t[0][1] * p[1] + du, t[1][0] * p[0] + t[1][1] * p[1] + dv]);
            }
        }
    }
    Ok(islands.len())
}

// ---------------------------------------------------------------------------------------------
// Align, weld, merge by distance, snap
// ---------------------------------------------------------------------------------------------

/// Mode of [`align`] (Blender's UV Align).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignAxis {
    /// Straighten: project onto the line between the two end points.
    Straighten,
    /// Straighten X: move along U onto that line.
    StraightenX,
    /// Straighten Y: move along V onto that line.
    StraightenY,
    Auto,
    /// Same U ("Align Vertically").
    X,
    /// Same V ("Align Horizontally").
    Y,
}

impl AlignAxis {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "straighten" | "s" | "align_s" => Ok(Self::Straighten),
            "straighten_x" | "t" | "align_t" => Ok(Self::StraightenX),
            "straighten_y" | "u" | "align_u" => Ok(Self::StraightenY),
            "auto" | "align_auto" => Ok(Self::Auto),
            "x" | "align_x" | "vertical" => Ok(Self::X),
            "y" | "align_y" | "horizontal" => Ok(Self::Y),
            o => Err(format!("unknown axis '{o}' (use \"auto\", \"x\", \"y\", \"straighten\", \"straighten_x\" or \"straighten_y\")")),
        }
    }
}

/// Where [`align`] puts the line for `x` / `y`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignPosition {
    Mean,
    Min,
    Max,
}

impl AlignPosition {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mean" | "median" => Ok(Self::Mean),
            "min" => Ok(Self::Min),
            "max" => Ok(Self::Max),
            o => Err(format!("unknown position '{o}' (use \"mean\", \"min\" or \"max\")")),
        }
    }
}

/// Selected UV corners: every corner of the selected faces.
fn corners(mesh: &PolyMesh, sel: &[usize]) -> Vec<(usize, usize)> {
    sel.iter().flat_map(|&f| (0..mesh.faces[f].uvs.len()).map(move |c| (f, c))).collect()
}

/// `uv_align("auto"|"x"|"y"|"straighten"|"straighten_x"|"straighten_y", position="mean", faces=)`
/// (Blender's Align). `x` gives every selected UV the same U (the mean, min or max), `y` the
/// same V; `auto` picks `y` when the selection is at least as wide as it is tall. The
/// straighten modes line each island's selected UVs up between its two end points (found by
/// Blender's end-point search in `straighten_ends`).
pub fn align(mesh: &mut PolyMesh, axis: AlignAxis, position: AlignPosition, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uv_align")?;
    let sel = selected(mesh, faces);
    let cs = corners(mesh, &sel);
    if cs.is_empty() {
        return Ok(0);
    }
    match axis {
        AlignAxis::Auto | AlignAxis::X | AlignAxis::Y => {
            let b = bounds(mesh, &sel);
            let (tool, pos) = match axis {
                AlignAxis::Auto => (if b[2] - b[0] >= b[3] - b[1] { AlignAxis::Y } else { AlignAxis::X }, AlignPosition::Mean),
                a => (a, position),
            };
            let k = if tool == AlignAxis::X { 0 } else { 1 };
            let v = match pos {
                AlignPosition::Mean => cs.iter().map(|&(f, c)| uv(mesh, f, c)[k]).sum::<f64>() / cs.len() as f64,
                AlignPosition::Min => b[k],
                AlignPosition::Max => b[k + 2],
            };
            for &(f, c) in &cs {
                let mut q = uv(mesh, f, c);
                q[k] = v;
                set_uv(mesh, f, c, q);
            }
        }
        AlignAxis::Straighten | AlignAxis::StraightenX | AlignAxis::StraightenY => {
            let pinned = pins(mesh);
            for isl in selected_islands(mesh, &sel) {
                let s: HashSet<usize> = sel.iter().copied().collect();
                let ic: Vec<(usize, usize)> = corners(mesh, &isl.iter().copied().filter(|f| s.contains(f)).collect::<Vec<_>>());
                let Some((a, b)) = straighten_ends(mesh, &ic, &pinned) else { continue };
                let mut mode = axis;
                if (mode == AlignAxis::StraightenX && a[1] == b[1]) || (mode == AlignAxis::StraightenY && a[0] == b[0]) {
                    mode = AlignAxis::Straighten;
                }
                for &(f, c) in &ic {
                    let p = mesh.faces[f].uvs[c];
                    let q = match mode {
                        AlignAxis::StraightenX => [(b[0] - a[0]) / (b[1] - a[1]) * (p[1] - a[1]) + a[0], p[1]],
                        AlignAxis::StraightenY => [p[0], (b[1] - a[1]) / (b[0] - a[0]) * (p[0] - a[0]) + a[1]],
                        _ => closest_on_segment_f32(p, a, b),
                    };
                    mesh.faces[f].uvs[c] = q;
                }
            }
        }
    }
    Ok(cs.len())
}

/// Blender's straighten end points (`uvedit_line_update_endpoint`): up to ten passes over the
/// island's selected UVs in order, each moving one end to a UV further from the other end, pinned
/// UVs taking precedence. Blender starts from uninitialised ends; any start other than NaN gives
/// the same ends on a selection with a single farthest pair, (0, 0) is used here. Returns `None`
/// when two ends cannot be found.
fn straighten_ends(mesh: &PolyMesh, ic: &[(usize, usize)], pinned: &[Vec<bool>]) -> Option<([f32; 2], [f32; 2])> {
    let d2 = |p: [f32; 2], q: [f32; 2]| {
        let d = [p[0] - q[0], p[1] - q[1]];
        d[0] * d[0] + d[1] * d[1]
    };
    let (mut a, mut b) = ([0.0f32; 2], [0.0f32; 2]);
    let (mut pa, mut pb) = (0u8, 0u8);
    for _ in 0..10 {
        let mut update = false;
        for &(f, c) in ic {
            let p = mesh.faces[f].uvs[c];
            let flags = if pinned.get(f).and_then(|x| x.get(c)).copied().unwrap_or(false) { 3 } else { 1 };
            let (la, lb, lab) = (d2(a, p), d2(b, p), d2(a, b));
            if (pa < flags && 0.0 < lb) || (pa == flags && lab < lb) {
                pa = flags;
                a = p;
                update = true;
            } else if (pb < flags && 0.0 < la) || (pb == flags && lab < la) {
                pb = flags;
                b = p;
                update = true;
            }
        }
        if !update {
            break;
        }
    }
    (pa != 0 && pb != 0).then_some((a, b))
}

/// Blender's `closest_to_line_segment_v2` in single precision.
fn closest_on_segment_f32(p: [f32; 2], l1: [f32; 2], l2: [f32; 2]) -> [f32; 2] {
    let u = [l2[0] - l1[0], l2[1] - l1[1]];
    let h = [p[0] - l1[0], p[1] - l1[1]];
    let denom = u[0] * u[0] + u[1] * u[1];
    if denom == 0.0 {
        return l1;
    }
    let lambda = (u[0] * h[0] + u[1] * h[1]) / denom;
    if lambda.is_nan() || lambda <= 0.0 {
        l1
    } else if lambda >= 1.0 {
        l2
    } else {
        [l1[0] + u[0] * lambda, l1[1] + u[1] * lambda]
    }
}

/// `uv_weld(faces=)` (Blender's Weld): every selected UV moves to the centre of their bounds.
pub fn weld(mesh: &mut PolyMesh, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uv_weld")?;
    let sel = selected(mesh, faces);
    let cs = corners(mesh, &sel);
    if cs.is_empty() {
        return Ok(0);
    }
    let b = bounds(mesh, &sel);
    let m = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
    for &(f, c) in &cs {
        set_uv(mesh, f, c, m);
    }
    Ok(cs.len())
}

/// `uv_merge(threshold=0.02, faces=, unselected=false, shared_vertex=false)` (Blender's Merge by
/// Distance): selected UVs closer than `threshold` merge at their mean (groups grow from the
/// first corner in face order); with `unselected` each selected UV snaps to the nearest
/// unselected UV closer than `threshold` instead; with `shared_vertex` only the UVs of one
/// mesh vertex merge with each other (Blender's Shared Vertex). Returns the corners moved.
pub fn merge_by_distance(mesh: &mut PolyMesh, threshold: f64, faces: Option<&[usize]>, unselected: bool, shared_vertex: bool) -> Result<usize, String> {
    require(mesh, "uv_merge")?;
    let sel = selected(mesh, faces);
    let cs = corners(mesh, &sel);
    let t2 = threshold * threshold;
    let mut moved = 0;
    if unselected {
        let s: HashSet<usize> = sel.iter().copied().collect();
        let others: Vec<[f64; 2]> = (0..mesh.faces.len())
            .filter(|f| !s.contains(f) && has_uvs(mesh, *f))
            .flat_map(|f| (0..mesh.faces[f].uvs.len()).map(move |c| (f, c)))
            .map(|(f, c)| uv(mesh, f, c))
            .collect();
        for &(f, c) in &cs {
            let p = uv(mesh, f, c);
            let best = others
                .iter()
                .map(|q| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2), *q))
                .fold(None::<(f64, [f64; 2])>, |acc, x| match acc {
                    Some(a) if a.0 <= x.0 => Some(a),
                    _ => Some(x),
                });
            if let Some((d, q)) = best {
                if d < t2 {
                    set_uv(mesh, f, c, q);
                    moved += 1;
                }
            }
        }
        return Ok(moved);
    }
    if shared_vertex {
        // Blender's loop: per vertex, take the UV closest to the mean as the reference, merge
        // every UV closer than the threshold to it at their mean, and repeat with the rest.
        let mut by_vert: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for &(f, c) in &cs {
            by_vert.entry(mesh.faces[f].verts[c]).or_default().push((f, c));
        }
        for (_, mut rest) in by_vert {
            while rest.len() > 1 {
                let n = rest.len() as f64;
                let avg = rest.iter().fold([0.0, 0.0], |a, &(f, c)| {
                    let q = uv(mesh, f, c);
                    [a[0] + q[0] / n, a[1] + q[1] / n]
                });
                let d2 = |q: [f64; 2], r: [f64; 2]| (q[0] - r[0]).powi(2) + (q[1] - r[1]).powi(2);
                let mut ri = 0;
                for i in 1..rest.len() {
                    if d2(avg, uv(mesh, rest[i].0, rest[i].1)) < d2(avg, uv(mesh, rest[ri].0, rest[ri].1)) {
                        ri = i;
                    }
                }
                let r = uv(mesh, rest[ri].0, rest[ri].1);
                let (mut near, mut far) = (Vec::new(), Vec::new());
                for (i, &(f, c)) in rest.iter().enumerate() {
                    if i == ri || d2(r, uv(mesh, f, c)) < t2 {
                        near.push((f, c));
                    } else {
                        far.push((f, c));
                    }
                }
                if near.len() > 1 {
                    let m = near.len() as f64;
                    let s = near.iter().fold([0.0, 0.0], |a, &(f, c)| {
                        let q = uv(mesh, f, c);
                        [a[0] + q[0], a[1] + q[1]]
                    });
                    for &(f, c) in &near {
                        set_uv(mesh, f, c, [s[0] / m, s[1] / m]);
                    }
                    moved += near.len();
                }
                rest = far;
            }
        }
        return Ok(moved);
    }
    let pts: Vec<[f64; 2]> = cs.iter().map(|&(f, c)| uv(mesh, f, c)).collect();
    let mut group = vec![usize::MAX; pts.len()];
    for i in 0..pts.len() {
        if group[i] != usize::MAX {
            continue;
        }
        group[i] = i;
        for j in i + 1..pts.len() {
            if group[j] == usize::MAX && (pts[i][0] - pts[j][0]).powi(2) + (pts[i][1] - pts[j][1]).powi(2) <= t2 {
                group[j] = i;
            }
        }
    }
    let mut sums: BTreeMap<usize, ([f64; 2], usize)> = BTreeMap::new();
    for (i, &g) in group.iter().enumerate() {
        let e = sums.entry(g).or_insert(([0.0, 0.0], 0));
        e.0[0] += pts[i][0];
        e.0[1] += pts[i][1];
        e.1 += 1;
    }
    for (i, &(f, c)) in cs.iter().enumerate() {
        let (s, n) = sums[&group[i]];
        if n > 1 {
            set_uv(mesh, f, c, [s[0] / n as f64, s[1] / n as f64]);
            moved += 1;
        }
    }
    Ok(moved)
}

/// Target of [`snap`] (Blender's Snap Selected).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapTarget {
    /// The pixel grid of a `w` x `h` image: `round(u w) / w`.
    Pixels([f64; 2]),
    /// One point (Blender's Selected to Cursor).
    Point([f64; 2]),
    /// Move the selection so its median lands on the point (Selected to Cursor (Offset)).
    Offset([f64; 2]),
    /// Each selected UV to the mean of the unselected UVs of the same mesh vertex
    /// (Selected to Adjacent Unselected).
    AdjacentUnselected,
}

/// `uv_snap(pixels=(w,h) | to=(u,v) | offset_to=(u,v) | adjacent=true, faces=)` (Blender's Snap
/// Selected). Returns the number of UV corners moved.
pub fn snap(mesh: &mut PolyMesh, target: SnapTarget, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uv_snap")?;
    let sel = selected(mesh, faces);
    let cs = corners(mesh, &sel);
    if cs.is_empty() {
        return Ok(0);
    }
    match target {
        SnapTarget::AdjacentUnselected => {
            let s: HashSet<usize> = sel.iter().copied().collect();
            let mut other: BTreeMap<usize, ([f64; 2], usize)> = BTreeMap::new();
            for f in (0..mesh.faces.len()).filter(|f| !s.contains(f) && has_uvs(mesh, *f)) {
                for (c, &v) in mesh.faces[f].verts.iter().enumerate() {
                    let q = uv(mesh, f, c);
                    let e = other.entry(v).or_insert(([0.0, 0.0], 0));
                    e.0[0] += q[0];
                    e.0[1] += q[1];
                    e.1 += 1;
                }
            }
            let mut n = 0;
            for &(f, c) in &cs {
                if let Some(&(sum, k)) = other.get(&mesh.faces[f].verts[c]) {
                    set_uv(mesh, f, c, [sum[0] / k as f64, sum[1] / k as f64]);
                    n += 1;
                }
            }
            Ok(n)
        }
        SnapTarget::Offset(t) => {
            let n = cs.len() as f64;
            let m = cs.iter().fold([0.0, 0.0], |a, &(f, c)| {
                let q = uv(mesh, f, c);
                [a[0] + q[0] / n, a[1] + q[1] / n]
            });
            for &(f, c) in &cs {
                let q = uv(mesh, f, c);
                set_uv(mesh, f, c, [q[0] + t[0] - m[0], q[1] + t[1] - m[1]]);
            }
            Ok(cs.len())
        }
        SnapTarget::Pixels([w, h]) => {
            // Blender's uv_snap_to_pixel, in single precision.
            let (w, h) = (w as f32, h as f32);
            for &(f, c) in &cs {
                let p = mesh.faces[f].uvs[c];
                mesh.faces[f].uvs[c] = [(p[0] * w).round() / w, (p[1] * h).round() / h];
            }
            Ok(cs.len())
        }
        SnapTarget::Point(t) => {
            for &(f, c) in &cs {
                set_uv(mesh, f, c, t);
            }
            Ok(cs.len())
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pins
// ---------------------------------------------------------------------------------------------

/// Per face, per corner: pinned (from the `uv_pin` corner layer).
pub fn pins(mesh: &PolyMesh) -> Vec<Vec<bool>> {
    let off = at::corner_offsets(mesh);
    let layer = at::layer(mesh, PIN_LAYER);
    mesh.faces
        .iter()
        .enumerate()
        .map(|(f, face)| (0..face.verts.len()).map(|c| layer.is_some_and(|l| l.scalar(off[f] + c) != 0.0)).collect())
        .collect()
}

/// `uv_pin(faces=, verts=, clear=false, invert=false)` (Blender's Pin): pin (or unpin, or
/// toggle) the UV corners of the selected faces, or every corner at the selected vertices
/// (Blender's vertex select mode); stored in the corner bool layer `uv_pin`.
pub fn pin(mesh: &mut PolyMesh, faces: Option<&[usize]>, verts: Option<&[usize]>, clear: bool, invert: bool) -> Result<usize, String> {
    let sel: Vec<usize> = match faces {
        Some(f) => f.to_vec(),
        None => (0..mesh.faces.len()).collect(),
    };
    let vmask: Option<HashSet<usize>> = verts.map(|v| v.iter().copied().collect());
    if clear && at::layer(mesh, PIN_LAYER).is_none() {
        return Ok(0);
    }
    let li = at::ensure_layer(mesh, PIN_LAYER, Domain::Corner, AttrType::Bool, Role::Generic)?;
    let off = at::corner_offsets(mesh);
    let mut n = 0;
    for &f in &sel {
        for c in 0..mesh.faces[f].verts.len() {
            if vmask.as_ref().is_some_and(|m| !m.contains(&mesh.faces[f].verts[c])) {
                continue;
            }
            let i = off[f] + c;
            let old = mesh.attrs.layers[li].data[i] != 0.0;
            let new = if invert { !old } else { !clear };
            mesh.attrs.layers[li].data[i] = if new { 1.0 } else { 0.0 };
            n += 1;
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// Remove a UV map
// ---------------------------------------------------------------------------------------------

/// `uv_map_remove("name")` (Blender's Remove UV Map; no name: the active map). The map before
/// the removed one becomes active when the active map goes, as in Blender; removing the only
/// map leaves the part without UVs. Returns the number of maps left.
pub fn remove_map(mesh: &mut PolyMesh, name: Option<&str>) -> Result<usize, String> {
    marks::refresh(mesh);
    let (names, active) = marks::uv_map_names(mesh);
    let idx = match name {
        Some(n) => names.iter().position(|m| m == n.trim()).ok_or_else(|| format!("uv_map_remove: no UV map '{}' (maps: {})", n.trim(), names.join(", ")))?,
        None => active,
    };
    if mesh.marks.uv_maps.len() <= 1 {
        for f in &mut mesh.faces {
            f.uvs.clear();
        }
        mesh.marks.uv_maps.clear();
        mesh.marks.active_uv = 0;
        return Ok(0);
    }
    if idx == active {
        // The previous map (or the next when the first goes) becomes active.
        let next = if idx > 0 { idx - 1 } else { 1 };
        let load = std::mem::take(&mut mesh.marks.uv_maps[next].uvs);
        for (f, uv) in mesh.faces.iter_mut().zip(load.into_iter().chain(std::iter::repeat(Vec::new()))) {
            f.uvs = uv;
        }
        mesh.marks.uv_maps.remove(idx);
        mesh.marks.active_uv = if idx > 0 { idx - 1 } else { 0 };
    } else {
        mesh.marks.uv_maps.remove(idx);
        if idx < active {
            mesh.marks.active_uv = active - 1;
        }
    }
    Ok(mesh.marks.uv_maps.len())
}

// ---------------------------------------------------------------------------------------------
// Copy mirrored UVs (Blender's MeshMirrorUV script)
// ---------------------------------------------------------------------------------------------

/// `copy_mirrored_faces(direction="positive"|"negative", precision=3, faces=)` (Blender's Copy
/// Mirrored UV Coordinates, a port of its script): faces mirrored across X (vertex positions
/// rounded to `precision` decimals) copy the UVs of their mirror face, flipped as `u -> 1 - u`.
/// `positive` writes the faces on the +X side (centre x >= 0), `negative` those on the -X side;
/// both faces of a pair must be selected. Returns the number of faces written.
pub fn copy_mirrored(mesh: &mut PolyMesh, positive: bool, precision: u32, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "copy_mirrored_faces")?;
    let scale = 10f64.powi(precision.min(12) as i32);
    let key = |p: Vec3| -> [i64; 3] { p.to_array().map(|c| (c * scale).round() as i64) };
    // Later vertices win, as the script's dict assignment does.
    let mut gt: BTreeMap<[i64; 3], usize> = BTreeMap::new();
    let mut lt: BTreeMap<[i64; 3], usize> = BTreeMap::new();
    for (i, &p) in mesh.verts.iter().enumerate() {
        let k = key(p);
        if k[0] >= 0 {
            gt.insert(k, i);
        }
        if k[0] <= 0 {
            lt.insert(k, i);
        }
    }
    let mut vmap: BTreeMap<usize, usize> = BTreeMap::new();
    for (a, b) in [(&gt, &lt), (&lt, &gt)] {
        for (k, &i) in a {
            if let Some(&j) = b.get(&[-k[0], k[1], k[2]]) {
                vmap.insert(i, j);
            }
        }
    }
    let nf = mesh.faces.len();
    let mut by_verts: BTreeMap<Vec<usize>, usize> = BTreeMap::new();
    for (f, face) in mesh.faces.iter().enumerate() {
        let mut v: Vec<usize> = face.verts.to_vec();
        v.sort_unstable();
        by_verts.insert(v, f);
    }
    let sel: HashSet<usize> = selected(mesh, faces).into_iter().collect();
    let old: Vec<Vec<[f32; 2]>> = mesh.faces.iter().map(|f| f.uvs.clone()).collect();
    let mut n = 0;
    for i in 0..nf {
        let Some(mut t) = mesh.faces[i].verts.iter().map(|v| vmap.get(v).copied()).collect::<Option<Vec<usize>>>() else { continue };
        t.sort_unstable();
        let Some(&j) = by_verts.get(&t) else { continue };
        if !sel.contains(&i) || !sel.contains(&j) {
            continue;
        }
        // Blender's polygon centre: the mean of its vertices.
        let fv = &mesh.faces[i].verts;
        let cx = fv.iter().map(|&v| mesh.verts[v].x).sum::<f64>() / fv.len() as f64;
        if (positive && cx < 0.0) || (!positive && cx > 0.0) {
            continue;
        }
        let vj = &mesh.faces[j].verts;
        let vi: Vec<usize> = mesh.faces[i].verts.iter().map(|v| vmap[v]).collect();
        if vj.len() != vi.len() || old[j].len() != vj.len() {
            continue;
        }
        let mut new = Vec::with_capacity(vi.len());
        for v in &vi {
            let Some(km) = vj.iter().position(|x| x == v) else { break };
            let q = old[j][km];
            new.push([(-(f64::from(q[0]) - 0.5) + 0.5) as f32, q[1]]);
        }
        if new.len() == vi.len() {
            mesh.faces[i].uvs = new;
            n += 1;
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// Arrange islands (Blender's Arrange/Align Islands)
// ---------------------------------------------------------------------------------------------

/// Island alignment across the arrangement axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangeAlign {
    Min,
    Max,
    Center,
    None,
}

/// Island order along the arrangement axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangeOrder {
    LargeToSmall,
    SmallToLarge,
    Fixed,
}

/// Options of [`arrange_islands`].
#[derive(Clone, Copy, Debug)]
pub struct ArrangeOptions {
    /// 0: islands in a row along U, 1: a column along V.
    pub axis: usize,
    pub align: ArrangeAlign,
    pub order: ArrangeOrder,
    pub margin: f64,
    /// Start: `None` the selection's bounds (Blender's Bounding Box), or `(region min, region max)`
    /// (UV Grid / a UDIM tile), or a start point (2D Cursor) when min == max.
    pub start: Option<([f64; 2], [f64; 2])>,
}

/// `arrange_islands(axis="y", align="min", order="large_to_small", margin=0.05, start=, faces=)`
/// (Blender's Arrange/Align Islands): the selected islands in a row (`x`) or column (`y`), each
/// `margin` after the last, ordered by bounding-box area or kept in place order, aligned across
/// the row at the minimum, centre or maximum.
pub fn arrange_islands(mesh: &mut PolyMesh, o: &ArrangeOptions, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "arrange_islands")?;
    let sel = selected(mesh, faces);
    let islands = selected_islands(mesh, &sel);
    let (ax, other) = (o.axis, 1 - o.axis);
    let s: HashSet<usize> = sel.iter().copied().collect();
    // Blender works on the selected UVs of each island.
    let sel_faces: Vec<Vec<usize>> = islands.iter().map(|isl| isl.iter().copied().filter(|f| s.contains(f)).collect()).collect();
    let bnds: Vec<[f64; 4]> = sel_faces.iter().map(|fs| bounds(mesh, fs)).collect();
    let mut pos = [0.0f64; 2];
    let (rmin, rmax, cursor) = match o.start {
        None => {
            let b = bounds(mesh, &sel);
            ([b[0], b[1]], [b[2], b[3]], false)
        }
        Some((a, b)) if a == b => (a, b, true),
        Some((a, b)) => (a, b, false),
    };
    if cursor {
        pos = rmin;
    } else {
        pos[other] = match o.align {
            ArrangeAlign::Min => rmin[other],
            ArrangeAlign::Center => (rmin[other] + rmax[other]) / 2.0,
            _ => rmax[other],
        };
        pos[ax] = rmin[ax];
    }
    // Blender's stable_sort with a non-strict comparator for largest first: emulated as an
    // insertion sort that moves an element before every earlier one the comparator allows.
    // Blender's float arithmetic: islands of the same size in f32 tie (and keep their order).
    let area = |b: &[f64; 4]| ((b[2] - b[0]) as f32) * ((b[3] - b[1]) as f32);
    let before = |a: usize, b: usize| -> bool {
        match o.order {
            ArrangeOrder::Fixed => bnds[a][ax] < bnds[b][ax],
            ArrangeOrder::LargeToSmall => area(&bnds[a]) >= area(&bnds[b]),
            ArrangeOrder::SmallToLarge => area(&bnds[a]) < area(&bnds[b]),
        }
    };
    let mut order: Vec<usize> = Vec::with_capacity(islands.len());
    for i in 0..islands.len() {
        let mut k = order.len();
        while k > 0 && before(i, order[k - 1]) {
            k -= 1;
        }
        order.insert(k, i);
    }
    for &i in &order {
        let b = bnds[i];
        let (mn, mx) = ([b[0], b[1]], [b[2], b[3]]);
        let d_other = match o.align {
            ArrangeAlign::Min => pos[other] - mn[other],
            ArrangeAlign::Center => pos[other] - (mn[other] + mx[other]) / 2.0,
            ArrangeAlign::Max => pos[other] - mx[other],
            ArrangeAlign::None => 0.0,
        };
        let d_ax = pos[ax] - mn[ax];
        for &f in &sel_faces[i] {
            for c in 0..mesh.faces[f].uvs.len() {
                let mut q = uv(mesh, f, c);
                q[other] += d_other;
                q[ax] += d_ax;
                set_uv(mesh, f, c, q);
            }
        }
        pos[ax] += (mx[ax] - mn[ax]) + o.margin;
    }
    Ok(order.len())
}

// ---------------------------------------------------------------------------------------------
// Island transforms
// ---------------------------------------------------------------------------------------------

/// Pivot of [`transform_islands`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pivot {
    /// Each island about its own bounds centre (Blender's Individual Origins).
    Islands,
    /// The selection's bounds centre.
    Bounds,
    /// The mean of the selected UVs (Median Point).
    Median,
    Point([f64; 2]),
}

/// `uv_transform(rotate=deg, mirror="x"|"y"|"xy", scale=(su,sv), offset=(du,dv), pivot="islands",
/// faces=)`: rotate (counter-clockwise), mirror and scale the selected islands about the pivot,
/// then move them; Blender's UV editor Rotate / Mirror / Scale / Move on whole islands.
pub fn transform_islands(mesh: &mut PolyMesh, rotate_deg: f64, mirror: [bool; 2], scale: [f64; 2], offset: [f64; 2], pivot: Pivot, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uv_transform")?;
    let sel = selected(mesh, faces);
    let islands = selected_islands(mesh, &sel);
    let all: Vec<usize> = islands.iter().flatten().copied().collect();
    let shared = match pivot {
        Pivot::Islands => None,
        Pivot::Bounds => {
            let b = bounds(mesh, &all);
            Some([(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0])
        }
        Pivot::Median => {
            let cs = corners(mesh, &all);
            let n = cs.len().max(1) as f64;
            let s = cs.iter().fold([0.0, 0.0], |a, &(f, c)| {
                let q = uv(mesh, f, c);
                [a[0] + q[0], a[1] + q[1]]
            });
            Some([s[0] / n, s[1] / n])
        }
        Pivot::Point(p) => Some(p),
    };
    let (sn, cs) = rotate_deg.to_radians().fsin_cos();
    let sx = scale[0] * if mirror[0] { -1.0 } else { 1.0 };
    let sy = scale[1] * if mirror[1] { -1.0 } else { 1.0 };
    for isl in &islands {
        let c = shared.unwrap_or_else(|| {
            let b = bounds(mesh, isl);
            [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
        });
        for &f in isl {
            for k in 0..mesh.faces[f].uvs.len() {
                let p = uv(mesh, f, k);
                let (x, y) = ((p[0] - c[0]) * sx, (p[1] - c[1]) * sy);
                set_uv(mesh, f, k, [cs * x - sn * y + c[0] + offset[0], sn * x + cs * y + c[1] + offset[1]]);
            }
        }
    }
    Ok(islands.len())
}

// ---------------------------------------------------------------------------------------------
// Overlap query
// ---------------------------------------------------------------------------------------------

/// Overlapping UVs (Blender's Select Overlap): faces whose UV triangles overlap a triangle of
/// another face (touching does not count), and the island pairs they join. Faces of one island
/// that overlap each other (folds) count too.
pub fn overlaps(mesh: &PolyMesh, faces: Option<&[usize]>) -> (Vec<usize>, Vec<(usize, usize)>) {
    let sel = selected(mesh, faces);
    let islands = marks::uv_islands(mesh);
    let mut island_of = vec![usize::MAX; mesh.faces.len()];
    for (i, isl) in islands.iter().enumerate() {
        for &f in isl {
            island_of[f] = i;
        }
    }
    let tris: Vec<(usize, [[f64; 2]; 3], [f64; 4])> = sel
        .iter()
        .flat_map(|&f| {
            mesh.triangulate_face_corners(f).into_iter().map(move |t| (f, t))
        })
        .map(|(f, t)| {
            let p = [uv(mesh, f, t[0]), uv(mesh, f, t[1]), uv(mesh, f, t[2])];
            let b = [p[0][0].fmin(p[1][0]).fmin(p[2][0]), p[0][1].fmin(p[1][1]).fmin(p[2][1]), p[0][0].fmax(p[1][0]).fmax(p[2][0]), p[0][1].fmax(p[1][1]).fmax(p[2][1])];
            (f, p, b)
        })
        .collect();
    let mut order: Vec<usize> = (0..tris.len()).collect();
    order.sort_by(|&a, &b| tris[a].2[0].total_cmp(&tris[b].2[0]).then(a.cmp(&b)));
    let mut hit: BTreeMap<usize, ()> = BTreeMap::new();
    let mut pairs: std::collections::BTreeSet<(usize, usize)> = std::collections::BTreeSet::new();
    for (k, &a) in order.iter().enumerate() {
        for &b in &order[k + 1..] {
            if tris[b].2[0] >= tris[a].2[2] {
                break;
            }
            let (fa, pa, ba) = &tris[a];
            let (fb, pb, bb) = &tris[b];
            if fa == fb || bb[1] >= ba[3] || ba[1] >= bb[3] {
                continue;
            }
            // Faces sharing a mesh edge meet along it; only a real crossing counts.
            if crate::uv_unwrap::tris_overlap(pa, pb) {
                hit.insert(*fa, ());
                hit.insert(*fb, ());
                let (ia, ib) = (island_of[*fa], island_of[*fb]);
                if ia != ib {
                    pairs.insert((ia.min(ib), ia.max(ib)));
                }
            }
        }
    }
    (hit.into_keys().collect(), pairs.into_iter().collect())
}

// ---------------------------------------------------------------------------------------------
// Stitch
// ---------------------------------------------------------------------------------------------

/// What [`stitch`] joins (Blender's Stitch mode).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StitchMode {
    /// Every selected UV of a mesh vertex shared by several islands (Blender's default).
    #[default]
    Vertex,
    /// Whole edges: each edge whose two faces lie on different islands.
    Edge,
}

/// Options of [`stitch`].
#[derive(Clone, Copy, Debug)]
pub struct StitchOptions {
    /// Vertex or edge stitching.
    pub mode: StitchMode,
    /// Move whole islands (rotation + translation) onto the static island before welding.
    pub snap_islands: bool,
    /// Weld at the midpoint instead of at the static island's UVs.
    pub midpoint: bool,
    /// Index of the static island among the islands being stitched (in island order).
    pub static_island: usize,
    /// Only stitch UVs closer than this (Blender's Use Limit / Limit).
    pub limit: Option<f64>,
    /// Clear the seams on stitched edges.
    pub clear_seams: bool,
}

/// `uv_stitch(mode="vertex"|"edge", snap_islands=true, midpoint=false, static_island=0, limit=,
/// clear_seams=true, faces=)`: Blender's Stitch (uvedit_smart_stitch.cc) on the UVs of the
/// selected faces. Vertex mode: each UV vertex that meets a UV vertex of another island at the
/// same mesh vertex, with the static island on one side, moves to the static island's UV (or
/// the midpoint). Edge mode: whole edges, each UV edge whose mesh edge has a UV edge on another
/// island. With `snap_islands` every moved island is first turned about the median of its
/// stitched UVs by Blender's averaged angle (from fully stitched edges, else from the boundary
/// normals at the stitched vertices) and moved by the mean offset. `static_island` counts the
/// islands that can be stitched, in island order. Returns the number of mesh vertices stitched.
pub fn stitch(mesh: &mut PolyMesh, o: &StitchOptions, faces: Option<&[usize]>) -> Result<usize, String> {
    require(mesh, "uv_stitch")?;
    let sel = selected(mesh, faces);
    let in_sel: HashSet<usize> = sel.iter().copied().collect();
    // Islands over the selected (visible) faces only.
    let mut island_of = vec![usize::MAX; mesh.faces.len()];
    let mut n_islands = 0;
    for isl in marks::uv_islands(mesh) {
        let mine: Vec<usize> = isl.into_iter().filter(|f| in_sel.contains(f)).collect();
        if mine.is_empty() {
            continue;
        }
        for f in mine {
            island_of[f] = n_islands;
        }
        n_islands += 1;
    }
    let s = StitchUvs::new(mesh, &sel, &island_of);
    let n = s.uvs.len();
    if n == 0 {
        return Ok(0);
    }
    let close = |a: usize, b: usize| o.limit.is_none_or(|l| (s.uvs[a].uv[0] - s.uvs[b].uv[0]).abs() < l && (s.uvs[a].uv[1] - s.uvs[b].uv[1]).abs() < l);
    let other_island = |a: usize, b: usize| s.uvs[a].island != s.uvs[b].island || (o.midpoint && !o.snap_islands);
    let uv_ok = |a: usize, b: usize| a != b && other_island(a, b) && close(a, b);
    // UV edges by mesh edge, for edge mode.
    let mut by_edge: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, e) in s.edges.iter().enumerate() {
        by_edge.entry(e.mesh_edge).or_default().push(i);
    }
    // The UV of `b`'s edge at the mesh vertex of `a`'s end `end`.
    let end_at = |e: usize, v: usize| if s.uvs[s.edges[e].uv[0]].vert == v { s.edges[e].uv[0] } else { s.edges[e].uv[1] };
    let edge_ok = |a: usize, b: usize| {
        a != b
            && other_island(s.edges[a].uv[0], s.edges[b].uv[0])
            && s.edges[a].uv.iter().all(|&u| close(u, end_at(b, s.uvs[u].vert)))
    };
    // Islands with a stitchable candidate, in order; the static island among them.
    let mut cand_island = vec![false; n_islands];
    if o.mode == StitchMode::Vertex {
        for a in 0..n {
            if s.at_vert[&s.uvs[a].vert].iter().any(|&b| uv_ok(a, b)) {
                cand_island[s.uvs[a].island] = true;
            }
        }
    } else {
        for es in by_edge.values() {
            for &a in es {
                if es.iter().any(|&b| edge_ok(a, b)) {
                    cand_island[s.uvs[s.edges[a].uv[0]].island] = true;
                }
            }
        }
    }
    let cands: Vec<usize> = (0..n_islands).filter(|&i| cand_island[i]).collect();
    let Some(&stat) = cands.get(o.static_island.min(cands.len().saturating_sub(1))) else {
        return Ok(0);
    };
    let keep_static = o.snap_islands && !o.midpoint;
    // Final positions of the stitchable UV vertices.
    let mut stitchable = vec![false; n];
    let mut fin: Vec<([f64; 2], usize)> = s.uvs.iter().map(|u| (u.uv, 1)).collect();
    let mut stitched_edges: Vec<usize> = Vec::new();
    if o.mode == StitchMode::Vertex {
        for a in 0..n {
            let peers: Vec<usize> = s.at_vert[&s.uvs[a].vert].iter().copied().filter(|&b| uv_ok(a, b)).collect();
            if !peers.iter().any(|&b| s.uvs[b].island == stat || s.uvs[a].island == stat) {
                continue;
            }
            stitchable[a] = true;
            if keep_static && s.uvs[a].island == stat {
                continue;
            }
            let mut f = (s.uvs[a].uv, 1);
            for &b in &peers {
                if o.midpoint {
                    f = ([f.0[0] + s.uvs[b].uv[0], f.0[1] + s.uvs[b].uv[1]], f.1 + 1);
                } else if s.uvs[b].island == stat {
                    f.0 = s.uvs[b].uv;
                }
            }
            if o.midpoint {
                f = ([f.0[0] / f.1 as f64, f.0[1] / f.1 as f64], 1);
            }
            fin[a] = f;
        }
    } else {
        for es in by_edge.values() {
            for &a in es {
                let isl = s.uvs[s.edges[a].uv[0]].island;
                let peers: Vec<usize> = es.iter().copied().filter(|&b| edge_ok(a, b)).collect();
                if peers.iter().any(|&b| s.uvs[s.edges[b].uv[0]].island == stat || isl == stat) {
                    stitched_edges.push(a);
                }
            }
        }
        stitched_edges.sort_unstable();
        for &a in &stitched_edges {
            let [u1, u2] = s.edges[a].uv;
            fin[u1] = (s.uvs[u1].uv, 1);
            fin[u2] = (s.uvs[u2].uv, 1);
            stitchable[u1] = true;
            stitchable[u2] = true;
            if keep_static && s.uvs[u1].island == stat {
                continue;
            }
            for &b in &by_edge[&s.edges[a].mesh_edge] {
                if !edge_ok(a, b) {
                    continue;
                }
                for u in [u1, u2] {
                    let q = s.uvs[end_at(b, s.uvs[u].vert)].uv;
                    if o.midpoint {
                        fin[u] = ([fin[u].0[0] + q[0], fin[u].0[1] + q[1]], fin[u].1 + 1);
                    } else if s.uvs[s.edges[b].uv[0]].island == stat {
                        fin[u].0 = q;
                    }
                }
            }
        }
        if o.midpoint {
            for f in fin.iter_mut() {
                *f = ([f.0[0] / f.1 as f64, f.0[1] / f.1 as f64], 1);
            }
        }
    }
    if !stitchable.iter().any(|&b| b) {
        return Ok(0);
    }
    // Island snapping (Blender's stitch_calculate_island_snapping).
    if o.snap_islands {
        #[derive(Default, Clone)]
        struct Snap {
            translation: [f64; 2],
            median: [f64; 2],
            count: usize,
            rot: f64,
            n_rot: usize,
            rot_neg: f64,
            n_rot_neg: usize,
            edge_rotation: bool,
        }
        let mut sd = vec![Snap::default(); n_islands];
        for a in (0..n).filter(|&a| stitchable[a]) {
            let d = &mut sd[s.uvs[a].island];
            d.translation = [d.translation[0] + fin[a].0[0] - s.uvs[a].uv[0], d.translation[1] + fin[a].0[1] - s.uvs[a].uv[1]];
            d.median = [d.median[0] + s.uvs[a].uv[0], d.median[1] + s.uvs[a].uv[1]];
            d.count += 1;
        }
        let edge_rotation = |sd: &mut [Snap], e: usize| {
            let [u1, u2] = s.edges[e].uv;
            let a = normalized2([s.uvs[u2].uv[0] - s.uvs[u1].uv[0], s.uvs[u2].uv[1] - s.uvs[u1].uv[1]]);
            let b = normalized2([fin[u2].0[0] - fin[u1].0[0], fin[u2].0[1] - fin[u1].0[1]]);
            let ang = (a[0] * b[0] + a[1] * b[1]).clamp(-1.0, 1.0).facos();
            let d = &mut sd[s.uvs[u1].island];
            if a[0] * b[1] - a[1] * b[0] > 0.0 {
                d.n_rot += 1;
                d.rot += ang;
            } else {
                d.n_rot_neg += 1;
                d.rot_neg += ang;
            }
            d.edge_rotation = true;
        };
        if o.mode == StitchMode::Vertex {
            for (e, ed) in s.edges.iter().enumerate() {
                if ed.boundary && ed.uv.iter().all(|&u| stitchable[u]) {
                    edge_rotation(&mut sd, e);
                }
            }
            for a in (0..n).filter(|&a| stitchable[a]) {
                let isl = s.uvs[a].island;
                if sd[isl].edge_rotation || (isl == stat && !o.midpoint) {
                    continue;
                }
                let (mut r, mut rn, mut k, mut kn) = (0.0, 0.0, 0, 0);
                for &b in &s.at_vert[&s.uvs[a].vert] {
                    if !uv_ok(a, b) || (!o.midpoint && s.uvs[b].island != stat) {
                        continue;
                    }
                    let na = [-s.normal[a][0], -s.normal[a][1]];
                    let nb = s.normal[b];
                    let ang = (na[0] * nb[0] + na[1] * nb[1]).clamp(-1.0, 1.0).facos();
                    if na[0] * nb[1] - na[1] * nb[0] > 0.0 {
                        r += ang;
                        k += 1;
                    } else {
                        rn += ang;
                        kn += 1;
                    }
                }
                if o.midpoint {
                    r /= 2.0;
                    rn /= 2.0;
                }
                let d = &mut sd[isl];
                d.n_rot += k;
                d.rot += r;
                d.n_rot_neg += kn;
                d.rot_neg += rn;
            }
        } else {
            for &e in &stitched_edges {
                edge_rotation(&mut sd, e);
            }
        }
        for (isl, d) in sd.iter_mut().enumerate() {
            if d.count == 0 {
                continue;
            }
            if d.n_rot > 1 {
                d.rot /= d.n_rot as f64;
            }
            if d.n_rot_neg > 1 {
                d.rot_neg /= d.n_rot_neg as f64;
            }
            if d.count > 1 {
                d.median = [d.median[0] / d.count as f64, d.median[1] / d.count as f64];
                d.translation = [d.translation[0] / d.count as f64, d.translation[1] / d.count as f64];
            }
            let tot = (d.n_rot + d.n_rot_neg) as f64;
            let rotation = if tot == 0.0 {
                0.0
            } else if d.rot + d.rot_neg < std::f64::consts::FRAC_PI_2 || d.n_rot == 0 || d.n_rot_neg == 0 {
                (d.rot * d.n_rot as f64 - d.rot_neg * d.n_rot_neg as f64) / tot
            } else {
                (d.rot * d.n_rot as f64 + (std::f64::consts::TAU - d.rot_neg) * d.n_rot_neg as f64) / tot
            };
            let (sn, cs) = rotation.fsin_cos();
            for a in (0..n).filter(|&a| s.uvs[a].island == isl && !stitchable[a]) {
                let p = [s.uvs[a].uv[0] - d.median[0], s.uvs[a].uv[1] - d.median[1]];
                fin[a].0 = [cs * p[0] - sn * p[1] + d.median[0] + d.translation[0], sn * p[0] + cs * p[1] + d.median[1] + d.translation[1]];
            }
        }
        for a in (0..n).filter(|&a| !stitchable[a] && sd[s.uvs[a].island].count > 0) {
            for &(f, c) in &s.uvs[a].corners {
                set_uv(mesh, f, c, fin[a].0);
            }
        }
    }
    let mut verts: BTreeSet<usize> = BTreeSet::new();
    for a in (0..n).filter(|&a| stitchable[a]) {
        verts.insert(s.uvs[a].vert);
        for &(f, c) in &s.uvs[a].corners {
            set_uv(mesh, f, c, fin[a].0);
        }
    }
    if o.clear_seams && !mesh.marks.seams.is_empty() {
        let cleared: HashSet<(usize, usize)> = if o.mode == StitchMode::Edge {
            stitched_edges.iter().map(|&e| s.edges[e].mesh_edge).collect()
        } else {
            s.edges.iter().filter(|e| e.uv.iter().all(|&u| stitchable[u])).map(|e| e.mesh_edge).collect()
        };
        let edges: Vec<(usize, usize)> = mesh.marks.seams.iter().copied().filter(|&(a, b)| cleared.contains(&(a.min(b), a.max(b)))).collect();
        if !edges.is_empty() {
            marks::set_edge_marks(mesh, marks::EdgeMark::Seam, Some(&edges), false);
        }
    }
    Ok(verts.len())
}

fn normalized2(v: [f64; 2]) -> [f64; 2] {
    let l = v[0].fhypot(v[1]);
    if l > 0.0 { [v[0] / l, v[1] / l] } else { v }
}

/// One UV vertex of the stitch: the selected corners of one island at one mesh vertex sharing a UV.
struct StitchUv {
    island: usize,
    vert: usize,
    uv: [f64; 2],
    corners: Vec<(usize, usize)>,
}

/// One UV edge of the stitch (between two UV vertices, ends ordered by UV vertex index).
struct StitchEdge {
    uv: [usize; 2],
    mesh_edge: (usize, usize),
    /// Used by one face only (a boundary of its island).
    boundary: bool,
}

/// Blender's UV element map for the stitch, over the selected faces.
struct StitchUvs {
    uvs: Vec<StitchUv>,
    edges: Vec<StitchEdge>,
    at_vert: BTreeMap<usize, Vec<usize>>,
    /// 2D normal of each boundary UV vertex (zero inside an island).
    normal: Vec<[f64; 2]>,
}

impl StitchUvs {
    fn new(mesh: &PolyMesh, sel: &[usize], island_of: &[usize]) -> Self {
        let mut uvs: Vec<StitchUv> = Vec::new();
        let mut at_vert: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut corner_uv: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        // UV vertices in mesh-vertex order, as Blender numbers its unique UVs.
        let mut by_vert: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for &f in sel {
            for (c, &v) in mesh.faces[f].verts.iter().enumerate() {
                by_vert.entry(v).or_default().push((f, c));
            }
        }
        for (v, cs) in by_vert {
            for (f, c) in cs {
                let q = uv(mesh, f, c);
                let found = at_vert.get(&v).and_then(|ids| {
                    ids.iter().copied().find(|&i| uvs[i].island == island_of[f] && (uvs[i].uv[0] - q[0]).abs() < 1e-6 && (uvs[i].uv[1] - q[1]).abs() < 1e-6)
                });
                let id = match found {
                    Some(i) => i,
                    None => {
                        uvs.push(StitchUv { island: island_of[f], vert: v, uv: q, corners: Vec::new() });
                        at_vert.entry(v).or_default().push(uvs.len() - 1);
                        uvs.len() - 1
                    }
                };
                uvs[id].corners.push((f, c));
                corner_uv.insert((f, c), id);
            }
        }
        let mut edge_index: BTreeMap<[usize; 2], usize> = BTreeMap::new();
        let mut edges: Vec<StitchEdge> = Vec::new();
        let mut uses: Vec<usize> = Vec::new();
        // Each face-side edge as (UV a -> UV b) in face winding, for the normals.
        let mut sides: Vec<(usize, usize, usize)> = Vec::new();
        for &f in sel {
            let k = mesh.faces[f].verts.len();
            for c in 0..k {
                let (a, b) = (corner_uv[&(f, c)], corner_uv[&(f, (c + 1) % k)]);
                let key = [a.min(b), a.max(b)];
                let e = *edge_index.entry(key).or_insert_with(|| {
                    let (va, vb) = (mesh.faces[f].verts[c], mesh.faces[f].verts[(c + 1) % k]);
                    edges.push(StitchEdge { uv: key, mesh_edge: (va.min(vb), va.max(vb)), boundary: false });
                    uses.push(0);
                    edges.len() - 1
                });
                uses[e] += 1;
                sides.push((e, a, b));
            }
        }
        for (e, n) in edges.iter_mut().zip(&uses) {
            e.boundary = *n == 1;
        }
        let mut normal = vec![[0.0, 0.0]; uvs.len()];
        for &(e, a, b) in &sides {
            if !edges[e].boundary {
                continue;
            }
            let t = [uvs[b].uv[0] - uvs[a].uv[0], uvs[b].uv[1] - uvs[a].uv[1]];
            let nrm = normalized2([t[1], -t[0]]);
            for u in [a, b] {
                normal[u] = normalized2([normal[u][0] + nrm[0], normal[u][1] + nrm[1]]);
            }
        }
        Self { uvs, edges, at_vert, normal }
    }
}

/// `uv_rip(faces, offset=(du,dv))`: Blender's UV Rip followed by its move (Rip Move): the UVs of
/// the selected faces are torn from the faces around them and moved by `offset`; the other faces
/// keep theirs. Returns (faces moved, mesh vertices where a selected and an unselected face shared
/// a UV before the rip).
pub fn rip(mesh: &mut PolyMesh, faces: &[usize], offset: [f64; 2]) -> Result<(usize, usize), String> {
    require(mesh, "uv_rip")?;
    if !(offset[0].is_finite() && offset[1].is_finite()) {
        return Err("uv_rip: offset must be finite".into());
    }
    let sel: BTreeSet<usize> = faces.iter().copied().filter(|&f| f < mesh.faces.len()).collect();
    if sel.is_empty() {
        return Err("uv_rip: the face selection is empty".into());
    }
    // UVs of unselected corners, by mesh vertex.
    let mut rest: BTreeMap<usize, Vec<[u32; 2]>> = BTreeMap::new();
    for (f, face) in mesh.faces.iter().enumerate() {
        if !sel.contains(&f) {
            for (&v, q) in face.verts.iter().zip(&face.uvs) {
                rest.entry(v).or_default().push([q[0].to_bits(), q[1].to_bits()]);
            }
        }
    }
    let mut torn: BTreeSet<usize> = BTreeSet::new();
    for &f in &sel {
        for c in 0..mesh.faces[f].verts.len() {
            let (v, q) = (mesh.faces[f].verts[c], mesh.faces[f].uvs[c]);
            if rest.get(&v).is_some_and(|r| r.contains(&[q[0].to_bits(), q[1].to_bits()])) {
                torn.insert(v);
            }
            let p = uv(mesh, f, c);
            set_uv(mesh, f, c, [p[0] + offset[0], p[1] + offset[1]]);
        }
    }
    Ok((sel.len(), torn.len()))
}
