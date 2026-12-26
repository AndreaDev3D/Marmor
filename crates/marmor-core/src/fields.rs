//! Built-in field inputs (Blender Geometry Nodes' mesh topology and measure inputs), computed
//! per element of one attribute domain:
//!
//! | Name | Domains | Blender node |
//! | --- | --- | --- |
//! | `island_index`, `island_count` | all | Mesh Island |
//! | `vertex_count` | point (edge-connected vertices), face (its corners) | Vertex Neighbors / Face Neighbors |
//! | `face_count` | point (faces using it), edge (faces on it), face (faces sharing an edge) | Vertex / Edge / Face Neighbors |
//! | `edge_angle`, `edge_angle_signed` | edge | Edge Angle (radians; 0 unless exactly two faces) |
//! | `edge_length` | edge | Edge Length (`length` of Edge Vertices' positions) |
//! | `v1`, `v2` | edge | Edge Vertices (vertex indices) |
//! | `face_area` | face | Face Area |
//! | `vertex_index`, `face_index`, `index_in_face` | corner | Vertex of Corner, Face of Corner |
//!
//! Edges are in [`crate::attributes::mesh_edges`] order, corners face by face. Islands are
//! numbered in the order of their lowest vertex, as Blender's Mesh Island.
//!
//! [`shortest_paths`] is Blender's Shortest Edge Paths (Dijkstra from the end vertices).

use crate::fmath::Fmath;
use crate::attributes::{self as at, Domain};
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::HashMap;
use std::collections::BinaryHeap;

/// Every built-in field name.
pub const FIELD_NAMES: &[&str] = &[
    "island_index",
    "island_count",
    "vertex_count",
    "face_count",
    "edge_angle",
    "edge_angle_signed",
    "edge_length",
    "v1",
    "v2",
    "face_area",
    "vertex_index",
    "face_index",
    "index_in_face",
];

/// Island of every vertex, numbered by lowest vertex; and the island count.
fn islands(mesh: &PolyMesh) -> (Vec<usize>, usize) {
    let n = mesh.verts.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for f in &mesh.faces {
        for w in f.verts.windows(2) {
            let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    let mut id = vec![usize::MAX; n];
    let mut ids: HashMap<usize, usize> = HashMap::default();
    for (v, slot) in id.iter_mut().enumerate() {
        let r = find(&mut parent, v);
        let next = ids.len();
        *slot = *ids.entry(r).or_insert(next);
    }
    (id, ids.len())
}

/// Newell normal of a face (length = twice the area).
fn newell(mesh: &PolyMesh, f: usize) -> Vec3 {
    let vs = &mesh.faces[f].verts;
    let k = vs.len();
    let mut s = Vec3::ZERO;
    for i in 0..k {
        s += mesh.verts[vs[i]].cross(mesh.verts[vs[(i + 1) % k]]);
    }
    s
}

/// Faces on each undirected edge, with the face whose order runs `a -> b` (a < b) first when there is one.
fn edge_faces(mesh: &PolyMesh) -> HashMap<(usize, usize), Vec<(usize, bool)>> {
    let mut m: HashMap<(usize, usize), Vec<(usize, bool)>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            m.entry(edge_key(a, b)).or_default().push((fi, a < b));
        }
    }
    m
}

