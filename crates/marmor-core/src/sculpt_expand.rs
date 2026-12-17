//! Sculpt Expand: Blender 5.1's `SCULPT_OT_expand` (`editors/sculpt_paint/mesh/sculpt_expand.cc`)
//! for scripts, on the float point layer `sculpt_mask` or the int face layer `face_set`.
//!
//! Blender's Expand is modal: it starts at the vertex under the cursor, builds a falloff over the
//! mesh from it (geodesic distance, edge hops, normals, ...) and, while the mouse moves, enables
//! every element whose falloff is below the falloff of the vertex now under the cursor; a click
//! confirms. A script gives both vertices (the nearest vertex to `from` and to `to`); no `to` is
//! Blender's cursor-off-the-mesh case, where every element of the active part is enabled.
//!
//! Ported for meshes (not multires grids or dyntopo, which Marmor's parts never are). Marmor has no
//! hidden faces or vertices, no brush textures (texture distortion 0) and no transform pivot, so
//! those branches drop out. Interactive-only parts of the operator (the modal keys: loop count,
//! recursion steps, snapping to face sets, moving the origin, texture distortion, the brush curve
//! gradient) have no script form.

use crate::fmath::Fmath;
use crate::mask_filter::vert_neighbors;
use crate::mesh::PolyMesh;
use std::collections::VecDeque;

/// Blender's `SCULPT_EXPAND_LOOP_THRESHOLD`.
const LOOP_THRESHOLD: f32 = 0.00001;
/// Blender's `SCULPT_EXPAND_NORMALS_FALLOFF_EDGE_SENSITIVITY`.
const NORMALS_EDGE_SENSITIVITY: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falloff {
    Geodesic,
    Topology,
    TopologyDiagonals,
    Normals,
    Spherical,
    BoundaryTopology,
    BoundaryFaceSet,
    ActiveFaceSet,
}

impl Falloff {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "geodesic" | "geodesics" => Self::Geodesic,
            "topology" => Self::Topology,
            "topology_diagonals" | "diagonals" => Self::TopologyDiagonals,
            "normals" => Self::Normals,
            "spherical" | "sphere" => Self::Spherical,
            "boundary_topology" => Self::BoundaryTopology,
            "boundary_face_set" => Self::BoundaryFaceSet,
            "active_face_set" => Self::ActiveFaceSet,
            o => {
                return Err(format!(
                    "falloff_type is geodesic, topology, topology_diagonals, normals, spherical, boundary_topology, boundary_face_set or active_face_set (got '{o}')"
                ))
            }
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Geodesic => "geodesic",
            Self::Topology => "topology",
            Self::TopologyDiagonals => "topology_diagonals",
            Self::Normals => "normals",
            Self::Spherical => "spherical",
            Self::BoundaryTopology => "boundary_topology",
            Self::BoundaryFaceSet => "boundary_face_set",
            Self::ActiveFaceSet => "active_face_set",
        }
    }
    /// Blender's `check_topology_islands`: these falloffs leave other loose parts alone.
    fn checks_islands(self) -> bool {
        matches!(self, Self::Geodesic | Self::Topology | Self::TopologyDiagonals | Self::BoundaryTopology | Self::Normals)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Mask,
    FaceSets,
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub target: Target,
    pub falloff: Falloff,
    pub invert: bool,
    /// Preserve Previous (`use_mask_preserve`).
    pub preserve: bool,
    /// Falloff Gradient (`use_falloff_gradient`).
    pub gradient: bool,
    /// Modify Active (`use_modify_active`).
    pub modify_active: bool,
    /// Auto Create (`use_auto_mask`).
    pub auto_mask: bool,
    /// Normal Smooth (`normal_falloff_smooth`, 0..10).
    pub normal_smooth: usize,
    /// Mesh symmetry (Blender's X / Y / Z mirror of the mesh).
    pub symmetry: [bool; 3],
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            target: Target::Mask,
            falloff: Falloff::Geodesic,
            invert: false,
            preserve: false,
            gradient: false,
            modify_active: false,
            auto_mask: false,
            normal_smooth: 2,
            symmetry: [false; 3],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// The falloff used (a start on an open boundary switches to boundary_topology, as Blender).
    pub falloff: Option<Falloff>,
    pub enabled: usize,
    /// The face set written (face set target).
    pub face_set: Option<i32>,
}

