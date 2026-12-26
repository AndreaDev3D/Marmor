//! UVs of the faces an edge bevel builds, ported from Blender's bevel (`bmesh_bevel.cc`).
//!
//! Blender gives each corner of a new face the UV of a source face interpolated at the corner
//! (`BM_loop_interp_from_face`: mean-value weights in the source face's plane). The source face
//! is chosen per corner as `bevel_build_edge_polygons` and `bevel_build_poly` do:
//! - a strip half reads the face on its own side;
//! - across a UV seam the strip reads the face `choose_rep_face` prefers, and the corners on the
//!   other side are first snapped onto the bevelled edge;
//! - a corner face reads the face its corner lies in, or one rep face when a seam meets the vertex.
//!
//! Finally, the corners meeting at one new vertex are averaged when their source corners were
//! UV-connected (`bevel_merge_uvs`).
//!
//! [`band_uvs`] runs at the end of the edge-bevel build, on the mesh that build was given. A face
//! whose source face has no UVs (a merged or collapsed face) is left to the generic UV carry, as
//! today. Only the active map is handled here; the other maps are carried.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::hash::{HashMap, HashSet};

/// Blender's `STD_UV_CONNECT_LIMIT`.
const UV_CONNECT: f32 = 1e-4;
/// Blender's `BEVEL_EPSILON_BIG`.
const EPS_BIG: f64 = 1e-4;

/// What a face added by the edge bevel is, for [`band_uvs`].
#[derive(Clone, Debug)]
pub(crate) enum BandFace {
    /// A corner patch or end cap around bevelled vertex `v`; `grid` when the patch is Blender's
    /// grid in `bevel_build_rings` order (else the ring fill's order, a cut-off or one polygon).
    Corner { v: usize, grid: bool },
    /// Segment `k` (0-based, counted from the side of the face holding `v1 -> v0`) of the strip
    /// along edge `v0 -> v1`. `low` lists the strip's vertices on the `k` side.
    Strip { v0: usize, v1: usize, k: usize, low: Vec<usize> },
}

/// Where one corner reads its UV: a source face and, optionally, the edge it is snapped onto.
#[derive(Clone, Copy)]
struct Src {
    face: usize,
    snap: Option<(usize, usize)>,
}

struct Ctx<'a> {
    mesh: &'a PolyMesh,
    /// Directed edge -> the face holding it.
    dir: HashMap<(usize, usize), usize>,
    /// The faces around each vertex, in face order.
    vfaces: Vec<Vec<usize>>,
    /// UV-connected face components (odd segment counts only), as `math_layer_info_init`.
    comp: Option<Vec<i64>>,
    /// Faces whose edges are all bevelled: the faces Blender's edge selection selects.
    selected: Vec<bool>,
}

fn full_uvs(mesh: &PolyMesh, f: usize) -> bool {
    let face = &mesh.faces[f];
    face.verts.len() >= 3 && face.uvs.len() == face.verts.len()
}

fn uv_at(mesh: &PolyMesh, f: usize, v: usize) -> Option<[f32; 2]> {
    let face = &mesh.faces[f];
    let i = face.verts.iter().position(|&x| x == v)?;
    face.uvs.get(i).copied()
}

/// Blender's float2 `CustomData_data_equals`.
fn uv_equal(a: [f32; 2], b: [f32; 2]) -> bool {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    dx * dx + dy * dy < 1e-5
}

fn center_bounds(mesh: &PolyMesh, f: usize) -> [f32; 3] {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for &v in &mesh.faces[f].verts {
        let p = mesh.verts[v];
        for (k, c) in [p.x as f32, p.y as f32, p.z as f32].into_iter().enumerate() {
            lo[k] = lo[k].fmin(c);
            hi[k] = hi[k].fmax(c);
        }
    }
    [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5]
}

/// An orthonormal frame of a face's plane.
fn plane_frame(n: Vec3) -> (Vec3, Vec3) {
    let a = if n.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let t = n.cross(a).normalized();
    (t, n.cross(t))
}

fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let d = b - a;
    let l = d.len_sq();
    if l <= 0.0 {
        return a;
    }
    let t = ((p - a).dot(d) / l).clamp(0.0, 1.0);
    a + d * t
}

fn dist_sq_segment_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = d[0] * d[0] + d[1] * d[1];
    let t = if l > 0.0 { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0) } else { 0.0 };
    let q = [a[0] + d[0] * t - p[0], a[1] + d[1] * t - p[1]];
    q[0] * q[0] + q[1] * q[1]
}

