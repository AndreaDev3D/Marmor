//! Blender's Grid Fill vertex mesh (`M_ADJ` in bmesh_bevel.cc), ported step for step: the patch
//! that closes a bevelled vertex is a grid of `n` sectors (one per boundary corner) of
//! `ns / 2` rings by `ns` segments, built from a two-segment control mesh by Catmull-Clark steps
//! with Levin's boundary rule and Sabin's centre rule (`cubic_subdiv`), resampled to the segment
//! count when it is not a power of two (`interp_vmesh`). Three-edge corners that pass Blender's
//! tri-corner test take the unit cube corner snapped to the superellipsoid
//! (`make_cube_corner_adj_vmesh`), mapped onto the corner; pipes snap the grid onto the pipe's
//! profile (`pipe_adj_vmesh`).

use crate::fmath::Fmath;
use crate::math::Vec3;

/// One boundary side of the patch (Blender's BoundVert profile): from `start` round `mid` to
/// `end`, superellipse exponent `r` (1 = straight, 2 = circle).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ProfSpec {
    pub start: Vec3,
    pub mid: Vec3,
    pub end: Vec3,
    pub r: f64,
}

/// Blender's `make_unit_square_map`: the affine map taking (0, 1) to `va`, (1, 1) to `vmid` and
/// (1, 0) to `vb` (the third axis the unit normal); `None` when degenerate.
#[derive(Clone, Copy, Debug)]
struct SquareMap {
    c0: Vec3,
    c1: Vec3,
    c2: Vec3,
    t: Vec3,
}

impl SquareMap {
    fn new(va: Vec3, vmid: Vec3, vb: Vec3) -> Option<Self> {
        let va_vmid = vmid - va;
        let vb_vmid = vmid - vb;
        if va_vmid.len_sq() == 0.0 || vb_vmid.len_sq() == 0.0 {
            return None;
        }
        let ang = va_vmid.normalized().dot(vb_vmid.normalized()).clamp(-1.0, 1.0).facos();
        if (ang - std::f64::consts::PI).abs() <= 2f64.to_radians() {
            return None;
        }
        let n = vb_vmid.cross(va_vmid).normalized();
        Some(Self { c0: va_vmid, c1: vb_vmid, c2: n, t: va + vb - vmid })
    }

    fn apply(&self, x: f64, y: f64, z: f64) -> Vec3 {
        self.t + self.c0 * x + self.c1 * y + self.c2 * z
    }

    /// The inverse map (`None` when singular).
    fn invert(&self, p: Vec3) -> Option<(f64, f64, f64)> {
        let d = p - self.t;
        let det = self.c0.dot(self.c1.cross(self.c2));
        if det.abs() < 1e-300 {
            return None;
        }
        let x = d.dot(self.c1.cross(self.c2)) / det;
        let y = self.c0.dot(d.cross(self.c2)) / det;
        let z = self.c0.dot(self.c1.cross(d)) / det;
        Some((x, y, z))
    }
}

/// A side's points at the segment count and at Blender's power-of-two count `seg_2`. `rough`:
/// a bevel with a custom profile, whose boundary Blender does not smooth while subdividing.
#[derive(Clone, Debug)]
pub(crate) struct Prof {
    spec: ProfSpec,
    pts: Vec<Vec3>,
    pts2: Vec<Vec3>,
    rough: bool,
}

/// Blender's `seg_2`: the power of two at or above `seg`, at least 4.
pub(crate) fn seg2_of(seg: usize) -> usize {
    seg.next_power_of_two().max(4)
}

/// `calculate_profile_segments`: the spacing mapped onto the side (straight sides and degenerate
/// ones interpolated linearly).
fn sample(spec: &ProfSpec, n: usize) -> Vec<Vec3> {
    let map = if (spec.r - 1.0).abs() < 1e-12 { None } else { SquareMap::new(spec.start, spec.mid, spec.end) };
    let xy = crate::bevel::profile_spacing(n, spec.r);
    (0..=n)
        .map(|k| {
            if k == 0 {
                spec.start
            } else if k == n {
                spec.end
            } else {
                match &map {
                    Some(m) => m.apply(xy[k].0, xy[k].1, 0.0),
                    None => spec.start + (spec.end - spec.start) * (k as f64 / n as f64),
                }
            }
        })
        .collect()
}

