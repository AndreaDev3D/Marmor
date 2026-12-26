//! Blender's Solidify modifier, Simple mode (`MOD_solidify_extrude`), with its options: offset,
//! Even Thickness, High Quality Normals, Fill Rim, Only Rim, Flip Normals, Thickness Clamp with
//! Angle Clamp, the vertex-group thickness factor, Shell / Rim vertex groups, Material Offset
//! (shell and rim), Crease Inner / Outer / Rim and Bevel Convex. Vertex positions match Blender
//! 5.1 (checked on an open cup, an L-shaped solid and an icosphere for every combination of
//! offset, even and high-quality normals, and the clamp options).
//!
//! The original vertices move `(offset + 1) / 2 * thickness` along their normal and the copies sit
//! `thickness` behind them (Flip swaps the two). Normals are the angle-weighted vertex normals, or
//! with `quality_normals` the sum over the vertex's edges of the edge normal (mean of the two face
//! normals) times the angle between those faces over pi / 2 (the face normal on an open edge,
//! nothing on an edge with three or more faces; the angle-weighted normal where the sum is zero,
//! as on a flat region). Even Thickness
//! scales each vertex by the average over its corners of `1 / (face normal . vertex normal)`,
//! weighted by `pi - corner angle`. Thickness Clamp limits each vertex's offset to its shortest
//! edge when that is shorter than `clamp * thickness`; with Angle Clamp the limit also takes the
//! angle between the faces at the vertex into account (Blender's two formulas, with and without
//! Even Thickness).
//!
//! Crease, bevel weight and vertex group values are returned as [`SolidifyExtras`] and applied
//! with [`SolidifyExtras::apply`] after the caller has carried the part's own layers, since
//! Blender adds them to the values copied from the original edges.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use smallvec::SmallVec;
use crate::hash::HashMap;
use std::f64::consts::PI;

/// Options of [`solidify`] (Blender's Solidify modifier, Simple mode).
#[derive(Debug, Clone)]
pub struct SolidifyOpts {
    pub thickness: f64,
    /// -1 (inside, Blender's default) .. 1 (outside).
    pub offset: f64,
    /// Even Thickness.
    pub even: bool,
    /// High Quality Normals.
    pub quality_normals: bool,
    /// Fill Rim: close open edges with a rim.
    pub rim: bool,
    /// Only Rim: keep the original faces and the rim, no copied shell.
    pub rim_only: bool,
    /// Flip Normals: the copy goes to the other side.
    pub flip: bool,
    /// Thickness Clamp factor (0 = off).
    pub clamp: f64,
    /// Angle Clamp (with Thickness Clamp): the limit depends on the angle between the faces.
    pub angle_clamp: bool,
    /// Per-vertex thickness factor (vertex group), one per vertex.
    pub vertex_factor: Option<Vec<f64>>,
    /// Material Offset of the copied shell's faces (used when the part has 2 or more materials;
    /// clamped to the last material).
    pub material_offset: i32,
    /// Material Offset of the rim faces.
    pub material_offset_rim: i32,
    /// Crease added to the copied shell's open edges (0..1).
    pub crease_inner: f64,
    /// Crease added to the original open edges (0..1).
    pub crease_outer: f64,
    /// Crease of the rim's edges across the thickness (0..1).
    pub crease_rim: f64,
    /// Bevel Convex (-1..1): bevel weight added to convex edges (and taken from concave ones when
    /// negative); the copy's edges get the opposite.
    pub bevel_convex: f64,
    /// Shell vertex group: weight 1 on every copied vertex.
    pub shell_vgroup: Option<String>,
    /// Rim vertex group: weight 1 on the rim's vertices.
    pub rim_vgroup: Option<String>,
}

impl Default for SolidifyOpts {
    fn default() -> Self {
        Self {
            thickness: 0.01,
            offset: -1.0,
            even: false,
            quality_normals: false,
            rim: true,
            rim_only: false,
            flip: false,
            clamp: 0.0,
            angle_clamp: false,
            vertex_factor: None,
            material_offset: 0,
            material_offset_rim: 0,
            crease_inner: 0.0,
            crease_outer: 0.0,
            crease_rim: 0.0,
            bevel_convex: 0.0,
            shell_vgroup: None,
            rim_vgroup: None,
        }
    }
}