/// Blender's `interp_weights_poly_v2` (mean-value weights, snapped to a vertex or an edge when
/// the point is on one).
fn poly_weights(v: &[[f64; 2]], co: [f64; 2]) -> Vec<f64> {
    let n = v.len();
    let mut w = vec![0.0; n];
    let max_value = v.iter().fold(0.0f64, |m, p| m.fmax((p[0] - co[0]).abs()).fmax((p[1] - co[1]).abs()));
    let eps = 16.0 * f64::from(f32::EPSILON) * max_value;
    let eps_sq = eps * eps;
    let dir = |p: [f64; 2]| {
        let d = [p[0] - co[0], p[1] - co[1]];
        (d, (d[0] * d[0] + d[1] * d[1]).sqrt())
    };
    let half_tan = |c: ([f64; 2], f64), nx: ([f64; 2], f64)| {
        let area = c.0[0] * nx.0[1] - c.0[1] * nx.0[0];
        if area != 0.0 {
            let dot = c.0[0] * nx.0[0] + c.0[1] * nx.0[1];
            let r = (c.1 * nx.1 - dot) / area;
            if r.is_finite() {
                return r;
            }
        }
        0.0
    };
    let mut i_curr = n - 1;
    let mut i_next = 0;
    let mut d_curr;
    let mut d_next = dir(v[n - 1]);
    let mut ht_prev = half_tan(dir(v[n - 2]), d_next);
    let mut total = 0.0;
    let mut hit = 0u8;
    while i_next < n {
        if d_next.1 < eps {
            hit = 1;
            break;
        }
        if dist_sq_segment_2d(co, v[i_curr], v[i_next]) < eps_sq {
            hit = 2;
            break;
        }
        d_curr = d_next;
        d_next = dir(v[i_next]);
        let ht = half_tan(d_curr, d_next);
        w[i_curr] = if d_curr.1 == 0.0 { 0.0 } else { (ht_prev + ht) / d_curr.1 };
        total += w[i_curr];
        i_curr = i_next;
        i_next += 1;
        ht_prev = ht;
    }
    if hit != 0 {
        w.iter_mut().for_each(|x| *x = 0.0);
        if hit == 1 {
            w[i_curr] = 1.0;
        } else {
            let (a, b) = (v[i_curr], v[i_next]);
            let u = [b[0] - a[0], b[1] - a[1]];
            let l = u[0] * u[0] + u[1] * u[1];
            let fac = if l > 0.0 { ((co[0] - a[0]) * u[0] + (co[1] - a[1]) * u[1]) / l } else { 0.0 };
            let fac = fac.clamp(0.0, 1.0);
            w[i_curr] = 1.0 - fac;
            w[i_next] = fac;
        }
    } else if total != 0.0 {
        w.iter_mut().for_each(|x| *x /= total);
    }
    w
}

