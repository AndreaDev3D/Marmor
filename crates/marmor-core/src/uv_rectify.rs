//! `uv_rectify`: pieces of cloth as straight rectangles.
//!
//! A sleeve, a trouser leg or a strap that is one grid of quads, cut open along its seams, unfolds
//! into a bent strip; laid out as a rectangle it wastes no texture and its rows of texels run along
//! the weave. Each piece is numbered as a grid from any of its quads, so no quad's skew spreads,
//! as it does from the active quad of `follow_active_quads`. Rows and columns take the mean real
//! length of their edges.

use crate::fmath::Fmath;
use crate::hash::{HashMap, HashSet};
use crate::marks::{self, EdgeMark};
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::uv_lay::{Strip, StripOptions};
use crate::uv_pack::{PackOptions, PackShape};
use crate::uv_unwrap::{pack_islands, PackIslandsOptions, UdimSource};
use std::collections::{BTreeMap, VecDeque};

type Cell = (i64, i64);

/// What `uv_rectify` did.
pub struct Rectified {
    pub pieces: usize,
    pub quads: usize,
    /// With a region: how much more the piece is stretched along u than along v.
    pub stretch: Option<f64>,
    /// The most one edge differs from the mean of its row or column (1: none).
    pub uneven: f64,
}

/// One piece: its faces with the grid place of every corner, and its size along u and v.
struct Piece {
    faces: Vec<(usize, [Cell; 4])>,
    /// Where each column and row starts, from its first number on.
    at: [Vec<f64>; 2],
    first: Cell,
    uneven: f64,
}

/// Lay the pieces of `faces` (all without) out as rectangles, v towards `up`. A piece ends at the
/// marked seams, or in a part without them at the borders of its UV islands. One piece fills
/// `region` when that is given; else the pieces are packed into the unit square at one scale,
/// `margin` apart.
pub fn uv_rectify(mesh: &mut PolyMesh, faces: Option<&[usize]>, region: Option<[[f64; 2]; 2]>, up: Vec3, margin: f64) -> Result<Rectified, String> {
    let mut sel: Vec<usize> = faces.map_or_else(|| (0..mesh.faces.len()).collect(), <[usize]>::to_vec);
    sel.sort_unstable();
    sel.dedup();
    if let Some([a, b]) = region {
        if !(b[0] > a[0] && b[1] > a[1] && [a, b].iter().flatten().all(|x| x.is_finite())) {
            return Err("region= must be ((u0,v0),(u1,v1)) with u1 > u0 and v1 > v0".into());
        }
    }
    let odd: Vec<usize> = sel.iter().copied().filter(|&f| mesh.faces[f].verts.len() != 4).collect();
    if let Some(&f) = odd.first() {
        return Err(format!("{} of the {} faces are no quads (the first{}); give faces= without them, or make them quads", odd.len(), sel.len(), near(mesh, f)));
    }
    let pieces = pieces(mesh, &sel, up)?;
    if region.is_some() && pieces.len() > 1 {
        let of: Vec<String> = pieces.iter().take(4).map(|p| format!("{} quads{}", p.faces.len(), near(mesh, p.faces[0].0))).collect();
        return Err(format!("region= takes one piece, and there are {} ({}{}); choose one with faces=", pieces.len(), of.join(", "), if pieces.len() > 4 { ", ..." } else { "" }));
    }
    let mut stretch = None;
    let mut left = 0.0;
    for p in &pieces {
        let size = [0, 1].map(|k| p.at[k].last().copied().unwrap_or(0.0));
        let (from, scale) = match region {
            Some([a, b]) => {
                let s = [(b[0] - a[0]) / size[0], (b[1] - a[1]) / size[1]];
                stretch = Some(s[0] / s[1]);
                (a, s)
            }
            None => ([left, 0.0], [1.0, 1.0]),
        };
        // Apart, so that the packer sees each piece as an island of its own.
        left += size[0] * 1.5;
        for (f, cells) in &p.faces {
            let place = |c: &Cell| {
                let (x, y) = (p.at[0][(c.0 - p.first.0) as usize], p.at[1][(c.1 - p.first.1) as usize]);
                [(from[0] + x * scale[0]) as f32, (from[1] + y * scale[1]) as f32]
            };
            mesh.faces[*f].uvs = cells.iter().map(place).collect();
        }
    }
    if region.is_none() {
        let opts = PackOptions { margin, rotate: false, shape: PackShape::Aabb, ..PackOptions::default() };
        // Into the unit square, wherever the strip above has put them: a bake keeps no other layout.
        pack_islands(mesh, &opts, Some(&sel), &PackIslandsOptions { udim: UdimSource::Region([0.0; 2], [1.0; 2]), ..Default::default() })?;
    }
    Ok(Rectified { pieces: pieces.len(), quads: sel.len(), stretch, uneven: pieces.iter().map(|p| p.uneven).fold(1.0, |a, b| a.fmax(b)) })
}