/// Values [`solidify_ex`] leaves for after the attribute carry (Blender adds them to the values
/// copied from the original edges).
#[derive(Debug, Clone, Default)]
pub struct SolidifyExtras {
    /// `(edge, value, add)`: crease set (`add == false`) or added, clamped to 0..1.
    pub crease: Vec<((usize, usize), f64, bool)>,
    /// `(edge, value)`: bevel weight added, clamped to 0..1.
    pub bevel_weight: Vec<((usize, usize), f64)>,
    /// `(edge, value)`: bevel weight set (Complex mode computes every new edge's value).
    pub bevel_weight_set: Vec<((usize, usize), f64)>,
    /// Remove the vertex creases (Complex mode with a rim).
    pub drop_vertex_crease: bool,
    /// Shell group and its vertices (weight 1).
    pub shell: Option<(String, Vec<usize>)>,
    /// Rim group and its vertices (weight 1).
    pub rim: Option<(String, Vec<usize>)>,
}

impl SolidifyExtras {
    pub fn is_empty(&self) -> bool {
        self.crease.is_empty() && self.bevel_weight.is_empty() && self.bevel_weight_set.is_empty() && !self.drop_vertex_crease && self.shell.is_none() && self.rim.is_none()
    }

    /// Write the creases, bevel weights and vertex groups onto `mesh` (the solidified part, with
    /// the layers carried from the input).
    pub fn apply(&self, mesh: &mut PolyMesh) -> Result<(), String> {
        use crate::attributes::{self as at, AttrType, Domain, Role, BEVEL_WEIGHT_EDGE, CREASE_EDGE, CREASE_VERT};
        let edge_layer = |mesh: &mut PolyMesh, name: &str, vals: &[((usize, usize), f64, bool)]| -> Result<(), String> {
            if vals.is_empty() {
                return Ok(());
            }
            let old = at::edge_values(mesh, name).unwrap_or_default();
            let li = at::ensure_layer(mesh, name, Domain::Edge, AttrType::Float, Role::Generic)?;
            let edges = at::mesh_edges(mesh);
            let idx = at::edge_index(&edges);
            let mut new: HashMap<usize, f64> = HashMap::default();
            for &(e, v, add) in vals {
                let Some(&i) = idx.get(&edge_key(e.0, e.1)) else { continue };
                let base = if add { new.get(&i).copied().unwrap_or_else(|| old.get(&edges[i]).copied().unwrap_or(0.0)) } else { 0.0 };
                new.insert(i, (base + v).clamp(0.0, 1.0));
            }
            let elems: Vec<usize> = new.keys().copied().collect();
            at::write(mesh, li, &elems, |i| [new[&i] as f32, 0.0, 0.0, 0.0]);
            Ok(())
        };
        edge_layer(mesh, CREASE_EDGE, &self.crease)?;
        let bw: Vec<((usize, usize), f64, bool)> =
            self.bevel_weight_set.iter().map(|&(e, v)| (e, v, false)).chain(self.bevel_weight.iter().map(|&(e, v)| (e, v, true))).collect();
        edge_layer(mesh, BEVEL_WEIGHT_EDGE, &bw)?;
        if self.drop_vertex_crease {
            at::remove(mesh, CREASE_VERT);
        }
        for (name, verts) in [&self.rim, &self.shell].into_iter().flatten() {
            let w: Vec<(usize, f64)> = verts.iter().map(|&v| (v, 1.0)).collect();
            crate::vgroups::assign(mesh, name, &w, crate::vgroups::AssignMode::Replace)?;
        }
        Ok(())
    }
}

fn corner_angle(m: &PolyMesh, f: &[usize], i: usize) -> f64 {
    let k = f.len();
    let c = m.verts[f[i]];
    let a = (m.verts[f[(i + k - 1) % k]] - c).normalized();
    let b = (m.verts[f[(i + 1) % k]] - c).normalized();
    a.dot(b).clamp(-1.0, 1.0).facos()
}

