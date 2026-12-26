//! Operations on stored data layers (parity backlog F3, G10): Catmull-Clark subdivision that
//! honours per-edge and per-vertex crease weights and carries every layer with Blender's
//! (bilinear) rule.

use crate::fmath::Fmath;
use crate::attributes::{self as at, AttrType, Attributes, Domain, Layer, Role, CREASE_EDGE, CREASE_VERT};
use crate::marks::topo_hash;
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use smallvec::smallvec;
use std::collections::HashMap;

/// Subdivision sharpness of a crease weight `c` in `0..=1`: `10 * c^2`, as Blender (checked
/// against Blender 5.1 vertex positions); a crease of 1 stays sharp at every level.
pub fn crease_to_sharpness(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c >= 1.0 { f64::INFINITY } else { 10.0 * c * c }
}

/// One subdivided level: the new mesh and where its vertices, edges, faces and corners come
/// from (for the layer carry).
struct Step {
    mesh: PolyMesh,
    /// Per new face: (parent face, parent corner).
    face_src: Vec<(usize, usize)>,
    /// Parent edge keys in edge-point order.
    edge_keys: Vec<(usize, usize)>,
    n_verts: usize,
    n_faces: usize,
}

fn cc_step(mesh: &PolyMesh, crease_cos: Option<f64>, sharp: &HashMap<(usize, usize), f64>, vsharp: &[f64], op_id: u32) -> (Step, HashMap<(usize, usize), f64>, Vec<f64>) {
    let n_verts = mesh.verts.len();
    let n_faces = mesh.faces.len();
    let face_normals: Vec<Vec3> = if crease_cos.is_some() { (0..n_faces).map(|fi| mesh.face_normal(fi)).collect() } else { Vec::new() };
    let mut face_pts: Vec<Vec3> = Vec::with_capacity(n_faces);
    let mut v_face_sum = vec![Vec3::ZERO; n_verts];
    let mut v_face_cnt = vec![0u32; n_verts];
    let mut half: Vec<((usize, usize), usize)> = Vec::with_capacity(n_faces * 4);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        let mut sum = Vec3::ZERO;
        for &vi in &f.verts {
            sum += mesh.verts[vi];
        }
        let fp = if k > 0 { sum / (k as f64) } else { Vec3::ZERO };
        face_pts.push(fp);
        for i in 0..k {
            let (vi, vj) = (f.verts[i], f.verts[(i + 1) % k]);
            v_face_sum[vi] += fp;
            v_face_cnt[vi] += 1;
            if vi != vj {
                half.push((edge_key(vi, vj), fi));
            }
        }
    }
    half.sort_unstable_by_key(|h| h.0);
    let mut v_edge_sum = vec![Vec3::ZERO; n_verts];
    let mut v_edge_cnt = vec![0u32; n_verts];
    // Sharp incident edges per vertex: (sum of other ends' midpoints, count, sharpness sum, any infinite).
    let mut v_sharp_mid = vec![Vec3::ZERO; n_verts];
    let mut v_sharp_cnt = vec![0u32; n_verts];
    let mut v_sharp_sum = vec![0f64; n_verts];
    let mut v_inf_cnt = vec![0u32; n_verts];
    let mut edge_keys = Vec::new();
    let mut edge_pts = Vec::new();
    let mut edge_s = Vec::new();
    let mut i = 0;
    while i < half.len() {
        let key = half[i].0;
        let mut j = i + 1;
        while j < half.len() && half[j].0 == key {
            j += 1;
        }
        let run = j - i;
        let (u, v) = key;
        let mid = (mesh.verts[u] + mesh.verts[v]) * 0.5;
        let s = if run != 2 {
            f64::INFINITY
        } else {
            let angle_sharp = crease_cos.is_some_and(|ct| face_normals[half[i].1].dot(face_normals[half[i + 1].1]) < ct);
            if angle_sharp { f64::INFINITY } else { sharp.get(&key).copied().unwrap_or(0.0) }
        };
        let ep = if run == 2 {
            let smooth = (mesh.verts[u] + mesh.verts[v] + face_pts[half[i].1] + face_pts[half[i + 1].1]) * 0.25;
            if s >= 1.0 { mid } else if s > 0.0 { smooth.lerp(mid, s) } else { smooth }
        } else {
            mid
        };
        edge_keys.push(key);
        edge_pts.push(ep);
        edge_s.push(s);
        for x in [u, v] {
            v_edge_sum[x] += mid;
            v_edge_cnt[x] += 1;
            if s > 0.0 {
                v_sharp_mid[x] += mid;
                v_sharp_cnt[x] += 1;
                if s.is_infinite() {
                    v_inf_cnt[x] += 1;
                } else {
                    v_sharp_sum[x] += s;
                }
            }
        }
        i = j;
    }
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    out.surface = mesh.surface;
    for vi in 0..n_verts {
        let p = mesh.verts[vi];
        let smooth = if v_face_cnt[vi] > 0 && v_edge_cnt[vi] == v_face_cnt[vi] {
            let n = v_face_cnt[vi] as f64;
            (v_face_sum[vi] + v_edge_sum[vi] * 2.0) / (n * n) + p * ((n - 3.0) / n)
        } else {
            p
        };
        let cnt = v_sharp_cnt[vi];
        // Average sharpness of the sharp edges (infinite counts as >= 1).
        let avg = if v_inf_cnt[vi] > 0 { f64::INFINITY } else if cnt > 0 { v_sharp_sum[vi] / cnt as f64 } else { 0.0 };
        let mut np = if cnt >= 3 {
            if avg >= 1.0 { p } else { smooth.lerp(p, avg) }
        } else if cnt == 2 {
            let crease = v_sharp_mid[vi] * 0.25 + p * 0.5;
            if avg >= 1.0 { crease } else { smooth.lerp(crease, avg) }
        } else if cnt == 1 && v_inf_cnt[vi] == 1 {
            (v_sharp_mid[vi] + p) * 0.5
        } else {
            smooth
        };
        let vs = vsharp.get(vi).copied().unwrap_or(0.0);
        if vs >= 1.0 {
            np = p;
        } else if vs > 0.0 {
            np = np.lerp(p, vs);
        }
        out.verts.push(np);
    }
    let fp_base = out.verts.len();
    out.verts.extend_from_slice(&face_pts);
    let ep_base = out.verts.len();
    out.verts.extend_from_slice(&edge_pts);
    let mut face_src = Vec::with_capacity(n_faces * 4);
    let mut next_sharp: HashMap<(usize, usize), f64> = HashMap::new();
    for (ei, &(u, v)) in edge_keys.iter().enumerate() {
        let s = edge_s[ei];
        let ns = if s.is_infinite() { f64::INFINITY } else { (s - 1.0).fmax(0.0) };
        // Boundary and angle creases are found again at the next level; keep only weights.
        if ns > 0.0 && ns.is_finite() {
            next_sharp.insert(edge_key(u, ep_base + ei), ns);
            next_sharp.insert(edge_key(v, ep_base + ei), ns);
        } else if s.is_infinite() && sharp.get(&(u, v)).is_some_and(|x| x.is_infinite()) {
            next_sharp.insert(edge_key(u, ep_base + ei), f64::INFINITY);
            next_sharp.insert(edge_key(v, ep_base + ei), f64::INFINITY);
        }
    }
    for (fi, f) in mesh.faces.iter().enumerate() {
        let fp = fp_base + fi;
        let k = f.verts.len();
        for ci in 0..k {
            let (vc, vn, vp) = (f.verts[ci], f.verts[(ci + 1) % k], f.verts[(ci + k - 1) % k]);
            if vc == vn || vp == vc {
                continue;
            }
            let Ok(en) = edge_keys.binary_search(&edge_key(vc, vn)) else { continue };
            let Ok(ep) = edge_keys.binary_search(&edge_key(vp, vc)) else { continue };
            let mut nf = Face::new(smallvec![vc, ep_base + en, fp, ep_base + ep], f.lineage, op_id);
            nf.tags = f.tags.clone();
            nf.mat_id = f.mat_id;
            out.faces.push(nf);
            face_src.push((fi, ci));
        }
    }
    let mut next_v = vec![0f64; out.verts.len()];
    for (vi, nv) in next_v.iter_mut().enumerate().take(n_verts) {
        let vs = vsharp.get(vi).copied().unwrap_or(0.0);
        *nv = if vs.is_infinite() { vs } else { (vs - 1.0).fmax(0.0) };
    }
    (Step { mesh: out, face_src, edge_keys, n_verts, n_faces }, next_sharp, next_v)
}