impl Ctx<'_> {
    fn face_2d(&self, f: usize) -> (Vec3, Vec3, Vec<[f64; 2]>) {
        let (t, b) = plane_frame(self.mesh.face_normal(f));
        let pts = self.mesh.faces[f].verts.iter().map(|&v| {
            let p = self.mesh.verts[v];
            [p.dot(t), p.dot(b)]
        });
        (t, b, pts.collect())
    }

    /// `BM_loop_interp_from_face` for the active UV map.
    fn interp(&self, f: usize, p: Vec3) -> Option<[f32; 2]> {
        if !full_uvs(self.mesh, f) {
            return None;
        }
        let (t, b, poly) = self.face_2d(f);
        let w = poly_weights(&poly, [p.dot(t), p.dot(b)]);
        let mut uv = [0.0f32; 2];
        for (wi, s) in w.iter().zip(&self.mesh.faces[f].uvs) {
            uv[0] += *wi as f32 * s[0];
            uv[1] += *wi as f32 * s[1];
        }
        Some(uv)
    }

    /// `BM_face_point_inside_test`: the point projected into the face's plane is inside it.
    fn inside(&self, f: usize, p: Vec3) -> bool {
        let (t, b, poly) = self.face_2d(f);
        let q = [p.dot(t), p.dot(b)];
        let mut odd = false;
        let n = poly.len();
        for (i, a) in poly.iter().enumerate() {
            let c = poly[(i + n - 1) % n];
            if (a[1] > q[1]) != (c[1] > q[1]) && q[0] < (c[0] - a[0]) * (q[1] - a[1]) / (c[1] - a[1]) + a[0] {
                odd = !odd;
            }
        }
        odd
    }

    /// `contig_ldata_across_edge` for the active map: the two faces share UVs along edge a-b.
    fn contig(&self, f1: usize, f2: usize, a: usize, b: usize) -> bool {
        match (uv_at(self.mesh, f1, a), uv_at(self.mesh, f2, a), uv_at(self.mesh, f1, b), uv_at(self.mesh, f2, b)) {
            (Some(p), Some(q), Some(r), Some(s)) => uv_equal(p, q) && uv_equal(r, s),
            _ => false,
        }
    }

    fn is_seam(&self, a: usize, b: usize) -> bool {
        match (self.dir.get(&(a, b)), self.dir.get(&(b, a))) {
            (Some(&f1), Some(&f2)) => !self.contig(f1, f2, a, b),
            _ => true,
        }
    }

    /// Blender's `choose_rep_face` (a face counts as selected when all its edges are bevelled, as
    /// the Bevel tool's edge selection flushes).
    fn choose(&self, faces: &[usize]) -> usize {
        let vals: Vec<[f32; 6]> = faces
            .iter()
            .map(|&f| {
                let c = center_bounds(self.mesh, f);
                let comp = self.comp.as_ref().map_or(0.0, |cs| cs[f] as f32);
                let sel = if self.selected[f] { 0.0 } else { 1.0 };
                [comp, sel, f32::from(self.mesh.faces[f].mat_id), c[2], c[0], c[1]]
            })
            .collect();
        let n = faces.len();
        let mut viable = vec![true; n];
        let mut num_viable = n;
        let mut best: Option<usize> = None;
        // The six keys in order (Blender's choose_rep_face).
        for vi in [0usize, 1, 2, 3, 4, 5] {
            if num_viable <= 1 {
                break;
            }
            for f in 0..n {
                if !viable[f] || best == Some(f) {
                    continue;
                }
                let Some(b) = best else {
                    best = Some(f);
                    continue;
                };
                if vals[f][vi] < vals[b][vi] {
                    best = Some(f);
                    for x in viable[..f].iter_mut().rev() {
                        if *x {
                            *x = false;
                            num_viable -= 1;
                        }
                    }
                } else if vals[f][vi] > vals[b][vi] {
                    viable[f] = false;
                    num_viable -= 1;
                }
            }
        }
        faces[best.unwrap_or(0)]
    }

    /// The faces around vertex `v`, in face order.
    fn faces_at(&self, v: usize) -> &[usize] {
        self.vfaces.get(v).map_or(&[], Vec::as_slice)
    }

    /// The two edges of face `f` at vertex `v`.
    fn edges_at(&self, f: usize, v: usize) -> Option<((usize, usize), (usize, usize))> {
        let fv = &self.mesh.faces[f].verts;
        let n = fv.len();
        let i = fv.iter().position(|&x| x == v)?;
        Some(((fv[(i + n - 1) % n], v), (v, fv[(i + 1) % n])))
    }

    /// The edge of `f` at `v` closer to point `p` (`find_closer_edge`).
    fn closer_edge(&self, f: usize, v: usize, p: Vec3) -> Option<(usize, usize)> {
        let (e1, e2) = self.edges_at(f, v)?;
        let d = |e: (usize, usize)| (closest_on_segment(p, self.mesh.verts[e.0], self.mesh.verts[e.1]) - p).len_sq();
        Some(if d(e1) < d(e2) { e1 } else { e2 })
    }

    /// `projected_boundary_area` of the corner points `bound` snapped into face `f`.
    fn snapped_area(&self, f: usize, v: usize, bound: &[Vec3]) -> f64 {
        let Some((e1, e2)) = self.edges_at(f, v) else { return 0.0 };
        let (t, b, _) = self.face_2d(f);
        let m = &self.mesh.verts;
        let mut pts: Vec<[f64; 2]> = bound
            .iter()
            .map(|&p| {
                let q = if self.inside(f, p) {
                    p
                } else {
                    let s1 = closest_on_segment(p, m[e1.0], m[e1.1]);
                    let s2 = closest_on_segment(p, m[e2.0], m[e2.1]);
                    if (s1 - p).len_sq() <= (s2 - p).len_sq() { s1 } else { s2 }
                };
                [q.dot(t), q.dot(b)]
            })
            .collect();
        let c = m[v];
        let o = [c.dot(t), c.dot(b)];
        pts.sort_by(|p, q| (p[1] - o[1]).fatan2(p[0] - o[0]).total_cmp(&(q[1] - o[1]).fatan2(q[0] - o[0])));
        let n = pts.len();
        let twice: f64 = pts.iter().enumerate().map(|(i, p)| {
            let q = pts[(i + 1) % n];
            p[0] * q[1] - q[0] * p[1]
        }).sum();
        (twice * 0.5).abs()
    }

    /// `frep_for_center_poly`: the rep face of the corner face at `v`.
    fn center_rep(&self, v: usize, bevelled: &[(usize, usize)], bound: &[Vec3]) -> Option<usize> {
        let mut any = None;
        let mut choices: Vec<usize> = Vec::new();
        for &(a, b) in bevelled {
            let (Some(&f1), Some(&f2)) = (self.dir.get(&(a, b)), self.dir.get(&(b, a))) else { continue };
            let f = self.choose(&[f1, f2]);
            any.get_or_insert(f);
            if choices.contains(&f) || self.snapped_area(f, v, bound) < EPS_BIG {
                continue;
            }
            choices.push(f);
        }
        if choices.is_empty() { any } else { Some(self.choose(&choices)) }
    }

    /// The face around `v` that point `p` lies in (`boundvert_rep_face`).
    fn own_face(&self, v: usize, p: Vec3) -> Option<usize> {
        let pv = self.mesh.verts[v];
        self.faces_at(v).iter().copied().min_by(|&f, &g| {
            let df = (p - pv).dot(self.mesh.face_normal(f)).abs();
            let dg = (p - pv).dot(self.mesh.face_normal(g)).abs();
            df.total_cmp(&dg).then_with(|| self.inside(g, p).cmp(&self.inside(f, p)))
        })
    }
}