/// Lay a strip of a sheet that repeats every `size` along ribbons: pieces of `faces` that are one
/// grid of quads each, a seam on cloth, the tape of a zip, a weld round a pipe. The strip runs along
/// the longer side of the grid and fills the other one, however the ribbon bends. Returns how much
/// the strip was scaled on each piece, as [`crate::uv_lay::lay_strip`] does.
pub fn uv_ribbon(mesh: &mut PolyMesh, faces: &[usize], strip: &Strip, size: f64, o: &StripOptions) -> Result<Vec<f64>, String> {
    if let Some(&f) = faces.iter().find(|&&f| mesh.faces[f].verts.len() != 4) {
        return Err(format!("along=\"grid\" follows quads, and a face{} is none; choose the ribbon with faces=", near(mesh, f)));
    }
    let mut grown = Vec::new();
    for p in pieces(mesh, faces, Vec3::Z)? {
        let size_of = |k: usize| p.at[k].last().copied().unwrap_or(0.0);
        let turn = size_of(1) > size_of(0);
        let wide = size_of(usize::from(!turn)).fmax(1e-300);
        let grow = if o.real && wide <= strip.height { 1.0 } else { wide / strip.height };
        let (dv, mid) = ((strip.v1 - strip.v0) / (strip.height * grow), (strip.v0 + strip.v1) * 0.5);
        for (f, cells) in &p.faces {
            let place = |c: &Cell| {
                let (x, y) = (p.at[0][(c.0 - p.first.0) as usize], p.at[1][(c.1 - p.first.1) as usize]);
                // A quarter turn, not a swap: the picture is not mirrored.
                let (along, across) = if turn { (y, wide - x) } else { (x, y) };
                let side = if o.flip { -1.0 } else { 1.0 };
                [((along / grow + o.offset) / size) as f32, (mid + side * (across - wide * 0.5) * dv) as f32]
            };
            mesh.faces[*f].uvs = cells.iter().map(place).collect();
        }
        grown.push(grow);
    }
    Ok(grown)
}

fn near(mesh: &PolyMesh, f: usize) -> String {
    crate::validity::near(Some(mesh.face_centroid(f)))
}

fn pieces(mesh: &PolyMesh, sel: &[usize], up: Vec3) -> Result<Vec<Piece>, String> {
    let mut cuts: HashSet<(usize, usize)> = marks::edge_marks(mesh, EdgeMark::Seam);
    if cuts.is_empty() {
        cuts.extend(marks::island_border_edges(mesh).into_iter().map(|(a, b)| edge_key(a, b)));
    }
    // The face on each side of an edge, by the direction in which it runs along it.
    let mut beside: HashMap<(usize, usize), (usize, usize)> = HashMap::default();
    for &f in sel {
        let v = &mesh.faces[f].verts;
        for c in 0..4 {
            beside.insert((v[c], v[(c + 1) % 4]), (f, c));
        }
    }
    let mut placed: HashMap<usize, [Cell; 4]> = HashMap::default();
    let mut out = Vec::new();
    for &seed in sel {
        if placed.contains_key(&seed) {
            continue;
        }
        placed.insert(seed, [(0, 0), (1, 0), (1, 1), (0, 1)]);
        let mut list = vec![seed];
        let mut queue = VecDeque::from([seed]);
        while let Some(f) = queue.pop_front() {
            let v = &mesh.faces[f].verts;
            let at = placed[&f];
            for c in 0..4 {
                let (a, b) = (v[c], v[(c + 1) % 4]);
                let Some(&(g, d)) = beside.get(&(b, a)).filter(|_| !cuts.contains(&edge_key(a, b))) else { continue };
                // The neighbour lies to the right of a -> b and runs along it from b to a.
                let (p, q) = (at[c], at[(c + 1) % 4]);
                let right = (q.1 - p.1, p.0 - q.0);
                let mut cells = [(0, 0); 4];
                for (k, cell) in [q, p, (p.0 + right.0, p.1 + right.1), (q.0 + right.0, q.1 + right.1)].into_iter().enumerate() {
                    cells[(d + k) % 4] = cell;
                }
                match placed.get(&g) {
                    None => {
                        placed.insert(g, cells);
                        list.push(g);
                        queue.push_back(g);
                    }
                    Some(have) if *have == cells => {}
                    Some(_) => {
                        let mid = crate::validity::near(Some((mesh.verts[a] + mesh.verts[b]) * 0.5));
                        return Err(format!("the piece{} is no grid that lies flat: it closes on itself, or more or fewer than four quads meet inside it (found{mid}); cut it open with seam()", near(mesh, seed)));
                    }
                }
            }
        }
        let mut taken: HashSet<Cell> = HashSet::default();
        for f in &list {
            let c = placed[f];
            if !taken.insert((c.iter().map(|x| x.0).fold(i64::MAX, Ord::min), c.iter().map(|x| x.1).fold(i64::MAX, Ord::min))) {
                return Err(format!("the piece{} lies on itself when it is flat (a quad{} takes a place that is taken); cut it with seam()", near(mesh, seed), near(mesh, *f)));
            }
        }
        list.sort_unstable();
        out.push(turned(mesh, list.into_iter().map(|f| (f, placed[&f])).collect(), up));
    }
    Ok(out)
}