/// Values of the field `name` on `domain`, one per element; `None` when the name is not a field
/// of that domain.
pub fn field(mesh: &PolyMesh, domain: Domain, name: &str) -> Option<Vec<f64>> {
    let len = at::domain_len(mesh, domain);
    match (name, domain) {
        ("island_index" | "island_count", _) => {
            let (id, count) = islands(mesh);
            if name == "island_count" {
                return Some(vec![count as f64; len]);
            }
            Some(match domain {
                Domain::Point => id.iter().map(|&i| i as f64).collect(),
                Domain::Edge => at::mesh_edges(mesh).iter().map(|e| id[e.0] as f64).collect(),
                Domain::Face => mesh.faces.iter().map(|f| f.verts.first().map(|&v| id[v] as f64).unwrap_or(0.0)).collect(),
                Domain::Corner => mesh.faces.iter().flat_map(|f| f.verts.iter().map(|&v| id[v] as f64)).collect(),
            })
        }
        ("vertex_count", Domain::Point) => {
            let mut c = vec![0.0; mesh.verts.len()];
            for (a, b) in at::mesh_edges(mesh) {
                c[a] += 1.0;
                c[b] += 1.0;
            }
            Some(c)
        }
        ("vertex_count", Domain::Face) => Some(mesh.faces.iter().map(|f| f.verts.len() as f64).collect()),
        ("face_count", Domain::Point) => {
            let mut c = vec![0.0; mesh.verts.len()];
            for f in &mesh.faces {
                let mut seen: Vec<usize> = f.verts.to_vec();
                seen.sort_unstable();
                seen.dedup();
                for v in seen {
                    c[v] += 1.0;
                }
            }
            Some(c)
        }
        ("face_count", Domain::Edge) => {
            let ef = edge_faces(mesh);
            Some(at::mesh_edges(mesh).iter().map(|e| ef.get(e).map(|v| v.len() as f64).unwrap_or(0.0)).collect())
        }
        ("face_count", Domain::Face) => {
            // Blender's Face Neighbors Face Count: the other faces sharing an edge with the face,
            // each counted once.
            let ef = edge_faces(mesh);
            Some(
                mesh.faces
                    .iter()
                    .enumerate()
                    .map(|(fi, f)| {
                        let k = f.verts.len();
                        let mut nb: Vec<usize> = (0..k)
                            .filter_map(|i| ef.get(&edge_key(f.verts[i], f.verts[(i + 1) % k])))
                            .flat_map(|v| v.iter().map(|x| x.0))
                            .filter(|&g| g != fi)
                            .collect();
                        nb.sort_unstable();
                        nb.dedup();
                        nb.len() as f64
                    })
                    .collect(),
            )
        }
        ("edge_angle" | "edge_angle_signed", Domain::Edge) => {
            let ef = edge_faces(mesh);
            let signed = name == "edge_angle_signed";
            Some(
                at::mesh_edges(mesh)
                    .iter()
                    .map(|&(a, b)| {
                        let Some(fs) = ef.get(&(a, b)).filter(|v| v.len() == 2) else { return 0.0 };
                        // Face 1 runs a -> b.
                        let (f1, f2) = if fs[0].1 { (fs[0].0, fs[1].0) } else { (fs[1].0, fs[0].0) };
                        let (n1, n2) = (newell(mesh, f1).normalized(), newell(mesh, f2).normalized());
                        let ang = n1.dot(n2).clamp(-1.0, 1.0).facos();
                        if !signed {
                            return ang;
                        }
                        // Convex (positive) when the normals turn the way the edge runs.
                        if n1.cross(n2).dot(mesh.verts[b] - mesh.verts[a]) >= 0.0 {
                            ang
                        } else {
                            -ang
                        }
                    })
                    .collect(),
            )
        }
        ("edge_length", Domain::Edge) => Some(at::mesh_edges(mesh).iter().map(|&(a, b)| (mesh.verts[a] - mesh.verts[b]).len()).collect()),
        ("v1" | "v2", Domain::Edge) => Some(at::mesh_edges(mesh).iter().map(|&(a, b)| if name == "v1" { a as f64 } else { b as f64 }).collect()),
        ("face_area", Domain::Face) => Some((0..mesh.faces.len()).map(|f| 0.5 * newell(mesh, f).len()).collect()),
        ("vertex_index", Domain::Corner) => Some(mesh.faces.iter().flat_map(|f| f.verts.iter().map(|&v| v as f64)).collect()),
        ("face_index", Domain::Corner) => Some(mesh.faces.iter().enumerate().flat_map(|(fi, f)| std::iter::repeat_n(fi as f64, f.verts.len())).collect()),
        ("index_in_face", Domain::Corner) => Some(mesh.faces.iter().flat_map(|f| (0..f.verts.len()).map(|i| i as f64)).collect()),
        _ => None,
    }
}

/// Blender's Shortest Edge Paths: from every vertex, the cheapest path along edges to an `ends`
/// vertex, with `cost(a, b)` per edge (Blender's default Edge Cost is 1). Returns the total cost
/// and the next vertex on the path; an end vertex has cost 0 and is its own next vertex, as is a
/// vertex that cannot reach an end (cost 0, Blender's output).
pub fn shortest_paths(mesh: &PolyMesh, ends: &[bool], cost: impl Fn(usize, usize) -> f64) -> (Vec<f64>, Vec<usize>) {
    let n = mesh.verts.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (a, b) in at::mesh_edges(mesh) {
        adj[a].push(b);
        adj[b].push(a);
    }
    #[derive(PartialEq)]
    struct Item(f64, usize);
    impl Eq for Item {}
    impl PartialOrd for Item {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Item {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
        }
    }
    let mut dist = vec![f64::INFINITY; n];
    let mut next: Vec<usize> = (0..n).collect();
    let mut heap = BinaryHeap::new();
    for (v, d) in dist.iter_mut().enumerate() {
        if ends.get(v).copied().unwrap_or(false) {
            *d = 0.0;
            heap.push(Item(0.0, v));
        }
    }
    while let Some(Item(d, v)) = heap.pop() {
        if d > dist[v] {
            continue;
        }
        for &u in &adj[v] {
            let nd = d + cost(u, v).fmax(0.0);
            if nd < dist[u] {
                dist[u] = nd;
                next[u] = v;
                heap.push(Item(nd, u));
            }
        }
    }
    for d in &mut dist {
        if !d.is_finite() {
            *d = 0.0;
        }
    }
    (dist, next)
}
