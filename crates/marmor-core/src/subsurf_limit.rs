//! Catmull-Clark limit surface (Blender's Subdivision Surface `use_limit_surface`): every vertex
//! of the subdivided mesh is moved to the point of the limit surface it converges to.
//!
//! Smooth vertices use the quad limit mask `(n² v + 4 Σ e + Σ d) / (n (n + 5))` (edge neighbours
//! `e`, diagonal neighbours `d`); vertices on exactly two sharp edges (boundary, angle crease or a
//! crease of weight 1) the cubic B-spline mask `(e0 + 4 v + e1) / 6` along them; vertices on three
//! or more sharp edges, or with a vertex crease of 1, stay. Semi-sharp creases still active at the
//! last level are subdivided further, as Blender does, up to its Quality level (default 3, counted
//! from the base mesh); sharpness left after that is ignored, then the masks apply (checked against
//! Blender 5.1 to 1e-6 on a cube, an L-shape, an icosphere, a box with creases 0.3, 0.5 and 1, and
//! an all-creased box at 0.7 and 0.9 with Quality 3, 5 and 6). One difference: a corner of an open mesh touching a single
//! face (the corner of a plane) lands within ~0.2% of the face size of Blender's, which evaluates
//! those irregular corners with an approximate patch.

use crate::fmath::Fmath;
use crate::attr_tools::{subsurf_continue, Sharpness};
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::HashMap;

/// Most faces the extra refinement for semi-sharp creases may build.
const MAX_LIMIT_FACES: usize = 4_000_000;

/// Catmull-Clark subdivision (`levels` 1..=4, honouring crease layers and the angle crease like
/// [`crate::attr_tools::subsurf`]) with every vertex moved onto the limit surface.
pub fn subsurf_limit(mesh: &PolyMesh, levels: usize, crease_deg: Option<f64>, op_id: u32) -> Result<PolyMesh, String> {
    subsurf_ex(mesh, &SubsurfOpts { levels, crease_deg, limit: true, ..Default::default() }, op_id)
}

/// Options of Blender's Subdivision Surface modifier that [`subsurf_ex`] honours.
#[derive(Debug, Clone)]
pub struct SubsurfOpts {
    pub levels: usize,
    /// Marmor's angle crease (`subsurf(crease=)`), degrees.
    pub crease_deg: Option<f64>,
    /// Use Limit Surface.
    pub limit: bool,
    /// Simple subdivision type: Catmull-Clark topology (a triangle becomes three quads, an n-gon
    /// n quads) with no smoothing: edge points at edge midpoints, face points at face centroids.
    pub simple: bool,
    /// Boundary Smooth "Keep Corners": a boundary vertex with one face stays a sharp corner.
    pub preserve_corners: bool,
    /// Use Creases: honour the `crease_edge` / `crease_vert` layers.
    pub use_creases: bool,
    /// Quality (Blender's adaptive isolation level, default 3): with the limit surface, semi-sharp
    /// creases are refined until this many levels in all; sharpness still left then is ignored
    /// (smooth), as in Blender. Higher values approach the exact semi-sharp limit.
    pub quality: usize,
    /// UV Smooth (Blender's default Keep Boundaries).
    pub uv_smooth: UvSmooth,
}

impl Default for SubsurfOpts {
    fn default() -> Self {
        Self { levels: 1, crease_deg: None, limit: false, simple: false, preserve_corners: false, use_creases: true, quality: 3, uv_smooth: UvSmooth::default() }
    }
}