fn avg_into(ty: AttrType, role: Role, c: usize, srcs: &[&[f32]], out: &mut Vec<f32>) {
    if role == Role::Members {
        // Vertex-group membership: in the group when any source vertex is.
        out.push(if srcs.iter().any(|s| s[0] > 0.5) { 1.0 } else { 0.0 });
        return;
    }
    let n = srcs.len().max(1) as f32;
    for k in 0..c {
        let v = srcs.iter().map(|s| s[k]).sum::<f32>() / n;
        out.push(match ty {
            AttrType::Int => v.round(),
            AttrType::Bool => {
                if v >= 0.5 { 1.0 } else { 0.0 }
            }
            _ => v,
        });
    }
}

/// Carry the layers of `parent` through one subdivided level (Blender's bilinear rule: original
/// vertices keep their values, edge points average their edge, face points their face; child
/// edges keep their parent edge's value, inner edges get 0; child faces their parent's).
fn carry_level(parent: &PolyMesh, layers: &[Layer], st: &Step) -> Vec<Layer> {
    let child = &st.mesh;
    let p_off = at::corner_offsets(parent);
    let p_edges = at::mesh_edges(parent);
    let p_eidx = at::edge_index(&p_edges);
    let c_edges = at::mesh_edges(child);
    let ep_base = st.n_verts + st.n_faces;
    let mut out = Vec::with_capacity(layers.len());
    for l in layers {
        let c = l.comps();
        let mut data: Vec<f32> = Vec::new();
        match l.domain {
            Domain::Point => {
                data.extend_from_slice(&l.data[..st.n_verts * c]);
                for f in &parent.faces {
                    let srcs: Vec<&[f32]> = f.verts.iter().map(|&v| l.get(v)).collect();
                    avg_into(l.ty, l.role, c, &srcs, &mut data);
                }
                for &(u, v) in &st.edge_keys {
                    avg_into(l.ty, l.role, c, &[l.get(u), l.get(v)], &mut data);
                }
            }
            Domain::Face => {
                for &(fi, _) in &st.face_src {
                    data.extend_from_slice(l.get(fi));
                }
            }
            Domain::Corner => {
                for &(fi, ci) in &st.face_src {
                    let k = parent.faces[fi].verts.len();
                    let at_c = |i: usize| l.get(p_off[fi] + (i % k));
                    let all: Vec<&[f32]> = (0..k).map(at_c).collect();
                    // Child corners: [v_curr, next edge point, face point, previous edge point].
                    data.extend_from_slice(at_c(ci));
                    avg_into(l.ty, l.role, c, &[at_c(ci), at_c(ci + 1)], &mut data);
                    avg_into(l.ty, l.role, c, &all, &mut data);
                    avg_into(l.ty, l.role, c, &[at_c(ci), at_c(ci + k - 1)], &mut data);
                }
            }
            Domain::Edge => {
                for &(a, b) in &c_edges {
                    // A child edge of a parent edge joins an original vertex and that edge's point.
                    let (lo, hi) = (a.min(b), a.max(b));
                    let val = if lo < st.n_verts && hi >= ep_base {
                        let (u, v) = st.edge_keys[hi - ep_base];
                        if lo == u || lo == v { p_eidx.get(&(u, v)).map(|&pi| l.get(pi)) } else { None }
                    } else {
                        None
                    };
                    match val {
                        Some(s) => data.extend_from_slice(s),
                        None => data.extend(std::iter::repeat_n(0.0, c)),
                    }
                }
            }
        }
        out.push(Layer { name: l.name.clone(), domain: l.domain, ty: l.ty, role: l.role, data });
    }
    out
}

