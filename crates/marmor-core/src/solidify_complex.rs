//! Blender's Solidify modifier, Complex mode (`MOD_solidify_nonmanifold`), ported from Blender
//! 5.1 with all its options: Thickness Mode (Fixed, Even, Constraints), Boundary (None, Round,
//! Flat), Merge Threshold, the vertex group with its Factor, Invert and Flat Faces, Thickness
//! Clamp with Angle Clamp, Fill Rim, Only Rim, Flip, Material Offset (shell and rim), Bevel
//! Convex, the Shell / Rim vertex groups, and the part's own creases and bevel weights (edge and
//! vertex), which Blender carries onto the new edges.
//!
//! Complex mode works on non-manifold input: around every edge the faces are sorted by angle
//! and each face side gets its own copy, so a fin (three faces on one edge), two boxes sharing an
//! edge, a Mobius strip or a bow tie (two faces sharing one vertex) become closed solids. Around
//! each vertex the edges are gathered into groups (one per side of the surface); each group
//! becomes one new vertex, placed from the planes of its faces (Constraints), their angle-weighted
//! normals (Even) or plain average (Fixed).
//!
//! The port follows Blender's code step by step, in `f32` as Blender computes, over Blender's
//! own edge order (`mesh_calc_edges`: face by face, each face's closing edge first), so the new
//! vertices come out in Blender's order at Blender's positions. Blender's quirks are kept (they
//! decide the result): the material consensus of a boundary fan that starts from the groups of
//! an earlier fan, the raw (unmerged) neighbour positions in the boundary fix, MSVC's `qsort`
//! order for faces at the same angle.
//!
//! Crease Inner / Outer / Rim, Even Thickness and High Quality Normals are Simple-mode options:
//! Blender's Complex mode has none of them.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::solidify_simple::{SolidifyExtras, SolidifyOpts};
use smallvec::SmallVec;
use std::collections::HashMap;

/// How Complex mode sets the thickness at a vertex (Blender's Thickness Mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThicknessMode {
    /// Average of the face normals.
    Fixed,
    /// Face normals weighted by the corner angle, scaled to keep the thickness.
    Even,
    /// The point at the given distance from every face plane (least squares past three).
    #[default]
    Constraints,
}

impl ThicknessMode {
    pub const NAMES: &'static str = "\"fixed\", \"even\" or \"constraints\"";

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "fixed" => Some(Self::Fixed),
            "even" => Some(Self::Even),
            "constraints" => Some(Self::Constraints),
            _ => None,
        }
    }
}

/// How Complex mode shapes the open edges (Blender's Boundary).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoundaryMode {
    /// No fix: boundary vertices move like the others.
    #[default]
    None,
    /// Rounded rim: the boundary vertices stay in the plane between the edge's face normals.
    Round,
    /// Flat rim: the boundary vertices stay in the plane of the two boundary edges.
    Flat,
}

impl BoundaryMode {
    pub const NAMES: &'static str = "\"none\", \"round\" or \"flat\"";

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "round" => Some(Self::Round),
            "flat" => Some(Self::Flat),
            _ => None,
        }
    }
}

/// The Complex-mode options of [`solidify_complex`] (the shared ones are in [`SolidifyOpts`]).
#[derive(Debug, Clone)]
pub struct ComplexOpts {
    pub thickness_mode: ThicknessMode,
    pub boundary: BoundaryMode,
    /// Flat Faces (needs `weights`): each face takes the smallest weight of its vertices.
    pub flat_faces: bool,
    /// Merge Threshold: edges at most this long are collapsed first (Blender's default 1e-4).
    pub merge_threshold: f64,
    /// Vertex group weights (0..1, already inverted when asked), one per vertex. Without them
    /// [`SolidifyOpts::vertex_factor`] is used as the weights (with factor 0).
    pub weights: Option<Vec<f64>>,
    /// The vertex group Factor: the thickness factor at weight 0.
    pub vgroup_factor: f64,
}

impl Default for ComplexOpts {
    fn default() -> Self {
        Self { thickness_mode: ThicknessMode::Constraints, boundary: BoundaryMode::None, flat_faces: false, merge_threshold: 1e-4, weights: None, vgroup_factor: 0.0 }
    }
}

// ---------------------------------------------------------------------------------------------
// Blender's float vector math (BLI_math_vector)
// ---------------------------------------------------------------------------------------------

type F3 = [f32; 3];

fn sub(a: F3, b: F3) -> F3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: F3, b: F3) -> F3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn mul(a: F3, f: f32) -> F3 {
    [a[0] * f, a[1] * f, a[2] * f]
}

fn neg(a: F3) -> F3 {
    [-a[0], -a[1], -a[2]]
}

fn dot(a: F3, b: F3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: F3, b: F3) -> F3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len(a: F3) -> f32 {
    dot(a, a).sqrt()
}

/// `normalize_v3`: returns the old length (0 and a zero vector when tiny).
fn normalize(a: &mut F3) -> f32 {
    let d = dot(*a, *a);
    if d > 1.0e-35 {
        let d = d.sqrt();
        *a = mul(*a, 1.0 / d);
        d
    } else {
        *a = [0.0; 3];
        0.0
    }
}

fn safe_asin(a: f32) -> f32 {
    if a <= -1.0 {
        -std::f32::consts::FRAC_PI_2
    } else if a >= 1.0 {
        std::f32::consts::FRAC_PI_2
    } else {
        a.fasin()
    }
}

/// `angle_normalized_v3v3`.
fn angle_normalized(a: F3, b: F3) -> f32 {
    if dot(a, b) >= 0.0 {
        2.0 * safe_asin(len(sub(a, b)) / 2.0)
    } else {
        std::f32::consts::PI - 2.0 * safe_asin(len(add(a, b)) / 2.0)
    }
}

/// `angle_v3v3v3`: the angle at `b`.
fn angle3(a: F3, b: F3, c: F3) -> f32 {
    let mut v1 = sub(b, a);
    let mut v2 = sub(b, c);
    normalize(&mut v1);
    normalize(&mut v2);
    angle_normalized(v1, v2)
}

/// The file's `project_v3_v3`: removes the `a` component from `r`, returns it.
fn project(r: &mut F3, a: F3) -> f32 {
    let d = dot(*r, a);
    r[0] -= a[0] * d;
    r[1] -= a[1] * d;
    r[2] -= a[2] * d;
    d
}

/// The file's `angle_signed_on_axis_normalized_v3v3_v3`.
fn angle_signed_on_axis(n: F3, ref_n: F3, axis: F3) -> f32 {
    let d = dot(n, ref_n).clamp(-1.0, 1.0);
    let mut angle = d.facos();
    if dot(cross(n, ref_n), axis) >= 0.0 {
        angle = (2.0 * std::f64::consts::PI - f64::from(angle)) as f32;
    }
    angle
}

fn clamp_nonzero(value: f32, epsilon: f32) -> f32 {
    if value < 0.0 {
        value.fmin(-epsilon)
    } else {
        value.fmax(epsilon)
    }
}

/// `invert_m3` (adjoint over determinant; unchanged adjoint when singular).
fn invert_m3(m: &mut [[f32; 3]; 3]) {
    let [[m00, m01, m02], [m10, m11, m12], [m20, m21, m22]] = *m;
    let mut r = [
        [m11 * m22 - m12 * m21, -m01 * m22 + m02 * m21, m01 * m12 - m02 * m11],
        [-m10 * m22 + m12 * m20, m00 * m22 - m02 * m20, -m00 * m12 + m02 * m10],
        [m10 * m21 - m11 * m20, -m00 * m21 + m01 * m20, m00 * m11 - m01 * m10],
    ];
    let det = m00 * (m11 * m22 - m12 * m21) - m10 * (m01 * m22 - m02 * m21) + m20 * (m01 * m12 - m02 * m11);
    if det != 0.0 {
        let inv = 1.0 / det;
        for row in &mut r {
            for x in row.iter_mut() {
                *x *= inv;
            }
        }
    }
    *m = r;
}

/// `mul_v3_m3v3` (column-major `m[col][row]`).
fn mul_m3_v3(m: &[[f32; 3]; 3], a: F3) -> F3 {
    [
        m[0][0] * a[0] + m[1][0] * a[1] + m[2][0] * a[2],
        m[0][1] * a[0] + m[1][1] * a[1] + m[2][1] * a[2],
        m[0][2] * a[0] + m[1][2] * a[1] + m[2][2] * a[2],
    ]
}

/// MSVC's `qsort` on up to 8 elements (`shortsort`: the largest goes last, the first of equal
/// keys moving to the back); a stable sort past that.
fn msvc_qsort<T: Copy>(v: &mut [T], key: impl Fn(&T) -> f32) {
    let cmp = |a: &T, b: &T| -> i32 {
        let (x, y) = (key(a), key(b));
        i32::from(x > y) - i32::from(x < y)
    };
    if v.len() <= 8 {
        let mut hi = v.len();
        while hi > 1 {
            let mut max = 0;
            for p in 1..hi {
                if cmp(&v[p], &v[max]) > 0 {
                    max = p;
                }
            }
            v.swap(max, hi - 1);
            hi -= 1;
        }
    } else {
        v.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
    }
}

// ---------------------------------------------------------------------------------------------
// The modifier's data (MOD_solidify_nonmanifold.cc)
// ---------------------------------------------------------------------------------------------

const EMPTY: u32 = u32::MAX;
const FLT_EPSILON: f32 = f32::EPSILON;

/// One side of an original face (`NewFaceRef`): index `2 * face + reversed`.
struct FaceSide {
    face: usize,
    reversed: bool,
    link_edges: Vec<Option<usize>>,
}

