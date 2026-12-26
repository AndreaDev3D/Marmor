//! Blender's Select Similar Region (`MESH_OT_select_similar_region`), ported from
//! bmesh_region_match.cc: each connected group of selected faces (connected through vertices) is
//! matched by topology against the rest of the mesh, walking outward from an inner pivot edge
//! with order-independent hashes of vertices and faces, and every matching region is added.

use crate::mesh::{edge_key, PolyMesh};
use crate::hash::{HashMap, HashSet};

const PRIME_VERT_INIT: u64 = 100003;

/// Mesh adjacency in BMesh terms.
struct Topo {
    faces: Vec<Vec<usize>>,
    edges: Vec<(usize, usize)>,
    /// Faces round each edge (BMesh radial cycle).
    edge_faces: Vec<Vec<usize>>,
    /// Edge from corner `i` to corner `i + 1` of each face.
    face_edges: Vec<Vec<usize>>,
    vert_edges: Vec<Vec<usize>>,
    vert_faces: Vec<Vec<usize>>,
    /// (face, corner) at each vertex.
    vert_loops: Vec<Vec<(usize, usize)>>,
}

impl Topo {
    fn new(mesh: &PolyMesh) -> Topo {
        let nv = mesh.verts.len();
        let faces: Vec<Vec<usize>> = mesh.faces.iter().map(|f| f.verts.to_vec()).collect();
        let mut index: HashMap<(usize, usize), usize> = HashMap::default();
        let mut edges = Vec::new();
        let mut edge_faces: Vec<Vec<usize>> = Vec::new();
        let mut face_edges = Vec::with_capacity(faces.len());
        let mut vert_edges = vec![Vec::new(); nv];
        let mut vert_faces = vec![Vec::new(); nv];
        let mut vert_loops = vec![Vec::new(); nv];
        for (fi, f) in faces.iter().enumerate() {
            let n = f.len();
            let mut fe = Vec::with_capacity(n);
            for i in 0..n {
                let (a, b) = (f[i], f[(i + 1) % n]);
                let e = *index.entry(edge_key(a, b)).or_insert_with(|| {
                    edges.push(edge_key(a, b));
                    edge_faces.push(Vec::new());
                    vert_edges[a].push(edges.len() - 1);
                    vert_edges[b].push(edges.len() - 1);
                    edges.len() - 1
                });
                edge_faces[e].push(fi);
                fe.push(e);
                if !vert_faces[a].contains(&fi) {
                    vert_faces[a].push(fi);
                }
                vert_loops[a].push((fi, i));
            }
            face_edges.push(fe);
        }
        Topo { faces, edges, edge_faces, face_edges, vert_edges, vert_faces, vert_loops }
    }

    fn other(&self, e: usize, v: usize) -> usize {
        let (a, b) = self.edges[e];
        if a == v { b } else { a }
    }
}

struct Item {
    uid: u64,
    list: Vec<usize>,
}

struct Step {
    faces: Vec<usize>,
    items: Vec<Item>,
}

/// Blender's `UIDWalk`.
struct Walk<'a> {
    t: &'a Topo,
    isolate: Option<&'a [bool]>,
    verts_uid: HashMap<usize, u64>,
    faces_uid: HashMap<usize, u64>,
    /// Head first, as Blender's list (new passes are added at the head).
    steps: Vec<Step>,
    pass: u64,
}

impl<'a> Walk<'a> {
    fn new(t: &'a Topo, isolate: Option<&'a [bool]>) -> Self {
        Walk { t, isolate, verts_uid: HashMap::default(), faces_uid: HashMap::default(), steps: Vec::new(), pass: 1 }
    }

    fn face_test(&self, f: usize) -> bool {
        self.isolate.is_none_or(|m| m[f])
    }

    fn vert_uid(&self, v: usize) -> u64 {
        let mut uid = self.pass.wrapping_mul(1031);
        let mut tot: u64 = 0;
        for &e in &self.t.vert_edges[v] {
            if let Some(&o) = self.verts_uid.get(&self.t.other(e, v)) {
                uid ^= o.wrapping_mul(7);
                tot += 1;
            }
        }
        uid ^= tot.wrapping_mul(43);
        let mut tot: u64 = 0;
        for &f in &self.t.vert_faces[v] {
            if let Some(&o) = self.faces_uid.get(&f) {
                uid ^= o.wrapping_mul(13);
                tot += 1;
            }
        }
        uid ^= tot.wrapping_mul(53);
        uid
    }