/// Initial crease sharpness from the layers (none when `use_creases` is off).
fn initial_state(mesh: &PolyMesh, use_creases: bool) -> Sharpness {
    use crate::attributes::{self as at, Domain, CREASE_EDGE, CREASE_VERT};
    let mut sharp: HashMap<(usize, usize), f64> = HashMap::default();
    let mut vsharp = vec![0.0; mesh.verts.len()];
    if use_creases {
        if let Some(l) = at::layer(mesh, CREASE_EDGE) {
            let vals = at::adapt(mesh, l, Domain::Edge);
            for (i, &e) in at::mesh_edges(mesh).iter().enumerate() {
                let s = crate::attr_tools::crease_to_sharpness(vals[i] as f64);
                if s > 0.0 {
                    sharp.insert(e, s);
                }
            }
        }
        if let Some(l) = at::layer(mesh, CREASE_VERT) {
            vsharp = at::adapt(mesh, l, Domain::Point).iter().map(|&c| crate::attr_tools::crease_to_sharpness(c as f64)).collect();
        }
    }
    (sharp, vsharp)
}

/// Subdivision Surface with Blender's options (see [`SubsurfOpts`]).
///
/// Shape keys: Blender subdivides the mixed shape. Subdivision (and the limit surface) is linear
/// in the cage positions once the creases are fixed, so each key's offsets become the subdivided
/// keyed shape minus the subdivided basis, with the creases (layers and `crease=` angle) taken
/// from the basis: mixing after `subsurf` gives Blender's subdivided mix.
pub fn subsurf_ex(mesh: &PolyMesh, o: &SubsurfOpts, op_id: u32) -> Result<PolyMesh, String> {
    let mut out = subsurf_core(mesh, mesh, o, op_id)?;
    if o.levels.min(4) > 0 {
        crate::attr_tools::subdivide_shape_keys(mesh, &mut out, |keyed| subsurf_core(keyed, mesh, o, op_id).map(|m| m.verts))?;
    }
    Ok(out)
}

/// [`subsurf_ex`] without the shape-key pass: the positions of `mesh`, the crease layers, the
/// angle creases and the corners of `src` (same topology).
fn subsurf_core(mesh: &PolyMesh, src: &PolyMesh, o: &SubsurfOpts, op_id: u32) -> Result<PolyMesh, String> {
    let levels = o.levels.min(4);
    if levels == 0 {
        return Ok(mesh.clone());
    }
    if o.simple {
        // Every edge and vertex infinitely sharp, level by level: the linear split.
        let mut cur = mesh.clone();
        for _ in 0..levels {
            let sharp: HashMap<(usize, usize), f64> = crate::attributes::mesh_edges(&cur).into_iter().map(|e| (e, f64::INFINITY)).collect();
            let vs = vec![f64::INFINITY; cur.verts.len()];
            cur = subsurf_continue(&cur, 1, None, (sharp, vs), op_id).0;
        }
        return Ok(cur);
    }
    let mut state = initial_state(src, o.use_creases);
    if o.preserve_corners {
        let mut faces_at = vec![0usize; mesh.verts.len()];
        for f in &mesh.faces {
            for &v in &f.verts {
                faces_at[v] += 1;
            }
        }
        let mut edge_faces: HashMap<(usize, usize), usize> = HashMap::default();
        for f in &mesh.faces {
            let k = f.verts.len();
            for i in 0..k {
                *edge_faces.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default() += 1;
            }
        }
        let mut boundary = vec![false; mesh.verts.len()];
        for (&(a, b), &c) in &edge_faces {
            if c == 1 {
                boundary[a] = true;
                boundary[b] = true;
            }
        }
        for v in 0..mesh.verts.len() {
            if boundary[v] && faces_at[v] == 1 {
                state.1[v] = f64::INFINITY;
            }
        }
    }
    // `crease=angle`: every input edge whose faces meet at `angle` degrees or more is fully sharp
    // (Blender's edge crease 1), and its sub-edges stay so at every level; the angle is not
    // measured again on the subdivided mesh.
    if let Some(deg) = o.crease_deg {
        angle_creases(src, deg, &mut state.0);
    }
    let (mut out, state) = subsurf_continue(mesh, levels, None, state, op_id);
    if o.limit {
        out.verts = limit_positions(&out, None, state, o.quality.saturating_sub(levels), op_id)?;
    }
    smooth_uvs(mesh, &mut out, o, op_id)?;
    Ok(out)
}