/// Mesh adjacency in Blender's order.
struct Topo {
    nbrs: Vec<Vec<usize>>,
    vert_faces: Vec<Vec<usize>>,
    boundary: Vec<bool>,
    island: Vec<usize>,
}

impl Topo {
    fn new(mesh: &PolyMesh) -> Topo {
        let n = mesh.verts.len();
        let nbrs = vert_neighbors(mesh);
        let mut vert_faces: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut edge_count: std::collections::HashMap<(usize, usize), u32> = std::collections::HashMap::new();
        for (fi, f) in mesh.faces.iter().enumerate() {
            let k = f.verts.len();
            for i in 0..k {
                vert_faces[f.verts[i]].push(fi);
                let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
                *edge_count.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let mut boundary = vec![false; n];
        for (&(a, b), &c) in &edge_count {
            if c == 1 {
                boundary[a] = true;
                boundary[b] = true;
            }
        }
        // Islands: connected through faces.
        let mut island = vec![usize::MAX; n];
        let mut id = 0;
        for s in 0..n {
            if island[s] != usize::MAX {
                continue;
            }
            island[s] = id;
            let mut q = vec![s];
            while let Some(v) = q.pop() {
                for &u in &nbrs[v] {
                    if island[u] == usize::MAX {
                        island[u] = id;
                        q.push(u);
                    }
                }
            }
            id += 1;
        }
        Topo { nbrs, vert_faces, boundary, island }
    }
}

fn p32(mesh: &PolyMesh, v: usize) -> [f32; 3] {
    let p = mesh.verts[v];
    [p.x as f32, p.y as f32, p.z as f32]
}

fn dist32(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// The nearest vertex to `p` (lowest index on a tie).
pub fn nearest_vert(mesh: &PolyMesh, p: crate::math::Vec3) -> Option<usize> {
    (0..mesh.verts.len()).min_by(|&a, &b| (mesh.verts[a] - p).len_sq().total_cmp(&(mesh.verts[b] - p).len_sq()))
}

/// The face under a point on the surface (Blender's face under the cursor, whose face set is the
/// active one): the face nearest `p`, a tie going to the face whose centre is nearer.
pub fn face_at(mesh: &PolyMesh, p: crate::math::Vec3) -> Option<usize> {
    let key = |fi: usize| {
        let f = &mesh.faces[fi];
        let a = mesh.verts[f.verts[0]];
        let mut d = f64::MAX;
        for i in 1..f.verts.len().saturating_sub(1) {
            let q = crate::bvh::closest_pt_on_tri(p, a, mesh.verts[f.verts[i]], mesh.verts[f.verts[i + 1]]);
            d = d.fmin((q - p).len_sq());
        }
        let c = f.verts.iter().fold(crate::math::Vec3::ZERO, |s, &v| s + mesh.verts[v]) * (1.0 / f.verts.len() as f64);
        // Distances within a rounding error of each other are a tie.
        ((d * 1e12).round(), (c - p).len_sq())
    };
    (0..mesh.faces.len()).filter(|&f| mesh.faces[f].verts.len() >= 3).min_by(|&a, &b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.total_cmp(&kb.0).then(ka.1.total_cmp(&kb.1))
    })
}

/// Blender's `find_symm_verts`: the vertex and the nearest vertex to each mirrored position,
/// sorted.
fn symm_verts(mesh: &PolyMesh, v: usize, sym: [bool; 3]) -> Vec<usize> {
    let mut out = vec![v];
    let p = mesh.verts[v];
    for it in 1u8..8 {
        // Blender's is_symmetry_iteration_valid: every flipped axis must be enabled.
        if (0..3).any(|a| it & (1 << a) != 0 && !sym[a]) {
            continue;
        }
        let mut q = p;
        if it & 1 != 0 {
            q.x = -q.x;
        }
        if it & 2 != 0 {
            q.y = -q.y;
        }
        if it & 4 != 0 {
            q.z = -q.z;
        }
        if let Some(u) = nearest_vert(mesh, q) {
            out.push(u);
        }
    }
    out.sort_unstable();
    out
}

/// Blender's `geodesic::distances_create` (no radius limit): distances relaxed across triangles
/// of the faces around each edge, edge by edge in waves.
fn geodesic(mesh: &PolyMesh, initial: &[usize]) -> Vec<f32> {
    let n = mesh.verts.len();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut edge_faces: std::collections::HashMap<(usize, usize), Vec<usize>> = std::collections::HashMap::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            let e = (a.min(b), a.max(b));
            let list = edge_faces.entry(e).or_default();
            if list.is_empty() {
                edges.push(e);
            }
            list.push(fi);
        }
    }
    let mut vert_edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, &(a, b)) in edges.iter().enumerate() {
        vert_edges[a].push(i);
        vert_edges[b].push(i);
    }
    let mut init = vec![false; n];
    for &v in initial {
        init[v] = true;
    }
    let mut d = vec![f32::MAX; n];
    for &v in initial {
        d[v] = 0.0;
    }
    let pos: Vec<[f32; 3]> = (0..n).map(|v| p32(mesh, v)).collect();
    let test_add = |d: &mut Vec<f32>, v0: usize, v1: usize, v2: Option<usize>| -> bool {
        if init[v0] || d[v0] <= d[v1] {
            return false;
        }
        let dist0 = match v2 {
            Some(v2) => {
                if d[v0] <= d[v2] {
                    return false;
                }
                propagate_across_triangle(pos[v0], pos[v1], pos[v2], d[v1], d[v2])
            }
            None => d[v1] + dist32(pos[v1], pos[v0]),
        };
        if dist0 < d[v0] {
            d[v0] = dist0;
            return true;
        }
        false
    };
    let mut queue: Vec<usize> = (0..edges.len()).filter(|&i| d[edges[i].0] != f32::MAX || d[edges[i].1] != f32::MAX).collect();
    // Blender's link stack pops the last pushed first.
    let mut tag = vec![false; edges.len()];
    while !queue.is_empty() {
        let mut next: Vec<usize> = Vec::new();
        while let Some(e) = queue.pop() {
            let (mut v1, mut v2) = edges[e];
            if d[v1] == f32::MAX || d[v2] == f32::MAX {
                if d[v1] > d[v2] {
                    std::mem::swap(&mut v1, &mut v2);
                }
                test_add(&mut d, v2, v1, None);
            }
            for &f in &edge_faces[&edges[e]] {
                for &vo in &mesh.faces[f].verts {
                    if vo == v1 || vo == v2 {
                        continue;
                    }
                    if test_add(&mut d, vo, v1, Some(v2)) {
                        for &eo in &vert_edges[vo] {
                            let other = if edges[eo].0 == vo { edges[eo].1 } else { edges[eo].0 };
                            if eo != e && !tag[eo] && (edge_faces[&edges[eo]].is_empty() || d[other] != f32::MAX) {
                                tag[eo] = true;
                                next.push(eo);
                            }
                        }
                    }
                }
            }
        }
        for &e in &next {
            tag[e] = false;
        }
        // BLI_LINKSTACK_SWAP: the next wave is popped from its last push.
        queue = next;
    }
    d
}

