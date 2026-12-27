//! Blender 5.1's Mask Extract, Face Set Extract and Mask Slice (`sculpt_mask_extract.cc`), with
//! the BMesh tools they call: Edge-Net Fill (`bmesh_edgenet.cc`), Recalculate Normals
//! (`bmo_normals.cc`), extrude edges only and Smooth Vertex (`bmo_utils.cc`).
//!
//! Extract keeps the faces to extract, adds a boundary loop (the open edges extruded in place),
//! smooths it (per iteration: the inner vertices three times, the open boundary once), projects
//! the vertices back onto the source (Shrinkwrap, nearest surface point) and adds Blender's
//! Solidify (Simple, thickness 0.01). Blender's code sets the Solidify offset on a modifier name
//! it never created, so the offset stays at the default -1: Marmor does the same and takes
//! `offset=` as an option.
//!
//! Slice deletes the masked faces, fills every open boundary (Edge-Net Fill, then the new faces
//! triangulated with Beauty, then Recalculate Normals over all faces), and can give the masked
//! side instead (Blender's Slice to New Object).

use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use smallvec::SmallVec;
use crate::hash::HashMap;

type F3 = [f32; 3];

fn f3(v: Vec3) -> F3 {
    [v.x as f32, v.y as f32, v.z as f32]
}

fn v3(a: F3) -> Vec3 {
    Vec3::new(f64::from(a[0]), f64::from(a[1]), f64::from(a[2]))
}

fn sub(a: F3, b: F3) -> F3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: F3, b: F3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: F3, b: F3) -> F3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// C `normalize_v3`: returns the length; zero vector below 1e-35 squared.
fn normalize(a: &mut F3) -> f32 {
    let d = dot(*a, *a);
    if d > 1.0e-35 {
        let l = d.sqrt();
        let m = 1.0 / l;
        *a = [a[0] * m, a[1] * m, a[2] * m];
        l
    } else {
        *a = [0.0; 3];
        0.0
    }
}

/// Keep the faces `keep` says; drop the vertices no kept face uses. Faces keep their lineage.
/// Returns the mesh and the old index of every kept vertex.
pub(crate) fn keep_faces(mesh: &PolyMesh, keep: &[bool]) -> (PolyMesh, Vec<usize>) {
    let mut out = mesh.clone();
    let mut k = 0usize;
    out.faces.retain(|_| {
        let r = keep[k];
        k += 1;
        r
    });
    let mut used = vec![false; mesh.verts.len()];
    for f in &out.faces {
        for &v in &f.verts {
            used[v] = true;
        }
    }
    let old: Vec<usize> = (0..mesh.verts.len()).filter(|&v| used[v]).collect();
    out.compact_unused_verts();
    (out, old)
}

/// Blender's edges of `mesh` in the order `mesh_calc_edges` gives a mesh built face by face (in
/// order of first use, each face's closing edge first), as (low, high).
fn blender_edge_order(mesh: &PolyMesh) -> Vec<(usize, usize)> {
    let mut seen: HashMap<(usize, usize), ()> = HashMap::default();
    let mut edges = Vec::new();
    for f in &mesh.faces {
        let k = f.verts.len();
        for c in 0..k {
            let key = edge_key(f.verts[(c + k - 1) % k], f.verts[c]);
            if seen.insert(key, ()).is_none() {
                edges.push(key);
            }
        }
    }
    edges
}

// ---------------------------------------------------------------------------------------------
// Edge-Net Fill
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct VertNet {
    prev: usize,
    pass: i32,
    face: i64,
    mix: bool,
}

struct EdgeNet<'a> {
    edges: Vec<(usize, usize)>,
    edge_of: HashMap<(usize, usize), usize>,
    vert_edges: Vec<Vec<usize>>,
    edge_faces: Vec<SmallVec<[usize; 2]>>,
    tag: Vec<bool>,
    faces: &'a mut Vec<Vec<usize>>,
    vert_faces: Vec<Vec<usize>>,
    vn: Vec<VertNet>,
}