/// The corner weight of Blender's vertex normals (`mesh::normals_calc_verts`): the corner angle
/// through `math::safe_acos_approx` (within 4.5e-5 of the angle). Solidify's Even Thickness
/// divides by the dot of a face normal with the vertex normal, so on a folded vertex this small
/// difference is amplified (a fan folded to 1 degree of a face: 0.016 at thickness 0.1).
fn corner_weight_blender(m: &PolyMesh, f: &[usize], i: usize) -> f64 {
    let k = f.len();
    let c = m.verts[f[i]];
    let a = (m.verts[f[(i + k - 1) % k]] - c).normalized();
    let b = (m.verts[f[(i + 1) % k]] - c).normalized();
    let x = a.dot(b).clamp(-1.0, 1.0);
    let ax = x.abs();
    let r = (1.0 - ax).sqrt() * (std::f64::consts::FRAC_PI_2 + ax * (-0.213_300_989 + ax * (0.077_980_478 + ax * -0.021_640_95)));
    if x < 0.0 { PI - r } else { r }
}

/// Blender's `angle_signed_on_axis_v3v3_v3`: the angle from `a` to `b` around `axis`, both
/// projected onto the plane normal to it, in `0 .. 2 pi`.
fn angle_signed_on_axis(a: Vec3, b: Vec3, axis: Vec3) -> f64 {
    let pa = a - axis * a.dot(axis);
    let pb = b - axis * b.dot(axis);
    let ang = pa.normalized().dot(pb.normalized()).clamp(-1.0, 1.0).facos();
    if pa.cross(pb).dot(axis) < 0.0 {
        2.0 * PI - ang
    } else {
        ang
    }
}

/// Blender's Solidify (Simple). Closed parts become hollow (two shells); open surfaces become
/// solids through the rim, or stay open surfaces with `rim=false`. Creases, bevel weights and
/// vertex groups are not written (see [`solidify_ex`]).
pub fn solidify(mesh: &PolyMesh, o: &SolidifyOpts, op_id: u32) -> Result<PolyMesh, String> {
    solidify_ex(mesh, o, op_id).map(|(m, _)| m)
}