/// Blender's `geodesic_distance_propagate_across_triangle` (BLI math_geom.cc), single precision.
fn propagate_across_triangle(v0: [f32; 3], v1: [f32; 3], v2: [f32; 3], dist1: f32, dist2: f32) -> f32 {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let normalize = |a: [f32; 3]| {
        let l = dot(a, a).sqrt();
        if l > 1.0e-35 {
            ([a[0] / l, a[1] / l, a[2] / l], l)
        } else {
            ([0.0; 3], 0.0)
        }
    };
    let v10 = sub(v0, v1);
    let v12 = sub(v2, v1);
    if dist1 != 0.0 && dist2 != 0.0 {
        let (u, d12) = normalize(v12);
        if d12 * d12 > 0.0 {
            let (n, _) = normalize(cross(v12, v10));
            let v = cross(n, u);
            let v0_ = [dot(v10, u), dot(v10, v).abs()];
            let a = 0.5 * (1.0 + (dist1 * dist1 - dist2 * dist2) / (d12 * d12));
            let hh = dist1 * dist1 - a * a * d12 * d12;
            if hh > 0.0 {
                let h = hh.sqrt();
                let s_ = [a * d12, -h];
                let x_intercept = s_[0] + h * (v0_[0] - s_[0]) / (v0_[1] + h);
                if x_intercept >= 0.0 && x_intercept <= d12 {
                    let (dx, dy) = (s_[0] - v0_[0], s_[1] - v0_[1]);
                    return (dx * dx + dy * dy).sqrt();
                }
            }
        }
    }
    let v20 = sub(v0, v2);
    (dist1 + dot(v10, v10).sqrt()).fmin(dist2 + dot(v20, v20).sqrt())
}