/// `calculate_profile_segments` with a custom profile's samples `tab` (Blender's segments table,
/// in the profile's own coordinates: (1, 0) at the start, (1, 1) the corner): `rev` when the
/// profile starts at `end` (Blender's `reverse_profile`, the side that is not
/// `is_profile_start`).
pub(crate) fn custom_points(spec: &ProfSpec, n: usize, tab: &[(f32, f32)], rev: bool) -> Vec<Vec3> {
    let map = SquareMap::new(spec.start, spec.mid, spec.end);
    (0..=n)
        .map(|k| {
            if k == 0 {
                spec.start
            } else if k == n {
                spec.end
            } else {
                match &map {
                    // Blender's xvals = y, yvals = x of the samples; reversed, read backwards
                    // with the two swapped.
                    Some(m) => {
                        let (x, y) = if rev { (tab[n - k].0, tab[n - k].1) } else { (tab[k].1, tab[k].0) };
                        m.apply(f64::from(x), f64::from(y), 0.0)
                    }
                    None => spec.start + (spec.end - spec.start) * (k as f64 / n as f64),
                }
            }
        })
        .collect()
}

impl Prof {
    pub(crate) fn new(spec: ProfSpec, seg: usize) -> Self {
        let seg2 = seg2_of(seg);
        let pts = sample(&spec, seg);
        let pts2 = if seg2 == seg { pts.clone() } else { sample(&spec, seg2) };
        Self { spec, pts, pts2, rough: false }
    }

    /// A side with a custom profile: `tab` / `tab2` the samples at `seg` and at `seg_2`.
    pub(crate) fn custom(spec: ProfSpec, seg: usize, tab: &[(f32, f32)], tab2: &[(f32, f32)], rev: bool) -> Self {
        let seg2 = seg2_of(seg);
        let pts = custom_points(&spec, seg, tab, rev);
        let pts2 = if seg2 == seg { pts.clone() } else { custom_points(&spec, seg2, tab2, rev) };
        Self { spec, pts, pts2, rough: true }
    }

    /// The same side in a bevel with a custom profile (a miter's side keeps its superellipse,
    /// but the boundary is not smoothed).
    pub(crate) fn rough(mut self) -> Self {
        self.rough = true;
        self
    }

    /// Blender's `get_profile_point`: point `i` of `nseg` (the segment count, or a power of two
    /// up to `seg_2`, read from the `seg_2` samples).
    fn point(&self, i: usize, nseg: usize) -> Vec3 {
        let seg = self.pts.len() - 1;
        if nseg == seg {
            self.pts[i]
        } else {
            let seg2 = self.pts2.len() - 1;
            self.pts2[i * (seg2 / nseg)]
        }
    }
}

/// Blender's VMesh grid: sector `i`, ring `j` (0..=ns/2), segment `k` (0..=ns).
#[derive(Clone, Debug)]
pub(crate) struct VMesh {
    pub n: usize,
    pub ns: usize,
    co: Vec<Vec3>,
}

impl VMesh {
    fn new(n: usize, ns: usize) -> Self {
        Self { n, ns, co: vec![Vec3::ZERO; n * (ns / 2 + 1) * (ns + 1)] }
    }

    fn idx(&self, i: usize, j: usize, k: usize) -> usize {
        (i * (self.ns / 2 + 1) + j) * (self.ns + 1) + k
    }

    pub(crate) fn get(&self, i: usize, j: usize, k: usize) -> Vec3 {
        self.co[self.idx(i, j, k)]
    }

    fn set(&mut self, i: usize, j: usize, k: usize, p: Vec3) {
        let x = self.idx(i, j, k);
        self.co[x] = p;
    }

    /// Blender's `mesh_vert_canon`: the stored (canonical) index for any (i, j, k) with
    /// j, k in 0..=ns.
    pub(crate) fn canon(&self, i: usize, j: usize, k: usize) -> (usize, usize, usize) {
        let (n, ns) = (self.n, self.ns);
        let ns2 = ns / 2;
        let odd = ns % 2;
        if odd == 0 && j == ns2 && k == ns2 {
            return (0, j, k);
        }
        if j < ns2 + odd && k <= ns2 {
            return (i, j, k);
        }
        if k <= ns2 {
            return ((i + n - 1) % n, k, ns - j);
        }
        ((i + 1) % n, ns - k, j)
    }