/// Blender's UV Smooth of the Subdivision Surface modifier (OpenSubdiv face-varying linear
/// interpolation): which UV vertices stay linear while the rest are smoothed like positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UvSmooth {
    /// UVs interpolated linearly (Blender's None).
    None,
    /// Only UV island corners stay sharp (Keep Corners).
    Corners,
    /// Corners and junctions of three or more islands (Keep Corners, Junctions).
    CornersJunctions,
    /// Also concave island corners (Keep Corners, Junctions, Concave).
    CornersJunctionsConcave,
    /// Island boundaries stay linear (Keep Boundaries, Blender's default).
    #[default]
    Boundaries,
    /// Everything smoothed, boundaries as creases (All).
    All,
}

impl UvSmooth {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "none" | "linear" => Self::None,
            "corners" | "keep_corners" | "preserve_corners" => Self::Corners,
            "corners_junctions" | "keep_corners_junctions" | "preserve_corners_and_junctions" => Self::CornersJunctions,
            "corners_junctions_concave" | "keep_corners_junctions_concave" | "preserve_corners_junctions_and_concave" => Self::CornersJunctionsConcave,
            "boundaries" | "keep_boundaries" | "preserve_boundaries" => Self::Boundaries,
            "all" | "smooth_all" => Self::All,
            o => {
                return Err(format!(
                    "uv_smooth must be \"none\", \"keep_corners\", \"keep_corners_junctions\", \"keep_corners_junctions_concave\", \"keep_boundaries\" or \"all\" (got \"{o}\")"
                ))
            }
        })
    }
}

/// The UV mesh of one corner layer (u, v, flag per corner): a vertex per UV value of each mesh
/// vertex, the faces of `mesh`; with, per UV vertex, its mesh vertex. `None` when some corner has
/// no UV. As Blender's subdivision converter (`BKE_mesh_uv_vert_map_create`, limit
/// `STD_UV_CONNECT_LIMIT`, with winding), a corner shares a value when both UV components are
/// within 1e-4 of the value's first UV and its face has the same UV winding.
fn uv_mesh(mesh: &PolyMesh, data: &[f32]) -> Option<(PolyMesh, Vec<usize>)> {
    const LIMIT: f32 = 1e-4;
    /// (u, v, winding, UV vertex id) of one value.
    type UvValue = (f32, f32, bool, usize);
    // Per mesh vertex: its values.
    let mut values: Vec<smallvec::SmallVec<[UvValue; 2]>> = vec![smallvec::SmallVec::new(); mesh.verts.len()];
    let mut m = PolyMesh::new();
    let mut src = Vec::new();
    let mut c = 0usize;
    for f in &mesh.faces {
        let k = f.verts.len();
        let uv = data.get(c * 3..(c + k) * 3)?;
        if (0..k).any(|i| uv[i * 3 + 2] == 0.0) {
            return None;
        }
        // UV winding: the sign of the face's area in UV space.
        let area: f32 = (0..k).map(|i| uv[i * 3] * uv[((i + 1) % k) * 3 + 1] - uv[((i + 1) % k) * 3] * uv[i * 3 + 1]).sum();
        let wind = area > 0.0;
        let mut fv: smallvec::SmallVec<[usize; 4]> = smallvec::SmallVec::new();
        for (i, &v) in f.verts.iter().enumerate() {
            let (u, w) = (uv[i * 3], uv[i * 3 + 1]);
            let id = match values[v].iter().find(|x| (x.0 - u).abs() < LIMIT && (x.1 - w).abs() < LIMIT && x.2 == wind) {
                Some(x) => x.3,
                None => {
                    src.push(v);
                    let id = m.add_vert(Vec3::new(f64::from(u), f64::from(w), 0.0));
                    values[v].push((u, w, wind, id));
                    id
                }
            };
            fv.push(id);
        }
        c += k;
        m.add_face(fv, 0, None);
    }
    Some((m, src))
}

