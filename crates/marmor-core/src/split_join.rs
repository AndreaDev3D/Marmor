//! Split, rip, separate by selection and join (parity backlog E7): the operations that open a
//! part along a selection or put parts together without a boolean.
//!
//! - [`split_faces`] — Blender *Split*: the selected faces let go of the rest (their shared
//!   vertices are duplicated), so both sides get open edges there.
//! - [`rip_edges`] — Blender *Rip*: the part tears along a chain of edges; the faces on the two
//!   sides of the chain stop sharing it. The chain's end vertices stay joined unless they lie on
//!   an open edge (a tear that reaches the boundary, or a closed loop, cuts right through).
//! - [`separate_faces`] — Blender *Separate > Selection*: the selected faces become a part of their
//!   own.
//! - [`join_parts`] — Blender *Join*: several parts become one part with several shells; nothing
//!   is merged or cut, so solids that do not overlap stay separate closed shells.
//!
//! A result with open edges is an open surface ([`crate::surface::mark_surface`]); a result whose
//! every edge still has two faces stays (or becomes) a solid.

use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::selection::VertSelector;
use crate::selector::{EdgeSelector, FaceSelector};
use crate::hash::{HashMap, HashSet};

fn count_boundary_edges(m: &PolyMesh) -> usize {
    m.build_adjacency().edge_faces.values().filter(|f| f.len() == 1).count()
}

/// Settle the kind of an edited part and check it: closed -> solid checks, open -> surface checks.
fn settle(tool: &str, mut out: PolyMesh) -> Result<PolyMesh, String> {
    out.compact_unused_verts();
    if count_boundary_edges(&out) > 0 || out.surface {
        crate::surface::mark_surface(&mut out);
    }
    let inv = MeshInvariants::compute(&out);
    let ok = if out.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err(format!(
            "{tool}: the result is not a valid {} (non-manifold edges {}, consistent winding {}, degenerate faces {})",
            if out.surface { "surface" } else { "solid" },
            inv.non_manifold_edges,
            inv.consistent_winding,
            inv.degenerate_faces
        ));
    }
    Ok(out)
}

/// Split: duplicate every vertex shared by a selected and an unselected face, giving the copies
/// to the selected faces. Returns the mesh and the number of vertices duplicated.
pub fn split_faces(mesh: &PolyMesh, sel: &FaceSelector) -> Result<(PolyMesh, usize), String> {
    let hit: HashSet<usize> = sel.select(mesh).into_iter().collect();
    if hit.is_empty() {
        return Err("split: the selector matched no faces".into());
    }
    if hit.len() == mesh.faces.len() {
        return Err("split: every face is selected, nothing to split from (separate whole shells with separate(by=\"loose\"))".into());
    }
    let mut in_sel = vec![false; mesh.verts.len()];
    let mut in_rest = vec![false; mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            if hit.contains(&fi) {
                in_sel[v] = true;
            } else {
                in_rest[v] = true;
            }
        }
    }
    let mut out = mesh.clone();
    let mut copy: HashMap<usize, usize> = HashMap::default();
    for v in 0..mesh.verts.len() {
        if in_sel[v] && in_rest[v] {
            copy.insert(v, out.add_vert(mesh.verts[v]));
        }
    }
    if copy.is_empty() {
        return Err("split: the selected faces do not touch the other faces (already separate)".into());
    }
    for fi in &hit {
        for v in out.faces[*fi].verts.iter_mut() {
            if let Some(&c) = copy.get(v) {
                *v = c;
            }
        }
    }
    let n = copy.len();
    Ok((settle("split", out)?, n))
}

/// What [`rip_edges`] did.
#[derive(Debug, Clone, Default)]
pub struct RipStats {
    pub ripped_edges: usize,
    pub new_verts: usize,
    /// Open boundary loops after the rip.
    pub openings: usize,
    /// Vertices moved with the moving side (`move=`).
    pub moved_verts: usize,
    /// Faces added across the gap (`fill=true`).
    pub fill_faces: usize,
}