impl EdgeNet<'_> {
    fn step_ok(&self, e: usize) -> bool {
        self.tag[e] && self.edge_faces[e].len() <= 1
    }

    fn edge_face(&self, e: usize) -> i64 {
        self.edge_faces[e].first().map_or(-1, |&f| f as i64)
    }

    fn other(&self, e: usize, v: usize) -> usize {
        let (a, b) = self.edges[e];
        if a == v {
            b
        } else {
            a
        }
    }

    /// The vertices from `v` back to the start of its pass, in walking order.
    fn walk(&self, mut v: usize) -> Vec<usize> {
        let pass = self.vn[v].pass;
        let mut out = Vec::new();
        loop {
            out.push(v);
            v = self.vn[v].prev;
            if self.vn[v].pass != pass {
                break;
            }
        }
        out
    }

    /// `BM_face_exists_overlap_subset`: a face whose every vertex is on the path.
    fn overlap(&self, v1: usize, v2: usize) -> bool {
        let mut on = crate::hash::HashSet::default();
        for v in [v1, v2] {
            on.extend(self.walk(v));
        }
        on.iter().any(|&v| self.vert_faces[v].iter().any(|&f| self.faces[f].iter().all(|w| on.contains(w))))
    }

    fn path_step(&mut self, mut v_curr: usize, ls: &mut Vec<usize>) -> Option<usize> {
        loop {
            let mut tot = 0u32;
            let mut ls_tot = 0u32;
            let cur = self.vn[v_curr];
            for k in 0..self.vert_edges[v_curr].len() {
                let e = self.vert_edges[v_curr][k];
                let v_next = self.other(e, v_curr);
                if v_next == cur.prev {
                    continue;
                }
                if self.step_ok(e) {
                    let nx = self.vn[v_next];
                    if cur.pass != nx.pass {
                        if cur.pass == -nx.pass {
                            if (cur.mix || nx.mix) && !self.overlap(v_curr, v_next) {
                                return Some(e);
                            }
                        } else {
                            let face = self.edge_face(e);
                            self.vn[v_next] = VertNet { prev: v_curr, pass: cur.pass, face, mix: cur.mix || face == -1 || face != cur.face };
                            ls.push(v_next);
                            ls_tot += 1;
                        }
                    }
                }
                tot += 1;
            }
            // Walk along wire-like chains (a vertex with one way on) without a new pass level.
            if ls_tot == 1 && tot == 1 {
                if let Some(v) = ls.pop() {
                    v_curr = v;
                    continue;
                }
            }
            return None;
        }
    }

    fn path_calc(&mut self, e: usize, pass_nr: i32, cost_max: u32) -> Option<(Vec<usize>, u32)> {
        let f_index = self.edge_face(e);
        let (v1, v2) = self.edges[e];
        let mix = f_index == -1;
        self.vn[v1] = VertNet { prev: v2, pass: pass_nr, face: f_index, mix };
        self.vn[v2] = VertNet { prev: v1, pass: -pass_nr, face: f_index, mix };
        // Linked lists with the head at the end.
        let mut prev_ls = vec![v1, v2];
        let mut cost = 0u32;
        loop {
            if cost >= cost_max {
                return None;
            }
            let mut found = false;
            let mut next_ls = Vec::new();
            while let Some(v) = prev_ls.pop() {
                let before = next_ls.len();
                if let Some(ef) = self.path_step(v, &mut next_ls) {
                    let (a, b) = self.edges[ef];
                    let mut path: Vec<usize> = self.walk(b);
                    path.reverse();
                    path.extend(self.walk(a));
                    return Some((path, cost));
                }
                if next_ls.len() != before {
                    found = true;
                }
            }
            cost += 1;
            prev_ls = next_ls;
            if !found {
                break;
            }
        }
        self.tag[e] = false;
        None
    }

    fn path_calc_best(&mut self, e: usize, pass_nr: &mut i32) -> Option<Vec<usize>> {
        let r = self.path_calc(e, *pass_nr, u32::MAX);
        *pass_nr += 1;
        let (mut path, mut cost) = r?;
        if cost < 1 {
            return Some(path);
        }
        let verts = path.clone();
        let n = verts.len();
        let mut i_prev = n - 1;
        for i in 0..n {
            if let Some(&e_other) = self.edge_of.get(&edge_key(verts[i], verts[i_prev])) {
                if e_other != e {
                    let r = self.path_calc(e_other, *pass_nr, cost);
                    *pass_nr += 1;
                    if let Some((p, c)) = r {
                        path = p;
                        cost = c;
                    }
                }
            }
            i_prev = i;
        }
        Some(path)
    }

    fn add_face(&mut self, verts: Vec<usize>) {
        let fi = self.faces.len();
        let k = verts.len();
        for c in 0..k {
            let key = edge_key(verts[c], verts[(c + 1) % k]);
            if let Some(&e) = self.edge_of.get(&key) {
                self.edge_faces[e].push(fi);
            }
            self.vert_faces[verts[c]].push(fi);
        }
        self.faces.push(verts);
    }
}

/// Blender's `BM_mesh_edgenet` (no edge tags given): closes every loop of open edges with a face,
/// the shortest loop first. `faces` gets the new faces appended; `edge_order` is the order of the
/// mesh's edges (it decides where each search starts). Returns the number of new faces.
fn edgenet_fill(nverts: usize, faces: &mut Vec<Vec<usize>>, edge_order: &[(usize, usize)]) -> usize {
    let mut edge_of = HashMap::default();
    let mut vert_edges = vec![Vec::new(); nverts];
    for (i, &(a, b)) in edge_order.iter().enumerate() {
        edge_of.insert((a, b), i);
        vert_edges[a].push(i);
        vert_edges[b].push(i);
    }
    let mut edge_faces = vec![SmallVec::<[usize; 2]>::new(); edge_order.len()];
    let mut vert_faces = vec![Vec::new(); nverts];
    for (fi, f) in faces.iter().enumerate() {
        let k = f.len();
        for c in 0..k {
            if let Some(&e) = edge_of.get(&edge_key(f[c], f[(c + 1) % k])) {
                edge_faces[e].push(fi);
            }
            vert_faces[f[c]].push(fi);
        }
    }
    let tag: Vec<bool> = edge_faces.iter().map(|l| l.len() <= 1).collect();
    let n0 = faces.len();
    let mut net = EdgeNet { edges: edge_order.to_vec(), edge_of, vert_edges, edge_faces, tag, faces, vert_faces, vn: vec![VertNet::default(); nverts] };
    let mut queue: Vec<usize> = Vec::new();
    let mut pass_nr = 1i32;
    loop {
        let mut next = None;
        while let Some(e) = queue.pop() {
            if net.step_ok(e) {
                next = Some(e);
                break;
            }
        }
        if next.is_none() {
            next = (0..net.edges.len()).find(|&e| net.step_ok(e));
        }
        let Some(e) = next else { break };
        if let Some(path) = net.path_calc_best(e, &mut pass_nr) {
            let k = path.len();
            let fe: Vec<usize> = (0..k).filter_map(|c| net.edge_of.get(&edge_key(path[c], path[(c + 1) % k])).copied()).collect();
            net.add_face(path);
            for e in fe {
                if net.step_ok(e) {
                    queue.push(e);
                }
            }
        }
    }
    net.faces.len() - n0
}