    fn get_canon(&self, i: usize, j: usize, k: usize) -> Vec3 {
        let (a, b, c) = self.canon(i, j, k);
        self.get(a, b, c)
    }

    pub(crate) fn is_canon(&self, i: usize, j: usize, k: usize) -> bool {
        let ns2 = self.ns / 2;
        if self.ns % 2 == 1 {
            j <= ns2 && k <= ns2
        } else {
            (j < ns2 && k <= ns2) || (j == ns2 && k == ns2 && i == 0)
        }
    }

    /// `vmesh_copy_equiv_verts`.
    fn copy_equiv(&mut self) {
        let ns2 = self.ns / 2;
        for i in 0..self.n {
            for j in 0..=ns2 {
                for k in 0..=self.ns {
                    if !self.is_canon(i, j, k) {
                        let p = self.get_canon(i, j, k);
                        self.set(i, j, k, p);
                    }
                }
            }
        }
    }

    /// `vmesh_center`.
    fn center(&self) -> Vec3 {
        let ns2 = self.ns / 2;
        if self.ns % 2 == 1 {
            (0..self.n).fold(Vec3::ZERO, |s, i| s + self.get(i, ns2, ns2)) / self.n as f64
        } else {
            self.get(0, ns2, ns2)
        }
    }
}

