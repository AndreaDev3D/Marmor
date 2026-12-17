//! Wireframe modifier (parity backlog G13): every edge becomes a strut and the struts join at the
//! vertices into one closed solid.
//!
//! As in Blender, each vertex gets an outer and an inner ridge point along its normal (the
//! thickness apart; `offset` moves them: -1 inside the surface, 0 centred, 1 outside) and each face
//! corner gets one point inset by half the thickness in the face's plane. A strut along an edge is
//! the four-sided tube outer ridge / inset point of one face / inner ridge / inset point of the
//! other face. Open edges of a surface get an outer strut side (Blender's "Boundary" option), so
//! the result is a closed solid; with `boundary` off it is an open surface. Positions match
//! Blender's (Even and Relative Thickness included) to float precision.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use smallvec::{smallvec, SmallVec};
use std::collections::HashSet;

/// Options for [`wireframe_with`] (Blender's Wireframe modifier).
#[derive(Debug, Clone)]
pub struct WireframeOpts {
    pub thickness: f64,
    /// -1 (struts inside the surface) .. 1 (outside); 0 centres them.
    pub offset: f64,
    /// Keep the struts only (true) or unite them with the original solid.
    pub replace: bool,
    /// Even Thickness: mitre the inset at face corners (and open-edge corners) so the strut keeps
    /// its width; off, the inset runs along the corner bisector at plain half thickness.
    pub even: bool,
    /// Relative Thickness: scale everything at a vertex by the mean length of its edges.
    pub relative: bool,
    /// Boundary: close the open edges of a surface with an outer strut side. Off, those struts
    /// stay open and the result is an open surface.
    pub boundary: bool,
    /// Per-vertex thickness factor (Blender's vertex group: `factor + (1 - factor) * weight`),
    /// multiplying everything at the vertex like `relative`; one value per input vertex.
    pub vertex_factor: Option<Vec<f64>>,
    /// Crease Edges: the weight given (as the `crease_edge` layer) to the edges where the struts
    /// of neighbouring faces meet, for a later `subsurf` (Blender's `use_crease` / `crease_weight`).
    pub crease: Option<f64>,
    /// Material Offset: added to each strut face's material index (clamped to the part's
    /// materials).
    pub material_offset: i32,
}

impl Default for WireframeOpts {
    fn default() -> Self {
        Self { thickness: 0.02, offset: 0.0, replace: true, even: true, relative: false, boundary: true, vertex_factor: None, crease: None, material_offset: 0 }
    }
}

/// `wireframe(thickness, offset=0, replace=true)` with Blender's defaults for the other options.
pub fn wireframe(mesh: &PolyMesh, thickness: f64, offset: f64, replace: bool, op_id: u32) -> Result<PolyMesh, String> {
    wireframe_with(mesh, &WireframeOpts { thickness, offset, replace, ..Default::default() }, op_id)
}

fn miter(a: Vec3, b: Vec3, even: bool) -> Option<Vec3> {
    if even {
        let denom = 1.0 + a.dot(b);
        (denom >= 1e-9).then(|| (a + b) / denom)
    } else {
        let s = a + b;
        (s.len_sq() >= 1e-18).then(|| s.normalized())
    }
}