/// Where a vertex of a subdivided level comes from (see [`carry_subdivided`]).
#[derive(Clone, Copy)]
pub(crate) enum VertSrc {
    /// An original vertex.
    Vert(usize),
    /// The point of a parent edge (its key).
    Edge(usize, usize),
    /// The point of a parent face.
    Face(usize),
}

/// [`carry_level`] for a level built elsewhere (multires): `vert_src` gives the origin of each
/// child vertex, `face_src` the (parent face, parent corner) of each child face, whose corners
/// are `[parent vertex, next edge point, face point, previous edge point]`. Same bilinear rule
/// as subsurf, so a multires level carries UVs exactly as `subsurf` does.
pub(crate) fn carry_subdivided(parent: &PolyMesh, layers: &[Layer], child: &PolyMesh, vert_src: &[VertSrc], face_src: &[(usize, usize)]) -> Vec<Layer> {
    let p_off = at::corner_offsets(parent);
    let p_eidx = at::edge_index(&at::mesh_edges(parent));
    let c_edges = at::mesh_edges(child);
    let mut out = Vec::with_capacity(layers.len());
    for l in layers {
        let c = l.comps();
        let mut data: Vec<f32> = Vec::new();
        match l.domain {
            Domain::Point => {
                for vs in vert_src {
                    match *vs {
                        VertSrc::Vert(v) => data.extend_from_slice(l.get(v)),
                        VertSrc::Edge(a, b) => avg_into(l.ty, l.role, c, &[l.get(a), l.get(b)], &mut data),
                        VertSrc::Face(fi) => {
                            let srcs: Vec<&[f32]> = parent.faces[fi].verts.iter().map(|&v| l.get(v)).collect();
                            avg_into(l.ty, l.role, c, &srcs, &mut data);
                        }
                    }
                }
            }
            Domain::Face => {
                for &(fi, _) in face_src {
                    data.extend_from_slice(l.get(fi));
                }
            }
            Domain::Corner => {
                for &(fi, ci) in face_src {
                    let k = parent.faces[fi].verts.len();
                    let at_c = |i: usize| l.get(p_off[fi] + (i % k));
                    let all: Vec<&[f32]> = (0..k).map(at_c).collect();
                    data.extend_from_slice(at_c(ci));
                    avg_into(l.ty, l.role, c, &[at_c(ci), at_c(ci + 1)], &mut data);
                    avg_into(l.ty, l.role, c, &all, &mut data);
                    avg_into(l.ty, l.role, c, &[at_c(ci), at_c(ci + k - 1)], &mut data);
                }
            }
            Domain::Edge => {
                for &(a, b) in &c_edges {
                    // A child edge of a parent edge joins an original vertex and that edge's point.
                    let val = match (vert_src.get(a), vert_src.get(b)) {
                        (Some(&VertSrc::Vert(u)), Some(&VertSrc::Edge(x, y))) | (Some(&VertSrc::Edge(x, y)), Some(&VertSrc::Vert(u))) if u == x || u == y => {
                            p_eidx.get(&(x, y)).map(|&pi| l.get(pi))
                        }
                        _ => None,
                    };
                    match val {
                        Some(v) => data.extend_from_slice(v),
                        None => data.extend(std::iter::repeat_n(0.0, c)),
                    }
                }
            }
        }
        out.push(Layer { name: l.name.clone(), domain: l.domain, ty: l.ty, role: l.role, data });
    }
    out
}