/// [`solidify`] plus the creases, bevel weights and vertex groups to write after the attribute
/// carry ([`SolidifyExtras::apply`]).
pub fn solidify_ex(mesh: &PolyMesh, o: &SolidifyOpts, op_id: u32) -> Result<(PolyMesh, SolidifyExtras), String> {
    let t = o.thickness;
    if !t.is_finite() || t.abs() < 1e-12 {
        return Err("solidify: thickness must be non-zero".into());
    }
    if !(-1.0..=1.0).contains(&o.offset) {
        return Err("solidify: offset must be between -1 and 1".into());
    }
    if !o.clamp.is_finite() || o.clamp < 0.0 {
        return Err("solidify: clamp must be >= 0".into());
    }
    for (name, v) in [("crease_inner", o.crease_inner), ("crease_outer", o.crease_outer), ("crease_rim", o.crease_rim)] {
        if !(0.0..=1.0).contains(&v) {
            return Err(format!("solidify: {name} must be between 0 and 1"));
        }
    }
    if !(-1.0..=1.0).contains(&o.bevel_convex) {
        return Err("solidify: bevel_convex must be between -1 and 1".into());
    }
    let nv = mesh.verts.len();
    if mesh.faces.is_empty() {
        return Err("solidify: empty mesh".into());
    }
    if let Some(vf) = &o.vertex_factor {
        if vf.len() != nv {
            return Err("solidify: one vertex factor per vertex".into());
        }
    }
    let fnrm: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    // Directed edge -> face, for the face pair of a manifold edge.
    let mut directed: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
            edge_faces.entry(edge_key(u, v)).or_default().push(fi);
            directed.insert((u, v), fi);
        }
    }
    // Signed angle between the two faces of each manifold edge (Blender's `edge_user_pairs`):
    // around the axis a - b, from the face running b -> a to the face running a -> b; below pi
    // on a convex edge.
    // Also, for Even Thickness, pi minus the angle between the two face normals.
    let pair_angle = |a: usize, b: usize| -> Option<(f64, f64)> {
        if edge_faces.get(&edge_key(a, b)).map(Vec::len) != Some(2) {
            return None;
        }
        let (fab, fba) = (*directed.get(&(a, b))?, *directed.get(&(b, a))?);
        let signed = angle_signed_on_axis(fnrm[fba], fnrm[fab], (mesh.verts[a] - mesh.verts[b]).normalized());
        Some((signed, PI - fnrm[fba].dot(fnrm[fab]).clamp(-1.0, 1.0).facos()))
    };
    let mut sorted_edges: Vec<(usize, usize)> = edge_faces.keys().copied().collect();
    sorted_edges.sort_unstable();
    let edge_angle: HashMap<(usize, usize), (f64, f64)> = sorted_edges.iter().filter_map(|&(a, b)| pair_angle(a, b).map(|x| ((a, b), x))).collect();
    // Vertex normals.
    let mut vn = vec![Vec3::ZERO; nv];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for i in 0..f.verts.len() {
            vn[f.verts[i]] += fnrm[fi] * corner_weight_blender(mesh, &f.verts, i);
        }
    }
    for n in vn.iter_mut() {
        *n = n.normalized();
    }
    if o.quality_normals {
        // Blender's `mesh_calc_hq_normal`: an edge with two faces adds their mid normal scaled by
        // the angle between them over pi / 2 (`mid_v3_v3v3_angle_weighted`), so a flat edge adds
        // nothing; an open edge adds its face's normal; an edge with three or more faces adds
        // nothing. A vertex whose sum stays zero (all its faces coplanar) keeps the ordinary
        // vertex normal above.
        let mut hq = vec![Vec3::ZERO; nv];
        for &(a, b) in &sorted_edges {
            let fs = &edge_faces[&(a, b)];
            let en = match fs.len() {
                1 => fnrm[fs[0]],
                2 => {
                    let s = fnrm[fs[0]] + fnrm[fs[1]];
                    let l = s.len();
                    if l > 0.0 {
                        s * (std::f64::consts::FRAC_2_PI * 2.0 * (0.5 * l).fmin(1.0).facos() / l)
                    } else {
                        Vec3::ZERO
                    }
                }
                _ => continue,
            };
            hq[a] += en;
            hq[b] += en;
        }
        for (n, h) in vn.iter_mut().zip(hq) {
            let h = h.normalized();
            if h != Vec3::ZERO {
                *n = h;
            }
        }
    }
    // Per-vertex scale: even thickness, vertex group, clamp. Blender's two offset values
    // (`ofs_new`, applied to the originals unless flipped, and `ofs_orig`) clamp differently
    // under Angle Clamp without Even Thickness, so each has its own scale.
    let mut scale = vec![1.0f64; nv];
    if o.even {
        let mut s = vec![0.0f64; nv];
        let mut w = vec![0.0f64; nv];
        for (fi, f) in mesh.faces.iter().enumerate() {
            for i in 0..f.verts.len() {
                let v = f.verts[i];
                // Blender: the corner weight is pi minus the corner angle, at least FLT_EPSILON
                // (a straight corner still counts), and `shell_v3v3_normalized_to_dist` takes
                // 1 / |dot| (1 when |dot| < 1e-8): a face folded back under the vertex normal
                // pushes the vertex out like one leaning away by the same angle.
                let wt = (PI - corner_angle(mesh, &f.verts, i)).fmax(f64::from(f32::EPSILON));
                let d = fnrm[fi].dot(vn[v]).abs();
                s[v] += wt * if d < 1e-8 { 1.0 } else { 1.0 / d };
                w[v] += wt;
            }
        }
        for v in 0..nv {
            if w[v] > 1e-12 {
                scale[v] = s[v] / w[v];
            }
        }
    }
    if let Some(vf) = &o.vertex_factor {
        for v in 0..nv {
            scale[v] *= vf[v];
        }
    }
    let mut boundary: Vec<(usize, usize, usize)> = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
            if edge_faces[&edge_key(u, v)].len() == 1 {
                boundary.push((u, v, fi));
            }
        }
    }
    let mut rim_verts: Vec<usize> = boundary.iter().flat_map(|&(u, v, _)| [u, v]).collect();
    rim_verts.sort_unstable();
    rim_verts.dedup();
    let mut scale_new = scale.clone(); // Blender's ofs_new
    let mut scale_orig = scale; // Blender's ofs_orig
    if o.clamp > 0.0 {
        let mut shortest = vec![f64::INFINITY; nv];
        for &(a, b) in &sorted_edges {
            let l = (mesh.verts[a] - mesh.verts[b]).len();
            shortest[a] = shortest[a].fmin(l);
            shortest[b] = shortest[b].fmin(l);
        }
        if o.angle_clamp {
            // Largest angle between the faces at each vertex (pi / 2 when none is larger).
            let mut vang = vec![0.5 * PI; nv];
            for (&(a, b), &(signed, even)) in &edge_angle {
                let x = if o.even { even } else { signed };
                vang[a] = vang[a].fmax(x);
                vang[b] = vang[b].fmax(x);
            }
            // Even Thickness grows the limit with the offset factor.
            let offset = t.abs() * o.clamp * if o.even { 1.0 + o.offset.abs() } else { 1.0 };
            let limit = |s: &mut f64, half: f64, len: f64| {
                let c = half.fcos();
                if c > 0.0 {
                    let max_off = len * 0.5 / c;
                    if max_off < offset * 0.5 {
                        *s *= max_off / offset * 2.0;
                    }
                }
            };
            // With Only Rim, Blender reads the angle of the copies' `ofs_orig` limit from the
            // vertex whose index is the copy's rank among the rim vertices.
            let ranked = o.rim_only && !o.flip && t > 0.0;
            for v in 0..nv {
                if o.even {
                    limit(&mut scale_new[v], vang[v] * 0.5, shortest[v]);
                    limit(&mut scale_orig[v], vang[v] * 0.5, shortest[v]);
                } else {
                    limit(&mut scale_new[v], (2.0 * PI - vang[v]) * 0.5, shortest[v]);
                    let av = if ranked { rim_verts.binary_search(&v).ok().map_or(vang[v], |r| vang[r]) } else { vang[v] };
                    limit(&mut scale_orig[v], av * 0.5, shortest[v]);
                }
            }
        } else {
            let lim = t.abs() * o.clamp;
            for v in 0..nv {
                if shortest[v] < lim {
                    scale_new[v] *= shortest[v] / lim;
                    scale_orig[v] *= shortest[v] / lim;
                }
            }
        }
    }
    // Blender's ofs_new (here the originals' offset) and ofs_orig (the copies').
    let mut ofs_orig = (o.offset + 1.0) * 0.5 * t;
    let mut ofs_new = ofs_orig - t;
    let (mut s_orig, mut s_new) = (scale_new, scale_orig);
    if o.flip {
        std::mem::swap(&mut ofs_orig, &mut ofs_new);
        std::mem::swap(&mut s_orig, &mut s_new);
    }
    if o.rim_only && boundary.is_empty() {
        return Err("solidify: rim_only=true needs open edges (the part is closed)".into());
    }
    // Material offsets apply when the part has two or more materials (Blender: two or more
    // slots), clamped to the last one.
    let mat_max = mesh.materials.len().saturating_sub(1) as i64;
    let with_ofs = |m: u16, ofs: i32| -> u16 {
        if mat_max > 0 && ofs != 0 {
            (i64::from(m) + i64::from(ofs)).clamp(0, mat_max) as u16
        } else {
            m
        }
    };
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    for v in 0..nv {
        out.add_vert(mesh.verts[v] + vn[v] * (ofs_orig * s_orig[v]));
    }
    let mut copy = vec![usize::MAX; nv];
    let copy_pos = |v: usize| mesh.verts[v] + vn[v] * (ofs_new * s_new[v]);
    let copy_of = |v: usize, copy: &mut Vec<usize>, out: &mut PolyMesh| -> usize {
        if copy[v] == usize::MAX {
            copy[v] = out.add_vert(copy_pos(v));
        }
        copy[v]
    };
    if !o.rim_only {
        for v in 0..nv {
            copy_of(v, &mut copy, &mut out);
        }
    } else {
        // Blender adds the rim's copies in vertex order.
        for &v in &rim_verts {
            copy_of(v, &mut copy, &mut out);
        }
    }
    for f in &mesh.faces {
        let nf = out.add_face(f.verts.clone(), op_id, Some("outer"));
        out.faces[nf].mat_id = f.mat_id;
    }
    if !o.rim_only {
        for f in &mesh.faces {
            let mut c: SmallVec<[usize; 4]> = f.verts.iter().rev().map(|&v| copy[v]).collect();
            c.rotate_right(1);
            let nf = out.add_face(c, op_id, Some("cavity"));
            out.faces[nf].mat_id = with_ofs(f.mat_id, o.material_offset);
        }
    }
    let mut ex = SolidifyExtras::default();
    if o.rim || o.rim_only {
        for &(u, v, fi) in &boundary {
            let (cu, cv) = (copy_of(u, &mut copy, &mut out), copy_of(v, &mut copy, &mut out));
            let nf = out.add_face(SmallVec::from_slice(&[v, u, cu, cv]), op_id, Some("rim"));
            out.faces[nf].mat_id = with_ofs(mesh.faces[fi].mat_id, o.material_offset_rim);
            if o.crease_outer > 0.0 {
                ex.crease.push(((u, v), o.crease_outer, true));
            }
            if o.crease_inner > 0.0 {
                ex.crease.push(((cu, cv), o.crease_inner, true));
            }
        }
        if o.crease_rim > 0.0 {
            for &v in &rim_verts {
                ex.crease.push(((v, copy[v]), o.crease_rim, false));
            }
        }
        if let Some(g) = &o.rim_vgroup {
            ex.rim = Some((g.clone(), rim_verts.iter().flat_map(|&v| [v, copy[v]]).collect()));
        }
    }
    if o.bevel_convex != 0.0 {
        let (pos, neg) = (o.bevel_convex.clamp(0.0, 1.0), o.bevel_convex.clamp(-1.0, 0.0));
        for (&(a, b), &(x, _)) in &edge_angle {
            ex.bevel_weight.push(((a, b), if x < PI { pos } else { neg }));
            if !o.rim_only {
                ex.bevel_weight.push(((copy[a], copy[b]), if x > PI { pos } else { neg }));
            }
        }
        ex.bevel_weight.sort_by_key(|e| e.0);
    }
    if let Some(g) = &o.shell_vgroup {
        ex.shell = Some((g.clone(), (nv..out.verts.len()).collect()));
    }
    let closed = boundary.is_empty() || (o.rim && !o.rim_only);
    if closed {
        out.ensure_outward_winding();
        let inv = MeshInvariants::compute(&out);
        if !inv.is_valid_solid() {
            return Err(format!(
                "solidify: the result is not a valid solid (WT={}, NM={}, NMV={})",
                inv.watertight, inv.non_manifold_edges, inv.non_manifold_verts
            ));
        }
    } else {
        crate::surface::mark_surface(&mut out);
        let inv = MeshInvariants::compute(&out);
        if !inv.is_valid_surface() {
            return Err(format!("solidify: the result is not a valid surface (NM={}, NMV={})", inv.non_manifold_edges, inv.non_manifold_verts));
        }
    }
    if let (crate::boolean::OverlapCheck::Overlap, w) =
        crate::boolean::check_self_intersections_with_witness(&out, crate::boolean::SELF_INTERSECTION_BUDGET)
    {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        let hint = short_edge_hint(mesh, w, t);
        return Err(format!("solidify: the shells pass through each other{at}; use a smaller thickness or clamp={hint}"));
    }
    Ok((out, ex))
}