/// How a tear that ends inside the part ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RipEnds {
    /// Blender's Rip: the tear goes one edge further at each end inside the part (straight on at
    /// a four-edge vertex, on the moving side at a three-edge vertex, half way round otherwise),
    /// so the end vertices split too.
    #[default]
    Blender,
    /// The tear stops at its ends, which stay joined; a lone interior edge opens at a new
    /// midpoint into a zero-width slit (Marmor's rip before 2026-12-13).
    Joined,
}

/// Rip options. `offset`: Blender's Rip + move, the side of the tear lying toward it moves by it
/// (Blender: the side nearest the mouse, then dragged); without it the side of the first face of
/// the first ripped edge counts as the moving side where Blender asks the mouse. `fill`: faces
/// across the gap (Blender's Rip Fill), which needs `offset`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RipOpts {
    pub ends: RipEnds,
    pub offset: Option<Vec3>,
    pub fill: bool,
}

/// Rip along the selected edges (edges with two faces; others are ignored).
pub fn rip_edges(mesh: &PolyMesh, edges: &EdgeSelector, o: &RipOpts) -> Result<(PolyMesh, RipStats), String> {
    rip(mesh, edges.select(mesh), o)
}

/// Rip along the edges whose both ends are selected vertices.
pub fn rip_verts(mesh: &PolyMesh, verts: &VertSelector, o: &RipOpts) -> Result<(PolyMesh, RipStats), String> {
    let sel: HashSet<usize> = verts.select(mesh).into_iter().collect();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            if sel.contains(&a) && sel.contains(&b) {
                edges.push(edge_key(a, b));
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    if edges.is_empty() {
        return Err("rip: no edge joins two selected vertices; select a row of vertices along the tear (or use edges=)".into());
    }
    rip(mesh, edges, o)
}

/// Blender's extension of a tear at an end vertex `v` whose only ripped edge is `(v, w)`
/// (`edbm_rip_invoke__edge`): the edge it continues with. `side(f)` scores how much face `f`
/// lies on the moving side.
fn rip_extension(mesh: &PolyMesh, adj: &crate::mesh::EdgeAdjacency, v: usize, w: usize, side: &dyn Fn(usize) -> f64) -> Option<(usize, usize)> {
    let mut n = 0usize;
    let mut all_manifold = true;
    for (&(a, b), fs) in &adj.edge_faces {
        if a == v || b == v {
            n += 1;
            all_manifold &= fs.len() == 2;
        }
    }
    let faces = adj.edge_faces.get(&edge_key(v, w))?;
    if faces.len() != 2 {
        return None;
    }
    // The other edge at v of face f, beside the edge v-not.
    let other_at = |f: usize, not: usize| -> usize {
        let fv = &mesh.faces[f].verts;
        let k = fv.len();
        let i = fv.iter().position(|&x| x == v).unwrap_or(0);
        let (p, q) = (fv[(i + k - 1) % k], fv[(i + 1) % k]);
        if p == not {
            q
        } else {
            p
        }
    };
    let across = |x: usize, f: usize| -> Option<usize> {
        let fs = adj.edge_faces.get(&edge_key(v, x))?;
        (fs.len() == 2).then(|| if fs[0] == f { fs[1] } else { fs[0] })
    };
    if n == 3 || n == 4 || !all_manifold {
        // The face on the moving side, its other edge at v, across it, and once more round for 4.
        let f = if side(faces[0]) >= side(faces[1]) { faces[0] } else { faces[1] };
        let x = other_at(f, w);
        let g = across(x, f)?;
        if n == 3 {
            return Some(edge_key(v, x));
        }
        return Some(edge_key(v, other_at(g, x)));
    }
    // BM_vert_other_disk_edge: half way round the fan from v-w.
    let (mut cur, mut f) = (w, faces[0]);
    for _ in 0..n / 2 {
        let x = other_at(f, cur);
        f = across(x, f)?;
        cur = x;
    }
    Some(edge_key(v, cur))
}

fn rip(mesh: &PolyMesh, edges: Vec<(usize, usize)>, o: &RipOpts) -> Result<(PolyMesh, RipStats), String> {
    let offset = o.offset.filter(|d| d.len_sq() > 0.0);
    if o.fill && offset.is_none() {
        return Err("rip: fill=true needs move=(dx,dy,dz): the faces across the gap have no area until one side moves (Blender's Rip Fill moves it with the mouse)".into());
    }
    let adj = mesh.build_adjacency();
    let chosen: Vec<(usize, usize)> =
        edges.iter().map(|&(a, b)| edge_key(a, b)).filter(|k| adj.edge_faces.get(k).is_some_and(|f| f.len() == 2)).collect();
    let Some(&first) = chosen.first() else {
        return Err("rip: no selected edge lies between two faces (open edges are already apart)".into());
    };
    // The moving side: toward the offset, else the side of the first face of the first edge.
    let mid = |e: (usize, usize)| (mesh.verts[e.0] + mesh.verts[e.1]) * 0.5;
    let dir = offset.unwrap_or_else(|| mesh.face_centroid(adj.edge_faces[&first][0]) - mid(first));
    let mut set: HashSet<(usize, usize)> = chosen.iter().copied().collect();
    if o.ends == RipEnds::Blender {
        let mut deg: HashMap<usize, Vec<usize>> = HashMap::default();
        for &(a, b) in &set {
            deg.entry(a).or_default().push(b);
            deg.entry(b).or_default().push(a);
        }
        let mut ends: Vec<(usize, usize)> = deg.iter().filter(|(_, n)| n.len() == 1).map(|(&v, n)| (v, n[0])).collect();
        ends.sort_unstable();
        let mut extra = Vec::new();
        for (v, w) in ends {
            let side = |f: usize| (mesh.face_centroid(f) - mid((v, w))).dot(dir);
            if let Some(e) = rip_extension(mesh, &adj, v, w, &side) {
                if !set.contains(&e) && adj.edge_faces.get(&e).is_some_and(|f| f.len() == 2) {
                    extra.push(e);
                }
            }
        }
        set.extend(extra);
    }
    // Blender splits only the vertices of the edges asked for: an extension's far end stays.
    let asked: HashSet<usize> = chosen.iter().flat_map(|&(a, b)| [a, b]).collect();
    let keep: HashSet<usize> = set.iter().flat_map(|&(a, b)| [a, b]).filter(|v| !asked.contains(v)).collect();
    let mut keys: Vec<(usize, usize)> = set.into_iter().collect();
    keys.sort_unstable();
    let n0 = mesh.verts.len();
    let (before, out, ripped, mut st) = tear(mesh, keys, &keep)?;
    if offset.is_none() {
        return Ok((out, st));
    }
    let d = dir;
    let mut out = out;
    // Each side of each ripped edge: (face, copy of a, copy of b), a and b as in `before`.
    let adj_b = before.build_adjacency();
    let copy_in = |f: usize, v: usize| -> usize {
        let k = before.faces[f].verts.iter().position(|&x| x == v).expect("vertex of the face");
        out.faces[f].verts[k]
    };
    let mut sides: Vec<((usize, usize), usize, usize, usize)> = Vec::new();
    for &e in &ripped {
        for &f in &adj_b.edge_faces[&e] {
            sides.push((e, f, copy_in(f, e.0), copy_in(f, e.1)));
        }
    }
    // Sides of the user's edges joined through shared copies: one group per side of a tear.
    let picked: HashSet<(usize, usize)> = chosen.iter().copied().collect();
    let user: HashSet<(usize, usize)> = ripped.iter().copied().filter(|e| picked.contains(e) || e.0 >= n0 || e.1 >= n0).collect();
    let mut parent: Vec<usize> = (0..sides.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut by_vert: HashMap<usize, usize> = HashMap::default();
    for (i, s) in sides.iter().enumerate() {
        if !user.contains(&s.0) {
            continue;
        }
        for c in [s.2, s.3] {
            match by_vert.get(&c) {
                Some(&j) => {
                    let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                    parent[ri] = rj;
                }
                None => {
                    by_vert.insert(c, i);
                }
            }
        }
    }
    // Tears: the user's edges joined through original vertices; per tear the group facing `d` moves.
    let mut score: HashMap<usize, f64> = HashMap::default();
    for (i, s) in sides.iter().enumerate() {
        if user.contains(&s.0) {
            let r = find(&mut parent, i);
            *score.entry(r).or_default() += (before.face_centroid(s.1) - (before.verts[s.0 .0] + before.verts[s.0 .1]) * 0.5).dot(d);
        }
    }
    // Tears: the user's edges joined through their original vertices.
    let mut vparent: HashMap<usize, usize> = HashMap::default();
    fn vfind(p: &mut HashMap<usize, usize>, x: usize) -> usize {
        let mut r = x;
        while let Some(&q) = p.get(&r) {
            if q == r {
                break;
            }
            r = q;
        }
        p.insert(x, r);
        r
    }
    for &(a, b) in &user {
        vparent.entry(a).or_insert(a);
        vparent.entry(b).or_insert(b);
        let (ra, rb) = (vfind(&mut vparent, a), vfind(&mut vparent, b));
        if ra != rb {
            vparent.insert(ra.max(rb), ra.min(rb));
        }
    }
    let mut best: HashMap<usize, (f64, usize)> = HashMap::default();
    for (i, s) in sides.iter().enumerate() {
        if !user.contains(&s.0) {
            continue;
        }
        let g = find(&mut parent, i);
        let t = vfind(&mut vparent, s.0 .0);
        let sc = score[&g];
        let e = best.entry(t).or_insert((f64::MIN, g));
        if sc > e.0 || (sc == e.0 && g < e.1) {
            *e = (sc, g);
        }
    }
    let movers: HashSet<usize> = best.values().map(|&(_, g)| g).collect();
    let mut moved: HashSet<usize> = HashSet::default();
    for (i, s) in sides.iter().enumerate() {
        if user.contains(&s.0) && movers.contains(&find(&mut parent, i)) {
            moved.insert(s.2);
            moved.insert(s.3);
        }
    }
    for &v in &moved {
        out.verts[v] += d;
    }
    st.moved_verts = moved.len();
    if o.fill {
        // Blender's Rip Fill: a face between the two sides of every ripped edge, a triangle where
        // they share a vertex (the far end of an extension, a joined end).
        for &e in &ripped {
            let ss: Vec<&((usize, usize), usize, usize, usize)> = sides.iter().filter(|s| s.0 == e).collect();
            let [s1, s2] = ss[..] else { continue };
            let fv = &before.faces[s1.1].verts;
            let k = fv.len();
            let fwd = (0..k).any(|i| fv[i] == e.0 && fv[(i + 1) % k] == e.1);
            let ring = if fwd { [s1.3, s1.2, s2.2, s2.3] } else { [s1.2, s1.3, s2.3, s2.2] };
            let mut vs: Vec<usize> = Vec::with_capacity(4);
            for (i, &v) in ring.iter().enumerate() {
                if v != ring[(i + 3) % 4] {
                    vs.push(v);
                }
            }
            if vs.len() < 3 {
                continue;
            }
            let fi = out.add_face(vs, before.faces[s1.1].op_id, Some("rip_fill"));
            out.faces[fi].mat_id = before.faces[s1.1].mat_id;
            st.fill_faces += 1;
        }
    }
    // A fill can close the part again: settle its kind afresh.
    out.surface = mesh.surface;
    let out = settle("rip", out)?;
    st.openings = crate::surface::boundary_loops(&out).len();
    Ok((out, st))
}

/// Tear along `edges` (canonical keys of edges with two faces). Returns the mesh before the tear
/// (with any midpoints added), the torn mesh (same faces, vertex ids replaced), the torn edges of
/// the first, and the counts.
#[expect(clippy::type_complexity, reason = "the before/after pair and the torn edges are one result")]
fn tear(mesh: &PolyMesh, edges: Vec<(usize, usize)>, keep: &HashSet<usize>) -> Result<(PolyMesh, PolyMesh, Vec<(usize, usize)>, RipStats), String> {
    let adj = mesh.build_adjacency();
    let rip_set: HashSet<(usize, usize)> =
        edges.iter().map(|&(a, b)| edge_key(a, b)).filter(|k| adj.edge_faces.get(k).is_some_and(|f| f.len() == 2)).collect();
    if rip_set.is_empty() {
        return Err("rip: no selected edge lies between two faces (open edges are already apart)".into());
    }
    // A ripped edge alone, with both ends inside the part, has no fan to open at either end:
    // it gets a midpoint first, so the tear opens there into a zero-width slit (move the two
    // new midpoints apart to open it, as after Blender's rip).
    let mut deg: HashMap<usize, usize> = HashMap::default();
    for &(a, b) in &rip_set {
        *deg.entry(a).or_default() += 1;
        *deg.entry(b).or_default() += 1;
    }
    let on_rim: HashSet<usize> = adj.edge_faces.iter().filter(|(_, f)| f.len() == 1).flat_map(|(&(a, b), _)| [a, b]).collect();
    let lone: Vec<(usize, usize)> = rip_set
        .iter()
        .copied()
        .filter(|&(a, b)| deg[&a] == 1 && deg[&b] == 1 && !on_rim.contains(&a) && !on_rim.contains(&b))
        .collect();
    if !lone.is_empty() {
        let mut m2 = mesh.clone();
        let mut edges2: Vec<(usize, usize)> = rip_set.iter().copied().filter(|e| !lone.contains(e)).collect();
        for &(a, b) in &lone {
            let mid = m2.add_vert((mesh.verts[a] + mesh.verts[b]) * 0.5);
            for f in &mut m2.faces {
                let n = f.verts.len();
                if let Some(i) = (0..n).find(|&i| {
                    let (x, y) = (f.verts[i], f.verts[(i + 1) % n]);
                    (x == a && y == b) || (x == b && y == a)
                }) {
                    f.verts.insert(i + 1, mid);
                    f.uvs.clear();
                }
            }
            edges2.push(edge_key(a, mid));
            edges2.push(edge_key(mid, b));
        }
        let (before, out, ripped, mut st) = tear(&m2, edges2, keep)?;
        st.ripped_edges -= lone.len();
        st.new_verts += lone.len();
        return Ok((before, out, ripped, st));
    }
    let mut vf: HashMap<usize, Vec<usize>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            vf.entry(v).or_default().push(fi);
        }
    }
    let mut touched: Vec<usize> = rip_set.iter().flat_map(|&(a, b)| [a, b]).collect();
    touched.sort_unstable();
    touched.dedup();
    let mut out = mesh.clone();
    let mut new_verts = 0;
    // Per touched vertex: its faces split into fans joined across edges that are not ripped.
    let mut assign: HashMap<(usize, usize), usize> = HashMap::default();
    for &v in &touched {
        if keep.contains(&v) {
            continue;
        }
        let fs = &vf[&v];
        let idx: HashMap<usize, usize> = fs.iter().enumerate().map(|(i, &f)| (f, i)).collect();
        let mut parent: Vec<usize> = (0..fs.len()).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for &f in fs {
            let fv = &mesh.faces[f].verts;
            let n = fv.len();
            let k = fv.iter().position(|&x| x == v).unwrap_or(0);
            for w in [fv[(k + 1) % n], fv[(k + n - 1) % n]] {
                let key = edge_key(v, w);
                if rip_set.contains(&key) {
                    continue;
                }
                if let Some(other) = adj.edge_faces.get(&key) {
                    for &g in other {
                        if let (Some(&a), Some(&b)) = (idx.get(&f), idx.get(&g)) {
                            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                            if ra != rb {
                                parent[ra] = rb;
                            }
                        }
                    }
                }
            }
        }
        // The first fan keeps the vertex, later fans get copies.
        let mut root_vert: HashMap<usize, usize> = HashMap::default();
        let mut first = true;
        for (i, &f) in fs.iter().enumerate() {
            let r = find(&mut parent, i);
            let t = match root_vert.get(&r) {
                Some(&t) => t,
                None => {
                    let t = if first {
                        first = false;
                        v
                    } else {
                        new_verts += 1;
                        out.add_vert(mesh.verts[v])
                    };
                    root_vert.insert(r, t);
                    t
                }
            };
            assign.insert((f, v), t);
        }
    }
    for (fi, f) in out.faces.iter_mut().enumerate() {
        for x in f.verts.iter_mut() {
            if let Some(&t) = assign.get(&(fi, *x)) {
                *x = t;
            }
        }
    }
    // Every ripped edge must now be open on both sides.
    let adj2 = out.build_adjacency();
    let open = adj2.edge_faces.values().filter(|f| f.len() == 1).count();
    let before_open = adj.edge_faces.values().filter(|f| f.len() == 1).count();
    if open < before_open + 2 * rip_set.len() {
        return Err(
            "rip: a single edge with both ends inside the part cannot open on its own; rip two or more edges in a row, or a row that reaches an open edge"
                .into(),
        );
    }
    let out = settle("rip", out)?;
    let openings = crate::surface::boundary_loops(&out).len();
    let mut ripped: Vec<(usize, usize)> = rip_set.iter().copied().collect();
    ripped.sort_unstable();
    Ok((mesh.clone(), out, ripped, RipStats { ripped_edges: rip_set.len(), new_verts, openings, ..Default::default() }))
}