    fn face_uid(&self, f: usize) -> u64 {
        let fv = &self.t.faces[f];
        let mut uid = self.pass.wrapping_mul(fv.len() as u64).wrapping_mul(1013);
        for v in fv {
            if let Some(&o) = self.verts_uid.get(v) {
                uid ^= o.wrapping_mul(11);
            }
        }
        for &e in &self.t.face_edges[f] {
            let fs = &self.t.edge_faces[e];
            if fs.len() > 1 {
                // The rest of the radial cycle (Blender starts at radial_next, stops before itself).
                for &g in fs.iter().filter(|&&g| g != f) {
                    if let Some(&o) = self.faces_uid.get(&g) {
                        uid ^= o.wrapping_mul(17);
                    }
                }
            }
        }
        uid
    }

    fn rehash(&mut self) {
        let vs: Vec<(usize, u64)> = self.verts_uid.keys().map(|&v| (v, self.vert_uid(v))).collect();
        for (v, u) in vs {
            self.verts_uid.insert(v, u);
        }
        let fs: Vec<(usize, u64)> = self.faces_uid.keys().map(|&f| (f, self.face_uid(f))).collect();
        for (f, u) in fs {
            self.faces_uid.insert(f, u);
        }
    }

    fn rehash_faces(&mut self, faces: &[usize]) {
        let us: Vec<u64> = faces.iter().map(|&f| self.face_uid(f)).collect();
        for (&f, u) in faces.iter().zip(us) {
            self.faces_uid.insert(f, u);
        }
    }

    fn vert_is_uid_connect(&self, v: usize) -> bool {
        self.t.vert_edges[v].iter().any(|&e| self.verts_uid.contains_key(&self.t.other(e, v)))
    }

    /// `bm_uidwalk_pass_add`: returns the new step (Blender adds it at the head).
    fn pass_add(&mut self, faces_pass: &[usize]) -> Step {
        self.rehash_faces(faces_pass);
        let mut verts_pass: HashMap<usize, u64> = HashMap::default();
        let mut next: HashSet<usize> = HashSet::default();
        let mut step = Step { faces: Vec::new(), items: Vec::new() };
        for &f in faces_pass {
            let n = self.t.faces[f].len();
            for i in 0..n {
                let v = self.t.faces[f][i];
                if !self.verts_uid.contains_key(&v) && !verts_pass.contains_key(&v) && self.vert_is_uid_connect(v) {
                    verts_pass.insert(v, self.vert_uid(v));
                }
                let e = self.t.face_edges[f][i];
                if self.t.edge_faces[e].len() > 1 {
                    for &g in &self.t.edge_faces[e] {
                        if g != f && !self.faces_uid.contains_key(&g) && !next.contains(&g) && self.face_test(g) {
                            next.insert(g);
                            step.faces.push(g);
                        }
                    }
                }
            }
        }
        self.verts_uid.extend(verts_pass);
        self.rehash_faces(faces_pass);
        self.pass += 1;
        step
    }

    fn init_from_edge(&mut self, e: usize) -> usize {
        let mut fs: Vec<usize> = self.t.edge_faces[e].iter().copied().filter(|&f| self.face_test(f)).collect();
        fs.sort_by_key(|&f| self.t.faces[f].len());
        let (a, b) = self.t.edges[e];
        self.verts_uid.insert(a, PRIME_VERT_INIT);
        self.verts_uid.insert(b, PRIME_VERT_INIT);
        let mut n = 0;
        let mut i = 0;
        while i < fs.len() {
            let len = self.t.faces[fs[i]].len();
            let j = (i..fs.len()).find(|&k| self.t.faces[fs[k]].len() != len).unwrap_or(fs.len());
            let st = self.pass_add(&fs[i..j]);
            self.steps.insert(0, st);
            n += 1;
            i = j;
        }
        n
    }