/// True when the mesh has crease weights (`crease_edge` or `crease_vert` with a value > 0).
pub fn has_creases(mesh: &PolyMesh) -> bool {
    [CREASE_EDGE, CREASE_VERT].iter().any(|n| at::layer(mesh, n).is_some_and(|l| l.data.iter().any(|&x| x > 0.0)))
}

/// Catmull-Clark subdivision (`levels` 1..=4) honouring the `crease_edge` / `crease_vert` layers
/// (semi-sharp creases: sharpness `10 * c^2`, one unit used per level; a crease of 1 is sharp at
/// every level) and the angle crease of `subsurf(crease=)`, carrying every layer. Without
/// crease layers the positions are those of [`crate::ops::subsurf_catmull_clark_creased`].
pub fn subsurf(mesh: &PolyMesh, levels: usize, crease_deg: Option<f64>, op_id: u32) -> PolyMesh {
    let mut out = subsurf_state(mesh, levels.min(4), crease_deg, op_id).0;
    if levels > 0 {
        let _ = subdivide_shape_keys(mesh, &mut out, |keyed| Ok(subsurf_state(keyed, levels.min(4), crease_deg, op_id).0.verts));
    }
    out
}

/// Shape keys through an operation that is linear in the cage positions (subdivision, the limit
/// surface): Blender runs the operation on the mixed shape, so each key's offsets in `out` become
/// `run(basis + offsets) - out` (the key's own interpolation is replaced). `run` gets `input` with
/// the key added to its positions and the shape keys removed; a result with another vertex count
/// leaves the carried offsets.
pub(crate) fn subdivide_shape_keys(input: &PolyMesh, out: &mut PolyMesh, run: impl Fn(&PolyMesh) -> Result<Vec<Vec3>, String>) -> Result<(), String> {
    let keys: Vec<usize> = at::layers(input).iter().enumerate().filter(|(_, l)| l.role == Role::ShapeKey && l.domain == Domain::Point && l.comps() >= 3).map(|(i, _)| i).collect();
    if keys.is_empty() {
        return Ok(());
    }
    let mut bare = input.clone();
    bare.attrs.layers.retain(|l| l.role != Role::ShapeKey);
    for ki in keys {
        let l = &at::layers(input)[ki];
        let mut keyed = bare.clone();
        for (v, p) in keyed.verts.iter_mut().enumerate() {
            let o = l.get(v);
            *p += Vec3::new(o[0] as f64, o[1] as f64, o[2] as f64);
        }
        let pk = run(&keyed)?;
        let Some(li) = out.attrs.layers.iter().position(|x| x.name == l.name && x.role == Role::ShapeKey && x.domain == Domain::Point) else { continue };
        let c = out.attrs.layers[li].comps();
        if pk.len() != out.verts.len() || out.attrs.layers[li].data.len() != pk.len() * c {
            continue;
        }
        for (v, q) in pk.iter().enumerate() {
            let d = *q - out.verts[v];
            out.attrs.layers[li].data[v * c..v * c + 3].copy_from_slice(&[d.x as f32, d.y as f32, d.z as f32]);
        }
    }
    Ok(())
}