/// The faces around an original edge (`OldEdgeFaceRef`), shared by edges merged together.
struct AdjFaces {
    faces: Vec<u32>,
    reversed: Vec<bool>,
    used: u32,
}

/// A new edge between two face sides around an original edge (`NewEdgeRef`).
struct NewEdge {
    old_edge: usize,
    faces: [Option<usize>; 2],
    /// The edge groups at the edge's two original vertices: (vertex, group index).
    link: [Option<(usize, usize)>; 2],
    angle: f32,
    new_edge: u32,
}

/// The edges around a vertex on one side of the surface (`EdgeGroup`); one new vertex each.
#[derive(Clone, Default)]
struct EdgeGroup {
    valid: bool,
    edges: Vec<usize>,
    open_face_edge: u32,
    is_orig_closed: bool,
    is_even_split: bool,
    split: u32,
    is_singularity: bool,
    topo_group: u32,
    co: F3,
    new_vert: u32,
}

impl EdgeGroup {
    fn new(edges: Vec<usize>, is_orig_closed: bool, is_even_split: bool, split: u32, topo_group: u32) -> Self {
        Self { valid: true, edges, open_face_edge: EMPTY, is_orig_closed, is_even_split, split, is_singularity: false, topo_group, co: [0.0; 3], new_vert: EMPTY }
    }
}

/// `memmove` within a vertex's edge group array (grown when Blender would write past it).
fn group_memmove(gs: &mut Vec<EdgeGroup>, dst: usize, src: usize, count: usize) {
    if count == 0 {
        return;
    }
    let tmp: Vec<EdgeGroup> = (src..src + count).map(|i| gs.get(i).cloned().unwrap_or_default()).collect();
    if gs.len() < dst + count + 1 {
        gs.resize(dst + count + 1, EdgeGroup::default());
    }
    for (k, g) in tmp.into_iter().enumerate() {
        gs[dst + k] = g;
    }
}

/// The edge group a new edge links to at one end.
fn group_of(vgroups: &[Option<Vec<EdgeGroup>>], l: Option<(usize, usize)>) -> Result<&EdgeGroup, String> {
    let (v, gi) = l.ok_or("solidify: internal error (edge without a vertex group)")?;
    vgroups[v].as_ref().and_then(|gs| gs.get(gi)).ok_or_else(|| "solidify: internal error (vertex group)".to_string())
}

fn is_valid(gs: &[EdgeGroup], i: usize) -> bool {
    gs.get(i).is_some_and(|g| g.valid)
}

/// Blender's edges of `mesh` as `mesh_calc_edges` makes them for a mesh built face by face
/// (`from_pydata`): in order of first use, each face's closing edge first, as (low, high). Also
/// the edge of every corner (from the corner's vertex to the next).
fn blender_edges(mesh: &PolyMesh) -> (Vec<[usize; 2]>, Vec<usize>) {
    let mut map: HashMap<(usize, usize), usize> = HashMap::new();
    let mut edges = Vec::new();
    for f in &mesh.faces {
        let k = f.verts.len();
        for c in 0..k {
            let key = edge_key(f.verts[(c + k - 1) % k], f.verts[c]);
            map.entry(key).or_insert_with(|| {
                edges.push([key.0, key.1]);
                edges.len() - 1
            });
        }
    }
    let mut ce = Vec::new();
    for f in &mesh.faces {
        let k = f.verts.len();
        for c in 0..k {
            ce.push(map[&edge_key(f.verts[c], f.verts[(c + 1) % k])]);
        }
    }
    (edges, ce)
}