/// Breadth-first hops (Blender's flood fill with `add_and_skip_initial`).
fn topology(t: &Topo, initial: &[usize], d: &mut [f32]) {
    let mut seen = vec![false; d.len()];
    let mut q: VecDeque<usize> = VecDeque::new();
    for &v in initial {
        q.push_back(v);
        seen[v] = true;
    }
    while let Some(from) = q.pop_front() {
        for &to in &t.nbrs[from] {
            if seen[to] {
                continue;
            }
            seen[to] = true;
            d[to] = d[from] + 1.0;
            q.push_back(to);
        }
    }
}

/// Topology Diagonals: hops through any vertex of a shared face.
fn diagonals(mesh: &PolyMesh, t: &Topo, initial: &[usize]) -> Vec<f32> {
    let n = mesh.verts.len();
    let mut d = vec![0.0f32; n];
    let mut seen = vec![false; n];
    let mut q: VecDeque<usize> = VecDeque::new();
    for &v in initial {
        q.push_back(v);
        seen[v] = true;
    }
    while let Some(next) = q.pop_front() {
        for &f in &t.vert_faces[next] {
            for &v in &mesh.faces[f].verts {
                if seen[v] {
                    continue;
                }
                d[v] = d[next] + 1.0;
                seen[v] = true;
                q.push_back(v);
            }
        }
    }
    d
}

/// Vertex normals as Blender's (area-weighted face normals by corner angle are Blender's mesh
/// normals; Marmor's shading normal of a vertex stands in).
fn vert_normals(mesh: &PolyMesh) -> Vec<[f32; 3]> {
    let n = mesh.verts.len();
    let mut acc = vec![crate::math::Vec3::ZERO; n];
    for f in &mesh.faces {
        let k = f.verts.len();
        // Face normal (Newell).
        let mut fn_ = crate::math::Vec3::ZERO;
        for i in 0..k {
            fn_ += mesh.verts[f.verts[i]].cross(mesh.verts[f.verts[(i + 1) % k]]);
        }
        let fn_ = fn_.normalized();
        for i in 0..k {
            // Corner angle weight (Blender's `mesh_normals_vert`).
            let p = mesh.verts[f.verts[i]];
            let a = (mesh.verts[f.verts[(i + k - 1) % k]] - p).normalized();
            let b = (mesh.verts[f.verts[(i + 1) % k]] - p).normalized();
            let ang = a.dot(b).clamp(-1.0, 1.0).facos();
            acc[f.verts[i]] += fn_ * ang;
        }
    }
    acc.iter()
        .map(|v| {
            let u = v.normalized();
            [u.x as f32, u.y as f32, u.z as f32]
        })
        .collect()
}