    /// `bm_uidwalk_facestep_begin` on step `k`.
    fn step_begin(&mut self, k: usize) -> bool {
        let mut faces = std::mem::take(&mut self.steps[k].faces);
        faces.retain(|f| !self.faces_uid.contains_key(f));
        let mut items: Vec<Item> = Vec::new();
        let mut by_uid: HashMap<u64, usize> = HashMap::default();
        for &f in &faces {
            let uid = self.face_uid(f);
            let ix = *by_uid.entry(uid).or_insert_with(|| {
                items.push(Item { uid, list: Vec::new() });
                items.len() - 1
            });
            items[ix].list.push(f);
        }
        items.sort_by_key(|it| it.uid);
        let ok = !faces.is_empty();
        self.steps[k].faces = faces;
        self.steps[k].items = items;
        ok
    }
}

/// `bm_mesh_region_match_pair`: the faces of the region matching the source from `e_dst`.
fn match_pair(t: &Topo, src_faces: &[bool], e_src: usize, e_dst: usize, faces_len: usize) -> Option<Vec<usize>> {
    let mut ws = Walk::new(t, Some(src_faces));
    let mut wd = Walk::new(t, None);
    if ws.init_from_edge(e_src) != wd.init_from_edge(e_dst) {
        return None;
    }
    loop {
        let mut ok = false;
        // Lock-step over the steps present now; new steps go to the head (not walked this round).
        let count = ws.steps.len();
        let mut new_s: Vec<Step> = Vec::new();
        let mut new_d: Vec<Step> = Vec::new();
        let mut keep: Vec<bool> = vec![true; count];
        for (k, kept) in keep.iter_mut().enumerate() {
            if ws.steps[k].faces.is_empty() {
                *kept = false;
                continue;
            }
            if ws.step_begin(k) && wd.step_begin(k) {
                let si = std::mem::take(&mut ws.steps[k].items);
                let di = std::mem::take(&mut wd.steps[k].items);
                let (mut a, mut b) = (0usize, 0usize);
                while a < si.len() && b < di.len() {
                    while b < di.len() && di[b].uid < si[a].uid {
                        b += 1;
                    }
                    if b >= di.len() || si[a].uid != di[b].uid || si[a].list.len() > di[b].list.len() {
                        ok = false;
                        break;
                    }
                    if si[a].list.len() == di[b].list.len() {
                        new_s.push(ws.pass_add(&si[a].list));
                        new_d.push(wd.pass_add(&di[b].list));
                        ok = true;
                    }
                    a += 1;
                    b += 1;
                }
            }
        }
        let rebuild = |w: &mut Walk, added: Vec<Step>| {
            let old = std::mem::take(&mut w.steps);
            let mut steps: Vec<Step> = added.into_iter().rev().collect();
            steps.extend(old.into_iter().zip(&keep).filter(|(_, &k)| k).map(|(s, _)| s));
            w.steps = steps;
        };
        rebuild(&mut ws, new_s);
        rebuild(&mut wd, new_d);
        if !ok {
            return None;
        }
        if wd.faces_uid.len() == faces_len {
            let mut out: Vec<usize> = wd.faces_uid.keys().copied().collect();
            out.sort_unstable();
            return Some(out);
        }
        ws.rehash();
        wd.rehash();
    }
}

/// Blender's `bm_edge_is_region_boundary`.
fn region_boundary(t: &Topo, ftag: &[bool], e: usize) -> bool {
    let fs = &t.edge_faces[e];
    fs.len() == 1 || fs.iter().any(|&f| !ftag[f])
}

fn vert_boundary_id(t: &Topo, ftag: &[bool], v: usize) -> i64 {
    let mut id: i64 = 103;
    let mut tot: i64 = 0;
    for &(f, i) in &t.vert_loops[v] {
        let n = t.faces[f].len();
        let b = region_boundary(t, ftag, t.face_edges[f][i]) || region_boundary(t, ftag, t.face_edges[f][(i + n - 1) % n]);
        id ^= n as i64 * if b { 7 } else { 13 };
        tot += 1;
    }
    id ^= tot * 131;
    if id == 0 { 1 } else { id.wrapping_abs() }
}

