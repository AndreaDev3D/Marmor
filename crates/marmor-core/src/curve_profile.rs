//! Blender's CurveProfile (`BKE_curveprofile`, curveprofile.cc of Blender 5.1), the custom bevel
//! profile: a path from (1, 0) to (0, 1) through control points with Auto, Vector, Free or Aligned
//! handles, Blender's five presets, and the sampling the Bevel tool and modifier use
//! (`create_samples`, `create_samples_even_spacing`). Ported step for step in single precision:
//! Blender hands the samples out to the path's edges in an order sorted by the C library's
//! `qsort` with a comparator that never returns a negative value, so which edges get the extra
//! samples depends on that sort's exact steps and on the f32 values it compares; both are kept
//! (the sort is the Windows UCRT one Blender's official build calls). Checked against Blender 5.1
//! on every preset and on hand-made profiles, 1..16 segments, all three sampling modes: within
//! 6e-8.

/// Handle type of a profile point (Blender's `HD_FREE`, `HD_AUTO`, `HD_VECT`, `HD_ALIGN`).
use crate::fmath::Fmath;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleType {
    Free,
    Auto,
    Vector,
    Aligned,
}

impl HandleType {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "vector" | "vect" => Ok(Self::Vector),
            "free" => Ok(Self::Free),
            "aligned" | "align" => Ok(Self::Aligned),
            o => Err(format!("unknown profile handle '{o}' (use \"auto\", \"vector\", \"free\" or \"aligned\")")),
        }
    }
}

/// One control point. `h1_loc` / `h2_loc` place Free and Aligned handles; left out, they stay
/// where Auto would put them (as in Blender, where switching a point to Free leaves its handles
/// in place).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfilePoint {
    pub x: f64,
    pub y: f64,
    pub h1: HandleType,
    pub h2: HandleType,
    pub h1_loc: Option<(f64, f64)>,
    pub h2_loc: Option<(f64, f64)>,
}

impl ProfilePoint {
    pub fn new(x: f64, y: f64, h: HandleType) -> Self {
        Self { x, y, h1: h, h2: h, h1_loc: None, h2_loc: None }
    }
}

/// Blender's profile presets (`eCurveProfilePresets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfilePreset {
    Line,
    SupportLoops,
    CorniceMolding,
    CrownMolding,
    Steps,
}

impl ProfilePreset {
    /// Blender's identifiers and UI names, any case, spaces or underscores.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "line" => Some(Self::Line),
            "support_loops" | "supports" => Some(Self::SupportLoops),
            "cornice" | "cornice_molding" => Some(Self::CorniceMolding),
            "crown" | "crown_molding" => Some(Self::CrownMolding),
            "steps" => Some(Self::Steps),
            _ => None,
        }
    }
}

/// How the profile is sampled into segments (Blender's `use_sample_straight_edges` /
/// `use_sample_even_lengths`; with both on, Blender samples even lengths).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileSampling {
    /// Blender's default: straight (vector-vector) edges get one sample, the curved ones share
    /// the rest.
    #[default]
    Curves,
    /// Every path edge shares the samples evenly.
    StraightEdges,
    /// Samples at even lengths along the curve.
    EvenLengths,
}