fn normals_falloff(mesh: &PolyMesh, t: &Topo, v: usize, sym: [bool; 3], blur: usize) -> Vec<f32> {
    let n = mesh.verts.len();
    let nor = vert_normals(mesh);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut d = vec![0.0f32; n];
    let mut ef = vec![1.0f32; n];
    let orig = nor[v];
    let mut seen = vec![false; n];
    let mut q: VecDeque<usize> = symm_verts(mesh, v, sym).into_iter().collect();
    while let Some(from) = q.pop_front() {
        for &to in &t.nbrs[from] {
            if seen[to] {
                continue;
            }
            seen[to] = true;
            let fe = ef[from];
            let dist = dot(orig, nor[to]) * fe.fpowf(NORMALS_EDGE_SENSITIVITY);
            ef[to] = dot(nor[to], nor[from]) * fe;
            d[to] = dist.clamp(0.0, 1.0);
            q.push_back(to);
        }
    }
    // smooth::blur_geometry_data_array (Blender updates in place node by node; here every vertex
    // reads the previous step).
    for _ in 0..blur {
        let prev = d.clone();
        for (i, x) in d.iter_mut().enumerate() {
            let l = &t.nbrs[i];
            let f = if l.is_empty() { 0.0 } else { 1.0 / l.len() as f32 };
            let mut r = 0.0f32;
            for &j in l {
                r += prev[j] * f;
            }
            *x = r;
        }
    }
    d.iter().map(|x| 1.0 - x).collect()
}

fn spherical(mesh: &PolyMesh, initial: &[usize]) -> Vec<f32> {
    let locs: Vec<[f32; 3]> = initial.iter().map(|&v| p32(mesh, v)).collect();
    (0..mesh.verts.len()).map(|v| locs.iter().fold(f32::MAX, |m, &l| m.fmin(dist32(p32(mesh, v), l)))).collect()
}

/// Blender's `is_vert_in_editable_boundary_mesh`.
fn editable_boundary(t: &Topo, v: usize) -> bool {
    let n = t.nbrs[v].len();
    let b = t.nbrs[v].iter().filter(|&&u| t.boundary[u]).count();
    n > 2 && b <= 2
}

/// Blender's `boundary::data_init` (no radius limit): the open boundary loop nearest in hops to
/// `v`, flood-filled along boundary vertices.
fn boundary_verts_of(mesh: &PolyMesh, t: &Topo, v: usize) -> Vec<usize> {
    let n = mesh.verts.len();
    // get_closest_boundary_vert_mesh.
    let start = if t.boundary[v] {
        Some(v)
    } else {
        let mut steps = vec![0usize; n];
        let mut seen = vec![false; n];
        let mut best: Option<(usize, usize)> = None;
        let mut q: VecDeque<usize> = VecDeque::from([v]);
        while let Some(from) = q.pop_front() {
            for &to in &t.nbrs[from] {
                if seen[to] {
                    continue;
                }
                seen[to] = true;
                steps[to] = steps[from] + 1;
                if t.boundary[to] && best.is_none_or(|(s, _)| steps[to] < s) {
                    best = Some((steps[to], to));
                }
                q.push_back(to);
            }
        }
        best.map(|(_, u)| u)
    };
    let Some(start) = start else { return Vec::new() };
    if !editable_boundary(t, v) {
        return Vec::new();
    }
    let mut out = vec![start];
    let mut seen = vec![false; n];
    let mut q: VecDeque<usize> = VecDeque::from([start]);
    while let Some(from) = q.pop_front() {
        for &to in &t.nbrs[from] {
            if seen[to] {
                continue;
            }
            seen[to] = true;
            if !t.boundary[to] {
                continue;
            }
            if !out.contains(&to) {
                out.push(to);
            }
            if editable_boundary(t, to) {
                q.push_back(to);
            }
        }
    }
    out
}