/// The piece turned by quarter turns until v runs as much towards `up` as it can, and measured.
fn turned(mesh: &PolyMesh, mut faces: Vec<(usize, [Cell; 4])>, up: Vec3) -> Piece {
    // Where the piece runs along u and v on the whole; a sleeve that goes round runs nowhere there.
    // A tie (a piece that lies flat) is broken by the other two axes.
    let up = up.normalized() + Vec3::new(0.01, 0.1, 0.03);
    let mut run = [Vec3::ZERO; 2];
    let mut long = [0.0f64; 2];
    each_edge(mesh, &faces, |k, _, step| {
        run[k] += step;
        long[k] += step.len();
    });
    let along = [0, 1].map(|k| run[k].dot(up) / long[k].fmax(1e-300));
    // v may become u, v, -u or -v.
    let ways = [along[1], along[0], -along[1], -along[0]];
    let turns = (0..4).fold(0, |best, k| if ways[k] > ways[best] + 1e-9 { k } else { best });
    for (_, cells) in &mut faces {
        for c in cells {
            *c = match turns {
                0 => *c,
                1 => (-c.1, c.0),
                2 => (-c.0, -c.1),
                _ => (c.1, -c.0),
            };
        }
    }
    let mut lines: [BTreeMap<i64, Vec<f64>>; 2] = Default::default();
    each_edge(mesh, &faces, |k, n, step| lines[k].entry(n).or_default().push(step.len()));
    let mut uneven = 1.0f64;
    let at = [0, 1].map(|k| {
        let mut to = vec![0.0f64];
        for l in lines[k].values() {
            let mean = (l.iter().sum::<f64>() / l.len() as f64).fmax(1e-12);
            for x in l {
                uneven = uneven.fmax((x / mean).fmax(mean / x.fmax(1e-12)));
            }
            to.push(to[to.len() - 1] + mean);
        }
        to
    });
    let first = [0, 1].map(|k| lines[k].keys().next().copied().unwrap_or(0));
    Piece { faces, at, first: (first[0], first[1]), uneven }
}

/// Calls `f` for each side of each quad: 0 along u or 1 along v, the number of its column or row,
/// and the step it makes in that direction.
fn each_edge(mesh: &PolyMesh, faces: &[(usize, [Cell; 4])], mut f: impl FnMut(usize, i64, Vec3)) {
    for (fi, cells) in faces {
        let v = &mesh.faces[*fi].verts;
        for c in 0..4 {
            let (p, q) = (cells[c], cells[(c + 1) % 4]);
            let step = mesh.verts[v[(c + 1) % 4]] - mesh.verts[v[c]];
            let (k, n, d) = if p.1 == q.1 { (0, p.0.min(q.0), q.0 - p.0) } else { (1, p.1.min(q.1), q.1 - p.1) };
            f(k, n, step * d as f64);
        }
    }
}