fn avg4(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Vec3 {
    (a + b + c + d) * 0.25
}

/// Blender's `sabin_gamma`.
fn sabin_gamma(n: usize) -> f64 {
    match n {
        0..=2 => 0.0,
        3 => 0.065247584,
        4 => 0.25,
        5 => 0.401983447,
        6 => 0.523423277,
        _ => {
            let k = (std::f64::consts::PI / n as f64).fcos();
            let k2 = k * k;
            let k4 = k2 * k2;
            let k6 = k4 * k2;
            let y = (3f64.sqrt() * (64.0 * k6 - 144.0 * k4 + 135.0 * k2 - 27.0).sqrt() + 9.0 * k).fpowf(1.0 / 3.0);
            let x = 0.480749856769136 * y - (0.231120424783545 * (12.0 * k2 - 9.0)) / y;
            (k * x + 2.0 * k2 - 1.0) / (x * x * (k * x + 1.0))
        }
    }
}

/// One Catmull-Clark step (`cubic_subdiv`), `vm_in.ns` even.
fn cubic_subdiv(vm_in: &mut VMesh, profs: &[Prof], smooth: bool) -> VMesh {
    let n = vm_in.n;
    let ns_in = vm_in.ns;
    let ns_in2 = ns_in / 2;
    let ns_out = 2 * ns_in;
    let mut out = VMesh::new(n, ns_out);
    let rule = |co: Vec3, a: Vec3, b: Vec3| if smooth { co - (a + b - co * 2.0) * (1.0 / 6.0) } else { co };
    // Boundary: the even points smoothed.
    for i in 0..n {
        out.set(i, 0, 0, vm_in.get(i, 0, 0));
        for k in 1..ns_in {
            let co = rule(vm_in.get(i, 0, k), vm_in.get(i, 0, k - 1), vm_in.get(i, 0, k + 1));
            let (a, b, c) = out.canon(i, 0, 2 * k);
            out.set(a, b, c, co);
        }
    }
    // The odd boundary points from the profile, smoothed against the even ones.
    for (i, prof) in profs.iter().enumerate().take(n) {
        for k in (1..ns_out).step_by(2) {
            let co = rule(prof.point(k, ns_out), out.get_canon(i, 0, k - 1), out.get_canon(i, 0, k + 1));
            let (a, b, c) = out.canon(i, 0, k);
            out.set(a, b, c, co);
        }
    }
    out.copy_equiv();
    for i in 0..n {
        for k in 0..ns_in {
            let p = out.get(i, 0, 2 * k);
            vm_in.set(i, 0, k, p);
        }
    }
    vm_in.copy_equiv();
    // Face points.
    for i in 0..n {
        for j in 0..ns_in2 {
            for k in 0..ns_in2 {
                let co = avg4(vm_in.get(i, j, k), vm_in.get(i, j, k + 1), vm_in.get(i, j + 1, k), vm_in.get(i, j + 1, k + 1));
                out.set(i, 2 * j + 1, 2 * k + 1, co);
            }
        }
    }
    // Vertical edge points.
    for i in 0..n {
        for j in 0..ns_in2 {
            for k in 1..=ns_in2 {
                let co = avg4(vm_in.get(i, j, k), vm_in.get(i, j + 1, k), out.get_canon(i, 2 * j + 1, 2 * k - 1), out.get_canon(i, 2 * j + 1, 2 * k + 1));
                out.set(i, 2 * j + 1, 2 * k, co);
            }
        }
    }
    // Horizontal edge points.
    for i in 0..n {
        for j in 1..ns_in2 {
            for k in 0..ns_in2 {
                let co = avg4(vm_in.get(i, j, k), vm_in.get(i, j, k + 1), out.get_canon(i, 2 * j - 1, 2 * k + 1), out.get_canon(i, 2 * j + 1, 2 * k + 1));
                out.set(i, 2 * j, 2 * k + 1, co);
            }
        }
    }
    // Interior vertex points.
    let (gamma, beta) = (0.25, -0.25);
    for i in 0..n {
        for j in 1..ns_in2 {
            for k in 1..=ns_in2 {
                let co1 = avg4(out.get_canon(i, 2 * j, 2 * k - 1), out.get_canon(i, 2 * j, 2 * k + 1), out.get_canon(i, 2 * j - 1, 2 * k), out.get_canon(i, 2 * j + 1, 2 * k));
                let co2 = avg4(out.get_canon(i, 2 * j - 1, 2 * k - 1), out.get_canon(i, 2 * j + 1, 2 * k - 1), out.get_canon(i, 2 * j - 1, 2 * k + 1), out.get_canon(i, 2 * j + 1, 2 * k + 1));
                out.set(i, 2 * j, 2 * k, co1 + co2 * beta + vm_in.get(i, j, k) * gamma);
            }
        }
    }
    out.copy_equiv();
    // The centre.
    let gamma = sabin_gamma(n);
    let beta = -gamma;
    let (mut co1, mut co2) = (Vec3::ZERO, Vec3::ZERO);
    for i in 0..n {
        co1 += out.get(i, ns_in, ns_in - 1);
        co2 += out.get(i, ns_in - 1, ns_in - 1) + out.get(i, ns_in - 1, ns_in + 1);
    }
    let c = co1 * (1.0 / n as f64) + co2 * (beta / (2.0 * n as f64)) + vm_in.get(0, ns_in2, ns_in2) * gamma;
    for i in 0..n {
        out.set(i, ns_in, ns_in, c);
    }
    // The boundary from the profiles.
    for (i, prof) in profs.iter().enumerate().take(n) {
        let inext = (i + 1) % n;
        for k in 0..=ns_out {
            let co = prof.point(k, ns_out);
            out.set(i, 0, k, co);
            if k >= ns_in && k < ns_out {
                out.set(inext, ns_out - k, 0, co);
            }
        }
    }
    out
}

/// `fill_vmesh_fracs`: arc-length fractions along ring 0 of sector `i`.
fn vmesh_fracs(vm: &VMesh, i: usize) -> Vec<f64> {
    let mut frac = vec![0.0; vm.ns + 1];
    let mut total = 0.0;
    for k in 0..vm.ns {
        total += (vm.get(i, 0, k) - vm.get(i, 0, k + 1)).len();
        frac[k + 1] = total;
    }
    if total > 0.0 {
        for f in frac.iter_mut().skip(1) {
            *f /= total;
        }
    } else {
        frac[vm.ns] = 1.0;
    }
    frac
}

/// `fill_profile_fracs`.
fn profile_fracs(prof: &Prof, ns: usize) -> Vec<f64> {
    let mut frac = vec![0.0; ns + 1];
    let mut total = 0.0;
    let mut co = prof.spec.start;
    for k in 0..ns {
        let next = prof.point(k + 1, ns);
        total += (co - next).len();
        frac[k + 1] = total;
        co = next;
    }
    if total > 0.0 {
        for f in frac.iter_mut().skip(1) {
            *f /= total;
        }
    } else {
        frac[ns] = 1.0;
    }
    frac
}

/// `interp_range`.
fn interp_range(frac: &[f64], n: usize, f: f64) -> (usize, f64) {
    for i in 0..n {
        if f <= frac[i + 1] {
            let rest = f - frac[i];
            let mut r = if rest == 0.0 { 0.0 } else { rest / (frac[i + 1] - frac[i]) };
            let mut ii = i;
            if i == n - 1 && r == 1.0 {
                ii = n;
                r = 0.0;
            }
            return (ii, r);
        }
    }
    (n, 0.0)
}

const EPS: f64 = 1e-6;

/// `interp_vmesh`: resample to `nseg` segments.
fn interp_vmesh(vm_in: &VMesh, nseg: usize, profs: &[Prof]) -> VMesh {
    let n = vm_in.n;
    let ns_in = vm_in.ns;
    let nseg2 = nseg / 2;
    let odd = nseg % 2;
    let mut out = VMesh::new(n, nseg);
    let mut prev_frac = vmesh_fracs(vm_in, n - 1);
    let mut prev_new_frac = profile_fracs(&profs[n - 1], nseg);
    for (i, prof) in profs.iter().enumerate().take(n) {
        let frac = vmesh_fracs(vm_in, i);
        let new_frac = profile_fracs(prof, nseg);
        for j in 0..(nseg2 + odd) {
            for (k, &nf) in new_frac.iter().enumerate().take(nseg2 + 1) {
                let (k_in, restk) = interp_range(&frac, ns_in, nf);
                let (k_in_prev, restkprev) = interp_range(&prev_frac, ns_in, prev_new_frac[nseg - j]);
                let mut j_in = ns_in - k_in_prev;
                let mut restj = -restkprev;
                if restj > -EPS {
                    restj = 0.0;
                } else {
                    j_in -= 1;
                    restj += 1.0;
                }
                let co = if restj < EPS && restk < EPS {
                    vm_in.get_canon(i, j_in, k_in)
                } else {
                    let j0 = if restj < EPS || j_in == ns_in { 0 } else { 1 };
                    let k0 = if restk < EPS || k_in == ns_in { 0 } else { 1 };
                    let q0 = vm_in.get_canon(i, j_in, k_in);
                    let q1 = vm_in.get_canon(i, j_in, k_in + k0);
                    let q2 = vm_in.get_canon(i, j_in + j0, k_in + k0);
                    let q3 = vm_in.get_canon(i, j_in + j0, k_in);
                    let (u, v) = (restk, restj);
                    q0 * ((1.0 - u) * (1.0 - v)) + q1 * (u * (1.0 - v)) + q2 * (u * v) + q3 * ((1.0 - u) * v)
                };
                out.set(i, j, k, co);
            }
        }
        prev_frac = frac;
        prev_new_frac = new_frac;
    }
    if odd == 0 {
        out.set(0, nseg2, nseg2, vm_in.center());
    }
    out.copy_equiv();
    out
}

/// Blender's `find_profile_fullness` for the superellipse profiles.
pub(crate) fn fullness(profile: f64, r: f64, nseg: usize) -> f64 {
    const CIRCLE: [f64; 11] = [0.0, 0.559, 0.642, 0.551, 0.646, 0.624, 0.646, 0.619, 0.647, 0.639, 0.647];
    if (r - 1.0).abs() < 1e-12 {
        0.0
    } else if (r - 2.0).abs() < 1e-12 && (1..=11).contains(&nseg) {
        CIRCLE[nseg - 1]
    } else if nseg % 2 == 0 {
        2.4506 * profile - 0.000003 * nseg as f64 - 0.6266
    } else {
        2.3635 * profile + 0.000152 * nseg as f64 - 0.6060
    }
}

/// Blender's `adj_vmesh` (general corner): a two-segment control mesh whose centre lies
/// `fullness` of the way from the corners' centroid to the original vertex `pv`, subdivided.
pub(crate) fn adj_vmesh(profs: &[Prof], pv: Vec3, nseg: usize, full: f64) -> VMesh {
    let n = profs.len();
    let mut vm0 = VMesh::new(n, 2);
    let mut centre = Vec3::ZERO;
    for (i, p) in profs.iter().enumerate() {
        vm0.set(i, 0, 0, p.spec.start);
        vm0.set(i, 0, 1, p.point(1, 2));
        centre += p.spec.start;
    }
    centre = centre / n as f64;
    let dir = pv - centre;
    let c = if dir.len_sq() > 1e-12 { centre + dir * full } else { centre };
    vm0.set(0, 1, 1, c);
    vm0.copy_equiv();
    subdivide(vm0, profs, nseg)
}

fn subdivide(vm0: VMesh, profs: &[Prof], nseg: usize) -> VMesh {
    let mut vm1 = vm0;
    // (Custom profiles are not smoothed: Blender's `cubic_subdiv` boundary rule.)
    let smooth = !profs.iter().any(|p| p.rough);
    loop {
        vm1 = cubic_subdiv(&mut vm1, profs, smooth);
        if vm1.ns >= nseg {
            break;
        }
    }
    if vm1.ns != nseg {
        vm1 = interp_vmesh(&vm1, nseg, profs);
    }
    vm1
}

/// Blender's `snap_to_superellipsoid` (round profiles; the square ones are not modelled).
fn snap_superellipsoid(co: Vec3, r: f64) -> Vec3 {
    if (r - 2.0).abs() < 1e-12 {
        return co.normalized();
    }
    let (a, b, c) = (co.x.fmax(0.0), co.y.fmax(0.0), co.z.fmax(0.0));
    let rinv = 1.0 / r;
    if a == 0.0 {
        if b == 0.0 {
            Vec3::new(0.0, 0.0, c.fpowf(rinv))
        } else {
            let y = (1.0 / (1.0 + (c / b).fpowf(r))).fpowf(rinv);
            Vec3::new(0.0, y, c * y / b)
        }
    } else {
        let x = (1.0 / (1.0 + (b / a).fpowf(r) + (c / a).fpowf(r))).fpowf(rinv);
        Vec3::new(x, b * x / a, c * x / a)
    }
}

/// Blender's `make_cube_corner_adj_vmesh` mapped by `tri_corner_adj_vmesh` onto the corner with
/// boundary points `co[0..3]` round the original vertex `pv` (`make_unit_cube_map`).
pub(crate) fn tri_corner_vmesh(co: [Vec3; 3], pv: Vec3, nseg: usize, r: f64) -> VMesh {
    let axis = |i: usize| {
        let mut v = [0.0; 3];
        v[i] = 1.0;
        Vec3::new(v[0], v[1], v[2])
    };
    let profs: Vec<Prof> = (0..3)
        .map(|i| {
            let mut m = [0.0; 3];
            m[i] = 1.0;
            m[(i + 1) % 3] = 1.0;
            Prof::new(ProfSpec { start: axis(i), mid: Vec3::new(m[0], m[1], m[2]), end: axis((i + 1) % 3), r }, nseg)
        })
        .collect();
    let mut vm0 = VMesh::new(3, 2);
    for (i, p) in profs.iter().enumerate() {
        vm0.set(i, 0, 0, p.spec.start);
        vm0.set(i, 0, 1, p.point(1, 2));
    }
    let mut c = Vec3::new(1.0, 1.0, 1.0) * (1.0f64 / 3.0).sqrt();
    if nseg > 2 {
        if r > 1.5 {
            c = c * 1.4;
        } else if r < 0.75 {
            c = c * 0.6;
        }
    }
    vm0.set(0, 1, 1, c);
    vm0.copy_equiv();
    let mut vm = vm0;
    while vm.ns < nseg {
        vm = cubic_subdiv(&mut vm, &profs, true);
    }
    if vm.ns != nseg {
        vm = interp_vmesh(&vm, nseg, &profs);
    }
    // Snap to the superellipsoid, then map: (1,0,0) -> co0, (0,1,0) -> co1, (0,0,1) -> co2,
    // (1,1,1) -> pv.
    let c0 = (co[0] - co[1] - co[2] + pv) * 0.5;
    let c1 = (co[1] - co[0] - co[2] + pv) * 0.5;
    let c2 = (co[2] - co[0] - co[1] + pv) * 0.5;
    let t = (co[0] + co[1] + co[2] - pv) * 0.5;
    for p in vm.co.iter_mut() {
        let s = snap_superellipsoid(*p, r);
        *p = t + c0 * s.x + c1 * s.y + c2 * s.z;
    }
    vm
}

/// Blender's `pipe_adj_vmesh`: the grid snapped onto the profile of side `ipipe` (one of the two
/// in-line edges, whose direction is `edir`) in planes square to it; with a custom profile, each
/// ring a blend of the two profile points it joins.
pub(crate) fn pipe_vmesh(profs: &[Prof], pv: Vec3, nseg: usize, full: f64, ipipe: usize, edir: Vec3) -> VMesh {
    let mut vm = adj_vmesh(profs, pv, nseg, full);
    let pro = profs[ipipe].spec;
    let n = vm.n;
    let half = nseg / 2;
    if profs.iter().any(|p| p.rough) {
        let (ip1, ip2) = (ipipe, (ipipe + 2) % n);
        for i in 0..n {
            for j in 1..=half {
                for k in 0..=half {
                    if !vm.is_canon(i, j, k) {
                        continue;
                    }
                    let (a, b, f) = if i == ip1 || i == ip2 {
                        if n == 3 && i == ip1 {
                            // The triangular corner between the two pipe profiles.
                            let ring = j.max(k);
                            let f = if k < j { j.min(k) as f64 } else { (2 * ring - j) as f64 } / (2 * ring) as f64;
                            (vm.get(i, ring, 0), vm.get(i, 0, ring), f)
                        } else {
                            (vm.get(i, 0, k), vm.get(if i == ip1 { ip2 } else { ip1 }, 0, nseg - k), j as f64 / nseg as f64)
                        }
                    } else {
                        (vm.get(i, j, 0), vm.get(i, j, nseg), k as f64 / nseg as f64)
                    };
                    vm.set(i, j, k, a + (b - a) * f);
                }
            }
        }
        vm.copy_equiv();
        return vm;
    }
    for i in 0..n {
        for j in 1..=half {
            for k in 0..=half {
                if !vm.is_canon(i, j, k) {
                    continue;
                }
                let co = vm.get(i, j, k);
                if (pro.start - pro.end).len() <= 1e-6 {
                    vm.set(i, j, k, pro.start);
                    continue;
                }
                let e = edir.normalized();
                let onto = |p: Vec3| p - e * (p - co).dot(e);
                let (s, m, en) = (onto(pro.start), onto(pro.mid), onto(pro.end));
                let snapped = SquareMap::new(s, m, en).and_then(|map| {
                    map.invert(co).map(|(x, y, z)| {
                        let q = snap_superellipsoid(Vec3::new(x, y, z), pro.r);
                        map.apply(q.x, q.y, q.z)
                    })
                });
                let p = snapped.unwrap_or_else(|| {
                    let d = en - s;
                    let t = ((co - s).dot(d) / d.len_sq()).clamp(0.0, 1.0);
                    s + d * t
                });
                vm.set(i, j, k, p);
            }
        }
    }
    vm.copy_equiv();
    vm
}

/// Blender's faces of the grid (`bevel_build_rings`): quads with lower corner (i, j, k) for
/// j < ns/2 and k < ns/2 (+1 when odd), and for odd ns the centre polygon through (i, ns/2,
/// ns/2). `vid(i, j, k)` gives the vertex id of a canonical index.
pub(crate) fn grid_faces(vm: &VMesh, vid: &dyn Fn(usize, usize, usize) -> usize) -> Vec<Vec<usize>> {
    let (n, ns) = (vm.n, vm.ns);
    let ns2 = ns / 2;
    let odd = ns % 2;
    let id = |i: usize, j: usize, k: usize| {
        let (a, b, c) = vm.canon(i, j, k);
        vid(a, b, c)
    };
    let mut out = Vec::new();
    for i in 0..n {
        for j in 0..ns2 {
            for k in 0..(ns2 + odd) {
                out.push(vec![id(i, j, k), id(i, j, k + 1), id(i, j + 1, k + 1), id(i, j + 1, k)]);
            }
        }
    }
    if odd == 1 {
        out.push((0..n).map(|i| id(i, ns2, ns2)).collect());
    }
    out
}