/// One quad of Blender's ring patch: lower-left corner `(i, j, k)` and, for each of Blender's
/// corners, the position of that corner in the Marmor face.
struct RingQuad {
    face: usize,
    i: usize,
    j: usize,
    k: usize,
    pos: [usize; 4],
}

/// Blender's ring patch rules (`bevel_build_rings` with `snap_edges_for_vmesh_vert`) for the
/// corner faces at `v`, laid out as `ring_fill` builds them (rings from the outside in, side by
/// side, then the centre) or, with `grid`, as Blender's grid (`grid_faces`: quads with lower
/// corner (i, j, k) in Blender's corner order, then the centre). Returns per face its corner
/// sources and rep face, or None when the faces are not laid out that way.
#[expect(clippy::too_many_arguments, reason = "one step of band_uvs; the arguments are its shared lookups")]
fn ring_patch(
    ctx: &Ctx<'_>,
    out: &PolyMesh,
    v: usize,
    faces: &[usize],
    nb: usize,
    segs: usize,
    edge_of: &HashMap<usize, (usize, usize)>,
    center_frep: Option<usize>,
    any_seam: bool,
    grid: bool,
) -> Option<Vec<(usize, Vec<Src>, usize)>> {
    let (ns, ns2) = (segs, segs / 2);
    let odd = ns % 2 == 1;
    let mut quads: Vec<RingQuad> = Vec::new();
    let mut center: Vec<usize> = Vec::new();
    let mut idx = 0;
    let rot = [1, 2, 3, 0];
    // Where boundary vertex i and the first profile point of side i sit in ring 0's corner quad.
    let (bpos, ppos) = if grid { (0, 1) } else { (1, 2) };
    if grid {
        // Blender's order: i, then j < ns/2, then k < ns/2 (+1 when odd); the corners as bmv1-4.
        let per = ns2 * (ns2 + usize::from(odd));
        if per == 0 || faces.len() != nb * per + usize::from(odd) {
            return None;
        }
        for i in 0..nb {
            for j in 0..ns2 {
                for k in 0..(ns2 + usize::from(odd)) {
                    quads.push(RingQuad { face: faces[idx], i, j, k, pos: [0, 1, 2, 3] });
                    idx += 1;
                }
            }
        }
        center.extend_from_slice(&faces[idx..]);
        idx = faces.len();
    }
    for j in 0.. {
        if grid {
            break;
        }
        let n = ns.checked_sub(2 * j)?;
        if n >= 2 {
            for i in 0..nb {
                quads.push(RingQuad { face: *faces.get(idx)?, i, j, k: j, pos: rot });
                idx += 1;
                for kp in 1..n.saturating_sub(1) {
                    let kk = j + kp;
                    let q = if kk < ns2 + usize::from(odd) {
                        RingQuad { face: *faces.get(idx)?, i, j, k: kk, pos: [0, 1, 2, 3] }
                    } else {
                        RingQuad { face: *faces.get(idx)?, i: (i + 1) % nb, j: ns - kk - 1, k: j, pos: rot }
                    };
                    quads.push(q);
                    idx += 1;
                }
            }
            if n == 2 {
                break;
            }
        } else {
            center.extend_from_slice(faces.get(idx..)?);
            idx = faces.len();
            break;
        }
    }
    if idx != faces.len() || quads.iter().any(|q| out.faces[q.face].verts.len() != 4) {
        return None;
    }
    // Ring 0's corner quads hold boundary vertex i (position 1) and the first profile point of
    // side i (position 2).
    let mut fr = Vec::with_capacity(nb);
    let mut bme = Vec::with_capacity(nb);
    let mut edges = Vec::with_capacity(nb);
    for q in quads.iter().filter(|q| q.j == 0 && q.k == 0) {
        let fv = &out.faces[q.face].verts;
        fr.push(ctx.own_face(v, out.verts[fv[bpos]])?);
        let e = *edge_of.get(&fv[ppos])?;
        bme.push(e);
        edges.push(if ctx.is_seam(e.0, e.1) { Some(e) } else { None });
    }
    if fr.len() != nb {
        return None;
    }
    let beats: Vec<bool> = (0..nb).map(|i| ctx.choose(&[fr[i], fr[(i + 1) % nb]]) == fr[i]).collect();
    let center_snap = |i: usize| -> Option<(usize, usize)> {
        let (pi, ni) = ((i + nb - 1) % nb, (i + 1) % nb);
        if beats[pi] && Some(fr[pi]) == center_frep {
            return edges[pi];
        }
        if !beats[i] && Some(fr[ni]) == center_frep {
            return edges[i];
        }
        None
    };
    let mut res = Vec::with_capacity(faces.len());
    for q in &quads {
        let (i, j, k) = (q.i, q.j, q.k);
        let (pi, ni) = ((i + nb - 1) % nb, (i + 1) % nb);
        let f = fr[i];
        let mut fc = [f; 4];
        let mut se: [Option<(usize, usize)>; 4] = [None; 4];
        if odd {
            for (c, s) in se.iter_mut().enumerate() {
                let jj = if c < 2 { j } else { j + 1 };
                let kk = if c == 0 || c == 3 { k } else { k + 1 };
                *s = if jj < ns2 && kk < ns2 {
                    None
                } else if jj < ns2 && kk == ns2 {
                    if beats[i] { None } else { edges[i] }
                } else if jj < ns2 && kk == ns2 + 1 {
                    if beats[i] { edges[i] } else { None }
                } else if jj == ns2 && kk < ns2 {
                    if beats[pi] { edges[pi] } else { None }
                } else if jj == ns2 && kk == ns2 {
                    center_snap(i)
                } else if jj == ns2 && kk == ns2 + 1 {
                    center_snap(ni)
                } else {
                    None
                };
            }
            if k == ns2 {
                if edges[i].is_some() {
                    let w = if beats[i] { f } else { fr[ni] };
                    fc = [w; 4];
                } else {
                    fc = [f, fr[ni], fr[ni], f];
                }
            }
        } else {
            if k + 1 == ns2 {
                se[1] = Some(bme[i]);
            }
            if j + 1 == ns2 {
                se[3] = Some(bme[pi]);
            }
            se[2] = se[1].or(se[3]);
        }
        let mut srcs = vec![Src { face: f, snap: None }; 4];
        for ((&p, &face), &snap) in q.pos.iter().zip(&fc).zip(&se) {
            srcs[p] = Src { face, snap };
        }
        res.push((q.face, srcs, fc[0]));
    }
    // The centre (odd segment counts): Blender's centre polygon.
    for &cf in &center {
        let fv = &out.faces[cf].verts;
        let mut ring0: Vec<(usize, usize)> = quads.iter().filter(|q| q.j + 1 == ns2 && q.k == ns2).map(|q| (q.i, out.faces[q.face].verts[q.pos[3]])).collect();
        ring0.sort_unstable();
        let interp = |i: usize| if any_seam { center_frep.unwrap_or(fr[i]) } else { fr[i] };
        let srcs: Vec<Src> = fv
            .iter()
            .map(|x| match ring0.iter().position(|y| y.1 == *x) {
                Some(i) => Src { face: interp(i), snap: center_snap(i) },
                None => Src { face: interp(0), snap: None },
            })
            .collect();
        res.push((cf, srcs, interp(0)));
    }
    Some(res)
}