/// Expand from `start` to `end` (`None`: every element of the active part, Blender's cursor off
/// the mesh). `mask` has one value per vertex, `face_sets` one per face (missing layers start at
/// 0 / 1). `active_face`: the face under the cursor at the start (the active face set).
pub fn expand(
    mesh: &PolyMesh,
    mask: &mut [f32],
    face_sets: &mut [i32],
    start: usize,
    end: Option<usize>,
    active_face: Option<usize>,
    o: &Opts,
) -> Result<Report, String> {
    let n = mesh.verts.len();
    if n == 0 || start >= n {
        return Err("expand needs a vertex to start from".into());
    }
    let t = Topo::new(mesh);
    let mut rep = Report::default();
    // Auto Create: Blender fills the mask with 1 when anything is already masked (as the code does).
    if o.target == Target::Mask && o.auto_mask && mask.iter().any(|&m| m > 0.0) {
        mask.iter_mut().for_each(|m| *m = 1.0);
    }
    let original_mask = mask.to_vec();
    let original_sets = face_sets.to_vec();
    let active_set = active_face.map(|f| face_sets[f]).unwrap_or(0);
    let next_set = if o.modify_active { active_set } else { face_sets.iter().fold(1, |m, &x| m.max(x)) + 1 };
    // Islands of the start vertex and its mirrors.
    let sv = symm_verts(mesh, start, o.symmetry);
    let islands: Vec<usize> = sv.iter().map(|&v| t.island[v]).collect();
    let in_active = |v: usize| islands.contains(&t.island[v]);
    let mut work_sets = face_sets.to_vec();
    if o.target == Target::FaceSets && o.modify_active {
        delete_face_set_id(mesh, &t, &mut work_sets, &original_sets, active_set, &in_active);
    }
    // A start on an open boundary uses the boundary falloff, as Blender.
    let falloff = if t.boundary[start] { Falloff::BoundaryTopology } else { o.falloff };
    rep.falloff = Some(falloff);
    let vf: Vec<f32> = match falloff {
        Falloff::Geodesic => geodesic(mesh, &sv),
        Falloff::Topology => {
            let mut d = vec![0.0; n];
            topology(&t, &sv, &mut d);
            d
        }
        Falloff::TopologyDiagonals => diagonals(mesh, &t, &sv),
        Falloff::Normals => normals_falloff(mesh, &t, start, o.symmetry, o.normal_smooth),
        Falloff::Spherical => spherical(mesh, &sv),
        Falloff::BoundaryTopology => {
            let mut b: Vec<usize> = Vec::new();
            for &v in &sv {
                for u in boundary_verts_of(mesh, &t, v) {
                    if !b.contains(&u) {
                        b.push(u);
                    }
                }
            }
            b.sort_unstable();
            let mut d = vec![0.0; n];
            topology(&t, &b, &mut d);
            d
        }
        Falloff::BoundaryFaceSet | Falloff::ActiveFaceSet => face_set_boundary(mesh, &t, &original_sets, active_set, falloff == Falloff::BoundaryFaceSet),
    };
    let checks = falloff.checks_islands();
    let active_comp = |v: usize| !checks || in_active(v);
    // Blender's islands are always checked for the max and the states (is_vert_in_active_component).
    let max_vert = (0..n).filter(|&v| vf[v] != f32::MAX && in_active(v)).fold(f32::MIN, |m, v| m.fmax(vf[v]));
    let all_enabled = end.is_none();
    let active = match end {
        Some(e) => vf[e],
        None => max_vert,
    };
    match o.target {
        Target::Mask => {
            // Blender's loop count is 1 outside the modal keys.
            let loop_len = max_vert + LOOP_THRESHOLD;
            let act = active % loop_len;
            let mut enabled = vec![false; n];
            for v in 0..n {
                if !in_active(v) {
                    continue;
                }
                enabled[v] = if all_enabled { true } else { (vf[v] % loop_len) < act };
            }
            if all_enabled && o.invert {
                enabled.iter_mut().for_each(|e| *e = false);
            } else if o.invert {
                enabled.iter_mut().for_each(|e| *e = !*e);
            }
            for v in 0..n {
                if !active_comp(v) {
                    continue;
                }
                let mut m = if enabled[v] {
                    if o.gradient {
                        let ff = vf[v] % loop_len;
                        if o.invert {
                            (ff - act) / (loop_len - act)
                        } else {
                            1.0 - ff / act
                        }
                    } else {
                        1.0
                    }
                } else {
                    0.0
                };
                if o.preserve {
                    m = if o.invert { m.fmin(original_mask[v]) } else { m.fmax(original_mask[v]) };
                }
                mask[v] = m.clamp(0.0, 1.0);
                if enabled[v] {
                    rep.enabled += 1;
                }
            }
        }
        Target::FaceSets => {
            let nf = mesh.faces.len();
            let ff: Vec<f32> = mesh
                .faces
                .iter()
                .map(|f| {
                    let mut acc = 0.0f32;
                    for &v in &f.verts {
                        acc += vf[v];
                    }
                    acc / f.verts.len() as f32
                })
                .collect();
            let face_active = |f: usize| in_active(mesh.faces[f].verts[0]);
            let max_face = (0..nf).filter(|&f| ff[f] != f32::MAX && face_active(f)).fold(f32::MIN, |m, f| m.fmax(ff[f]));
            let loop_len = max_face + LOOP_THRESHOLD;
            let act = active % loop_len;
            // face_sets_restore then face_sets_update.
            for f in 0..nf {
                if !face_active(f) {
                    continue;
                }
                let mut en = if all_enabled { !o.invert } else { (ff[f] % loop_len) < act };
                if !all_enabled {
                    if falloff == Falloff::ActiveFaceSet && work_sets[f] == active_set {
                        en = false;
                    }
                    if o.invert {
                        en = !en;
                    }
                }
                if en {
                    rep.enabled += 1;
                    work_sets[f] = if o.preserve { work_sets[f] + next_set } else { next_set };
                }
            }
            face_sets.copy_from_slice(&work_sets);
            rep.face_set = Some(next_set);
        }
    }
    Ok(rep)
}