/// Wireframe with all options. Vertex positions follow Blender's Wireframe modifier: per vertex
/// an outer and an inner ridge point `v + n * ofs` (angle-weighted vertex normal, `ofs` from
/// `offset` as in Blender: inner at `-(1 - offset)/2 * t`, outer `t` further), per face corner a
/// point inset `t/2` into the face and moved along the vertex normal to the middle of the two,
/// and with `boundary` one outer point per open-edge vertex.
pub fn wireframe_with(mesh: &PolyMesh, o: &WireframeOpts, op_id: u32) -> Result<PolyMesh, String> {
    let (thickness, offset, replace) = (o.thickness, o.offset, o.replace);
    if !thickness.is_finite() || thickness <= 0.0 {
        return Err(format!("wireframe: thickness must be a positive length (got {thickness})"));
    }
    if !offset.is_finite() || !(-1.0..=1.0).contains(&offset) {
        return Err(format!("wireframe: offset must be between -1 and 1 (got {offset})"));
    }
    if mesh.faces.is_empty() {
        return Err("wireframe: the part has no faces".into());
    }
    let inv = MeshInvariants::compute(mesh);
    if inv.non_manifold_edges > 0 || inv.non_manifold_verts > 0 || !inv.consistent_winding {
        return Err(format!(
            "wireframe: needs a manifold, consistently wound mesh (NM={}, NMV={}, CW={})",
            inv.non_manifold_edges, inv.non_manifold_verts, inv.consistent_winding
        ));
    }
    if !replace && mesh.surface {
        return Err("wireframe: replace=false keeps the original, which needs a closed solid; this part is an open surface".into());
    }
    // Blender: ofs_orig = -((1 - offset) / 2) * t, ofs_new = ofs_orig + t.
    let h_bot = -((1.0 - offset) * 0.5) * thickness;
    let h_top = h_bot + thickness;
    let mid = 0.5 * (h_top + h_bot);
    let half_w = thickness * 0.5;

    let nf = mesh.faces.len();
    let nv = mesh.verts.len();
    let fnorm: Vec<Vec3> = (0..nf).map(|fi| mesh.face_normal(fi)).collect();
    if fnorm.iter().any(|n| n.len_sq() < 0.5) {
        return Err("wireframe: the part has a degenerate face (no normal)".into());
    }
    // Angle-weighted vertex normals (Blender's vertex normals).
    let mut vn = vec![Vec3::ZERO; nv];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            let p = mesh.verts[f.verts[(i + n - 1) % n]];
            let c = mesh.verts[f.verts[i]];
            let q = mesh.verts[f.verts[(i + 1) % n]];
            let ang = (p - c).normalized().dot((q - c).normalized()).clamp(-1.0, 1.0).facos();
            vn[f.verts[i]] += fnorm[fi] * ang;
        }
    }
    for v in &mut vn {
        *v = v.normalized();
    }
    // Relative Thickness: mean length of the edges at each vertex.
    let mut rf = vec![1.0f64; nv];
    if o.relative {
        let mut sum = vec![0.0f64; nv];
        let mut cnt = vec![0usize; nv];
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        for f in &mesh.faces {
            let n = f.verts.len();
            for i in 0..n {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
                if seen.insert(edge_key(a, b)) {
                    let l = (mesh.verts[a] - mesh.verts[b]).len();
                    sum[a] += l;
                    sum[b] += l;
                    cnt[a] += 1;
                    cnt[b] += 1;
                }
            }
        }
        for v in 0..nv {
            if cnt[v] > 0 {
                rf[v] = sum[v] / cnt[v] as f64;
            }
        }
    }
    if let Some(vf) = &o.vertex_factor {
        if vf.len() != nv || vf.iter().any(|f| !f.is_finite() || *f < 0.0) {
            return Err("wireframe: the vertex factors must be one finite value >= 0 per vertex".into());
        }
        for (r, f) in rf.iter_mut().zip(vf) {
            *r *= f;
        }
    }

    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    // Ridge vertices: top and bottom per original vertex.
    let mut vt = vec![usize::MAX; nv];
    let mut vb = vec![usize::MAX; nv];
    for v in 0..nv {
        if vn[v].len_sq() < 0.5 {
            continue;
        }
        vt[v] = out.add_vert(mesh.verts[v] + vn[v] * (h_top * rf[v]));
        vb[v] = out.add_vert(mesh.verts[v] + vn[v] * (h_bot * rf[v]));
    }
    let mat_max = i32::try_from(mesh.materials.len().saturating_sub(1)).unwrap_or(i32::MAX);
    let push = |out: &mut PolyMesh, verts: SmallVec<[usize; 4]>, src: &Face| {
        let lid = out.alloc_lineage();
        let mut f = Face::new(verts, lid, op_id);
        f.mat_id = if o.material_offset == 0 {
            src.mat_id
        } else {
            u16::try_from((i32::from(src.mat_id) + o.material_offset).clamp(0, mat_max)).unwrap_or(u16::MAX)
        };
        f.add_tag("wire");
        out.faces.push(f);
    };
    // Edges between a ridge point and a corner or open-edge point (Blender's creased edges).
    let mut crease_pairs: Vec<(usize, usize)> = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        let nrm = fnorm[fi];
        let pts: Vec<Vec3> = f.verts.iter().map(|&v| mesh.verts[v]).collect();
        // Small faces narrow the strut locally: at most 0.8 of the face's inradius estimate
        // 2A/P, so the inset polygon cannot collapse (Blender has no such clamp and overlaps).
        let perim: f64 = (0..n).map(|i| (pts[(i + 1) % n] - pts[i]).len()).sum();
        let clamp_w = 0.8 * 2.0 * mesh.face_area(fi) / perim.fmax(1e-300);
        // Inset corners in the face's plane.
        let mut inset: Vec<Vec3> = Vec::with_capacity(n);
        for i in 0..n {
            let p = pts[(i + n - 1) % n];
            let c = pts[i];
            let q = pts[(i + 1) % n];
            let in1 = nrm.cross((c - p).normalized()).normalized();
            let in2 = nrm.cross((q - c).normalized()).normalized();
            let Some(d) = miter(in1, in2, o.even) else {
                return Err(format!("wireframe: a face corner near ({:.3}, {:.3}, {:.3}) is too sharp to inset", c.x, c.y, c.z));
            };
            let w = (half_w * rf[f.verts[i]]).fmin(clamp_w);
            inset.push(c + d * w);
        }
        // The inset polygon must keep its orientation and not swallow an edge.
        for i in 0..n {
            let j = (i + 1) % n;
            if (inset[j] - inset[i]).dot(pts[j] - pts[i]) <= 1e-12 * (pts[j] - pts[i]).len_sq() {
                let c = pts[i];
                return Err(format!(
                    "wireframe: thickness {thickness} is too large for the face near ({:.3}, {:.3}, {:.3}): its struts would overlap; use a smaller thickness",
                    c.x, c.y, c.z
                ));
            }
        }
        // Blender moves each corner point along its vertex normal by the mid offset.
        let c: Vec<usize> = inset.iter().enumerate().map(|(i, &p)| out.add_vert(p + vn[f.verts[i]] * (mid * rf[f.verts[i]]))).collect();
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (f.verts[i], f.verts[j]);
            push(&mut out, smallvec![vt[a], vt[b], c[j], c[i]], f);
            push(&mut out, smallvec![vb[b], vb[a], c[i], c[j]], f);
            crease_pairs.push((vt[a], c[i]));
            crease_pairs.push((vb[a], c[i]));
        }
    }
    // Open edges (u -> v in their face's winding).
    let adj = mesh.build_adjacency();
    let mut boundary: Vec<(usize, usize)> = Vec::new();
    for (&(a, b), fs) in &adj.edge_faces {
        if fs.len() == 1 {
            let (u, v) = if adj.directed_counts.contains_key(&(a, b)) { (a, b) } else { (b, a) };
            boundary.push((u, v));
        }
    }
    boundary.sort_unstable();
    if o.boundary && !boundary.is_empty() {
        // One outer point per open-edge vertex: off the vertex along the bisector of its two open
        // edges, perpendicular to them in the plane of their faces (Blender's boundary tangent).
        let mut into: std::collections::HashMap<usize, (usize, usize)> = std::collections::HashMap::new(); // v -> (u, face)
        let mut from: std::collections::HashMap<usize, (usize, usize)> = std::collections::HashMap::new(); // u -> (v, face)
        for &(u, v) in &boundary {
            let fi = adj.edge_faces[&edge_key(u, v)][0];
            into.insert(v, (u, fi));
            from.insert(u, (v, fi));
        }
        let mut bo: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut verts: Vec<usize> = into.keys().copied().collect();
        verts.sort_unstable();
        for x in verts {
            let (Some(&(a, fa)), Some(&(b, fb))) = (into.get(&x), from.get(&x)) else {
                return Err("wireframe: an open edge loop is not closed".into());
            };
            let p = mesh.verts[x];
            let ta = (p - mesh.verts[a]).normalized();
            let tb = (mesh.verts[b] - p).normalized();
            let nface = (fnorm[fa] + fnorm[fb]).normalized();
            let tsum = (ta + tb).normalized();
            let mut d = tsum.cross(nface).normalized();
            if d.len_sq() < 0.5 {
                return Err(format!("wireframe: the open edge at ({:.3}, {:.3}, {:.3}) turns back on itself", p.x, p.y, p.z));
            }
            if o.even {
                let c = (1.0 - d.dot(ta).powi(2)).fmax(0.0).sqrt();
                if c < 1e-6 {
                    return Err(format!("wireframe: the open edge at ({:.3}, {:.3}, {:.3}) is too sharp", p.x, p.y, p.z));
                }
                d = d / c;
            }
            bo.insert(x, out.add_vert(p + d * (half_w * rf[x]) + vn[x] * (mid * rf[x])));
            crease_pairs.push((vt[x], bo[&x]));
            crease_pairs.push((vb[x], bo[&x]));
        }
        for &(u, v) in &boundary {
            let src = &mesh.faces[adj.edge_faces[&edge_key(u, v)][0]];
            push(&mut out, smallvec![vt[v], vt[u], bo[&u], bo[&v]], src);
            push(&mut out, smallvec![bo[&v], bo[&u], vb[u], vb[v]], src);
        }
    }
    if let Some(w) = o.crease {
        use crate::attributes::{self as at, AttrType, Domain, Role, CREASE_EDGE};
        let li = at::ensure_layer(&mut out, CREASE_EDGE, Domain::Edge, AttrType::Float, Role::Generic).map_err(|e| format!("wireframe: {e}"))?;
        let idx = at::edge_index(&at::mesh_edges(&out));
        let elems: Vec<usize> = crease_pairs.iter().filter_map(|&(a, b)| idx.get(&edge_key(a, b)).copied()).collect();
        #[expect(clippy::cast_possible_truncation, reason = "layers store single precision")]
        let wf = w.clamp(0.0, 1.0) as f32;
        at::write(&mut out, li, &elems, |_| [wf, 0.0, 0.0, 0.0]);
    }
    let open = !o.boundary && !boundary.is_empty();
    if open {
        crate::surface::mark_surface(&mut out);
        let winv = MeshInvariants::compute(&out);
        if !winv.is_valid_surface() {
            return Err(format!("wireframe: the struts do not form a valid surface (NM={}, NMV={})", winv.non_manifold_edges, winv.non_manifold_verts));
        }
        if !replace {
            return Err("wireframe: replace=false needs closed struts; keep boundary=true".into());
        }
    } else {
        out.ensure_outward_winding();
        let winv = MeshInvariants::compute(&out);
        if !winv.is_valid_solid() {
            return Err(format!(
                "wireframe: the struts do not form a valid solid (WT={}, NM={}, NMV={}); the thickness may be too large",
                winv.watertight, winv.non_manifold_edges, winv.non_manifold_verts
            ));
        }
    }
    if let (crate::boolean::OverlapCheck::Overlap, w) =
        crate::boolean::check_self_intersections_with_witness(&out, crate::boolean::SELF_INTERSECTION_BUDGET)
    {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        return Err(format!(
            "wireframe: struts of thickness {thickness} pass through each other{at} (faces too small or corners too sharp); use a smaller thickness"
        ));
    }
    if replace {
        return Ok(out);
    }
    crate::boolean::boolean_op(mesh, &out, crate::boolean::BoolOp::Union, Some("wire"), op_id)
}

/// Number of edges (struts) of a mesh, for reports.
pub fn edge_count(mesh: &PolyMesh) -> usize {
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            seen.insert(edge_key(f.verts[i], f.verts[(i + 1) % n]));
        }
    }
    seen.len()
}