/// `math_layer_info_init`: UV-connected components, the top face's first and the bottom face's
/// second.
fn components(ctx: &Ctx<'_>) -> Vec<i64> {
    let mesh = ctx.mesh;
    let nf = mesh.faces.len();
    let mut comp = vec![-1i64; nf];
    let mut current = -1i64;
    for start in 0..nf {
        if comp[start] != -1 {
            continue;
        }
        current += 1;
        let mut stack = vec![start];
        while let Some(f) = stack.pop() {
            if comp[f] != -1 {
                continue;
            }
            comp[f] = current;
            let fv = &mesh.faces[f].verts;
            let n = fv.len();
            for (i, &a) in fv.iter().enumerate() {
                let b = fv[(i + 1) % n];
                if let Some(&g) = ctx.dir.get(&(b, a)) {
                    if g != f && comp[g] == -1 && ctx.contig(f, g, a, b) {
                        stack.push(g);
                    }
                }
            }
        }
    }
    if current <= 0 || nf < 2 {
        return comp;
    }
    let (mut top, mut top_z, mut bot, mut bot_z) = (0, -1e30f32, 0, 1e30f32);
    for f in 0..nf {
        let z = center_bounds(mesh, f)[2];
        if z > top_z {
            top_z = z;
            top = f;
        }
        if z < bot_z {
            bot_z = z;
            bot = f;
        }
    }
    let swap = |comp: &mut [i64], a: i64, b: i64| {
        if a != b {
            for c in comp.iter_mut() {
                if *c == a {
                    *c = b;
                } else if *c == b {
                    *c = a;
                }
            }
        }
    };
    let top_c = comp[top];
    let mut bot_c = comp[bot];
    let c0 = comp[0];
    swap(&mut comp, c0, top_c);
    if bot_c != top_c {
        if bot_c == 0 {
            bot_c = top_c;
        }
        let c1 = comp[1];
        swap(&mut comp, c1, bot_c);
    }
    comp
}