/// UV vertices that stay linear under `rule` (OpenSubdiv's face-varying rules; island
/// boundaries are creases already): a corner is a value whose faces are one face; a junction a
/// vertex with three or more values; Concave (`LINEAR_CORNERS_PLUS2`) also sharpens both values of
/// a two-value vertex when either is a corner, and a dart (an interior vertex with one value on a
/// UV seam that ends there). `mesh_boundary`: per UV vertex, whether its mesh vertex is on an open
/// edge of the mesh.
fn uv_sharp_verts(uvm: &PolyMesh, src: &[usize], rule: UvSmooth, mesh_boundary: &[bool]) -> Vec<bool> {
    let n = uvm.verts.len();
    let mut edge_faces: HashMap<(usize, usize), usize> = HashMap::default();
    let mut faces_at = vec![0usize; n];
    for f in &uvm.faces {
        let k = f.verts.len();
        for i in 0..k {
            *edge_faces.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default() += 1;
            faces_at[f.verts[i]] += 1;
        }
    }
    let mut boundary = vec![false; n];
    for (&(a, b), &c) in &edge_faces {
        if c == 1 {
            boundary[a] = true;
            boundary[b] = true;
        }
    }
    // Per mesh vertex: its number of values and whether any of them is a corner.
    let mut values_at: HashMap<usize, (usize, bool)> = HashMap::default();
    for (v, &s) in src.iter().enumerate() {
        let e = values_at.entry(s).or_default();
        e.0 += 1;
        e.1 |= boundary[v] && faces_at[v] == 1;
    }
    (0..n)
        .map(|v| {
            if !boundary[v] {
                return false;
            }
            let corner = faces_at[v] == 1;
            let (count, any_corner) = values_at.get(&src[v]).copied().unwrap_or((0, false));
            let junction = count >= 3;
            let concave = (count == 2 && any_corner) || (count == 1 && !mesh_boundary.get(v).copied().unwrap_or(false));
            match rule {
                UvSmooth::None | UvSmooth::Boundaries => true,
                UvSmooth::All => false,
                UvSmooth::Corners => corner,
                UvSmooth::CornersJunctions => corner || junction,
                UvSmooth::CornersJunctionsConcave => corner || junction || concave,
            }
        })
        .collect()
}