fn vert_pass_id(t: &Topo, gh: &HashMap<usize, i64>, etag: &[bool], vtag: &[bool], ftag: &[bool], v: usize) -> i64 {
    let (mut tot, mut sum_len, mut sum_id) = (0i64, 0i64, 0i64);
    for &e in &t.vert_edges[v] {
        if !etag[e] {
            continue;
        }
        let o = t.other(e, v);
        if !vtag[o] {
            continue;
        }
        let oid = gh.get(&o).copied().unwrap_or(0);
        if oid > 0 {
            sum_id = sum_id.wrapping_add(oid);
            tot += 1;
            for &f in &t.edge_faces[e] {
                if ftag[f] {
                    sum_len += t.faces[f].len() as i64;
                }
            }
        }
    }
    let mut id = tot.wrapping_mul(23);
    id ^= sum_len.wrapping_mul(31);
    id ^= sum_id;
    let id_min = i64::MIN + 1;
    let id = if id == 0 { 1 } else if id < id_min { id_min } else { id };
    id.wrapping_abs()
}

fn pivot_use_best(t: &Topo, gh: &HashMap<usize, i64>, e: usize, best: &mut Option<usize>, best_id: &mut [i64; 2]) {
    let (a, b) = t.edges[e];
    let mut id = [gh.get(&a).copied().unwrap_or(0), gh.get(&b).copied().unwrap_or(0)];
    if id[0] > id[1] {
        id.swap(0, 1);
    }
    let better = if best_id[0] != id[0] { best_id[0] < id[0] } else { best_id[1] < id[1] };
    if best.is_none() || better {
        *best_id = id;
        *best = Some(e);
    }
}

/// `bm_face_region_pivot_edge_find`: the inner-most edge and its depth.
fn pivot_edge(t: &Topo, region: &[usize], ftag: &[bool], etag: &[bool], vtag: &mut [bool], verts_len: usize) -> Option<(usize, usize)> {
    let mut gh: HashMap<usize, i64> = HashMap::default();
    let mut fallback = None;
    let mut prev: Vec<usize> = Vec::new();
    let mut used = 0usize;
    for &f in region {
        for &e in &t.face_edges[f] {
            if region_boundary(t, ftag, e) {
                let (a, b) = t.edges[e];
                for v in [a, b] {
                    if let std::collections::hash_map::Entry::Vacant(s) = gh.entry(v) {
                        s.insert(vert_boundary_id(t, ftag, v));
                        prev.push(v);
                        used += 1;
                    }
                }
            } else {
                fallback = Some(e);
            }
        }
    }
    let mut pass: i64 = 0;
    while !prev.is_empty() {
        let mut next: Vec<usize> = Vec::new();
        while let Some(v) = prev.pop() {
            for &e in &t.vert_edges[v] {
                if !etag[e] {
                    continue;
                }
                let o = t.other(e, v);
                if vtag[o] && !gh.contains_key(&o) {
                    let id = -vert_pass_id(t, &gh, etag, vtag, ftag, o);
                    gh.insert(o, id);
                    next.push(o);
                    used += 1;
                }
            }
        }
        for v in &next {
            if let Some(x) = gh.get_mut(v) {
                *x = -*x;
            }
        }
        // Blender's link stack: the swapped-in list pops from its last push.
        prev = next;
        pass += 1;
        if used == verts_len {
            break;
        }
    }
    let mut pivot = None;
    if prev.len() >= 2 {
        let mut best = None;
        let mut best_id = [0i64; 2];
        for &v in &prev {
            vtag[v] = false;
        }
        for &v in prev.iter().rev() {
            vtag[v] = true;
            for &e in &t.vert_edges[v] {
                if etag[e] && !vtag[t.other(e, v)] {
                    pivot_use_best(t, &gh, e, &mut best, &mut best_id);
                }
            }
        }
        pivot = best;
    }
    if pivot.is_none() && !prev.is_empty() {
        let mut best = None;
        let mut best_id = [0i64; 2];
        pass -= 1;
        for &v in prev.iter().rev() {
            for &e in &t.vert_edges[v] {
                if etag[e] && vtag[t.other(e, v)] {
                    pivot_use_best(t, &gh, e, &mut best, &mut best_id);
                }
            }
        }
        pivot = best;
    }
    if pivot.is_none() {
        pass = 0;
        pivot = fallback;
    }
    pivot.map(|e| (e, pass.max(0) as usize))
}