impl ProfileSampling {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "curves" | "default" => Ok(Self::Curves),
            "straight" | "straight_edges" => Ok(Self::StraightEdges),
            "even" | "even_lengths" => Ok(Self::EvenLengths),
            o => Err(format!("unknown profile_sampling '{o}' (use \"curves\", \"straight\" or \"even\")")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProfileShape {
    Preset(ProfilePreset),
    Points(Vec<ProfilePoint>),
}

/// A custom bevel profile (Blender's Profile Type "Custom").
#[derive(Clone, Debug, PartialEq)]
pub struct CustomProfile {
    pub shape: ProfileShape,
    pub sampling: ProfileSampling,
}

impl CustomProfile {
    pub fn preset(p: ProfilePreset, sampling: ProfileSampling) -> Self {
        Self { shape: ProfileShape::Preset(p), sampling }
    }

    /// A profile through `points`, which must start at (1, 0) and end at (0, 1) as Blender's do
    /// (the bevel runs from the side at (1, 0) round to the side at (0, 1); the corner of the
    /// unbevelled edge is (1, 1)).
    pub fn points(points: Vec<ProfilePoint>, sampling: ProfileSampling) -> Result<Self, String> {
        if points.len() < 2 {
            return Err("a custom profile needs at least two points, from (1, 0) to (0, 1)".into());
        }
        if points.len() > PROF_TABLE_MAX - 1 {
            return Err(format!("a custom profile takes at most {} points (got {})", PROF_TABLE_MAX - 1, points.len()));
        }
        for p in &points {
            let finite = p.x.is_finite() && p.y.is_finite() && [p.h1_loc, p.h2_loc].iter().flatten().all(|h| h.0.is_finite() && h.1.is_finite());
            if !finite {
                return Err("a custom profile point must be finite".into());
            }
        }
        let (a, b) = (points[0], points[points.len() - 1]);
        if (a.x - 1.0).abs() > 1e-9 || a.y.abs() > 1e-9 {
            return Err(format!("a custom profile starts at (1, 0) (got ({}, {}))", a.x, a.y));
        }
        if b.x.abs() > 1e-9 || (b.y - 1.0).abs() > 1e-9 {
            return Err(format!("a custom profile ends at (0, 1) (got ({}, {}))", b.x, b.y));
        }
        Ok(Self { shape: ProfileShape::Points(points), sampling })
    }

    /// The control points (`BKE_curveprofile_reset` for a preset; Support Loops and Steps take
    /// as many points as the bevel has segments, as Blender's widget does).
    fn path(&self, segs: usize) -> Vec<Pt> {
        match &self.shape {
            ProfileShape::Preset(p) => preset_path(*p, segs),
            ProfileShape::Points(pts) => {
                let mut path: Vec<Pt> = pts
                    .iter()
                    .map(|p| {
                        let free = |h: HandleType| matches!(h, HandleType::Free | HandleType::Aligned);
                        Pt {
                            x: p.x as f32,
                            y: p.y as f32,
                            // A Free / Aligned handle without a place starts where Auto puts it.
                            h1: if free(p.h1) && p.h1_loc.is_none() { HandleType::Auto } else { p.h1 },
                            h2: if free(p.h2) && p.h2_loc.is_none() { HandleType::Auto } else { p.h2 },
                            h1_loc: p.h1_loc.map_or([0.0; 2], |h| [h.0 as f32, h.1 as f32]),
                            h2_loc: p.h2_loc.map_or([0.0; 2], |h| [h.0 as f32, h.1 as f32]),
                        }
                    })
                    .collect();
                if pts.iter().any(|p| (path_free(p.h1) && p.h1_loc.is_none()) || (path_free(p.h2) && p.h2_loc.is_none())) {
                    calculate_path_handles(&mut path);
                    for (q, p) in path.iter_mut().zip(pts) {
                        q.h1 = p.h1;
                        q.h2 = p.h2;
                    }
                }
                path
            }
        }
    }

    /// `n + 1` samples from the start (1, 0) to the end (0, 1) in the profile's own coordinates,
    /// as Blender's segments table (`BKE_curveprofile_init(profile, n)`) for a bevel of `segs`
    /// segments (which sets the point count of Support Loops and Steps; Blender's bevel also
    /// samples its power-of-two `seg_2` table from the same points). Where the path has more
    /// edges than `n`, Blender's samples need not start at (1, 0); the bevel takes its ends from
    /// the boundary points anyway (`calculate_profile_segments`).
    pub fn samples(&self, segs: usize, n: usize) -> Vec<(f32, f32)> {
        let n = n.max(1);
        let mut path = self.path(segs.max(1));
        let mut out = match self.sampling {
            ProfileSampling::EvenLengths => {
                let table = make_table(&mut path);
                even_spacing(&table, n)
            }
            s => create_samples(&mut path, n, s == ProfileSampling::StraightEdges),
        };
        // (Blender leaves the last entry as the forward differencing of the last sampled edge
        // ends it, or unset; the bevel never reads it.)
        out.truncate(n + 1);
        out
    }

    /// The samples of a bevel of `n` segments.
    pub fn segments(&self, n: usize) -> Vec<(f32, f32)> {
        self.samples(n, n)
    }
}

fn path_free(h: HandleType) -> bool {
    matches!(h, HandleType::Free | HandleType::Aligned)
}

/// Number of points in the high resolution table, at most.
const PROF_TABLE_MAX: usize = 512;

#[derive(Clone, Copy, Debug)]
struct Pt {
    x: f32,
    y: f32,
    h1: HandleType,
    h2: HandleType,
    h1_loc: [f32; 2],
    h2_loc: [f32; 2],
}

fn pt(x: f32, y: f32, h: HandleType) -> Pt {
    Pt { x, y, h1: h, h2: h, h1_loc: [0.0; 2], h2_loc: [0.0; 2] }
}

/// `BKE_curveprofile_reset` (curveprofile.cc l.426) for `segments_len = segs`.
fn preset_path(p: ProfilePreset, segs: usize) -> Vec<Pt> {
    use HandleType::{Auto as A, Vector as V};
    let list = |pts: &[(f32, f32, HandleType)]| pts.iter().map(|&(x, y, h)| pt(x, y, h)).collect::<Vec<Pt>>();
    match p {
        ProfilePreset::Line => list(&[(1.0, 0.0, A), (0.0, 1.0, A)]),
        ProfilePreset::SupportLoops => {
            // `curveprofile_build_supports` (its loop overwrites point 1, as in Blender).
            let n = if segs < 4 { 5 } else { segs + 1 };
            let mut path = vec![pt(0.0, 0.0, V); n];
            path[0] = pt(1.0, 0.0, V);
            path[1] = pt(1.0, 0.5, V);
            for (i, q) in path.iter_mut().enumerate().take(n - 2).skip(1) {
                let t = (i as f32 / (n - 3) as f32) * std::f32::consts::FRAC_PI_2;
                let x = 1.0 - (0.5 * (1.0 - t.fcos()));
                let y = 0.5 + 0.5 * t.fsin();
                *q = pt(x, y, A);
            }
            path[n - 2] = pt(0.5, 1.0, V);
            path[n - 1] = pt(0.0, 1.0, V);
            path
        }
        ProfilePreset::CorniceMolding => list(&[
            (1.0, 0.0, V),
            (1.0, 0.125, V),
            (0.92, 0.16, A),
            (0.875, 0.25, V),
            (0.8, 0.25, V),
            (0.733, 0.433, A),
            (0.582, 0.522, A),
            (0.4, 0.6, A),
            (0.289, 0.727, A),
            (0.25, 0.925, V),
            (0.175, 0.925, V),
            (0.175, 1.0, V),
            (0.0, 1.0, V),
        ]),
        ProfilePreset::CrownMolding => list(&[
            (1.0, 0.0, V),
            (1.0, 0.25, V),
            (0.75, 0.25, V),
            (0.75, 0.325, V),
            (0.925, 0.4, A),
            (0.975, 0.5, A),
            (0.94, 0.65, A),
            (0.85, 0.75, A),
            (0.75, 0.875, A),
            (0.7, 1.0, V),
            (0.0, 1.0, V),
        ]),
        ProfilePreset::Steps => {
            // `curveprofile_build_steps`.
            let n = segs + 1;
            if n <= 2 {
                return list(&[(1.0, 0.0, V), (0.0, 1.0, V)]);
            }
            let nx = if n % 2 == 0 { n } else { n - 1 } as f32;
            let ny = if n % 2 == 0 { n - 2 } else { n - 1 } as f32;
            (0..n)
                .map(|i| {
                    let (sx, sy) = (i.div_ceil(2), i / 2);
                    pt(1.0 - ((2 * sx) as f32 / nx), (2 * sy) as f32 / ny, V)
                })
                .collect()
        }
    }
}

fn len2(a: [f32; 2]) -> f32 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

/// `point_calculate_handle` (l.545).
fn point_calculate_handle(path: &mut [Pt], i: usize) {
    let n = path.len();
    let p = path[i];
    if p.h1 == HandleType::Free && p.h2 == HandleType::Free {
        return;
    }
    let loc = [p.x, p.y];
    let (prev_loc, next_loc) = if i == 0 {
        let nx = [path[1].x, path[1].y];
        ([2.0 * loc[0] - nx[0], 2.0 * loc[1] - nx[1]], nx)
    } else if i == n - 1 {
        let pv = [path[i - 1].x, path[i - 1].y];
        (pv, [2.0 * loc[0] - pv[0], 2.0 * loc[1] - pv[1]])
    } else {
        ([path[i - 1].x, path[i - 1].y], [path[i + 1].x, path[i + 1].y])
    };
    let dvec_a = [loc[0] - prev_loc[0], loc[1] - prev_loc[1]];
    let dvec_b = [next_loc[0] - loc[0], next_loc[1] - loc[1]];
    let mut len_a = len2(dvec_a);
    let mut len_b = len2(dvec_b);
    if len_a == 0.0 {
        len_a = 1.0;
    }
    if len_b == 0.0 {
        len_b = 1.0;
    }
    let q = &mut path[i];
    if p.h1 == HandleType::Auto || p.h2 == HandleType::Auto {
        let tvec = [dvec_b[0] / len_b + dvec_a[0] / len_a, dvec_b[1] / len_b + dvec_a[1] / len_a];
        let len = len2(tvec) * 2.5614;
        if len != 0.0 {
            if p.h1 == HandleType::Auto {
                let f = -(len_a / len);
                q.h1_loc = [loc[0] + tvec[0] * f, loc[1] + tvec[1] * f];
            }
            if p.h2 == HandleType::Auto {
                let f = len_b / len;
                q.h2_loc = [loc[0] + tvec[0] * f, loc[1] + tvec[1] * f];
            }
        }
    }
    if p.h1 == HandleType::Vector {
        let f = -1.0f32 / 3.0;
        q.h1_loc = [loc[0] + dvec_a[0] * f, loc[1] + dvec_a[1] * f];
    }
    if p.h2 == HandleType::Vector {
        let f = 1.0f32 / 3.0;
        q.h2_loc = [loc[0] + dvec_b[0] * f, loc[1] + dvec_b[1] * f];
    }
}

fn calculate_path_handles(path: &mut [Pt]) {
    for i in 0..path.len() {
        point_calculate_handle(path, i);
    }
}

/// Blender's `normalize_v2` (in place, zero below 1e-35 squared length).
fn normalize2(a: [f32; 2]) -> [f32; 2] {
    let d = a[0] * a[0] + a[1] * a[1];
    if d > 1.0e-35 {
        let f = 1.0 / d.sqrt();
        [a[0] * f, a[1] * f]
    } else {
        [0.0, 0.0]
    }
}

/// Blender's `angle_v2v2` (normalised, then `angle_normalized_v2v2`).
fn angle_v2v2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (a, b) = (normalize2(a), normalize2(b));
    if a[0] * b[0] + a[1] * b[1] >= 0.0 {
        let d = len2([a[0] - b[0], a[1] - b[1]]);
        return 2.0 * safe_asin(d / 2.0);
    }
    let d = len2([a[0] + b[0], a[1] + b[1]]);
    std::f32::consts::PI - 2.0 * safe_asin(d / 2.0)
}

fn safe_asin(x: f32) -> f32 {
    if x <= -1.0 {
        -std::f32::consts::FRAC_PI_2
    } else if x >= 1.0 {
        std::f32::consts::FRAC_PI_2
    } else {
        x.fasin()
    }
}

/// `bezt_edge_handle_angle` (l.631).
fn edge_handle_angle(path: &[Pt], i: usize) -> f32 {
    let s = [path[i].h2_loc[0] - path[i].x, path[i].h2_loc[1] - path[i].y];
    let e = [path[i + 1].x - path[i + 1].h1_loc[0], path[i + 1].y - path[i + 1].h1_loc[1]];
    angle_v2v2(s, e)
}

fn is_curved_edge(path: &[Pt], i: usize) -> bool {
    path[i].h2 != HandleType::Vector || path[i + 1].h1 != HandleType::Vector
}

/// The C library `qsort` of the Windows UCRT (median-of-three quicksort, selection sort under
/// nine elements), which Blender's `create_samples` calls with a comparator (`a > b ? 0 : 1`)
/// that is not an ordering: the result is whatever these exact steps make of it.
fn ucrt_qsort<T: Copy>(a: &mut [T], comp: &dyn Fn(&T, &T) -> i32) {
    let n = a.len();
    if n < 2 {
        return;
    }
    let shortsort = |a: &mut [T], lo: usize, mut hi: usize| {
        while hi > lo {
            let mut max = lo;
            for p in lo + 1..=hi {
                if comp(&a[p], &a[max]) > 0 {
                    max = p;
                }
            }
            a.swap(max, hi);
            hi -= 1;
        }
    };
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let (mut lo, mut hi) = (0usize, n - 1);
    loop {
        let size = hi - lo + 1;
        let mut next: Option<(usize, usize)> = None;
        if size <= 8 {
            shortsort(a, lo, hi);
        } else {
            let mut mid = lo + size / 2;
            if comp(&a[lo], &a[mid]) > 0 {
                a.swap(lo, mid);
            }
            if comp(&a[lo], &a[hi]) > 0 {
                a.swap(lo, hi);
            }
            if comp(&a[mid], &a[hi]) > 0 {
                a.swap(mid, hi);
            }
            let (mut loguy, mut higuy) = (lo as isize, hi as isize);
            let (lo_i, hi_i) = (lo as isize, hi as isize);
            let at = |a: &[T], i: isize| a[i as usize];
            loop {
                let m = mid as isize;
                if m > loguy {
                    loop {
                        loguy += 1;
                        if !(loguy < m && comp(&at(a, loguy), &at(a, m)) <= 0) {
                            break;
                        }
                    }
                }
                if m <= loguy {
                    loop {
                        loguy += 1;
                        if !(loguy <= hi_i && comp(&at(a, loguy), &at(a, m)) <= 0) {
                            break;
                        }
                    }
                }
                loop {
                    higuy -= 1;
                    if !(higuy > m && comp(&at(a, higuy), &at(a, m)) > 0) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                a.swap(loguy as usize, higuy as usize);
                if m == higuy {
                    mid = loguy as usize;
                }
            }
            let m = mid as isize;
            higuy += 1;
            if m < higuy {
                loop {
                    higuy -= 1;
                    if !(higuy > m && comp(&at(a, higuy), &at(a, m)) == 0) {
                        break;
                    }
                }
            }
            if m >= higuy {
                loop {
                    higuy -= 1;
                    if !(higuy > lo_i && comp(&at(a, higuy), &at(a, m)) == 0) {
                        break;
                    }
                }
            }
            if higuy - lo_i >= hi_i - loguy {
                if lo_i < higuy {
                    stack.push((lo, higuy as usize));
                }
                if loguy < hi_i {
                    next = Some((loguy as usize, hi));
                }
            } else {
                if loguy < hi_i {
                    stack.push((loguy as usize, hi));
                }
                if lo_i < higuy {
                    next = Some((lo, higuy as usize));
                }
            }
        }
        match next.or_else(|| stack.pop()) {
            Some((l, h)) => {
                lo = l;
                hi = h;
            }
            None => return,
        }
    }
}

/// `BKE_curve_forward_diff_bezier` for one coordinate: `it + 1` values from `q0` to `q3`.
fn forward_diff(q0: f32, q1: f32, q2: f32, q3: f32, it: usize) -> Vec<f32> {
    let mut f = it as f32;
    let rt0 = q0;
    let rt1 = 3.0 * (q1 - q0) / f;
    f *= f;
    let rt2 = 3.0 * (q0 - 2.0 * q1 + q2) / f;
    f *= it as f32;
    let rt3 = (q3 - q0 + 3.0 * (q1 - q2)) / f;
    let (mut a, mut b, mut c) = (rt0, rt1 + rt2 + rt3, 2.0 * rt2 + 6.0 * rt3);
    let d = 6.0 * rt3;
    let mut out = Vec::with_capacity(it + 1);
    for _ in 0..=it {
        out.push(a);
        a += b;
        b += c;
        c += d;
    }
    out
}

/// `create_samples` (l.679): `n_segments + 1` entries (the last as the forward differencing of
/// the last sampled edge ends it).
fn create_samples(path: &mut [Pt], n_segments: usize, sample_straight_edges: bool) -> Vec<(f32, f32)> {
    let totedges = path.len() - 1;
    calculate_path_handles(path);
    let mut curve_sorted: Vec<(usize, f32)> = (0..totedges).map(|i| (i, edge_handle_angle(path, i))).collect();
    ucrt_qsort(&mut curve_sorted, &|a: &(usize, f32), b: &(usize, f32)| if a.1 > b.1 { 0 } else { 1 });
    let mut n_samples = vec![0usize; totedges];
    let n_left;
    if n_segments >= totedges {
        if sample_straight_edges {
            let n_common = n_segments / totedges;
            n_left = n_segments % totedges;
            if n_common > 0 {
                n_samples.iter_mut().for_each(|s| *s = n_common);
            }
        } else {
            let mut n_curved = (0..totedges).filter(|&i| is_curved_edge(path, i)).count();
            if n_curved == 0 {
                n_curved = totedges;
            }
            let left = n_segments - (totedges - n_curved);
            let n_common = left / n_curved;
            if n_common > 0 {
                for (i, s) in n_samples.iter_mut().enumerate() {
                    if is_curved_edge(path, i) || n_curved == totedges {
                        *s += n_common;
                    } else {
                        *s = 1;
                    }
                }
            }
            n_left = left - n_common * n_curved;
        }
    } else {
        n_left = n_segments;
    }
    for c in curve_sorted.iter().take(n_left) {
        n_samples[c.0] += 1;
    }
    let mut out = vec![(0.0f32, 0.0f32); n_segments + 1];
    let mut i_sample = 0usize;
    for i in 0..totedges {
        let ns = n_samples[i];
        if ns > 0 {
            let xs = forward_diff(path[i].x, path[i].h2_loc[0], path[i + 1].h1_loc[0], path[i + 1].x, ns);
            let ys = forward_diff(path[i].y, path[i].h2_loc[1], path[i + 1].h1_loc[1], path[i + 1].y, ns);
            for a in 0..=ns {
                if let Some(o) = out.get_mut(i_sample + a) {
                    *o = (xs[a], ys[a]);
                }
            }
        }
        i_sample += ns;
    }
    out
}

/// `curveprofile_make_table` (l.925): 16 samples per path edge, ending at (0, 1).
fn make_table(path: &mut [Pt]) -> Vec<(f32, f32)> {
    let n = ((path.len() - 1) * 16 + 1).clamp(1, PROF_TABLE_MAX);
    let mut t = if n > 1 { create_samples(path, n - 1, false) } else { vec![(0.0, 0.0)] };
    t.truncate(n);
    t[n - 1] = (0.0, 1.0);
    t
}

/// `create_samples_even_spacing` (l.871).
fn even_spacing(table: &[(f32, f32)], n_segments: usize) -> Vec<(f32, f32)> {
    let d = |i: usize| {
        let (a, b) = (table[i], table[i + 1]);
        len2([a.0 - b.0, a.1 - b.1])
    };
    let mut total = 0.0f32;
    for i in 0..table.len() - 1 {
        total += d(i);
    }
    let segment_length = total / n_segments as f32;
    let mut out = vec![(0.0f32, 0.0f32); n_segments + 1];
    out[0] = table[0];
    let mut dist_next = d(0);
    let mut dist_prev = 0.0f32;
    let mut i_table = 0usize;
    let mut left = segment_length;
    for o in out.iter_mut().take(n_segments).skip(1) {
        while dist_next < left && i_table + 2 < table.len() {
            left -= dist_next;
            i_table += 1;
            dist_next = d(i_table);
            dist_prev = 0.0;
        }
        let factor = (dist_prev + left) / (dist_prev + dist_next);
        let interp = |target: f32, origin: f32| (factor * target) + (1.0 - factor) * origin;
        *o = (interp(table[i_table + 1].0, table[i_table].0), interp(table[i_table + 1].1, table[i_table].1));
        dist_next -= left;
        dist_prev += left;
        left = segment_length;
    }
    out[n_segments] = (0.0, 1.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn samples_match_blender() {
        // Blender 5.1 `CurveProfile.segments` (handover data cp/bl_seg.json).
        let p = CustomProfile::preset(ProfilePreset::CorniceMolding, ProfileSampling::Curves);
        let s = p.segments(3);
        assert!(close(s[0], (1.0, 0.125)) && close(s[1], (0.92, 0.16)) && close(s[2], (0.582, 0.522)), "{s:?}");
        let p = CustomProfile::preset(ProfilePreset::CrownMolding, ProfileSampling::Curves);
        let s = p.segments(3);
        assert!(close(s[0], (0.975, 0.5)) && close(s[1], (0.85, 0.75)) && close(s[2], (0.75, 0.875)), "{s:?}");
        use HandleType::{Auto as A, Vector as V};
        let hand = vec![ProfilePoint::new(1.0, 0.0, V), ProfilePoint::new(0.9, 0.35, A), ProfilePoint::new(0.55, 0.45, V), ProfilePoint::new(0.3, 0.8, A), ProfilePoint::new(0.0, 1.0, A)];
        let p = CustomProfile::points(hand.clone(), ProfileSampling::Curves).expect("valid");
        let s = p.segments(6);
        let want = [(1.0, 0.0), (0.9752, 0.1811), (0.9, 0.35), (0.7311, 0.4252), (0.55, 0.45), (0.3, 0.8)];
        for (g, w) in s.iter().zip(want) {
            assert!((g.0 - w.0).abs() < 1e-4 && (g.1 - w.1).abs() < 1e-4, "{s:?}");
        }
        let p = CustomProfile::points(hand, ProfileSampling::EvenLengths).expect("valid");
        let s = p.segments(6);
        let want = [(1.0, 0.0), (0.9594, 0.2522), (0.7782, 0.4164), (0.5357, 0.4705), (0.3978, 0.6861), (0.2188, 0.8673)];
        for (g, w) in s.iter().zip(want) {
            assert!((g.0 - w.0).abs() < 1e-4 && (g.1 - w.1).abs() < 1e-4, "{s:?}");
        }
    }

    #[test]
    fn the_sort_is_the_ucrt_one() {
        // The order Windows' qsort gives with Blender's comparator (checked with ucrtbase.dll).
        let mut a: Vec<(usize, f32)> = vec![(0, 0.0), (1, 0.0), (2, 0.0), (3, 0.351_128_55), (4, 0.697_567_4), (5, 0.598_231_5), (6, 0.222_754_24), (7, 0.176_153_6), (8, 0.147_118_31), (9, 0.0)];
        ucrt_qsort(&mut a, &|a: &(usize, f32), b: &(usize, f32)| if a.1 > b.1 { 0 } else { 1 });
        assert_eq!(a.iter().map(|x| x.0).collect::<Vec<_>>(), vec![5, 8, 7, 3, 4, 9, 6, 2, 1, 0]);
    }

    #[test]
    fn bad_ends_are_refused() {
        let p = vec![ProfilePoint::new(0.9, 0.0, HandleType::Auto), ProfilePoint::new(0.0, 1.0, HandleType::Auto)];
        assert!(CustomProfile::points(p, ProfileSampling::Curves).is_err());
    }
}