/// Recompute every UV map of `out` (subdivided from `mesh` with `o`) by Blender's face-varying
/// rule: the UV mesh is subdivided like the positions (same creases), its island boundaries are
/// creases, and the UV vertices `o.uv_smooth` keeps sharp (all boundaries by default) stay put
/// at every level.
fn smooth_uvs(mesh: &PolyMesh, out: &mut PolyMesh, o: &SubsurfOpts, op_id: u32) -> Result<(), String> {
    use crate::attributes::{Domain, Role};
    if o.uv_smooth == UvSmooth::None || o.simple {
        return Ok(());
    }
    let names: Vec<String> = mesh
        .attrs
        .layers
        .iter()
        .filter(|l| l.role == Role::Internal && l.domain == Domain::Corner && l.name.starts_with("!uv"))
        .map(|l| l.name.clone())
        .collect();
    let (mut mesh_sharp, mesh_vsharp) = initial_state(mesh, o.use_creases);
    if let Some(deg) = o.crease_deg {
        angle_creases(mesh, deg, &mut mesh_sharp);
    }
    // Mesh vertices on an open edge (a UV boundary there is not a seam).
    let mut mesh_open = vec![false; mesh.verts.len()];
    {
        let mut ef: HashMap<(usize, usize), usize> = HashMap::default();
        for f in &mesh.faces {
            let k = f.verts.len();
            for i in 0..k {
                *ef.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default() += 1;
            }
        }
        for (&(a, b), &c) in &ef {
            if c == 1 {
                mesh_open[a] = true;
                mesh_open[b] = true;
            }
        }
    }
    for name in names {
        let Some(layer) = mesh.attrs.layers.iter().find(|l| l.name == name) else { continue };
        let Some((uvm, src)) = uv_mesh(mesh, &layer.data) else { continue };
        // The mesh's creases apply to the UV mesh's matching edges and vertices.
        let mut sharp: HashMap<(usize, usize), f64> = HashMap::default();
        for f in &uvm.faces {
            let k = f.verts.len();
            for i in 0..k {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
                if let Some(&s) = mesh_sharp.get(&edge_key(src[a], src[b])) {
                    sharp.insert(edge_key(a, b), s);
                }
            }
        }
        let mut cur = uvm;
        let mut csrc_vs: Vec<f64> = src.iter().map(|&v| mesh_vsharp.get(v).copied().unwrap_or(0.0)).collect();
        let mut cur_src = Some(src);
        for _ in 0..o.levels.min(4) {
            let fixed = match cur_src.as_ref() {
                Some(s) => uv_sharp_verts(&cur, s, o.uv_smooth, &s.iter().map(|&v| mesh_open[v]).collect::<Vec<_>>()),
                // Below the first level only island boundaries can be kept linear.
                None => uv_sharp_verts(&cur, &(0..cur.verts.len()).collect::<Vec<_>>(), if o.uv_smooth == UvSmooth::Boundaries { UvSmooth::Boundaries } else { UvSmooth::All }, &[]),
            };
            for (v, &fx) in fixed.iter().enumerate() {
                if fx {
                    csrc_vs[v] = f64::INFINITY;
                }
            }
            let (next, (ns, nv)) = subsurf_continue(&cur, 1, None, (sharp, csrc_vs), op_id);
            cur = next;
            sharp = ns;
            csrc_vs = nv;
            cur_src = None;
        }
        let pos = if o.limit {
            let fixed = if o.uv_smooth == UvSmooth::Boundaries {
                uv_sharp_verts(&cur, &(0..cur.verts.len()).collect::<Vec<_>>(), UvSmooth::Boundaries, &[])
            } else {
                vec![false; cur.verts.len()]
            };
            for (v, &fx) in fixed.iter().enumerate() {
                if fx {
                    csrc_vs[v] = f64::INFINITY;
                }
            }
            limit_positions(&cur, None, (sharp, csrc_vs), o.quality.saturating_sub(o.levels), op_id)?
        } else {
            cur.verts.clone()
        };
        if cur.faces.len() != out.faces.len() {
            continue;
        }
        let data: Vec<f32> = cur.faces.iter().flat_map(|f| f.verts.iter().flat_map(|&v| [pos[v].x as f32, pos[v].y as f32, 1.0])).collect();
        if let Some(l) = out.attrs.layers.iter_mut().find(|l| l.name == name) {
            if l.data.len() == data.len() {
                l.data = data;
            }
        }
    }
    Ok(())
}

/// Marks every edge between two faces meeting at `deg` degrees or more (dihedral, from the face
/// normals) as infinitely sharp.
fn angle_creases(mesh: &PolyMesh, deg: f64, sharp: &mut HashMap<(usize, usize), f64>) {
    let cos = deg.to_radians().fcos();
    let mut ef: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            ef.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default().push(fi);
        }
    }
    let normals: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
    for (e, fs) in ef {
        if fs.len() == 2 && normals[fs[0]].dot(normals[fs[1]]) <= cos {
            sharp.insert(e, f64::INFINITY);
        }
    }
}