fn fasthash(t: &Topo, nv: usize, depth: usize) -> Vec<u64> {
    let mut prev: Vec<u64> = (0..nv)
        .map(|v| {
            let (mut en, mut fnum, mut ln) = (0u64, 0u64, 0u64);
            for &e in &t.vert_edges[v] {
                en += 1;
                for &f in &t.edge_faces[e] {
                    fnum += 1;
                    ln += t.faces[f].len() as u64;
                }
            }
            en.wrapping_mul(7) ^ fnum.wrapping_mul(31).wrapping_mul(ln.wrapping_mul(61))
        })
        .collect();
    for _ in 0..depth {
        let mut cur = prev.clone();
        for &(a, b) in &t.edges {
            cur[a] = cur[a].wrapping_add(prev[b]);
            cur[b] = cur[b].wrapping_add(prev[a]);
        }
        prev = cur;
    }
    prev
}

/// `BM_mesh_region_match` for one region: the faces of every matching region.
fn region_match(t: &Topo, nv: usize, region: &[usize]) -> Vec<usize> {
    let nf = t.faces.len();
    let mut ftag = vec![false; nf];
    let mut etag = vec![false; t.edges.len()];
    let mut vtag = vec![false; nv];
    let mut verts_len = 0;
    for &f in region {
        for (i, &v) in t.faces[f].iter().enumerate() {
            if !vtag[v] {
                verts_len += 1;
            }
            vtag[v] = true;
            etag[t.face_edges[f][i]] = true;
        }
        ftag[f] = true;
    }
    let Some((e_src, depth)) = pivot_edge(t, region, &ftag, &etag, &mut vtag, verts_len) else {
        return Vec::new();
    };
    let fm = (depth > 0).then(|| fasthash(t, nv, depth));
    let order = |e: usize, fm: &[u64]| {
        let (a, b) = t.edges[e];
        let (x, y) = (fm[a], fm[b]);
        if x > y { (y, x) } else { (x, y) }
    };
    let mut out = Vec::new();
    for e_dst in 0..t.edges.len() {
        if etag[e_dst] || t.edge_faces[e_dst].is_empty() {
            continue;
        }
        if let Some(fm) = &fm {
            if order(e_src, fm) != order(e_dst, fm) {
                continue;
            }
        }
        if let Some(faces) = match_pair(t, &ftag, e_src, e_dst, region.len()) {
            for &f in &faces {
                for (i, &v) in t.faces[f].iter().enumerate() {
                    vtag[v] = true;
                    etag[t.face_edges[f][i]] = true;
                }
            }
            out.extend(faces);
        }
    }
    out
}

/// Select Similar Region: `faces` (the selection) plus every region matching one of its
/// vertex-connected groups. Errs with Blender's message when fewer than two faces are selected.
pub fn similar_regions(mesh: &PolyMesh, faces: &[bool]) -> Result<Vec<bool>, String> {
    if faces.iter().filter(|&&s| s).count() < 2 {
        return Err("similar_region: no face regions selected (select at least two faces)".into());
    }
    let t = Topo::new(mesh);
    let nv = mesh.verts.len();
    // Groups of selected faces connected through vertices (BM_mesh_calc_face_groups, BM_VERT).
    let mut group = vec![usize::MAX; t.faces.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for s in 0..t.faces.len() {
        if !faces[s] || group[s] != usize::MAX {
            continue;
        }
        let id = groups.len();
        let mut g = vec![s];
        group[s] = id;
        let mut k = 0;
        while k < g.len() {
            let f = g[k];
            k += 1;
            for &v in &t.faces[f] {
                for &h in &t.vert_faces[v] {
                    if faces[h] && group[h] == usize::MAX {
                        group[h] = id;
                        g.push(h);
                    }
                }
            }
        }
        groups.push(g);
    }
    let mut out = faces.to_vec();
    for g in &groups {
        for f in region_match(&t, nv, g) {
            out[f] = true;
        }
    }
    Ok(out)
}