/// Blender-style UVs (active map) for the faces an edge bevel built: `out` is the build's result
/// before its unused vertices are dropped; its first `mesh.faces.len()` faces are `mesh`'s faces
/// (rebuilt or untouched), the rest are `kinds`' faces in order. `owner[i]` is the bevelled vertex
/// new vertex `mesh.verts.len() + i` belongs to.
pub(crate) fn band_uvs(mesh: &PolyMesh, out: &mut PolyMesh, bev: &HashSet<(usize, usize)>, owner: &[usize], kinds: &[BandFace], segs: usize) {
    let base_f = mesh.faces.len();
    let base_v = mesh.verts.len();
    if out.faces.len() != base_f + kinds.len() || !mesh.faces.iter().any(|f| !f.uvs.is_empty()) {
        return;
    }
    let mut dir = crate::hash::map_for(mesh.faces.len() * 4);
    let mut vfaces = vec![Vec::new(); base_v];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for (i, &a) in f.verts.iter().enumerate() {
            dir.insert((a, f.verts[(i + 1) % n]), fi);
            if let Some(fs) = vfaces.get_mut(a) {
                fs.push(fi);
            }
        }
    }
    let selected = mesh
        .faces
        .iter()
        .map(|f| {
            let n = f.verts.len();
            f.verts.iter().enumerate().all(|(i, &a)| bev.contains(&crate::mesh::edge_key(a, f.verts[(i + 1) % n])))
        })
        .collect();
    let mut ctx = Ctx { mesh, dir, vfaces, comp: None, selected };
    let odd = segs % 2 == 1;
    if odd {
        ctx.comp = Some(components(&ctx));
    }
    let own = |x: usize| if x >= base_v { owner.get(x - base_v).copied() } else { Some(x) };

    // Bevelled edges and seams around each bevelled vertex.
    let mut bev_at: HashMap<usize, Vec<(usize, usize)>> = HashMap::default();
    let mut sorted: Vec<(usize, usize)> = bev.iter().copied().collect();
    sorted.sort_unstable();
    for &(a, b) in &sorted {
        bev_at.entry(a).or_default().push((a, b));
        bev_at.entry(b).or_default().push((b, a));
    }
    let any_seam = |v: usize| ctx.faces_at(v).iter().any(|&f| ctx.edges_at(f, v).is_some_and(|(_, (a, b))| ctx.is_seam(a, b)));
    let mut center: HashMap<usize, Option<usize>> = HashMap::default();
    let mut corner_faces: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut grid_at: HashSet<usize> = HashSet::default();
    for (j, kind) in kinds.iter().enumerate() {
        if let BandFace::Corner { v, grid } = kind {
            corner_faces.entry(*v).or_default().push(base_f + j);
            if *grid {
                grid_at.insert(*v);
            }
        }
    }
    let mut on_surface: Option<HashSet<usize>> = None;
    let mut bounds: HashMap<usize, Vec<usize>> = HashMap::default();

    // (output face, per-corner sources, the rep face its corners are bucketed by).
    let mut plans: Vec<(usize, Vec<Src>, usize)> = Vec::new();
    for (fi, f) in out.faces[..base_f].iter().enumerate() {
        if f.uvs.is_empty() && full_uvs(mesh, fi) {
            let srcs = vec![Src { face: fi, snap: None }; f.verts.len()];
            plans.push((fi, srcs, fi));
        }
    }
    // Corner patches of several segments where three or more bevelled edges meet: Blender's
    // ring rules.
    let mut ring_done: HashSet<usize> = HashSet::default();
    if segs >= 2 {
        let mut edge_of: HashMap<usize, (usize, usize)> = HashMap::default();
        for (j, kind) in kinds.iter().enumerate() {
            if let BandFace::Strip { v0, v1, .. } = kind {
                for &x in &out.faces[base_f + j].verts {
                    edge_of.insert(x, (*v0, *v1));
                }
            }
        }
        let surface: HashSet<usize> = out.faces[..base_f].iter().flat_map(|f| f.verts.iter().copied()).collect();
        let mut vs: Vec<usize> = corner_faces.keys().copied().collect();
        vs.sort_unstable();
        for v in vs {
            let Some(bevelled) = bev_at.get(&v).filter(|b| b.len() >= 3) else { continue };
            let faces = corner_faces.get(&v).map_or(&[][..], Vec::as_slice);
            let mut pts: Vec<Vec3> = Vec::new();
            let mut seen: HashSet<usize> = HashSet::default();
            for &cf in faces {
                for &x in &out.faces[cf].verts {
                    if surface.contains(&x) && seen.insert(x) {
                        pts.push(out.verts[x]);
                    }
                }
            }
            let center_frep = if odd { ctx.center_rep(v, bevelled, &pts) } else { None };
            if let Some(res) = ring_patch(&ctx, out, v, faces, bevelled.len(), segs, &edge_of, center_frep, any_seam(v), grid_at.contains(&v)) {
                for (fo, srcs, rep) in res {
                    ring_done.insert(fo);
                    plans.push((fo, srcs, rep));
                }
            }
        }
    }
    for (j, kind) in kinds.iter().enumerate() {
        let fo = base_f + j;
        if ring_done.contains(&fo) {
            continue;
        }
        let verts = out.faces[fo].verts.clone();
        match kind {
            BandFace::Strip { v0, v1, k, low } => {
                let (Some(&f2), Some(&f1)) = (ctx.dir.get(&(*v0, *v1)), ctx.dir.get(&(*v1, *v0))) else { continue };
                let (k1, mid) = (k + 1, segs / 2);
                let seam = ctx.is_seam(*v0, *v1);
                let choice = if odd && seam { Some(ctx.choose(&[f1, f2])) } else { None };
                let center_adj = match choice {
                    Some(c) if segs > 1 => Some(if c == f1 { mid + 2 } else { mid }),
                    _ => None,
                };
                let edge = Some((*v0, *v1));
                // (face for the low corners, face for the high ones, snap low, snap high, rep).
                let (fl_, fh, sl, sh, rep) = if odd && k1 == mid + 1 {
                    match choice {
                        Some(c) if c == f1 => (c, c, None, edge, c),
                        Some(c) => (c, c, edge, None, c),
                        None => (f1, f2, None, None, f1),
                    }
                } else if odd && center_adj == Some(k1) {
                    if k1 == mid { (f1, f1, None, edge, f1) } else { (f2, f2, edge, None, f2) }
                } else if !odd && k1 == mid {
                    (f1, f1, None, edge, f1)
                } else if !odd && k1 == mid + 1 {
                    (f2, f2, edge, None, f2)
                } else {
                    let f = if k1 <= mid { f1 } else { f2 };
                    (f, f, None, None, f)
                };
                let srcs = verts
                    .iter()
                    .map(|x| if low.contains(x) { Src { face: fl_, snap: sl } } else { Src { face: fh, snap: sh } })
                    .collect();
                plans.push((fo, srcs, rep));
            }
            BandFace::Corner { v, .. } => {
                // The corner points lying on the original surface stand for Blender's boundary
                // vertices.
                let bound = bounds.entry(*v).or_insert_with(|| {
                    let surface = on_surface.get_or_insert_with(|| out.faces[..base_f].iter().flat_map(|f| f.verts.iter().copied()).collect());
                    let mut bound: Vec<usize> = Vec::new();
                    for &cf in corner_faces.get(v).map_or(&[][..], Vec::as_slice) {
                        for &x in &out.faces[cf].verts {
                            if !bound.contains(&x) && surface.contains(&x) {
                                bound.push(x);
                            }
                        }
                    }
                    bound
                });
                let pts: Vec<Vec3> = bound.iter().map(|&x| out.verts[x]).collect();
                let interior = verts.iter().all(|x| !bound.contains(x));
                let rep = if any_seam(*v) && (segs == 1 || (odd && interior)) {
                    *center.entry(*v).or_insert_with(|| {
                        let edges: Vec<(usize, usize)> = if bev_at.get(v).map_or(0, Vec::len) == 1 {
                            ctx.faces_at(*v).iter().filter_map(|&f| ctx.edges_at(f, *v).map(|e| e.1)).collect()
                        } else {
                            bev_at.get(v).cloned().unwrap_or_default()
                        };
                        ctx.center_rep(*v, &edges, &pts)
                    })
                } else {
                    None
                };
                // Several segments: each quad of the patch reads the face of the boundary vertex
                // nearest to it (Blender's ring quads read their boundary vertex's face).
                let nearest = |p: Vec3| pts.iter().min_by(|a, b| (**a - p).len_sq().total_cmp(&(**b - p).len_sq())).copied();
                let srcs: Option<Vec<Src>> = verts
                    .iter()
                    .map(|&x| {
                        let p = out.verts[x];
                        match rep {
                            Some(r) if ctx.inside(r, p) => Some(Src { face: r, snap: None }),
                            Some(r) => Some(Src { face: r, snap: ctx.closer_edge(r, *v, p) }),
                            None if segs == 1 => ctx.own_face(*v, p).map(|f| Src { face: f, snap: None }),
                            None => nearest(p).and_then(|q| ctx.own_face(*v, q)).map(|f| Src { face: f, snap: None }),
                        }
                    })
                    .collect();
                if let Some(srcs) = srcs {
                    let n = verts.len() as f64;
                    let c = verts.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, &x| a + out.verts[x] * (1.0 / n));
                    let r = rep.or_else(|| nearest(c).and_then(|q| ctx.own_face(*v, q))).unwrap_or(srcs[0].face);
                    plans.push((fo, srcs, r));
                }
            }
        }
    }

    // Interpolate every corner; a face with any corner that has no source UV is left to the carry.
    let mut faces_uv: Vec<(usize, Vec<[f32; 2]>, usize)> = Vec::with_capacity(plans.len());
    for (fo, srcs, rep) in plans {
        let uvs: Option<Vec<[f32; 2]>> = out.faces[fo]
            .verts
            .iter()
            .zip(&srcs)
            .map(|(&x, s)| {
                let mut p = out.verts[x];
                if let Some((a, b)) = s.snap {
                    p = closest_on_segment(p, mesh.verts[a], mesh.verts[b]);
                }
                ctx.interp(s.face, p)
            })
            .collect();
        if let Some(uvs) = uvs {
            faces_uv.push((fo, uvs, rep));
        }
    }

    // `bevel_merge_uvs`: average the corners at one new vertex whose rep faces' corners at the
    // original vertex were UV-connected.
    let mut orig_bucket: HashMap<(usize, usize), usize> = HashMap::default();
    let mut bucket_of = |o: usize, f: usize| -> Option<usize> {
        if let Some(&b) = orig_bucket.get(&(o, f)) {
            return Some(b);
        }
        let mut reps: Vec<[f32; 2]> = Vec::new();
        for &g in ctx.faces_at(o) {
            let id = match uv_at(mesh, g, o) {
                Some(uv) => match reps.iter().position(|r| (r[0] - uv[0]).abs() <= UV_CONNECT && (r[1] - uv[1]).abs() <= UV_CONNECT) {
                    Some(id) => id,
                    None => {
                        reps.push(uv);
                        reps.len() - 1
                    }
                },
                None => usize::MAX - g,
            };
            orig_bucket.insert((o, g), id);
        }
        orig_bucket.get(&(o, f)).copied()
    };
    let mut sums: HashMap<(usize, usize, usize), ([f32; 2], u32)> = HashMap::default();
    let mut keys: Vec<Vec<Option<(usize, usize, usize)>>> = Vec::with_capacity(faces_uv.len());
    for (fo, uvs, rep) in &faces_uv {
        let mut fk = Vec::with_capacity(uvs.len());
        for (&x, uv) in out.faces[*fo].verts.iter().zip(uvs) {
            let key = if x >= base_v { own(x).and_then(|o| bucket_of(o, *rep).map(|b| (x, o, b))) } else { None };
            if let Some(key) = key {
                let e = sums.entry(key).or_insert(([0.0, 0.0], 0));
                e.0[0] += uv[0];
                e.0[1] += uv[1];
                e.1 += 1;
            }
            fk.push(key);
        }
        keys.push(fk);
    }
    for ((fo, mut uvs, _), fk) in faces_uv.into_iter().zip(keys) {
        for (uv, key) in uvs.iter_mut().zip(fk) {
            if let Some(&(s, n)) = key.as_ref().and_then(|k| sums.get(k)) {
                if n > 1 {
                    let inv = 1.0 / n as f32;
                    *uv = [s[0] * inv, s[1] * inv];
                }
            }
        }
        out.faces[fo].uvs = uvs;
    }
}