/// Blender's `init_from_face_set_boundary`.
fn face_set_boundary(mesh: &PolyMesh, t: &Topo, sets: &[i32], active: i32, internal: bool) -> Vec<f32> {
    let n = mesh.verts.len();
    let has = |v: usize| t.vert_faces[v].iter().any(|&f| sets[f] == active);
    let unique = |v: usize| t.vert_faces[v].windows(2).all(|w| sets[w[0]] == sets[w[1]]);
    let enabled: Vec<bool> = (0..n).map(|v| has(v) && unique(v)).collect();
    // boundary_from_enabled(use_mesh_boundary = false): enabled vertices with a disabled neighbour.
    let bverts: Vec<usize> = (0..n).filter(|&v| enabled[v] && t.nbrs[v].iter().any(|&u| !enabled[u])).collect();
    let mut d = geodesic(mesh, &bverts);
    if internal {
        for (x, &e) in d.iter_mut().zip(&enabled) {
            if e {
                *x *= -1.0;
            }
        }
        let min = d.iter().fold(f32::MAX, |m, &x| m.fmin(x));
        let add = min.abs();
        for x in d.iter_mut() {
            *x += add;
        }
    } else {
        for (v, x) in d.iter_mut().enumerate() {
            if has(v) {
                *x = 0.0;
            }
        }
    }
    d
}

/// Blender's `delete_face_set_id` (Modify Active): faces of `id` take a neighbouring face's set.
fn delete_face_set_id(mesh: &PolyMesh, t: &Topo, sets: &mut [i32], original: &[i32], id: i32, in_active: &dyn Fn(usize) -> bool) {
    let nf = mesh.faces.len();
    if (0..nf).filter(|&f| in_active(mesh.faces[f].verts[0])).all(|f| sets[f] == id) {
        return;
    }
    let mut queue: Vec<usize> = (0..nf).filter(|&f| sets[f] == id).collect();
    while !queue.is_empty() {
        let mut next = Vec::new();
        let mut any = false;
        // A link stack: last pushed first.
        while let Some(f) = queue.pop() {
            let mut other = id;
            for &v in &mesh.faces[f].verts {
                for &g in &t.vert_faces[v] {
                    if original[g] <= 0 {
                        continue;
                    }
                    if sets[g] != id {
                        other = sets[g];
                    }
                }
            }
            if other != id {
                any = true;
                sets[f] = other;
            } else {
                next.push(f);
            }
        }
        if !any {
            break;
        }
        queue = next;
    }
}