/// Blender's Solidify (Complex). Returns the solidified part and the creases, bevel weights and
/// vertex groups to write after the attribute carry ([`SolidifyExtras::apply`]).
///
/// Uses from `o`: thickness, offset, rim, rim_only (implies rim), flip, clamp, angle_clamp,
/// vertex_factor (see [`ComplexOpts::weights`]), the material offsets, bevel_convex and the
/// shell / rim vertex groups.
pub fn solidify_complex(mesh: &PolyMesh, o: &SolidifyOpts, c: &ComplexOpts, op_id: u32) -> Result<(PolyMesh, SolidifyExtras), String> {
    if !o.thickness.is_finite() || o.thickness.abs() < 1e-12 {
        return Err("solidify: thickness must be non-zero".into());
    }
    if !(-1.0..=1.0).contains(&o.offset) {
        return Err("solidify: offset must be between -1 and 1".into());
    }
    if !o.clamp.is_finite() || !(0.0..=100.0).contains(&o.clamp) {
        return Err("solidify: clamp must be between 0 and 100".into());
    }
    if !(-1.0..=1.0).contains(&o.bevel_convex) {
        return Err("solidify: bevel_convex must be between -1 and 1".into());
    }
    if !(0.0..=1.0).contains(&c.merge_threshold) {
        return Err("solidify: merge_threshold must be between 0 and 1".into());
    }
    if !(0.0..=1.0).contains(&c.vgroup_factor) {
        return Err("solidify: vgroup_factor must be between 0 and 1".into());
    }
    let nv = mesh.verts.len();
    let nf = mesh.faces.len();
    if nf == 0 {
        return Err("solidify: empty mesh".into());
    }
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        if k < 3 || f.verts.iter().any(|&v| v >= nv) || (0..k).any(|i| f.verts[i] == f.verts[(i + 1) % k]) {
            return Err(format!("solidify: face {fi} is degenerate (fewer than 3 corners or a repeated vertex)"));
        }
    }
    let weights: Option<Vec<f32>> = match (&c.weights, &o.vertex_factor) {
        (Some(w), _) | (None, Some(w)) => {
            if w.len() != nv {
                return Err("solidify: one vertex group weight per vertex".into());
            }
            Some(w.iter().map(|&x| x as f32).collect())
        }
        _ => None,
    };
    let (vg_fac, vg_fac_inv) = if c.weights.is_some() {
        let f = c.vgroup_factor as f32;
        (f, 1.0 - f)
    } else {
        (0.0, 1.0)
    };
    let thickness_mode = c.thickness_mode;
    let boundary_mode = c.boundary;

    // Faces as Blender's offsets / corner verts / corner edges.
    let mut fstart = Vec::with_capacity(nf + 1);
    let mut cv: Vec<usize> = Vec::new();
    for f in &mesh.faces {
        fstart.push(cv.len());
        cv.extend_from_slice(&f.verts);
    }
    fstart.push(cv.len());
    let fsize = |f: usize| fstart[f + 1] - fstart[f];
    let (edges, ce) = blender_edges(mesh);
    let ne = edges.len();
    let mat_of = |f: usize| i32::from(mesh.faces[f].mat_id);

    // Settings.
    let thick = o.thickness as f32;
    let offset_fac = o.offset as f32;
    let mat_nrs: i32 = if mesh.materials.len() > 1 { mesh.materials.len() as i32 } else { 1 };
    let mat_nr_max = mat_nrs - 1;
    let mat_ofs = if mat_nrs > 1 { o.material_offset } else { 0 };
    let mat_ofs_rim = if mat_nrs > 1 { o.material_offset_rim } else { 0 };
    let ofs_front = (offset_fac + 1.0) * 0.5 * thick;
    let ofs_back = ofs_front - thick * offset_fac;
    let ofs_front_clamped = clamp_nonzero(ofs_front, 1e-5);
    let ofs_back_clamped = clamp_nonzero(ofs_back, 1e-5);
    let clamp_offset = thick.abs() * o.clamp as f32;
    let do_angle_clamp = o.angle_clamp;
    let do_flip = o.flip == (thick > 0.0);
    let do_rim = o.rim || o.rim_only;
    let do_shell = !(do_rim && o.rim_only);
    let do_clamp = o.clamp != 0.0;
    let bevel_convex = o.bevel_convex as f32;
    let do_flat_faces = weights.is_some() && c.flat_faces;
    let constraints = thickness_mode == ThicknessMode::Constraints;

    // The part's own creases and bevel weights.
    use crate::attributes as at;
    let blender_edge_layer = |name: &str| -> Option<Vec<f32>> {
        let vals = at::edge_values(mesh, name)?;
        Some(edges.iter().map(|e| vals.get(&(e[0], e[1])).copied().unwrap_or(0.0) as f32).collect())
    };
    let point_layer = |name: &str| -> Option<Vec<f32>> { at::point_weights(mesh, name).map(|w| w.into_iter().map(|x| x as f32).collect()) };
    let orig_edge_crease = blender_edge_layer(at::CREASE_EDGE);
    let orig_edge_bweight = blender_edge_layer(at::BEVEL_WEIGHT_EDGE);
    let vertex_crease = point_layer(at::CREASE_VERT);
    let orig_vert_bweight = point_layer(at::BEVEL_WEIGHT_VERT);

    let pos: Vec<F3> = mesh.verts.iter().map(|v| [v.x as f32, v.y as f32, v.z as f32]).collect();

    // Face normals (`face_normals_true`: Newell's method).
    let mut face_nors: Vec<F3> = (0..nf)
        .map(|f| {
            let s = &cv[fstart[f]..fstart[f + 1]];
            let mut n = [0.0f32; 3];
            let mut prev = pos[s[s.len() - 1]];
            for &v in s {
                let cur = pos[v];
                n[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
                n[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
                n[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
                prev = cur;
            }
            if normalize(&mut n) == 0.0 {
                n[2] = 1.0;
            }
            n
        })
        .collect();
    let mut null_faces = vec![false; nf];
    let mut face_sides: Vec<FaceSide> = Vec::with_capacity(2 * nf);
    for i in 0..nf {
        if dot(face_nors[i], face_nors[i]) < 0.5 {
            let e = edges[ce[fstart[i]]];
            let d = sub(pos[e[1]], pos[e[0]]);
            if d[2].abs() < d[1].abs() {
                face_nors[i][2] = 1.0;
            } else {
                face_nors[i][1] = 1.0;
            }
            null_faces[i] = constraints;
        }
        for reversed in [false, true] {
            face_sides.push(FaceSide { face: i, reversed, link_edges: vec![None; fsize(i)] });
        }
    }

    let mut edge_adj_faces_len = vec![0u32; ne];
    for &e in &ce {
        edge_adj_faces_len[e] += 1;
    }
    let mut orig_edge_data: Vec<Option<usize>> = vec![None; ne];
    let mut edge_lists: Vec<Vec<usize>> = Vec::new();
    let mut nedges: Vec<NewEdge> = Vec::new();
    let mut orig_edge_lengths = vec![0.0f32; ne];
    let mut vm: Vec<usize> = (0..nv).collect();
    let mut co = pos;
    let mut has_singularities = false;
    let mut vert_adj: Vec<Option<(Vec<u32>, u32)>> = vec![None; nv];

    // Edge to adjacent faces.
    let mut adjs: Vec<AdjFaces> = Vec::new();
    let mut edge_adj: Vec<Option<usize>> = vec![None; ne];
    for f in 0..nf {
        for corner in fstart[f]..fstart[f + 1] {
            let vert = cv[corner];
            let e = ce[corner];
            let reversed = edges[e][1] != vert;
            match edge_adj[e] {
                None => {
                    let n = edge_adj_faces_len[e] as usize;
                    let mut faces = vec![EMPTY; n];
                    faces[0] = f as u32;
                    let mut rev = vec![false; n];
                    rev[0] = reversed;
                    adjs.push(AdjFaces { faces, reversed: rev, used: 1 });
                    edge_adj[e] = Some(adjs.len() - 1);
                }
                Some(a) => {
                    let r = &mut adjs[a];
                    for k in 1..r.faces.len() {
                        if r.faces[k] == EMPTY {
                            r.faces[k] = f as u32;
                            r.reversed[k] = reversed;
                            break;
                        }
                    }
                }
            }
        }
    }

    // Edge lengths, merging of short edges.
    let mut vert_adj_len = vec![0u32; nv];
    {
        let mt = c.merge_threshold as f32;
        let merge_tolerance_sqr = mt * mt;
        let mut combined = vec![0u32; nv];
        for i in 0..ne {
            if edge_adj_faces_len[i] == 0 {
                continue;
            }
            let (mut v1, mut v2) = (vm[edges[i][0]], vm[edges[i][1]]);
            if v1 == v2 {
                continue;
            }
            if v2 < v1 {
                std::mem::swap(&mut v1, &mut v2);
            }
            let mut edgedir = sub(co[v2], co[v1]);
            orig_edge_lengths[i] = dot(edgedir, edgedir);
            if orig_edge_lengths[i] <= merge_tolerance_sqr {
                let is = |x: usize| x == v1 || x == v2;
                let mut can_merge = true;
                let mut k = 0;
                while k < ne && can_merge {
                    if k != i && edge_adj_faces_len[k] > 0 && is(vm[edges[k][0]]) != is(vm[edges[k][1]]) {
                        let a = edge_adj[k].ok_or("solidify: internal error (edge without faces)")?;
                        let mut j = 0;
                        while j < adjs[a].faces.len() && can_merge {
                            let face = adjs[a].faces[j] as usize;
                            let (s, n) = (fstart[face], fsize(face));
                            let mut changes = 0u32;
                            let mut multiple = false;
                            let mut unique_other = usize::MAX;
                            let mut cur = n - 1;
                            let mut next = 0;
                            while next < n && changes <= 2 {
                                let cur_v = vm[cv[s + cur]];
                                let next_v = vm[cv[s + next]];
                                changes += u32::from(is(cur_v) != is(next_v));
                                if !is(cur_v) {
                                    if unique_other == usize::MAX {
                                        unique_other = cur_v;
                                    } else if unique_other != cur_v {
                                        multiple = true;
                                    }
                                }
                                cur = next;
                                next += 1;
                            }
                            can_merge = can_merge && changes <= 2 && !(changes == 2 && !multiple);
                            j += 1;
                        }
                    }
                    k += 1;
                }
                if !can_merge {
                    orig_edge_lengths[i] = 0.0;
                    vert_adj_len[v1] += 1;
                    vert_adj_len[v2] += 1;
                    continue;
                }
                edgedir = mul(edgedir, (combined[v2] + 1) as f32 / (combined[v1] + combined[v2] + 2) as f32);
                co[v1] = add(co[v1], edgedir);
                for x in vm.iter_mut().skip(v2) {
                    if *x == v2 {
                        *x = v1;
                    }
                }
                vert_adj_len[v1] += vert_adj_len[v2];
                vert_adj_len[v2] = 0;
                combined[v1] += combined[v2] + 1;
                edge_adj_faces_len[i] = 0;
                edge_adj[i] = None;
            } else {
                orig_edge_lengths[i] = orig_edge_lengths[i].sqrt();
                vert_adj_len[v1] += 1;
                vert_adj_len[v2] += 1;
            }
        }
        // Edges collapsed by the merge lose their faces.
        for i in 0..ne {
            if vm[edges[i][0]] == vm[edges[i][1]] && edge_adj[i].is_some() {
                edge_adj_faces_len[i] = 0;
                edge_adj[i] = None;
            }
        }
    }

    // Vertex to adjacent edges; merged duplicate edges share their faces.
    {
        let mut i = 0;
        while i < ne {
            if edge_adj_faces_len[i] > 0 {
                let vs = [vm[edges[i][0]], vm[edges[i][1]]];
                let mut invalid = 0usize;
                let mut invalid_rev = false;
                for j in 0..2 {
                    let vert = vs[j];
                    let n = vert_adj_len[vert] as usize;
                    if n == 0 {
                        continue;
                    }
                    let mut drop_first = false;
                    match &mut vert_adj[vert] {
                        None => {
                            let mut e = vec![EMPTY; n];
                            e[0] = i as u32;
                            vert_adj[vert] = Some((e, 1));
                        }
                        Some((e, elen)) => {
                            let mut k = 0;
                            while k < n && k <= *elen as usize {
                                let edge = e[k];
                                if edge == EMPTY || k == *elen as usize {
                                    e[k] = i as u32;
                                    *elen += 1;
                                    break;
                                }
                                let ed = edges[edge as usize];
                                if vm[ed[0]] == vs[1 - j] {
                                    invalid = edge as usize + 1;
                                    invalid_rev = j == 0;
                                    break;
                                }
                                if vm[ed[1]] == vs[1 - j] {
                                    invalid = edge as usize + 1;
                                    invalid_rev = j == 1;
                                    break;
                                }
                                k += 1;
                            }
                            drop_first = invalid != 0 && j == 1;
                        }
                    }
                    if invalid != 0 {
                        if drop_first {
                            if let Some((_, l)) = &mut vert_adj[vs[0]] {
                                *l -= 1;
                            }
                        }
                        break;
                    }
                }
                if invalid != 0 {
                    // Remove zero faces in the shape of an edge: merge the two edges' faces.
                    let first = invalid - 1;
                    let (ia, ib) = match (edge_adj[first], edge_adj[i]) {
                        (Some(a), Some(b)) if a != b => (a, b),
                        _ => return Err("solidify: internal error (merged edges)".into()),
                    };
                    let mut af = adjs[ia].faces.clone();
                    let mut bf = adjs[ib].faces.clone();
                    for a in &mut af {
                        for b in &mut bf {
                            if *a == *b && *a != EMPTY {
                                *a = EMPTY;
                                *b = EMPTY;
                            }
                        }
                    }
                    let mut faces = Vec::new();
                    let mut rev = Vec::new();
                    for (&f, &r) in af.iter().zip(&adjs[ia].reversed) {
                        if f != EMPTY {
                            faces.push(f);
                            rev.push(r);
                        }
                    }
                    for (&f, &r) in bf.iter().zip(&adjs[ib].reversed) {
                        if f != EMPTY {
                            faces.push(f);
                            rev.push(invalid_rev != r);
                        }
                    }
                    edge_adj_faces_len[i] = 0;
                    edge_adj_faces_len[first] = faces.len() as u32;
                    adjs[ia].faces = faces;
                    adjs[ia].reversed = rev;
                    adjs[ia].used += adjs[ib].used;
                    edge_adj[i] = Some(ia);
                }
            }
            i += 1;
        }
    }

    // Filter duplicate faces (the same vertices around one edge).
    for i in 0..ne {
        if edge_adj_faces_len[i] == 0 {
            continue;
        }
        let Some(aid) = edge_adj[i] else { continue };
        let mut adj_len = adjs[aid].faces.len();
        if adj_len <= 1 {
            continue;
        }
        let mut j = 0;
        while j < adj_len {
            let Some(&face) = adjs[aid].faces.get(j) else { break };
            let face = face as usize;
            let (j_ls, totloop) = (fstart[face], fsize(face));
            let j_first_v = vm[cv[j_ls]];
            let mut k = j + 1;
            while k < adj_len {
                let Some(&fk) = adjs[aid].faces.get(k) else { break };
                let fk = fk as usize;
                if fsize(fk) != totloop {
                    k += 1;
                    continue;
                }
                let k_ls = fstart[fk];
                let Some(l) = (0..totloop).find(|&l| vm[cv[k_ls + l]] == j_first_v) else {
                    k += 1;
                    continue;
                };
                let reversed = adjs[aid].reversed[j] != adjs[aid].reversed[k];
                let mut has_diff = false;
                let mut n = (l + totloop) as i64;
                for m in 0..totloop {
                    if has_diff {
                        break;
                    }
                    has_diff = vm[cv[j_ls + m]] != vm[cv[k_ls + (n as usize) % totloop]];
                    n += if reversed { -1 } else { 1 };
                }
                if !has_diff {
                    // Discard face j from every edge around it.
                    for m in 0..totloop {
                        let e = ce[j_ls + m];
                        let Some(eid) = edge_adj[e] else { continue };
                        let mut face_index = j;
                        if eid != aid {
                            match adjs[eid].faces.iter().position(|&x| x as usize == face) {
                                Some(p) => face_index = p,
                                None => continue,
                            }
                        } else {
                            adj_len -= 1;
                        }
                        if face_index < adjs[eid].faces.len() {
                            adjs[eid].faces.remove(face_index);
                            adjs[eid].reversed.remove(face_index);
                        }
                        if edge_adj_faces_len[e] > 0 {
                            edge_adj_faces_len[e] -= 1;
                            if edge_adj_faces_len[e] == 0 {
                                adjs[eid].used -= 1;
                                edge_adj[e] = None;
                            }
                        } else if adjs[eid].used > 1 {
                            for n2 in 0..ne {
                                if edge_adj[n2] == Some(eid) && edge_adj_faces_len[n2] > 0 {
                                    edge_adj_faces_len[n2] -= 1;
                                    if edge_adj_faces_len[n2] == 0 {
                                        adjs[eid].used -= 1;
                                        edge_adj[n2] = None;
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    break;
                }
                k += 1;
            }
            j += 1;
        }
    }

    // New edges: the face sides around every edge, sorted by angle.
    for i in 0..ne {
        if edge_adj_faces_len[i] == 0 {
            continue;
        }
        let (v1, v2) = (vm[edges[i][0]], vm[edges[i][1]]);
        let mut edgedir;
        if orig_edge_lengths[i] > FLT_EPSILON {
            edgedir = mul(sub(co[v2], co[v1]), 1.0 / orig_edge_lengths[i]);
        } else {
            // Smart fallback: the direction from the other edges' far ends.
            let p = co[v2];
            let side_dir = |v: usize| -> F3 {
                let mut d = [0.0f32; 3];
                if let Some((list, l)) = &vert_adj[v] {
                    for &e in list.iter().take(*l as usize) {
                        if e == EMPTY {
                            continue;
                        }
                        let e = e as usize;
                        if edge_adj_faces_len[e] > 0 && e != i {
                            let other = vm[if vm[edges[e][0]] == v { edges[e][1] } else { edges[e][0] }];
                            d = add(d, sub(co[other], p));
                        }
                    }
                }
                d
            };
            edgedir = sub(side_dir(v2), side_dir(v1));
            if normalize(&mut edgedir) == 0.0 {
                edgedir = [0.0, 0.0, 1.0];
            }
        }
        let aid = edge_adj[i].ok_or("solidify: internal error (edge without faces)")?;
        let adj_len = adjs[aid].faces.len();
        // (angle, face side)
        let mut sorted: Vec<(f32, usize)> = Vec::with_capacity(adj_len.max(1));
        let new_edges_len;
        if adj_len > 1 {
            new_edges_len = adj_len;
            let mut ref_nor = [0.0f32; 3];
            for j in 0..adj_len {
                let rev = adjs[aid].reversed[j];
                let fi = adjs[aid].faces[j] as usize;
                let mut nor = if rev { neg(face_nors[fi]) } else { face_nors[fi] };
                let mut d = 1.0f32;
                if fsize(fi) > 3 {
                    d = project(&mut nor, edgedir);
                    d = if d != 0.0 { normalize(&mut nor) } else { 1.0 };
                }
                let angle = if d == 0.0 {
                    0.0
                } else if j == 0 {
                    ref_nor = nor;
                    0.0
                } else {
                    -angle_signed_on_axis(nor, ref_nor, edgedir)
                };
                sorted.push((angle, fi * 2 + usize::from(rev)));
            }
            msvc_qsort(&mut sorted, |x| x.0);
        } else {
            new_edges_len = 2;
            sorted.push((0.0, adjs[aid].faces[0] as usize * 2 + usize::from(adjs[aid].reversed[0])));
        }
        let list_id = edge_lists.len();
        edge_lists.push(Vec::with_capacity(new_edges_len));
        let ed_aid = edge_adj[i];
        for j in 0..new_edges_len {
            let (f0, f1, angle) = if adj_len > 1 {
                let next_j = if j + 1 == adj_len { 0 } else { j + 1 };
                let mut angle = sorted[next_j].0 - sorted[j].0;
                if angle < 0.0 {
                    angle = (f64::from(angle) + 2.0 * std::f64::consts::PI) as f32;
                }
                (sorted[j].1, Some(sorted[next_j].1 ^ 1), angle)
            } else {
                (if j == 0 { sorted[0].1 } else { sorted[0].1 ^ 1 }, None, 0.0)
            };
            let new_edge = if do_shell || (adj_len == 1 && do_rim) { 0 } else { EMPTY };
            let eid = nedges.len();
            nedges.push(NewEdge { old_edge: i, faces: [Some(f0), f1], link: [None, None], angle, new_edge });
            edge_lists[list_id].push(eid);
            for fs in [Some(f0), f1].into_iter().flatten() {
                let f = face_sides[fs].face;
                for l in 0..fsize(f) {
                    let e = ce[fstart[f] + l];
                    if edge_adj[e] == ed_aid {
                        if e != i && orig_edge_data[e].is_none() {
                            orig_edge_data[e] = Some(list_id);
                        }
                        face_sides[fs].link_edges[l] = Some(eid);
                        break;
                    }
                }
            }
        }
        orig_edge_data[i] = Some(list_id);
    }

    // Sorted edge groups around every vertex.
    let mut vgroups: Vec<Option<Vec<EdgeGroup>>> = vec![None; nv];
    let mut new_verts_num: u32 = 0;
    for i in 0..nv {
        let Some((adj_edges, tot)) = &vert_adj[i] else { continue };
        if *tot < 2 {
            continue;
        }
        let mut unassigned: Vec<Option<usize>> = Vec::new();
        for &e in adj_edges.iter().take(*tot as usize) {
            if e == EMPTY {
                continue;
            }
            if let Some(l) = orig_edge_data[e as usize] {
                unassigned.extend(edge_lists[l].iter().map(|&x| Some(x)));
            }
        }
        let ulen = unassigned.len();
        let mut gs: Vec<EdgeGroup> = vec![EdgeGroup::default(); ulen / 2 + 1];
        let mut eg_index: i64 = -1;
        let mut contains_long_groups = false;
        let mut topo_groups: u32 = 0;
        {
            let mut assigned = 0;
            let mut track: [Option<usize>; 2] = [None, None];
            let mut last_open_edge_track: Option<usize> = None;
            while assigned < ulen {
                let mut found: Option<usize> = None;
                let mut found_index = 0usize;
                let mut insert_at_start = false;
                if eg_index >= 0 && gs[eg_index as usize].edges.is_empty() {
                    let eg = eg_index as usize;
                    // Start the next group.
                    let mut j = 0;
                    let mut edge: Option<usize> = None;
                    while edge.is_none() && j < ulen {
                        edge = unassigned[j];
                        j += 1;
                        if let (Some(e), Some(t)) = (edge, last_open_edge_track) {
                            if nedges[e].faces[0] != Some(t) || nedges[e].faces[1].is_some() {
                                edge = None;
                            }
                        }
                    }
                    if edge.is_none() && last_open_edge_track.is_some() {
                        topo_groups += 1;
                        last_open_edge_track = None;
                        gs[eg].topo_group += 1;
                        j = 0;
                        while edge.is_none() && j < ulen {
                            edge = unassigned[j];
                            j += 1;
                        }
                    } else if last_open_edge_track.is_none() && eg_index > 0 {
                        topo_groups += 1;
                        gs[eg].topo_group += 1;
                    }
                    let e = edge.ok_or("solidify: internal error (edge groups)")?;
                    found_index = j - 1;
                    found = Some(e);
                    let ne_ = &nedges[e];
                    if last_open_edge_track.is_none() && vm[edges[ne_.old_edge][0]] == i {
                        track = [ne_.faces[0], ne_.faces[1]];
                        if ne_.faces[1].is_none() {
                            last_open_edge_track = ne_.faces[0].map(|f| f ^ 1);
                        }
                    } else {
                        track = [ne_.faces[1], ne_.faces[0]];
                    }
                } else if eg_index >= 0 {
                    let eg = eg_index as usize;
                    found_index = 0;
                    while found_index < ulen {
                        if let Some(e) = unassigned[found_index] {
                            let ne_ = &nedges[e];
                            if ne_.faces[0] == track[1] {
                                insert_at_start = false;
                                track[1] = ne_.faces[1];
                                found = Some(e);
                                if ne_.faces[1].is_none() {
                                    gs[eg].is_orig_closed = false;
                                    last_open_edge_track = ne_.faces[0].map(|f| f ^ 1);
                                }
                                break;
                            }
                            if ne_.faces[0] == track[0] {
                                insert_at_start = true;
                                track[0] = ne_.faces[1];
                                found = Some(e);
                                if ne_.faces[1].is_none() {
                                    gs[eg].is_orig_closed = false;
                                }
                                break;
                            }
                            if ne_.faces[1].is_some() {
                                if ne_.faces[1] == track[1] {
                                    insert_at_start = false;
                                    track[1] = ne_.faces[0];
                                    found = Some(e);
                                    break;
                                }
                                if ne_.faces[1] == track[0] {
                                    insert_at_start = true;
                                    track[0] = ne_.faces[0];
                                    found = Some(e);
                                    break;
                                }
                            }
                        }
                        found_index += 1;
                    }
                }
                if let Some(e) = found {
                    let eg = eg_index as usize;
                    unassigned[found_index] = None;
                    assigned += 1;
                    if insert_at_start {
                        gs[eg].edges.insert(0, e);
                    } else {
                        gs[eg].edges.push(e);
                    }
                    let last = *gs[eg].edges.last().unwrap_or(&e);
                    if nedges[last].faces[1].is_some() {
                        last_open_edge_track = None;
                    }
                    if gs[eg].edges.len() > 3 {
                        contains_long_groups = true;
                    }
                } else {
                    // First iteration, or the current group is complete.
                    eg_index += 1;
                    let eg = eg_index as usize;
                    if eg >= gs.len() {
                        gs.resize(eg + 2, EdgeGroup::default());
                    }
                    gs[eg] = EdgeGroup::new(Vec::new(), true, false, 0, topo_groups);
                    track = [None, None];
                }
            }
            eg_index += 1;
        }
        let eg_count = eg_index.max(0) as usize;

        // Split long groups that hold both sides of an edge (self intersections).
        if contains_long_groups {
            let mut splits = 0u32;
            let mut add_index = 0usize;
            for j in 0..eg_count {
                let edges_len = gs.get(j + add_index).map_or(0, |g| g.edges.len());
                if edges_len <= 3 {
                    continue;
                }
                let g = gs[j + add_index].clone();
                let mut doubles = vec![false; edges_len];
                let mut has_doubles = false;
                for k in 0..edges_len {
                    for l in k + 1..edges_len {
                        if nedges[g.edges[k]].old_edge == nedges[g.edges[l]].old_edge {
                            doubles[k] = true;
                            doubles[l] = true;
                            has_doubles = true;
                        }
                    }
                }
                if !has_doubles {
                    continue;
                }
                let prior_splits = splits;
                let prior_index = add_index;
                let mut unique_start: i64 = -1;
                let mut first_unique_end: i64 = -1;
                let mut last_split: i64 = -1;
                let mut first_split: i64 = -1;
                let mut first_even_split = false;
                let el = edges_len as i64;
                let mut real_k: i64 = 0;
                while real_k < el || (g.is_orig_closed && (real_k <= (if first_unique_end == -1 { 0 } else { first_unique_end }) + el || first_split != last_split)) {
                    let k = (real_k % el) as usize;
                    if !doubles[k] {
                        if first_unique_end != -1 && unique_start == -1 {
                            unique_start = real_k;
                        }
                    } else if first_unique_end == -1 {
                        first_unique_end = k as i64;
                    } else if unique_start != -1 {
                        let split = ((unique_start + real_k + 1) / 2) % el;
                        let is_even_split = ((unique_start + real_k) & 1) != 0;
                        if last_split != -1 {
                            // The first split overrides g (no insert).
                            if prior_splits != splits {
                                group_memmove(&mut gs, j + add_index + 1, j + add_index, eg_count - j);
                                add_index += 1;
                            }
                            let ls = last_split as usize;
                            let sp = split as usize;
                            let part: Vec<usize> = if last_split > split {
                                g.edges[ls..].iter().chain(g.edges[..sp].iter()).copied().collect()
                            } else {
                                g.edges[ls..sp].to_vec()
                            };
                            let sv = (add_index - prior_index + 1) as u32 + u32::from(!g.is_orig_closed);
                            if j + add_index >= gs.len() {
                                gs.resize(j + add_index + 2, EdgeGroup::default());
                            }
                            gs[j + add_index] = EdgeGroup::new(part, g.is_orig_closed, is_even_split, sv, g.topo_group);
                            splits += 1;
                        }
                        last_split = split;
                        if first_split == -1 {
                            first_split = split;
                            first_even_split = is_even_split;
                        }
                        unique_start = -1;
                    }
                    real_k += 1;
                }
                if first_split != -1 && !g.is_orig_closed {
                    if prior_splits != splits {
                        group_memmove(&mut gs, j + prior_index + 1, j + prior_index, eg_count + add_index - (j + prior_index));
                        group_memmove(&mut gs, j + add_index + 2, j + add_index + 1, eg_count - j);
                        add_index += 1;
                    } else {
                        group_memmove(&mut gs, j + add_index + 2, j + add_index + 1, eg_count - j - 1);
                    }
                    let fs = first_split as usize;
                    gs[j + prior_index] = EdgeGroup::new(g.edges[..fs].to_vec(), g.is_orig_closed, first_even_split, 1, g.topo_group);
                    add_index += 1;
                    splits += 1;
                    let ls = last_split as usize;
                    let sv = (add_index - prior_index + 1) as u32;
                    if j + add_index >= gs.len() {
                        gs.resize(j + add_index + 2, EdgeGroup::default());
                    }
                    gs[j + add_index] = EdgeGroup::new(g.edges[ls..].to_vec(), g.is_orig_closed, false, sv, g.topo_group);
                }
                if first_unique_end != -1 && prior_splits == splits {
                    has_singularities = true;
                    gs[j + add_index].is_singularity = true;
                }
            }
        }

        // Link the edges to their groups and number the new vertices.
        let mut gi = 0;
        while is_valid(&gs, gi) {
            for &e in &gs[gi].edges {
                let flip = usize::from(vm[edges[nedges[e].old_edge][1]] == i);
                nedges[e].link[flip] = Some((i, gi));
            }
            if do_shell || (do_rim && !gs[gi].is_orig_closed) {
                gs[gi].new_vert = new_verts_num;
                new_verts_num += 1;
            }
            gi += 1;
        }
        vgroups[i] = Some(gs);
    }

    // Vertex positions of the edge groups.
    let face_weight: Option<Vec<f32>> = if do_flat_faces {
        let w = weights.as_ref().ok_or("solidify: internal error (weights)")?;
        Some(
            (0..nf)
                .map(|f| {
                    let mut s = 1.0f32;
                    for &v in &cv[fstart[f]..fstart[f + 1]] {
                        s = w[v].fmin(s);
                    }
                    vg_fac + s * vg_fac_inv
                })
                .collect(),
        )
    } else {
        None
    };
    for i in 0..nv {
        let Some(gs) = vgroups[i].as_mut() else { continue };
        let mut gi = 0;
        while is_valid(gs, gi) {
            let g = &gs[gi];
            if g.is_singularity {
                gs[gi].co = co[i];
                gi += 1;
                continue;
            }
            let elen = g.edges.len();
            let mut nor = [0.0f32; 3];
            let mut move_nor = [0.0f32; 3];
            let mut disable_boundary_fix = boundary_mode == BoundaryMode::None || g.is_orig_closed || g.split != 0;
            let mut approximate_free_direction = false;
            let cycle = (g.is_orig_closed && g.split == 0) || g.is_even_split;
            // The faces of every other edge (each face once).
            let visit = |f: &mut dyn FnMut(&FaceSide)| {
                let mut first_edge: Option<usize> = None;
                for (k, &e) in g.edges.iter().enumerate() {
                    if k & 1 == 0 || (!cycle && k == elen - 1) {
                        for l in 0..2 {
                            if let Some(fs) = nedges[e].faces[l] {
                                let skip = first_edge.is_some_and(|fe| nedges[fe].faces[0] == Some(fs) || nedges[fe].faces[1] == Some(fs));
                                if !skip {
                                    f(&face_sides[fs]);
                                }
                            }
                        }
                        if (cycle && k == 0) || (!cycle && k + 3 >= elen) {
                            first_edge = Some(e);
                        }
                    }
                }
            };
            if constraints {
                // Planes [nx, ny, nz, ofs].
                let mut planes: Vec<[f32; 4]> = Vec::with_capacity(elen + 1);
                let mut fallback_nor = [0.0f32; 3];
                let mut fallback_ofs = 0.0f32;
                visit(&mut |face: &FaceSide| {
                    let mut ofs = if face.reversed { ofs_back_clamped } else { ofs_front_clamped };
                    if let Some(fw) = &face_weight {
                        ofs *= fw[face.face];
                    }
                    let n = mul(face_nors[face.face], if face.reversed { -1.0 } else { 1.0 });
                    if !null_faces[face.face] {
                        planes.push([n[0], n[1], n[2], ofs]);
                    } else {
                        fallback_nor = n;
                        fallback_ofs = ofs;
                    }
                });
                let p3 = |p: &[f32; 4]| -> F3 { [p[0], p[1], p[2]] };
                let mut qi = planes.len();
                if qi > 2 {
                    // The two most different normals first, then the third.
                    let mut min_p = 2.0f32;
                    let (mut min_n0, mut min_n1) = (0, 0);
                    for k in 0..qi {
                        for m in k + 1..qi {
                            let p = dot(p3(&planes[k]), p3(&planes[m]));
                            if p < min_p {
                                min_p = p;
                                min_n0 = k;
                                min_n1 = m;
                            }
                        }
                    }
                    if min_n1 != 0 {
                        planes.swap(min_n0, 0);
                        planes.swap(min_n1, 1);
                    } else {
                        planes.swap(min_n0, 1);
                    }
                    min_p = 1.0;
                    min_n1 = 2;
                    for k in 2..qi {
                        let max_p = dot(p3(&planes[0]), p3(&planes[k])).fmax(dot(p3(&planes[1]), p3(&planes[k])));
                        if max_p <= min_p {
                            min_p = max_p;
                            min_n1 = k;
                        }
                    }
                    planes.swap(min_n1, 2);
                }
                // Average near-equal planes.
                while qi > 2 {
                    let (mut best_n0, mut best_n1) = (0, 0);
                    let mut best_p = -1.0f32;
                    let mut best_ofs_diff = 0.0f32;
                    for k in 0..qi {
                        for m in k + 1..qi {
                            let p = dot(p3(&planes[m]), p3(&planes[k]));
                            let ofs_diff = (planes[m][3] - planes[k][3]).abs();
                            if p > best_p + FLT_EPSILON || (p >= best_p && ofs_diff < best_ofs_diff) {
                                best_p = p;
                                best_ofs_diff = ofs_diff;
                                best_n0 = k;
                                best_n1 = m;
                            }
                        }
                    }
                    if best_p < 0.98 {
                        break;
                    }
                    let mut s = add(p3(&planes[best_n0]), p3(&planes[best_n1]));
                    normalize(&mut s);
                    let o3 = (planes[best_n0][3] + planes[best_n1][3]) * 0.5;
                    planes[best_n0] = [s[0], s[1], s[2], o3];
                    qi -= 1;
                    planes.remove(best_n1);
                }
                let size = qi;
                let boundary_fix_threshold = 0.7f32;
                if size > 3 {
                    // Least squares.
                    let mut mat = [[0.0f32; 3]; 3];
                    for k in 0..3 {
                        for p in planes.iter().take(size) {
                            for (x, &pc) in mat[k].iter_mut().zip(p.iter()) {
                                *x += pc * p[k];
                            }
                        }
                        mat[k][k] += 5e-5;
                    }
                    invert_m3(&mut mat);
                    for p in planes.iter().take(size) {
                        nor = add(nor, mul(p3(p), p[3]));
                    }
                    nor = mul_m3_v3(&mat, nor);
                    if !disable_boundary_fix {
                        let mut greatest_angle_cos = 1.0f32;
                        for k in 0..2 {
                            for m in 2..size {
                                greatest_angle_cos = dot(p3(&planes[m]), p3(&planes[k])).fmin(greatest_angle_cos);
                            }
                        }
                        if greatest_angle_cos > boundary_fix_threshold {
                            approximate_free_direction = true;
                        } else {
                            disable_boundary_fix = true;
                        }
                    }
                } else if size > 1 {
                    let stop_explosion = 0.999f32 - offset_fac.abs() * 0.05;
                    let q = dot(p3(&planes[0]), p3(&planes[1]));
                    let mut d = 1.0 - q * q;
                    move_nor = cross(p3(&planes[0]), p3(&planes[1]));
                    normalize(&mut move_nor);
                    let (a0, a1) = if d > FLT_EPSILON * 10.0 && q < stop_explosion {
                        d = 1.0 / d;
                        ((planes[0][3] - planes[1][3] * q) * d, (planes[1][3] - planes[0][3] * q) * d)
                    } else {
                        d = 1.0 / (q.abs() + 1.0);
                        (planes[0][3] * d, planes[1][3] * d)
                    };
                    let p0 = mul(p3(&planes[0]), a0);
                    let p1 = mul(p3(&planes[1]), a1);
                    nor = add(p0, p1);
                    if size == 3 {
                        let d = dot(p3(&planes[2]), move_nor);
                        if d.abs() > 0.02 {
                            let tmp = add(nor, mul(p3(&planes[2]), -planes[2][3]));
                            let tmp = mul(move_nor, dot(p3(&planes[2]), tmp) / d);
                            nor = sub(nor, tmp);
                            if d.abs() > 1.0 - boundary_fix_threshold {
                                disable_boundary_fix = true;
                            }
                        }
                    }
                    approximate_free_direction = false;
                } else if size == 1 {
                    nor = mul(p3(&planes[0]), planes[0][3]);
                    if elen > 2 {
                        disable_boundary_fix = true;
                        approximate_free_direction = true;
                    }
                } else {
                    nor = mul(fallback_nor, fallback_ofs);
                    disable_boundary_fix = true;
                }
            } else {
                // Fixed / Even.
                let even = thickness_mode == ThicknessMode::Even;
                let mut total_angle = 0.0f32;
                let mut total_angle_back = 0.0f32;
                let mut nor_back = [0.0f32; 3];
                let mut has_back = false;
                let mut has_front = false;
                visit(&mut |face: &FaceSide| {
                    let mut angle = 1.0f32;
                    let mut ofs = if face.reversed { -ofs_back_clamped } else { ofs_front_clamped };
                    if let Some(fw) = &face_weight {
                        ofs *= fw[face.face];
                    }
                    if even {
                        let (s, n) = (fstart[face.face], fsize(face.face));
                        let mut corner_next = s;
                        let mut corner = s + n - 1;
                        let mut corner_prev = corner - 1;
                        let mut m = 0;
                        while m < n && vm[cv[corner]] != i {
                            corner_prev = corner;
                            corner = corner_next;
                            m += 1;
                            corner_next += 1;
                        }
                        angle = angle3(co[vm[cv[corner_prev]]], co[i], co[vm[cv[corner_next]]]);
                        if face.reversed {
                            total_angle_back += angle * ofs * ofs;
                        } else {
                            total_angle += angle * ofs * ofs;
                        }
                    } else if face.reversed {
                        total_angle_back += 1.0;
                    } else {
                        total_angle += 1.0;
                    }
                    let fnor = mul(face_nors[face.face], angle * ofs);
                    if face.reversed {
                        nor_back = add(nor_back, fnor);
                        has_back = true;
                    } else {
                        nor = add(nor, fnor);
                        has_front = true;
                    }
                });
                if even {
                    if has_front {
                        let l2 = dot(nor, nor);
                        if l2 > FLT_EPSILON {
                            nor = mul(nor, total_angle / l2);
                        }
                    }
                    if has_back {
                        let l2 = dot(nor_back, nor_back);
                        if l2 > FLT_EPSILON {
                            nor_back = mul(nor_back, total_angle_back / l2);
                        }
                        if !has_front {
                            nor = nor_back;
                        }
                    }
                    if has_front && has_back {
                        let nor_length = len(nor);
                        let nor_back_length = len(nor_back);
                        let mut q = dot(nor, nor_back);
                        if q.abs() > FLT_EPSILON {
                            q /= nor_length * nor_back_length;
                        }
                        let mut d = 1.0 - q * q;
                        if d > FLT_EPSILON {
                            d = 1.0 / d;
                            if nor_length > FLT_EPSILON {
                                nor = mul(nor, (1.0 - nor_back_length * q / nor_length) * d);
                            }
                            if nor_back_length > FLT_EPSILON {
                                nor_back = mul(nor_back, (1.0 - nor_length * q / nor_back_length) * d);
                            }
                            nor = add(nor, nor_back);
                        } else {
                            nor = mul(nor, 0.5);
                            nor_back = mul(nor_back, 0.5);
                            nor = add(nor, nor_back);
                        }
                    }
                } else {
                    if has_front && total_angle > FLT_EPSILON {
                        nor = mul(nor, 1.0 / total_angle);
                    }
                    if has_back && total_angle_back > FLT_EPSILON {
                        nor_back = mul(nor_back, 1.0 / total_angle_back);
                        nor = add(nor, nor_back);
                        if has_front && total_angle > FLT_EPSILON {
                            nor = mul(nor, 0.5);
                        }
                    }
                }
                if !disable_boundary_fix && elen > 2 {
                    approximate_free_direction = true;
                } else {
                    disable_boundary_fix = true;
                }
            }
            // The far end of an edge seen from vertex i (Blender reads the unmerged position).
            let far = |e: usize| -> F3 {
                let ed = edges[nedges[e].old_edge];
                co[if vm[ed[0]] == i { ed[1] } else { ed[0] }]
            };
            if approximate_free_direction {
                let mut k = 1;
                while k + 1 < elen {
                    move_nor = add(move_nor, sub(far(g.edges[k]), co[i]));
                    k += 1;
                }
                disable_boundary_fix = if k == 1 { true } else { normalize(&mut move_nor) == 0.0 };
            }
            if !disable_boundary_fix {
                let e0 = sub(far(g.edges[0]), co[i]);
                let e1 = sub(far(g.edges[elen - 1]), co[i]);
                let mut constr_nor;
                if boundary_mode == BoundaryMode::Flat {
                    constr_nor = cross(e0, e1);
                    normalize(&mut constr_nor);
                } else {
                    let side_nor = |e: usize| -> F3 {
                        let fs = &face_sides[nedges[e].faces[0].unwrap_or(0)];
                        if fs.reversed {
                            neg(face_nors[fs.face])
                        } else {
                            face_nors[fs.face]
                        }
                    };
                    let f0 = side_nor(g.edges[0]);
                    let f1 = side_nor(g.edges[elen - 1]);
                    let mut n0 = cross(e0, f0);
                    let mut n1 = cross(f1, e1);
                    normalize(&mut n0);
                    normalize(&mut n1);
                    constr_nor = add(n0, n1);
                    normalize(&mut constr_nor);
                }
                let d = dot(constr_nor, move_nor);
                if d.abs() > 0.1 {
                    move_nor = mul(move_nor, dot(constr_nor, nor) / d);
                    nor = sub(nor, move_nor);
                }
            }
            let mut scalar_vgroup = 1.0f32;
            if let (Some(w), false) = (&weights, do_flat_faces) {
                scalar_vgroup = vg_fac + w[i] * vg_fac_inv;
            }
            if do_clamp {
                if do_angle_clamp {
                    if elen > 2 {
                        let mut min_length = 0.0f32;
                        let mut angle = (0.5 * std::f64::consts::PI) as f32;
                        for (k, &e) in g.edges.iter().enumerate() {
                            let l = orig_edge_lengths[nedges[e].old_edge];
                            angle = nedges[e].angle.fmax(angle);
                            if l < min_length || k == 0 {
                                min_length = l;
                            }
                        }
                        let cos_ang = (angle * 0.5).fcos();
                        if cos_ang > 0.0 {
                            let max_off = min_length * 0.5 / cos_ang;
                            if max_off < clamp_offset * 0.5 {
                                scalar_vgroup *= max_off / clamp_offset * 2.0;
                            }
                        }
                    }
                } else {
                    let mut min_length = 0.0f32;
                    for (k, &e) in g.edges.iter().enumerate() {
                        let l = orig_edge_lengths[nedges[e].old_edge];
                        if l < min_length || k == 0 {
                            min_length = l;
                        }
                    }
                    if min_length < clamp_offset {
                        scalar_vgroup *= min_length / clamp_offset;
                    }
                }
            }
            nor = mul(nor, scalar_vgroup);
            gs[gi].co = add(nor, co[i]);
            gi += 1;
        }
    }

    // Edges between pairs of one-sided groups (singularities) are made once.
    let mut singularity_edges: Vec<[u32; 2]> = Vec::new();
    if has_singularities {
        has_singularities = false;
        for i in 0..ne {
            let Some(l) = orig_edge_data[i] else { continue };
            if !((do_shell || edge_adj_faces_len[i] == 1) && nedges[edge_lists[l][0]].old_edge == i) {
                continue;
            }
            for &e in &edge_lists[l] {
                let (g0, g1) = (group_of(&vgroups, nedges[e].link[0])?, group_of(&vgroups, nedges[e].link[1])?);
                if g0.is_singularity && g1.is_singularity {
                    let (v1, v2) = (g0.new_vert, g1.new_vert);
                    if !singularity_edges.iter().any(|p| (p[0] == v1 && p[1] == v2) || (p[0] == v2 && p[1] == v1)) {
                        has_singularities = true;
                        singularity_edges.push([v1, v2]);
                    }
                }
            }
        }
    }
    let totsingularity = singularity_edges.len();

    // The result.
    let crease_active = vertex_crease.is_some() || orig_edge_crease.is_some();
    let bweight_active = orig_edge_bweight.is_some() || bevel_convex != 0.0 || orig_vert_bweight.is_some();
    let mut out_pos: Vec<F3> = vec![[0.0; 3]; new_verts_num as usize];
    for gs in vgroups.iter().flatten() {
        let mut gi = 0;
        while is_valid(gs, gi) {
            if gs[gi].new_vert != EMPTY {
                out_pos[gs[gi].new_vert as usize] = gs[gi].co;
            }
            gi += 1;
        }
    }
    let mut out_edges: Vec<[u32; 2]> = vec![[EMPTY, EMPTY]; totsingularity];
    let mut out_crease: Vec<f32> = vec![0.0; totsingularity];
    let mut out_bweight: Vec<f32> = vec![0.0; totsingularity];
    let set_edge = |out_edges: &mut Vec<[u32; 2]>, out_crease: &mut Vec<f32>, out_bweight: &mut Vec<f32>, idx: usize, e: [u32; 2], cr: f32, bw: f32| {
        if idx >= out_edges.len() {
            out_edges.resize(idx + 1, [EMPTY, EMPTY]);
            out_crease.resize(idx + 1, 0.0);
            out_bweight.resize(idx + 1, 0.0);
        }
        out_edges[idx] = e;
        out_crease[idx] = cr;
        out_bweight[idx] = bw;
    };
    let mut edge_index = totsingularity;
    // Make edges.
    for i in 0..ne {
        let Some(l) = orig_edge_data[i] else { continue };
        if !((do_shell || edge_adj_faces_len[i] == 1) && nedges[edge_lists[l][0]].old_edge == i) {
            continue;
        }
        for &e in &edge_lists[l] {
            if nedges[e].new_edge == EMPTY {
                continue;
            }
            let (g0, g1) = (group_of(&vgroups, nedges[e].link[0])?, group_of(&vgroups, nedges[e].link[1])?);
            let (v1, v2) = (g0.new_vert, g1.new_vert);
            let mut insert = edge_index;
            if has_singularities && g0.is_singularity && g1.is_singularity {
                insert = singularity_edges.iter().position(|p| (p[0] == v1 && p[1] == v2) || (p[0] == v2 && p[1] == v1)).unwrap_or(insert);
            } else {
                edge_index += 1;
            }
            let old = nedges[e].old_edge;
            let cr = orig_edge_crease.as_ref().map_or(0.0, |c| c[old]);
            let mut bw = orig_edge_bweight.as_ref().map_or(0.0, |b| b[old]);
            if bevel_convex != 0.0 && nedges[e].faces[1].is_some() {
                let a = f64::from(nedges[e].angle);
                let pi = std::f64::consts::PI;
                let add_ = if a > pi + f64::from(FLT_EPSILON) {
                    bevel_convex.clamp(0.0, 1.0)
                } else if a < pi - f64::from(FLT_EPSILON) {
                    bevel_convex.clamp(-1.0, 0.0)
                } else {
                    0.0
                };
                bw = (bw + add_).clamp(0.0, 1.0);
            }
            set_edge(&mut out_edges, &mut out_crease, &mut out_bweight, insert, [v1, v2], cr, bw);
            nedges[e].new_edge = insert as u32;
        }
    }

    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    for p in &out_pos {
        out.add_vert(Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])));
    }
    let clamp_mat = |m: i32| m.clamp(0, mat_nr_max) as u16;
    let mut rim_members: Vec<usize> = Vec::new();
    let mut shell_members: Vec<usize> = Vec::new();
    let in_fan = |g: &EdgeGroup| (do_rim && !g.is_orig_closed) || (do_shell && g.split != 0);

    // Boundary edges and the faces closing the fans of open groups around a vertex.
    for i in 0..nv {
        if vgroups[i].is_none() {
            continue;
        }
        let mv_crease = vertex_crease.as_ref().map_or(0.0, |c| c[i]);
        let mv_bweight = orig_vert_bweight.as_ref().map_or(0.0, |b| b[i]);
        let mut gi = 0;
        let mut g2 = 0;
        let mut last_g: Option<usize> = None;
        let mut first_g: Option<usize> = None;
        let (mut last_max_crease, mut first_max_crease, mut last_max_bweight, mut first_max_bweight) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut j = 0usize;
        while vgroups[i].as_ref().is_some_and(|gs| is_valid(gs, gi)) {
            let gs = vgroups[i].as_ref().ok_or("solidify: internal error")?;
            let g = &gs[gi];
            if in_fan(g) {
                let mut max_crease = 0.0f32;
                let mut max_bweight = 0.0f32;
                let elen = g.edges.len();
                if elen == 2 {
                    if crease_active {
                        max_crease = orig_edge_crease.as_ref().map_or(0.0, |c| c[nedges[g.edges[0]].old_edge].fmin(c[nedges[g.edges[1]].old_edge]));
                    }
                } else {
                    for k in 1..elen.saturating_sub(1) {
                        let e = &nedges[g.edges[k]];
                        if crease_active {
                            if let Some(c) = &orig_edge_crease {
                                if c[e.old_edge] > max_crease {
                                    max_crease = c[e.old_edge];
                                }
                            }
                        }
                        if e.new_edge != EMPTY && bweight_active {
                            let bw = out_bweight.get(e.new_edge as usize).copied().unwrap_or(0.0);
                            // Blender's `!(bweight < max_bweight)`.
                            if bw.partial_cmp(&max_bweight) != Some(std::cmp::Ordering::Less) {
                                max_bweight = bw;
                            }
                        }
                    }
                }
                let bweight_open_edge = orig_edge_bweight.as_ref().map_or(0.0, |b| b[nedges[g.edges[0]].old_edge].fmin(b[nedges[g.edges[elen - 1]].old_edge]));
                if bweight_open_edge > 0.0 {
                    max_bweight = bweight_open_edge.fmin(max_bweight);
                } else if bevel_convex < 0.0 {
                    max_bweight = 0.0;
                }
                let new_vert = g.new_vert;
                if let Some(lg) = last_g {
                    let gs = vgroups[i].as_mut().ok_or("solidify: internal error")?;
                    gs[lg].open_face_edge = edge_index as u32;
                    let e = [gs[lg].new_vert, new_vert];
                    set_edge(&mut out_edges, &mut out_crease, &mut out_bweight, edge_index, e, mv_crease.fmax(last_max_crease.fmin(max_crease)), mv_bweight.fmax(last_max_bweight.fmin(max_bweight)));
                    edge_index += 1;
                } else {
                    first_g = Some(gi);
                    first_max_crease = max_crease;
                    first_max_bweight = max_bweight;
                }
                last_g = Some(gi);
                last_max_crease = max_crease;
                last_max_bweight = max_bweight;
                j += 1;
            }
            let gs = vgroups[i].as_ref().ok_or("solidify: internal error")?;
            let ends = !is_valid(gs, gi + 1) || gs[gi].topo_group != gs[gi + 1].topo_group;
            if ends {
                if j == 2 {
                    if let Some(lg) = last_g {
                        vgroups[i].as_mut().ok_or("solidify: internal error")?[lg].open_face_edge = edge_index as u32 - 1;
                    }
                }
                if j > 2 {
                    let (lg, fg) = (last_g.ok_or("solidify: internal error")?, first_g.ok_or("solidify: internal error")?);
                    let gs = vgroups[i].as_mut().ok_or("solidify: internal error")?;
                    gs[lg].open_face_edge = edge_index as u32;
                    let e = [gs[lg].new_vert, gs[fg].new_vert];
                    set_edge(&mut out_edges, &mut out_crease, &mut out_bweight, edge_index, e, mv_crease.fmax(last_max_crease.fmin(first_max_crease)), mv_bweight.fmax(last_max_bweight.fmin(first_max_bweight)));
                    edge_index += 1;
                    let gs = vgroups[i].as_ref().ok_or("solidify: internal error")?;
                    // The material by consensus (Blender counts from g2, which only moves past
                    // the groups of a fan that was made).
                    let mut most_mat_nr = 0i32;
                    let mut most_count = 0u32;
                    for l in 0..mat_nrs {
                        let mut count = 0u32;
                        let mut k = 0;
                        let mut g3 = g2;
                        while is_valid(gs, g3) && k < j {
                            if in_fan(&gs[g3]) {
                                let first = &nedges[gs[g3].edges[0]];
                                if let Some(fs) = first.faces[0] {
                                    if mat_of(face_sides[fs].face) == l {
                                        count += 1;
                                    }
                                }
                                let le = &nedges[*gs[g3].edges.last().ok_or("solidify: internal error")?];
                                if let Some(f1) = le.faces[1] {
                                    if mat_of(face_sides[f1].face) == l {
                                        count += 1;
                                    }
                                } else if let Some(f0) = le.faces[0] {
                                    if mat_of(face_sides[f0].face) == l {
                                        count += 1;
                                    }
                                }
                                k += 1;
                            }
                            g3 += 1;
                        }
                        if count > most_count {
                            most_mat_nr = l;
                            most_count = count;
                        }
                    }
                    let mat = clamp_mat(most_mat_nr + if gs[gi].is_orig_closed || !do_rim { 0 } else { mat_ofs_rim });
                    let mut k = 0;
                    while is_valid(gs, g2) && k < j {
                        if in_fan(&gs[g2]) {
                            k += 1;
                        }
                        g2 += 1;
                    }
                    let verts: SmallVec<[usize; 4]> = if !do_flip {
                        (0..j).map(|k| out_edges[edge_index - j + k][0] as usize).collect()
                    } else {
                        (1..=j).map(|k| out_edges[edge_index - k][1] as usize).collect()
                    };
                    let nfi = out.add_face(verts, op_id, Some("rim"));
                    out.faces[nfi].mat_id = mat;
                }
                j = 0;
                last_g = None;
                first_g = None;
                last_max_crease = 0.0;
                first_max_crease = 0.0;
                last_max_bweight = 0.0;
                first_max_bweight = 0.0;
            }
            gi += 1;
        }
    }

    // Rim faces along the open edges.
    if do_rim {
        let edge_at = |idx: u32| -> Result<[u32; 2], String> {
            out_edges.get(idx as usize).copied().ok_or_else(|| "solidify: Blender's Complex Solidify reads past its edge list on this mesh (an open edge without a boundary edge)".to_string())
        };
        for i in 0..ne {
            if edge_adj_faces_len[i] != 1 {
                continue;
            }
            let Some(l) = orig_edge_data[i] else { continue };
            if nedges[edge_lists[l][0]].old_edge != i || edge_lists[l].len() < 2 {
                continue;
            }
            let (e1, e2) = (&nedges[edge_lists[l][0]], &nedges[edge_lists[l][1]]);
            let v1_singularity = group_of(&vgroups, e1.link[0])?.is_singularity && group_of(&vgroups, e2.link[0])?.is_singularity;
            let v2_singularity = group_of(&vgroups, e1.link[1])?.is_singularity && group_of(&vgroups, e2.link[1])?.is_singularity;
            if v1_singularity && v2_singularity {
                continue;
            }
            let face = face_sides[e1.faces[0].ok_or("solidify: internal error")?].face;
            let mat = clamp_mat(mat_of(face) + mat_ofs_rim);
            let ed1 = edge_at(e1.new_edge)?;
            let ed2 = edge_at(e2.new_edge)?;
            let mut verts: SmallVec<[usize; 4]> = SmallVec::new();
            if !do_flip {
                verts.push(ed1[0] as usize);
                if !v2_singularity {
                    verts.push(ed1[1] as usize);
                }
                verts.push(ed2[1] as usize);
                if !v1_singularity {
                    verts.push(ed2[0] as usize);
                }
            } else {
                if !v1_singularity {
                    verts.push(ed1[0] as usize);
                }
                verts.push(ed2[0] as usize);
                if !v2_singularity {
                    verts.push(ed2[1] as usize);
                }
                verts.push(ed1[1] as usize);
            }
            rim_members.extend(verts.iter().copied());
            let nfi = out.add_face(verts, op_id, Some("rim"));
            out.faces[nfi].mat_id = mat;
        }
    }

    // Shell faces: both sides of every face.
    if do_shell {
        for fr in &face_sides {
            let ls = fstart[fr.face];
            let mut totloop = fsize(fr.face);
            let live = |x: Option<usize>| x.is_some_and(|e| nedges[e].new_edge != EMPTY);
            while totloop > 0 && !live(fr.link_edges[totloop - 1]) {
                totloop -= 1;
            }
            if totloop == 0 {
                continue;
            }
            let mut valid_edges = 0;
            let mut face_verts: SmallVec<[usize; 8]> = SmallVec::new();
            for j in 0..totloop {
                let Some(e) = fr.link_edges[j].filter(|&e| nedges[e].new_edge != EMPTY) else { continue };
                valid_edges += 1;
                let flip = usize::from(vm[edges[nedges[e].old_edge][1]] == vm[cv[ls + j]]);
                let new_v1 = group_of(&vgroups, nedges[e].link[flip])?.new_vert as usize;
                let new_v2 = group_of(&vgroups, nedges[e].link[1 - flip])?.new_vert as usize;
                if face_verts.last() != Some(&new_v1) {
                    face_verts.push(new_v1);
                }
                if j < totloop - 1 || face_verts[0] != new_v2 {
                    face_verts.push(new_v2);
                }
            }
            let k = face_verts.len();
            if k > 2 && valid_edges > 2 {
                let copy_side = fr.reversed != do_flip;
                let mat = clamp_mat(mat_of(fr.face) + if copy_side { mat_ofs } else { 0 });
                let verts: SmallVec<[usize; 4]> = if copy_side {
                    shell_members.extend(face_verts.iter().copied());
                    face_verts.iter().rev().copied().collect()
                } else {
                    std::iter::once(face_verts[k - 1]).chain(face_verts[..k - 1].iter().copied()).collect()
                };
                let nfi = out.add_face(verts, op_id, Some(if copy_side { "cavity" } else { "outer" }));
                out.faces[nfi].mat_id = mat;
            }
        }
    }

    // Creases, bevel weights and vertex groups, written after the attribute carry.
    let mut ex = SolidifyExtras::default();
    for (k, e) in out_edges.iter().enumerate() {
        if e[0] == EMPTY || e[1] == EMPTY || e[0] == e[1] {
            continue;
        }
        let key = (e[0] as usize, e[1] as usize);
        if crease_active {
            ex.crease.push((key, f64::from(out_crease[k]), false));
        }
        if bweight_active {
            ex.bevel_weight_set.push((key, f64::from(out_bweight[k])));
        }
    }
    ex.drop_vertex_crease = crease_active && do_rim;
    if let Some(name) = &o.shell_vgroup {
        shell_members.sort_unstable();
        shell_members.dedup();
        ex.shell = Some((name.clone(), shell_members));
    }
    if let Some(name) = &o.rim_vgroup {
        rim_members.sort_unstable();
        rim_members.dedup();
        ex.rim = Some((name.clone(), rim_members));
    }

    if out.faces.is_empty() {
        return Err(if do_shell {
            "solidify: the result has no faces".into()
        } else {
            "solidify: rim_only=true needs open edges (the part is closed; Blender's Complex mode gives an empty mesh)".into()
        });
    }
    if out.faces.iter().any(|f| f.verts.iter().any(|&v| v >= out.verts.len())) {
        return Err("solidify: internal error (a face uses a vertex that was not made)".into());
    }
    let inv = MeshInvariants::compute(&out);
    if inv.watertight {
        out.ensure_outward_winding();
        let inv = MeshInvariants::compute(&out);
        if !inv.is_valid_solid() {
            return Err(format!("solidify: the result is not a valid solid (WT={}, NM={}, NMV={})", inv.watertight, inv.non_manifold_edges, inv.non_manifold_verts));
        }
    } else {
        crate::surface::mark_surface(&mut out);
        let inv = MeshInvariants::compute(&out);
        if !inv.is_valid_surface() {
            return Err(format!("solidify: the result is not a valid surface (NM={}, NMV={})", inv.non_manifold_edges, inv.non_manifold_verts));
        }
    }
    if let (crate::boolean::OverlapCheck::Overlap, w) = crate::boolean::check_self_intersections_with_witness(&out, crate::boolean::SELF_INTERSECTION_BUDGET) {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        let hint = crate::solidify_simple::short_edge_hint(mesh, w, o.thickness);
        return Err(format!("solidify: the shells pass through each other{at}; use a smaller thickness or clamp={hint}"));
    }
    Ok((out, ex))
}