// ---------------------------------------------------------------------------------------------
// Recalculate Normals
// ---------------------------------------------------------------------------------------------

/// `BM_face_calc_area`: half the Newell normal's length.
fn face_area(p: &[F3], f: &[usize]) -> f32 {
    let mut n = [0.0f32; 3];
    let k = f.len();
    for c in 0..k {
        let (a, b) = (p[f[c]], p[f[(c + 1) % k]]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    dot(n, n).sqrt() * 0.5
}

/// `BM_face_calc_center_median_weighted`: corners weighted by their two edges' lengths.
fn face_center_weighted(p: &[F3], f: &[usize]) -> F3 {
    let k = f.len();
    let elen = |c: usize| {
        let d = sub(p[f[(c + 1) % k]], p[f[c]]);
        dot(d, d).sqrt()
    };
    let mut r = [0.0f32; 3];
    let mut totw = 0.0f32;
    let mut w_prev = elen(k - 1);
    for c in 0..k {
        let w_curr = elen(c);
        let w = w_curr + w_prev;
        for i in 0..3 {
            r[i] += p[f[c]][i] * w;
        }
        totw += w;
        w_prev = w_curr;
    }
    if totw != 0.0 {
        let m = 1.0 / totw;
        r = [r[0] * m, r[1] * m, r[2] * m];
    }
    r
}

/// The (face, corner) uses of one edge.
type EdgeUses = SmallVec<[(usize, usize); 2]>;

/// Blender's `bmo_recalc_face_normals_exec` on every face: per group of faces joined by manifold
/// edges, the loop farthest from the group's centre decides outside, and the rest follow it.
/// Flips `faces` in place (Blender's `BM_face_normal_flip`: the first corner stays). Returns the
/// indices of the flipped faces.
fn recalc_normals(verts: &[Vec3], faces: &mut [Vec<usize>]) -> Vec<usize> {
    let p: Vec<F3> = verts.iter().map(|&v| f3(v)).collect();
    let nf = faces.len();
    let mut edge_faces: HashMap<(usize, usize), EdgeUses> = HashMap::default();
    for (fi, f) in faces.iter().enumerate() {
        let k = f.len();
        for c in 0..k {
            edge_faces.entry(edge_key(f[c], f[(c + 1) % k])).or_default().push((fi, c));
        }
    }
    let normals: Vec<F3> = faces
        .iter()
        .map(|f| {
            let mut n = [0.0f32; 3];
            let k = f.len();
            for c in 0..k {
                let (a, b) = (p[f[c]], p[f[(c + 1) % k]]);
                n[0] += (a[1] - b[1]) * (a[2] + b[2]);
                n[1] += (a[2] - b[2]) * (a[0] + b[0]);
                n[2] += (a[0] - b[0]) * (a[1] + b[1]);
            }
            normalize(&mut n);
            n
        })
        .collect();
    // The other face across the manifold edge of corner c of face f, and its corner there.
    let across = |f: usize, c: usize, faces: &[Vec<usize>]| -> Option<(usize, usize)> {
        let k = faces[f].len();
        let l = edge_faces.get(&edge_key(faces[f][c], faces[f][(c + 1) % k]))?;
        if l.len() != 2 {
            return None;
        }
        l.iter().copied().find(|&(g, _)| g != f)
    };
    // BM_mesh_calc_face_groups: depth first from the lowest face, recorded when popped.
    let mut seen = vec![false; nf];
    let mut flipped = Vec::new();
    for start in 0..nf {
        if seen[start] {
            continue;
        }
        let mut group = Vec::new();
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(f) = stack.pop() {
            group.push(f);
            for c in 0..faces[f].len() {
                if let Some((g, _)) = across(f, c, faces) {
                    if !seen[g] {
                        seen[g] = true;
                        stack.push(g);
                    }
                }
            }
        }
        // recalc_face_normals_find_index
        let eps = f32::EPSILON;
        let cent_fac = 1.0 / group.len() as f32;
        let mut cent = [0.0f32; 3];
        let mut area_acc = 0.0f32;
        for &f in &group {
            let a = face_area(&p, &faces[f]);
            let fc = face_center_weighted(&p, &faces[f]);
            for i in 0..3 {
                cent[i] += fc[i] * (cent_fac * a);
            }
            area_acc += a;
        }
        if area_acc != 0.0 {
            let m = 1.0 / area_acc;
            cent = [cent[0] * m, cent[1] * m, cent[2] * m];
        }
        let (mut b_dist, mut b_edge, mut b_loop) = (eps, -f32::MAX, -f32::MAX);
        let mut start_i = 0usize;
        let mut is_flip = false;
        for (gi, &f) in group.iter().enumerate() {
            let fv = &faces[f];
            let k = fv.len();
            for c in 0..k {
                let mut dir = sub(p[fv[c]], cent);
                let t_dist = dot(dir, dir);
                let best_dist = t_dist > b_dist;
                if !(best_dist || t_dist == b_dist) {
                    continue;
                }
                let m = 1.0 / t_dist.sqrt();
                dir = [dir[0] * m, dir[1] * m, dir[2] * m];
                let mut e0 = sub(p[fv[(c + 1) % k]], p[fv[c]]);
                let mut e1 = sub(p[fv[(c + k - 1) % k]], p[fv[c]]);
                if !(normalize(&mut e0) > eps && normalize(&mut e1) > eps) {
                    continue;
                }
                let (d0, d1) = (dot(dir, e0), dot(dir, e1));
                let t_edge = if d0 > d1 { d0 } else { d1 };
                let best_edge = t_edge > b_edge;
                if !(best_dist || best_edge || t_edge == b_edge) {
                    continue;
                }
                let mut ld = cross(e0, e1);
                if normalize(&mut ld) <= eps {
                    continue;
                }
                if dot(ld, normals[f]) < 0.0 {
                    ld = [-ld[0], -ld[1], -ld[2]];
                }
                let ldd = dot(dir, ld);
                let t_loop = ldd.abs();
                if best_dist || best_edge || t_loop > b_loop {
                    (b_dist, b_edge, b_loop) = (t_dist, t_edge, t_loop);
                    start_i = gi;
                    is_flip = ldd < 0.0;
                }
            }
        }
        // Spread the winding from the start face.
        let mut flip = vec![false; nf];
        let mut temp = vec![false; nf];
        let f0 = group[start_i];
        flip[f0] = is_flip;
        temp[f0] = true;
        let mut st = vec![f0];
        while let Some(f) = st.pop() {
            let state = flip[f];
            for c in 0..faces[f].len() {
                if let Some((g, gc)) = across(f, c, faces) {
                    if !temp[g] {
                        temp[g] = true;
                        // Same corner vertex on both sides: the two faces wind against each other.
                        flip[g] = (faces[g][gc] == faces[f][c]) != state;
                        st.push(g);
                    }
                }
            }
        }
        for &f in &group {
            if flip[f] {
                flipped.push(f);
            }
        }
    }
    flipped.sort_unstable();
    for &f in &flipped {
        faces[f][1..].reverse();
    }
    flipped
}

// ---------------------------------------------------------------------------------------------
// Triangulate (BM_face_triangulate, Beauty quads and n-gons)
// ---------------------------------------------------------------------------------------------

/// Blender's `cross_tri_v2`.
fn cross_tri(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (a[0] - b[0]) * (b[1] - c[1]) + (a[1] - b[1]) * (c[0] - b[0])
}

fn len2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    (dx * dx + dy * dy).sqrt()
}

/// `BLI_polyfill_beautify_quad_rotate_calc_ex` (lock_degenerate off): negative when the 1-3
/// diagonal beats the current 2-4 one; also the quad's area.
fn rotate_cost(v1: [f32; 2], v2: [f32; 2], v3: [f32; 2], v4: [f32; 2]) -> (f32, f32) {
    let eps = 1e-12f32;
    let a234 = cross_tri(v2, v3, v4);
    let a241 = cross_tri(v2, v4, v1);
    let a123 = cross_tri(v1, v2, v3);
    let a134 = cross_tri(v1, v3, v4);
    let area = (a234.abs() + a241.abs() + a123.abs() + a134.abs()) / 8.0;
    if (a123 >= 0.0) != (a134 >= 0.0) || a123.abs() <= eps || a134.abs() <= eps {
        return (f32::MAX, area);
    }
    if (a234 >= 0.0) != (a241 >= 0.0) || a234.abs() <= eps || a241.abs() <= eps {
        return (-f32::MAX, area);
    }
    let (l12, l23, l34, l41) = (len2(v1, v2), len2(v2, v3), len2(v3, v4), len2(v4, v1));
    let (l13, l24) = (len2(v1, v3), len2(v2, v4));
    let fac_24 = a234.abs() / (l23 + l34 + l24) + a241.abs() / (l41 + l12 + l24);
    let fac_13 = a123.abs() / (l12 + l23 + l13) + a134.abs() / (l34 + l41 + l13);
    (fac_24 - fac_13, area)
}

/// Blender's `BLI_heap` (binary min heap; equal values rise on insert).
struct Heap {
    tree: Vec<usize>,
    value: Vec<f32>,
    index: Vec<usize>,
    ptr: Vec<usize>,
}

impl Heap {
    fn swap(&mut self, i: usize, j: usize) {
        let (pi, pj) = (self.tree[i], self.tree[j]);
        self.index[pi] = j;
        self.tree[j] = pi;
        self.index[pj] = i;
        self.tree[i] = pj;
    }

    fn down(&mut self, mut i: usize) {
        let size = self.tree.len();
        loop {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            let mut s = i;
            if l < size && self.value[self.tree[l]] < self.value[self.tree[s]] {
                s = l;
            }
            if r < size && self.value[self.tree[r]] < self.value[self.tree[s]] {
                s = r;
            }
            if s == i {
                break;
            }
            self.swap(i, s);
            i = s;
        }
    }

    fn up(&mut self, mut i: usize) {
        while i > 0 {
            let p = (i - 1) >> 1;
            if self.value[self.tree[p]] < self.value[self.tree[i]] {
                break;
            }
            self.swap(p, i);
            i = p;
        }
    }

    /// Insert; returns the node.
    fn insert(&mut self, value: f32, ptr: usize) -> usize {
        let node = self.value.len();
        self.value.push(value);
        self.ptr.push(ptr);
        self.index.push(self.tree.len());
        self.tree.push(node);
        self.up(self.tree.len() - 1);
        node
    }

    fn pop_min(&mut self) -> usize {
        let ptr = self.ptr[self.tree[0]];
        let last = self.tree.len() - 1;
        if last > 0 {
            self.swap(0, last);
            self.tree.pop();
            self.down(0);
        } else {
            self.tree.pop();
        }
        ptr
    }

    fn remove(&mut self, node: usize) {
        let mut i = self.index[node];
        while i > 0 {
            let p = (i - 1) >> 1;
            self.swap(p, i);
            i = p;
        }
        self.pop_min();
    }

    fn update(&mut self, node: usize, value: f32, ptr: usize) {
        self.ptr[node] = ptr;
        if value < self.value[node] {
            self.value[node] = value;
            self.up(self.index[node]);
        } else if value > self.value[node] {
            self.value[node] = value;
            self.down(self.index[node]);
        }
    }
}

#[derive(Clone, Copy)]
struct HalfEdge {
    v: usize,
    next: usize,
    radial: usize,
    base: usize,
}

const NONE: usize = usize::MAX;

/// Blender's `BLI_polyfill_beautify`: rotates the inner edges of the ear-clipped `tris` (corner
/// indices into `co`) through a heap of their costs, then writes the triangles back from the
/// half edges (which decides their order and first corners).
fn beautify(co: &[[f32; 2]], tris: &mut [[usize; 3]]) {
    let n = co.len();
    let last = n - 1;
    let nt = tris.len();
    let mut he = vec![HalfEdge { v: NONE, next: NONE, radial: NONE, base: NONE }; 3 * nt];
    let mut order: Vec<(usize, usize, usize)> = Vec::new();
    for (i, t) in tris.iter().enumerate() {
        let mut j_prev = 2;
        for j_curr in 0..3 {
            let (ep, ec) = (i * 3 + j_prev, i * 3 + j_curr);
            he[ep].v = t[j_prev];
            he[ep].next = ec;
            let (a, b) = (t[j_prev].min(t[j_curr]), t[j_prev].max(t[j_curr]));
            let boundary = a + 1 == b || (a == 0 && b == last);
            if !boundary {
                order.push((a, b, ep));
            }
            j_prev = j_curr;
        }
    }
    order.sort_unstable();
    for (base, pair) in order.chunks(2).enumerate() {
        if let [x, y] = pair {
            he[x.2].radial = y.2;
            he[y.2].radial = x.2;
            he[x.2].base = base;
            he[y.2].base = base;
        }
    }
    let cost_of = |he: &[HalfEdge], e: usize| -> (f32, f32) {
        let b = he[e].radial;
        let a_other = he[he[e].next].next;
        let b_other = he[he[b].next].next;
        rotate_cost(co[he[a_other].v], co[he[e].v], co[he[b_other].v], co[he[b].v])
    };
    let mut heap = Heap { tree: Vec::new(), value: Vec::new(), index: Vec::new(), ptr: Vec::new() };
    let mut table: Vec<Option<usize>> = vec![None; order.len() / 2];
    for i in 0..he.len() {
        if he[i].radial != NONE && he[i].radial < i {
            let (cost, _) = cost_of(&he, i);
            table[he[i].base] = (cost < 0.0).then(|| heap.insert(cost, i));
        }
    }
    while !heap.tree.is_empty() {
        let e = heap.pop_min();
        table[he[e].base] = None;
        // polyedge_rotate
        let ed0 = e;
        let ed1 = he[ed0].next;
        let ed2 = he[ed1].next;
        let ed3 = he[e].radial;
        let ed4 = he[ed3].next;
        let ed5 = he[ed4].next;
        he[ed0].next = ed2;
        he[ed1].next = ed3;
        he[ed2].next = ed4;
        he[ed3].next = ed5;
        he[ed4].next = ed0;
        he[ed5].next = ed1;
        he[ed0].v = he[ed5].v;
        he[ed3].v = he[ed2].v;
        // polyedge_beauty_cost_update
        let a0 = he[e].next;
        let a1 = he[a0].next;
        let r = he[e].radial;
        let a2 = he[r].next;
        let a3 = he[a2].next;
        for x in [a0, a1, a2, a3] {
            let base = he[x].base;
            if base == NONE {
                continue;
            }
            let (cost, area) = cost_of(&he, x);
            if cost < -1e-6 * if area > 1.0 { area } else { 1.0 } {
                match table[base] {
                    Some(node) => heap.update(node, cost, x),
                    None => table[base] = Some(heap.insert(cost, x)),
                }
            } else if let Some(node) = table[base].take() {
                heap.remove(node);
            }
        }
    }
    let mut ti = 0;
    for i in 0..he.len() {
        if he[i].v == NONE {
            continue;
        }
        let mut e = i;
        for slot in &mut tris[ti] {
            *slot = he[e].v;
            he[e].v = NONE;
            e = he[e].next;
        }
        ti += 1;
    }
}

/// Blender's `BM_face_triangulate` with Beauty quads and Beauty n-gons on `face` (vertex ids of
/// `mesh`, from its first corner): the triangles as vertex triples in Blender's order, each from
/// Blender's first corner.
fn bm_face_tris(mesh: &PolyMesh, face: &[usize]) -> Vec<[usize; 3]> {
    match face.len() {
        0..=2 => Vec::new(),
        3 => vec![[face[0], face[1], face[2]]],
        4 => {
            let q = [face[0], face[1], face[2], face[3]];
            if crate::tri_methods::split_13(mesh, q, crate::tri_methods::QuadMethod::Beauty) {
                vec![[q[1], q[2], q[3]], [q[1], q[3], q[0]]]
            } else {
                vec![[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
            }
        }
        k => {
            // f->no (Newell), then axis_dominant_v3_to_m3_negate and mul_v2_m3v3.
            let p: Vec<F3> = face.iter().map(|&v| f3(mesh.verts[v])).collect();
            let mut nrm = [0.0f32; 3];
            for c in 0..k {
                let (a, b) = (p[c], p[(c + 1) % k]);
                nrm[0] += (a[1] - b[1]) * (a[2] + b[2]);
                nrm[1] += (a[2] - b[2]) * (a[0] + b[0]);
                nrm[2] += (a[0] - b[0]) * (a[1] + b[1]);
            }
            normalize(&mut nrm);
            let n = [-nrm[0], -nrm[1], -nrm[2]];
            let f = n[0] * n[0] + n[1] * n[1];
            let (r1, r2) = if f > f32::EPSILON {
                let d = 1.0 / f.sqrt();
                let r1 = [n[1] * d, -n[0] * d, 0.0];
                (r1, [-n[2] * r1[1], n[2] * r1[0], n[0] * r1[1] - n[1] * r1[0]])
            } else {
                ([if n[2] < 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0], [0.0, 1.0, 0.0])
            };
            let co: Vec<[f32; 2]> = p.iter().map(|&x| [dot(r1, x), dot(r2, x)]).collect();
            let pts: Vec<(f64, f64)> = co.iter().map(|c| (f64::from(c[0]), f64::from(c[1]))).collect();
            let mut tris = crate::tri_methods::blender_polyfill(&pts);
            if tris.len() == k - 2 {
                beautify(&co, &mut tris);
            }
            tris.into_iter().map(|[a, b, c]| [face[a], face[b], face[c]]).collect()
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Slice
// ---------------------------------------------------------------------------------------------

/// The result of [`mask_slice`].
pub struct Slice {
    pub mesh: PolyMesh,
    /// Old index of every vertex of `mesh`.
    pub old_verts: Vec<usize>,
    /// For every face of `mesh`: the old face it came from (`None`: made by the fill).
    pub old_faces: Vec<Option<usize>>,
}

/// Blender's Mask Slice: deletes the faces whose every vertex has a mask of `threshold` or more
/// (`masked_side`: keeps only those, Blender's Slice to New Object), then (`fill_holes`) fills
/// every open boundary, triangulates the new faces (Beauty) and recalculates the outside of all
/// faces. `Err` when no face is left.
pub fn mask_slice(mesh: &PolyMesh, mask: &[f32], threshold: f32, fill_holes: bool, masked_side: bool, op_id: u32) -> Result<Slice, String> {
    let all_in: Vec<bool> = mesh.faces.iter().map(|f| f.verts.iter().all(|&v| mask.get(v).copied().unwrap_or(0.0) >= threshold)).collect();
    let keep: Vec<bool> = all_in.iter().map(|&a| a == masked_side).collect();
    let order_all = blender_edge_order(mesh);
    let (mut out, old_verts) = keep_faces(mesh, &keep);
    if out.faces.is_empty() {
        return Err(if masked_side { "no face has every vertex masked at or above the threshold".into() } else { "every face is masked: nothing is left".into() });
    }
    let mut old_faces: Vec<Option<usize>> = (0..mesh.faces.len()).filter(|&f| keep[f]).map(Some).collect();
    if fill_holes {
        let mut new_of = vec![usize::MAX; mesh.verts.len()];
        for (i, &o) in old_verts.iter().enumerate() {
            new_of[o] = i;
        }
        let order: Vec<(usize, usize)> = order_all
            .iter()
            .filter_map(|&(a, b)| {
                let (x, y) = (new_of[a], new_of[b]);
                (x != usize::MAX && y != usize::MAX).then_some(edge_key(x, y))
            })
            .collect();
        // Only edges that a kept face still uses exist after the delete.
        let used: crate::hash::HashSet<(usize, usize)> = out
            .faces
            .iter()
            .flat_map(|f| {
                let k = f.verts.len();
                (0..k).map(move |c| edge_key(f.verts[c], f.verts[(c + 1) % k]))
            })
            .collect();
        let order: Vec<(usize, usize)> = order.into_iter().filter(|e| used.contains(e)).collect();
        let mut faces: Vec<Vec<usize>> = out.faces.iter().map(|f| f.verts.to_vec()).collect();
        let n0 = faces.len();
        edgenet_fill(out.verts.len(), &mut faces, &order);
        // BMesh keeps faces in a memory pool: a deleted face's slot is reused by the next face
        // made (last freed first), and the mesh written back follows the slots. Recalculate
        // Normals walks the faces in that order, which decides ties, so the slots are followed.
        let mut free: Vec<usize> = (0..mesh.faces.len()).filter(|&f| !keep[f]).collect();
        let mut end = mesh.faces.len();
        let mut alloc = |free: &mut Vec<usize>| {
            free.pop().unwrap_or_else(|| {
                end += 1;
                end - 1
            })
        };
        // (slot, corners from the first, source face)
        let mut slots: Vec<(usize, Vec<usize>, Option<usize>)> = Vec::new();
        let kept_src: Vec<usize> = (0..mesh.faces.len()).filter(|&f| keep[f]).collect();
        for (i, f) in faces[..n0].iter().enumerate() {
            slots.push((kept_src[i], f.clone(), Some(i)));
        }
        let mut made: Vec<(usize, Vec<usize>)> = faces[n0..].iter().map(|f| (alloc(&mut free), f.clone())).collect();
        // Triangulate the new faces of four corners or more, in slot order (BM_mesh_triangulate,
        // BM_face_triangulate: every triangle gets a new face; the old face takes the last one's
        // data and that last new face is freed again).
        made.sort_by_key(|m| m.0);
        for (s, f) in made {
            if f.len() < 4 {
                slots.push((s, f, None));
                continue;
            }
            let tris = bm_face_tris(&out, &f);
            let t = tris.len();
            let got: Vec<usize> = (0..t).map(|_| alloc(&mut free)).collect();
            for (i, tri) in tris.into_iter().enumerate() {
                let slot = if i + 1 == t { s } else { got[i] };
                slots.push((slot, tri.to_vec(), None));
            }
            free.push(got[t - 1]);
        }
        slots.sort_by_key(|x| x.0);
        let mut ordered: Vec<Vec<usize>> = slots.iter().map(|x| x.1.clone()).collect();
        recalc_normals(&out.verts, &mut ordered);
        // Write the faces back in slot order, as Blender does.
        let old_kept = std::mem::take(&mut out.faces);
        let kept_old_faces = std::mem::take(&mut old_faces);
        for ((_, _, src), f) in slots.iter().zip(ordered) {
            match src {
                Some(i) => {
                    let mut of = old_kept[*i].clone();
                    if of.verts.as_slice() != f.as_slice() {
                        // Flipped: the corners after the first reversed.
                        of.verts = SmallVec::from_slice(&f);
                        if of.uvs.len() == f.len() {
                            of.uvs[1..].reverse();
                        }
                    }
                    out.faces.push(of);
                    old_faces.push(kept_old_faces[*i]);
                }
                None => {
                    out.add_face(SmallVec::from_slice(&f), op_id, Some("fill"));
                    old_faces.push(None);
                }
            }
        }
    }
    let open = crate::surface::count_boundary_edges(&out) > 0;
    if open {
        crate::surface::mark_surface(&mut out);
    } else {
        out.surface = false;
    }
    Ok(Slice { mesh: out, old_verts, old_faces })
}

// ---------------------------------------------------------------------------------------------
// Extract
// ---------------------------------------------------------------------------------------------

/// Extract settings (Blender's defaults for Mask Extract; Face Set Extract uses no boundary
/// loop and no smoothing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractOpts {
    pub add_boundary_loop: bool,
    pub smooth_iterations: usize,
    pub apply_shrinkwrap: bool,
    pub add_solidify: bool,
    /// Solidify thickness (Blender's modifier default 0.01).
    pub thickness: f64,
    /// Solidify offset (-1: Blender's modifier default, which Blender's code leaves in place).
    pub offset: f64,
}

impl Default for ExtractOpts {
    fn default() -> Self {
        Self { add_boundary_loop: true, smooth_iterations: 4, apply_shrinkwrap: true, add_solidify: true, thickness: 0.01, offset: -1.0 }
    }
}

/// Blender's `bmo_smooth_vert_exec` with factor 1 on every axis and no mirror clipping: each
/// listed vertex moves to the average of its edge neighbours (all from the old positions).
fn smooth_verts(p: &mut [F3], nbrs: &[Vec<usize>], pick: &[bool]) {
    let mut new = Vec::new();
    for v in 0..p.len() {
        if !pick[v] {
            continue;
        }
        let ns = &nbrs[v];
        if ns.is_empty() {
            new.push((v, p[v]));
            continue;
        }
        let mut s = [0.0f32; 3];
        for &n in ns {
            s = [s[0] + p[n][0], s[1] + p[n][1], s[2] + p[n][2]];
        }
        let m = 1.0 / ns.len() as f32;
        new.push((v, [s[0] * m, s[1] * m, s[2] * m]));
    }
    for (v, c) in new {
        p[v] = c;
    }
}

/// Blender's `geometry_extract_apply` after the faces to delete were chosen: `keep` the faces to
/// extract from `mesh` (the source). Returns the new part, `Err` when nothing is extracted.
pub fn extract(mesh: &PolyMesh, keep: &[bool], o: &ExtractOpts, op_id: u32) -> Result<PolyMesh, String> {
    let (mut out, _) = keep_faces(mesh, keep);
    if out.faces.is_empty() {
        return Err("no face to extract".into());
    }
    if o.add_boundary_loop {
        // Extrude the open edges in place: a copy of every open-boundary vertex and a quad per
        // open edge, wound with the face it borders.
        let mut count: HashMap<(usize, usize), u32> = HashMap::default();
        for f in &out.faces {
            let k = f.verts.len();
            for c in 0..k {
                *count.entry(edge_key(f.verts[c], f.verts[(c + 1) % k])).or_default() += 1;
            }
        }
        let mut bnd: Vec<(usize, usize, usize)> = Vec::new();
        for (fi, f) in out.faces.iter().enumerate() {
            let k = f.verts.len();
            for c in 0..k {
                let (a, b) = (f.verts[c], f.verts[(c + 1) % k]);
                if count[&edge_key(a, b)] == 1 {
                    bnd.push((a, b, fi));
                }
            }
        }
        let mut copy_of = vec![usize::MAX; out.verts.len()];
        let mut on: Vec<usize> = bnd.iter().flat_map(|&(a, b, _)| [a, b]).collect();
        on.sort_unstable();
        on.dedup();
        for v in on {
            copy_of[v] = out.verts.len();
            let p = out.verts[v];
            out.verts.push(p);
        }
        for (a, b, fi) in bnd {
            let src = out.faces[fi].clone();
            let nf = out.add_face(SmallVec::from_slice(&[b, a, copy_of[a], copy_of[b]]), op_id, None);
            // Blender copies the bordering face's corner data onto the quad; the carry reads it
            // from that face.
            out.faces[nf].lineage = src.lineage;
        }
        // Smooth: per iteration the inner vertices three times, then the open boundary once.
        let mut count: HashMap<(usize, usize), u32> = HashMap::default();
        for f in &out.faces {
            let k = f.verts.len();
            for c in 0..k {
                *count.entry(edge_key(f.verts[c], f.verts[(c + 1) % k])).or_default() += 1;
            }
        }
        let mut nbrs = vec![Vec::new(); out.verts.len()];
        let mut boundary = vec![false; out.verts.len()];
        let mut keys: Vec<(&(usize, usize), &u32)> = count.iter().collect();
        keys.sort_unstable();
        for (&(a, b), &n) in keys {
            nbrs[a].push(b);
            nbrs[b].push(a);
            if n == 1 {
                boundary[a] = true;
                boundary[b] = true;
            }
        }
        let inner: Vec<bool> = boundary.iter().map(|b| !b).collect();
        let mut p: Vec<F3> = out.verts.iter().map(|&v| f3(v)).collect();
        for _ in 0..o.smooth_iterations {
            for _ in 0..3 {
                smooth_verts(&mut p, &nbrs, &inner);
            }
            smooth_verts(&mut p, &nbrs, &boundary);
        }
        out.verts = p.into_iter().map(v3).collect();
    }
    if o.apply_shrinkwrap {
        let wrap = crate::shrinkwrap_blender::BlenderWrap::default();
        let (pos, _) = crate::shrinkwrap_blender::shrinkwrap_blender(&out, mesh, &wrap, op_id)?;
        out.verts = pos;
    }
    crate::surface::mark_surface(&mut out);
    if o.add_solidify {
        let so = crate::solidify_simple::SolidifyOpts { thickness: o.thickness, offset: o.offset, ..Default::default() };
        out = crate::solidify_simple::solidify(&out, &so, op_id)?;
    }
    Ok(out)
}

/// Mask Extract: the faces whose every vertex has a mask of `threshold` or more.
pub fn mask_extract(mesh: &PolyMesh, mask: &[f32], threshold: f32, o: &ExtractOpts, op_id: u32) -> Result<PolyMesh, String> {
    let keep: Vec<bool> = mesh.faces.iter().map(|f| f.verts.iter().all(|&v| mask.get(v).copied().unwrap_or(0.0) >= threshold)).collect();
    if !keep.contains(&true) {
        return Err(format!("no face has every vertex masked at or above the threshold ({threshold})"));
    }
    extract(mesh, &keep, o, op_id)
}

/// Face Set Extract: the faces of face set `id`.
pub fn face_set_extract(mesh: &PolyMesh, sets: &[i32], id: i32, o: &ExtractOpts, op_id: u32) -> Result<PolyMesh, String> {
    let keep: Vec<bool> = (0..mesh.faces.len()).map(|f| sets.get(f) == Some(&id)).collect();
    if !keep.contains(&true) {
        return Err(format!("no face is in face set {id}"));
    }
    extract(mesh, &keep, o, op_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> PolyMesh {
        crate::primitives::make_box(2.0, 2.0, 2.0, 1)
    }

    #[test]
    fn edgenet_closes_a_square_hole() {
        let mut faces = vec![vec![0, 1, 4], vec![1, 2, 4], vec![2, 3, 4], vec![3, 0, 4]];
        let order = vec![(0, 1), (0, 4), (1, 4), (1, 2), (2, 4), (2, 3), (3, 4), (0, 3)];
        assert_eq!(edgenet_fill(5, &mut faces, &order), 1);
        let mut f = faces[4].clone();
        f.sort_unstable();
        assert_eq!(f, vec![0, 1, 2, 3]);
    }

    #[test]
    fn slice_of_a_cube_is_closed() {
        let m = cube();
        let mask: Vec<f32> = m.verts.iter().map(|v| if v.z > 0.0 { 1.0 } else { 0.0 }).collect();
        let s = mask_slice(&m, &mask, 0.5, true, false, 1).expect("slice");
        assert_eq!(crate::surface::count_boundary_edges(&s.mesh), 0);
    }
}