/// Remaining crease sharpness after some levels: per edge (vertex pair of the result; boundary
/// and angle creases are not listed) and per vertex.
pub(crate) type Sharpness = (HashMap<(usize, usize), f64>, Vec<f64>);

/// [`subsurf`] without the level cap, also returning the remaining sharpness (for the limit
/// surface in `subsurf_limit`).
pub(crate) fn subsurf_state(mesh: &PolyMesh, levels: usize, crease_deg: Option<f64>, op_id: u32) -> (PolyMesh, Sharpness) {
    let edges = at::mesh_edges(mesh);
    let mut sharp: HashMap<(usize, usize), f64> = HashMap::new();
    if let Some(l) = at::layer(mesh, CREASE_EDGE) {
        let vals = at::adapt(mesh, l, Domain::Edge);
        for (i, &e) in edges.iter().enumerate() {
            let s = crease_to_sharpness(vals[i] as f64);
            if s > 0.0 {
                sharp.insert(e, s);
            }
        }
    }
    let vsharp: Vec<f64> = match at::layer(mesh, CREASE_VERT) {
        Some(l) => at::adapt(mesh, l, Domain::Point).iter().map(|&c| crease_to_sharpness(c as f64)).collect(),
        None => vec![0.0; mesh.verts.len()],
    };
    subsurf_continue(mesh, levels, crease_deg, (sharp, vsharp), op_id)
}

/// Continue subdividing `levels` more times from a given remaining sharpness.
pub(crate) fn subsurf_continue(mesh: &PolyMesh, levels: usize, crease_deg: Option<f64>, state: Sharpness, op_id: u32) -> (PolyMesh, Sharpness) {
    let cos = crease_deg.map(|d| d.to_radians().fcos());
    let (mut sharp, mut vsharp) = state;
    let creased = has_creases(mesh) || !sharp.is_empty() || vsharp.iter().any(|&s| s > 0.0);
    let mut cur = mesh.clone();
    let mut layers: Vec<Layer> = at::layers(mesh).to_vec();
    for _ in 0..levels {
        let (mut st, ns, nv) = cc_step(&cur, cos, &sharp, &vsharp, op_id);
        if !creased {
            let exact = crate::ops::subsurf_catmull_clark_creased(&cur, 1, crease_deg, op_id);
            if exact.verts.len() == st.mesh.verts.len() {
                st.mesh.verts = exact.verts;
            }
        }
        let new_layers = carry_level(&cur, &layers, &st);
        cur = st.mesh;
        cur.attrs = Attributes { topo: topo_hash(&cur), layers: new_layers.clone(), bones: mesh.attrs.bones.clone(), shape_meta: mesh.attrs.shape_meta.clone(), vgroup_locks: mesh.attrs.vgroup_locks.clone() };
        layers = new_layers;
        sharp = ns;
        vsharp = nv;
    }
    if layers.is_empty() && mesh.attrs.bones.is_empty() {
        cur.attrs = Attributes::default();
    }
    (cur, (sharp, vsharp))
}