/// Limit position of every vertex of `mesh` (the result of some subdivision levels with the
/// remaining sharpness `state`).
fn limit_positions(mesh: &PolyMesh, crease_deg: Option<f64>, state: Sharpness, max_extra: usize, op_id: u32) -> Result<Vec<Vec3>, String> {
    let n = mesh.verts.len();
    let finite_max = state.0.values().chain(state.1.iter()).copied().filter(|s| s.is_finite() && *s > 0.0).fold(0.0f64, f64::fmax);
    // Blender refines semi-sharp creases only to its Quality level (counted from the base mesh).
    let mut extra = (finite_max.ceil() as usize).min(max_extra);
    if mesh.faces.iter().any(|f| f.verts.len() != 4) {
        extra = extra.max(1);
    }
    let (fine, (sharp, vsharp)) = if extra > 0 {
        let est = mesh.faces.len().saturating_mul(4usize.saturating_pow(extra as u32));
        if est > MAX_LIMIT_FACES {
            return Err(format!(
                "limit_surface: the semi-sharp creases need {extra} more levels (~{est} faces); use crease weights of 1 or 0, or limit_surface=false"
            ));
        }
        let mut bare = mesh.clone();
        bare.attrs = Default::default();
        subsurf_continue(&bare, extra, crease_deg, state, op_id)
    } else {
        (mesh.clone(), state)
    };
    // Semi-sharp sharpness still left at Blender's Quality level is dropped: Blender (OpenSubdiv
    // adaptive isolation) evaluates those edges as smooth there. Infinitely sharp edges stay.
    let sharp: HashMap<(usize, usize), f64> = sharp.into_iter().filter(|(_, s)| !s.is_finite()).collect();
    let vsharp: Vec<f64> = vsharp.into_iter().map(|s| if s.is_finite() { 0.0 } else { s }).collect();
    let pos = masks(&fine, crease_deg, &sharp, &vsharp);
    Ok(pos[..n].to_vec())
}

/// Apply the limit masks to a mesh whose remaining sharpness is 0 or infinite.
fn masks(m: &PolyMesh, crease_deg: Option<f64>, sharp: &HashMap<(usize, usize), f64>, vsharp: &[f64]) -> Vec<Vec3> {
    let nv = m.verts.len();
    let cos = crease_deg.map(|d| d.to_radians().fcos());
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a != b {
                edge_faces.entry(edge_key(a, b)).or_default().push(fi);
            }
        }
    }
    let normals: Vec<Vec3> = if cos.is_some() { (0..m.faces.len()).map(|fi| m.face_normal(fi)).collect() } else { Vec::new() };
    let mut nbrs: Vec<Vec<usize>> = vec![Vec::new(); nv];
    let mut sharp_nbrs: Vec<Vec<usize>> = vec![Vec::new(); nv];
    let mut manifold = vec![true; nv];
    for (&(a, b), fs) in &edge_faces {
        nbrs[a].push(b);
        nbrs[b].push(a);
        let is_sharp = fs.len() != 2
            || sharp.get(&(a, b)).is_some_and(|s| *s > 0.0)
            || cos.is_some_and(|ct| normals[fs[0]].dot(normals[fs[1]]) < ct);
        if is_sharp {
            sharp_nbrs[a].push(b);
            sharp_nbrs[b].push(a);
        }
        if fs.len() > 2 {
            manifold[a] = false;
            manifold[b] = false;
        }
    }
    // Neighbours in index order: the sums below must not depend on hash iteration order.
    for l in nbrs.iter_mut().chain(sharp_nbrs.iter_mut()) {
        l.sort_unstable();
    }
    let mut diag = vec![Vec3::ZERO; nv];
    let mut quads = vec![0usize; nv];
    let mut other = vec![false; nv];
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let v = f.verts[i];
            if k == 4 {
                diag[v] += m.verts[f.verts[(i + 2) % 4]];
                quads[v] += 1;
            } else {
                other[v] = true;
            }
        }
    }
    (0..nv)
        .map(|v| {
            let p = m.verts[v];
            if !manifold[v] || vsharp.get(v).is_some_and(|s| *s > 0.0) || nbrs[v].is_empty() {
                return p;
            }
            let s = &sharp_nbrs[v];
            match s.len() {
                0 | 1 => {
                    let n = nbrs[v].len();
                    if other[v] || quads[v] != n {
                        return p;
                    }
                    let nf = n as f64;
                    let e = nbrs[v].iter().fold(Vec3::ZERO, |acc, &u| acc + m.verts[u]);
                    (p * (nf * nf) + e * 4.0 + diag[v]) / (nf * (nf + 5.0))
                }
                2 => (m.verts[s[0]] + p * 4.0 + m.verts[s[1]]) / 6.0,
                _ => p,
            }
        })
        .collect()
}