/// When the part has a boundary edge much shorter than the thickness near where the shells
/// cross (within three thicknesses of `near`), the reason and the fix: its two ends move apart by
/// more than its length, so the offset rim turns over. An edge like that usually comes from an
/// outline passing a hair from a vertex or an edge (`imprint`). Empty otherwise.
pub(crate) fn short_edge_hint(mesh: &PolyMesh, near: Option<Vec3>, thickness: f64) -> String {
    let t = thickness.abs();
    let mut count: HashMap<(usize, usize), u32> = HashMap::default();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            *count.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    let mut best: Option<(f64, Vec3)> = None;
    let mut keys: Vec<(usize, usize)> = count.iter().filter(|(_, &c)| c == 1).map(|(&k, _)| k).collect();
    keys.sort_unstable();
    for (a, b) in keys {
        let (pa, pb) = (mesh.verts[a], mesh.verts[b]);
        let len = (pb - pa).len();
        let mid = (pa + pb) * 0.5;
        if len >= 0.05 * t || near.is_some_and(|p| (p - mid).len() > 3.0 * t) {
            continue;
        }
        if best.is_none_or(|(bl, _)| len < bl) {
            best = Some((len, mid));
        }
    }
    let Some((len, m)) = best else { return String::new() };
    let nice = crate::knife::round_up_nice(2.0 * len);
    format!(
        ". The part has a boundary edge only {len:.3} long at ({:.3}, {:.3}, {:.3}), far shorter than the thickness, and its offset turns over: remove it with dissolve_degenerate({nice}) first, or, if an imprint made it, imprint(..., snap={nice})",
        m.x, m.y, m.z
    )
}