/// Separate by selection: returns (rest, selected), each with its own kind (closed -> solid).
pub fn separate_faces(mesh: &PolyMesh, sel: &FaceSelector) -> Result<(PolyMesh, PolyMesh), String> {
    let hit: HashSet<usize> = sel.select(mesh).into_iter().collect();
    if hit.is_empty() {
        return Err("separate: the selector matched no faces".into());
    }
    if hit.len() == mesh.faces.len() {
        return Err("separate: every face is selected; nothing would be left of the part".into());
    }
    let mut a = mesh.clone();
    let mut b = mesh.clone();
    let mut k = 0;
    a.faces.retain(|_| {
        k += 1;
        !hit.contains(&(k - 1))
    });
    let mut k = 0;
    b.faces.retain(|_| {
        k += 1;
        hit.contains(&(k - 1))
    });
    for m in [&mut a, &mut b] {
        m.surface = mesh.surface;
        if count_boundary_edges(m) == 0 {
            m.surface = false;
        }
    }
    Ok((settle("separate", a)?, settle("separate", b)?))
}

/// What [`join_parts`] did.
#[derive(Debug, Clone, Default)]
pub struct JoinStats {
    pub parts: usize,
    pub shells: usize,
    /// Faces of different parts cross each other (the shells overlap: use `add` for a union).
    pub overlapping: bool,
}

/// Join parts into one, without a boolean: the faces are appended as they are.
pub fn join_parts(parts: &[&PolyMesh]) -> Result<(PolyMesh, JoinStats), String> {
    if parts.len() < 2 {
        return Err("join: give at least two parts".into());
    }
    let mut out = parts[0].clone();
    for p in &parts[1..] {
        out.append_mesh(p);
    }
    let inv = MeshInvariants::compute(&out);
    let sound = |m: &PolyMesh, inv: &MeshInvariants| if m.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    // A part that is already flawed on its own (a reduced level loaded from a file) is joined as it
    // is: the join did not cause it, and the check of the scene still reports it.
    if !sound(&out, &inv) && parts.iter().all(|p| sound(p, &MeshInvariants::compute(p))) {
        return Err("join: the joined part is not valid (do two parts share vertices?)".into());
    }
    let overlapping = crate::boolean::has_self_intersections(&out)
        && !parts.iter().any(|p| crate::boolean::has_self_intersections(p));
    Ok((out, JoinStats { parts: parts.len(), shells: inv.components, overlapping }))
}
