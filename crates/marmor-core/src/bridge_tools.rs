//! Bridge Edge Loops options (Blender: Bridge Edge Loops panel): connect loops `open` / `closed`
//! / `pairs`, twist, number of cuts with interpolation, smoothness and profile, merge with a
//! factor.
//!
//! Two inputs: boundary loops of a surface part ([`bridge_part`]) and paths, Marmor's form of
//! Blender's wire loops ([`bridge_paths`]). Cuts reuse `loop_tools::subdivide_ring_edges`, which
//! follows Blender's `subdivide_edgering` (Blender's bridge calls it the same way).
//!
//! Measured against Blender 5.1 (two 8-vertex circles r 1 at z 0 and 1): twist 0 pairs vertex
//! for vertex; Blender's `twist_offset=t` turns the pairing by `t + 1` steps for `t != 0`
//! (twist 1 = 2 steps, -1 = none), so Marmor's `twist=k` turns it by `k` (Blender `k - 1`).
//! Merge factor 0 puts the merged loop on the first loop, 1 on the second.
//!
//! Loops of different sizes are joined as Blender joins them ([`crate::bridge_zip`]): the
//! smaller loop's vertices repeat, quads split by Beauty, rungs turned by Beautify Fill; cuts then
//! slice each triangle into quads and a corner triangle.
//!
//! Facing (bridges of paths): between closed loops the faces point away from the loops' axis (a
//! tube's outside), each strip on its own in `mode="pairs"`, the chain as a whole otherwise;
//! between open paths they face (direction of the first path) x (towards the second), the rule of
//! every sheet swept from a path. Blender's facing follows its internal loop order there (its
//! closed chain of three circles faces in, its pairs face out). `flip=true` reverses a sheet.

use crate::fmath::Fmath;
use crate::loop_tools::subdivide_ring_edges;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::ring_interp::RingShape;
use crate::hash::{HashMap, HashSet};

/// How several loops are connected (Blender: Connect Loops).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeMode {
    /// A chain: 1-2, 2-3, ... (Blender: Open Loop).
    Open,
    /// A chain closed back to the first loop (Blender: Closed Loop).
    Closed,
    /// 1-2, 3-4, ... (Blender: Loop Pairs).
    Pairs,
}

impl BridgeMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "open" | "single" | "chain" => Ok(Self::Open),
            "closed" | "loop" => Ok(Self::Closed),
            "pairs" => Ok(Self::Pairs),
            o => Err(format!("bridge: mode is \"open\", \"closed\" or \"pairs\" (got \"{o}\")")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BridgeOpts {
    pub cuts: usize,
    pub twist: i64,
    pub shape: RingShape,
    pub merge: bool,
    pub merge_factor: f64,
    pub mode: BridgeMode,
}

impl Default for BridgeOpts {
    fn default() -> Self {
        Self { cuts: 0, twist: 0, shape: RingShape::default(), merge: false, merge_factor: 0.5, mode: BridgeMode::Open }
    }
}

impl BridgeOpts {
    /// Only the options `surface::bridge_loops` had before (2 loops, cuts, straight rings).
    pub fn is_plain(&self) -> bool {
        self.twist == 0 && self.shape.is_linear() && !self.merge && self.mode == BridgeMode::Open
    }

    fn check(&self) -> Result<(), String> {
        if self.cuts > 64 {
            return Err(format!("bridge: cuts must be 0..=64 (got {})", self.cuts));
        }
        if !(0.0..=1.0).contains(&self.merge_factor) {
            return Err(format!("bridge: merge_factor must be 0..1 (got {})", self.merge_factor));
        }
        if self.merge && (self.cuts > 0 || !self.shape.is_linear()) {
            return Err("bridge: merge=true welds the loops into one; cuts and ring shapes do not apply".into());
        }
        Ok(())
    }
}

fn centre(pts: &[Vec3]) -> Vec3 {
    pts.iter().fold(Vec3::ZERO, |s, &p| s + p) * (1.0 / pts.len().max(1) as f64)
}

/// Blender's loop order (`BM_mesh_edgeloops_calc_order`): start at the loop farthest from the
/// mean centre, then always the nearest loop not yet used.
pub fn chain_order(centres: &[Vec3]) -> Vec<usize> {
    let n = centres.len();
    if n == 0 {
        return vec![];
    }
    let mid = centre(centres);
    let mut cur = (0..n).max_by(|&i, &j| (centres[i] - mid).len().total_cmp(&(centres[j] - mid).len())).unwrap_or(0);
    let mut order = vec![cur];
    let mut used = vec![false; n];
    used[cur] = true;
    while order.len() < n {
        let next = (0..n).filter(|&j| !used[j]).min_by(|&i, &j| (centres[i] - centres[cur]).len().total_cmp(&(centres[j] - centres[cur]).len()));
        let Some(next) = next else { break };
        used[next] = true;
        order.push(next);
        cur = next;
    }
    order
}

/// The loop pairs to bridge, as positions in `order`.
pub fn pairs(order: &[usize], mode: BridgeMode) -> Result<Vec<(usize, usize)>, String> {
    let n = order.len();
    if n < 2 {
        return Err(format!("bridge: needs at least two loops (got {n})"));
    }
    Ok(match mode {
        BridgeMode::Open => (0..n - 1).map(|i| (order[i], order[i + 1])).collect(),
        BridgeMode::Closed => {
            if n < 3 {
                return Err("bridge: mode=\"closed\" needs three or more loops (two loops close into one strip already)".into());
            }
            (0..n).map(|i| (order[i], order[(i + 1) % n])).collect()
        }
        BridgeMode::Pairs => {
            if n % 2 != 0 {
                return Err(format!("bridge: mode=\"pairs\" needs an even number of loops (got {n})"));
            }
            (0..n / 2).map(|i| (order[2 * i], order[2 * i + 1])).collect()
        }
    })
}

/// Cumulative arc-length parameter of a loop, 0 at the first vertex, 1 back at it (closed) or at
/// the last vertex (open). Length `n + 1` (closed) or `n`.
fn params(pts: &[Vec3], closed: bool) -> Vec<f64> {
    let n = pts.len();
    let segs = if closed { n } else { n - 1 };
    let mut t = vec![0.0];
    let mut s = 0.0;
    for i in 0..segs {
        s += (pts[(i + 1) % n] - pts[i]).len();
        t.push(s);
    }
    let total = s.fmax(1e-300);
    t.iter().map(|x| x / total).collect()
}

/// Newell normal of a closed loop.
fn newell(pts: &[Vec3]) -> Vec3 {
    let c = centre(pts);
    let mut n = Vec3::ZERO;
    for i in 0..pts.len() {
        n += (pts[i] - c).cross(pts[(i + 1) % pts.len()] - c);
    }
    n
}

/// Order path `b` to run alongside `a`: reversed if needed (only when `may_reverse`), and for
/// closed equal loops started at the best match, then turned `twist` steps.
fn align(a: &[Vec3], b: &[Vec3], closed: bool, may_reverse: bool, twist: i64) -> Result<Vec<usize>, String> {
    let nb = b.len();
    let mut idx: Vec<usize> = (0..nb).collect();
    if !closed {
        if twist != 0 {
            return Err("bridge: twist= turns closed loops; open paths pair end to end".into());
        }
        let keep = (a[0] - b[0]).len() + (a[a.len() - 1] - b[nb - 1]).len();
        let flip = (a[0] - b[nb - 1]).len() + (a[a.len() - 1] - b[0]).len();
        if flip < keep {
            if !may_reverse {
                return Err("bridge: the closing pair of paths runs end to end the wrong way, so the strip would turn inside out (a one-sided surface); bridge these paths open instead".into());
            }
            idx.reverse();
        }
        return Ok(idx);
    }
    let (ca, cb) = (centre(a), centre(b));
    if newell(a).dot(newell(b)) < 0.0 {
        if !may_reverse {
            return Err("bridge: the closing pair of loops runs the opposite way round, so the strip would turn inside out (a one-sided surface); bridge these loops open instead".into());
        }
        idx.reverse();
    }
    // Best start: the smallest summed distance once the centres coincide.
    let ta = params(a, true);
    let pos_b = |k: usize| b[idx[k % nb]] - cb;
    let mut best = (0usize, f64::INFINITY);
    for s in 0..nb {
        let mut d = 0.0;
        if a.len() == nb {
            for (i, &p) in a.iter().enumerate() {
                d += ((p - ca) - pos_b(s + i)).len_sq();
            }
        } else {
            let tb = params(&(0..nb).map(|k| b[idx[(s + k) % nb]]).collect::<Vec<_>>(), true);
            for (i, &p) in a.iter().enumerate() {
                let k = tb.iter().take(nb).enumerate().min_by(|x, y| (x.1 - ta[i]).abs().total_cmp(&(y.1 - ta[i]).abs())).map_or(0, |x| x.0);
                d += ((p - ca) - pos_b(s + k)).len_sq();
            }
        }
        if d < best.1 - 1e-12 {
            best = (s, d);
        }
    }
    let sign = if newell(a).dot(cb - ca) >= 0.0 { 1 } else { -1 };
    let s = (best.0 as i64 + sign * twist).rem_euclid(nb as i64) as usize;
    Ok((0..nb).map(|k| idx[(s + k) % nb]).collect())
}

/// Quads of a strip between rows `a` and `b` (vertex ids, the same count), aligned. Returns the
/// rung edges `(a_i, b_i)`.
fn strip(m: &mut PolyMesh, a: &[usize], b: &[usize], closed: bool, op_id: u32, mat: u16) -> Vec<(usize, usize)> {
    let na = a.len();
    let segs = if closed { na } else { na - 1 };
    for i in 0..segs {
        let j = (i + 1) % na;
        let fi = m.add_face(vec![a[i], a[j], b[j], b[i]], op_id, Some("bridge"));
        m.faces[fi].mat_id = mat;
    }
    (0..na).map(|i| (a[i], b[i])).collect()
}

/// Blender's joining of loops of different sizes ([`crate::bridge_zip::zip`]) added to `m`:
/// `la`, `lb` in the order Blender would hold them, the triangles turned so that `a`'s first edge
/// runs `a[0] -> a[1]` (as [`strip`] makes faces; `forward = false` for the other way). Returns
/// the rung edges `(on a, on b)`.
#[expect(clippy::too_many_arguments, reason = "one strip of a bridge; the loops, their Blender order and the facing are all its input")]
fn zip_strip(
    m: &mut PolyMesh,
    a: &[usize],
    la: &[usize],
    lb: &[usize],
    closed: bool,
    twist: i64,
    winding: crate::bridge_zip::Winding,
    forward: bool,
    op_id: u32,
    mat: u16,
) -> Vec<(usize, usize)> {
    let mut tris = crate::bridge_zip::zip(m, la, lb, closed, twist, winding);
    let runs = |t: &[usize; 3], u: usize, v: usize| (0..3).any(|k| t[k] == u && t[(k + 1) % 3] == v);
    let (u, v) = (a[0], a[1]);
    let along = tris.iter().any(|t| runs(t, u, v));
    if along != forward {
        for t in &mut tris {
            t.swap(1, 2);
        }
    }
    let on_a: HashSet<usize> = a.iter().copied().collect();
    let mut rungs = Vec::new();
    for t in &tris {
        let fi = m.add_face(t.to_vec(), op_id, Some("bridge"));
        m.faces[fi].mat_id = mat;
        for k in 0..3 {
            let (p, q) = (t[k], t[(k + 1) % 3]);
            if on_a.contains(&p) != on_a.contains(&q) {
                rungs.push(if on_a.contains(&p) { (p, q) } else { (q, p) });
            }
        }
    }
    rungs.sort_unstable();
    rungs.dedup();
    rungs
}

/// The order Blender finds a wire loop made of edges `(p0, p1), (p1, p2), ...`
/// (`BM_mesh_edgeloops_find`): closed `p0, p_{n-1}, ..., p1`, open `p_{n-1}, ..., p0`.
fn found_order(l: &[usize], closed: bool) -> Vec<usize> {
    if closed {
        std::iter::once(l[0]).chain(l[1..].iter().rev().copied()).collect()
    } else {
        l.iter().rev().copied().collect()
    }
}

/// How much the faces from `f0` on face away from the axis through the loop centres `ca`, `cb`
/// (area-weighted; along the loops' own normal for loops in one plane around one centre).
fn outward_score(m: &PolyMesh, f0: usize, ca: Vec3, cb: Vec3) -> f64 {
    let axis = cb - ca;
    let mut score = 0.0;
    for f in &m.faces[f0..] {
        let pts: Vec<Vec3> = f.verts.iter().map(|&v| m.verts[v]).collect();
        let n = newell(&pts);
        let g = centre(&pts) - ca;
        let radial = if axis.len() > 1e-12 { g - axis * (g.dot(axis) / axis.len_sq()) } else { g };
        score += n.dot(radial);
    }
    score
}

fn finish(m: &mut PolyMesh) -> Result<(), String> {
    let inv = crate::invariants::MeshInvariants::compute(m);
    if inv.boundary_edges == 0 {
        m.surface = false;
        crate::surface::close_materials(m);
        m.ensure_outward_winding();
    } else {
        crate::surface::mark_surface(m);
    }
    let inv = crate::invariants::MeshInvariants::compute(m);
    let ok = if m.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err(format!(
            "bridge: the result is not a valid {} ({} non-manifold edge(s)); loops that cross, or a twist that folds the strip through itself?",
            if m.surface { "surface" } else { "solid" },
            inv.non_manifold_edges
        ));
    }
    Ok(())
}

fn add_cuts(m: &PolyMesh, rungs: &[(usize, usize)], o: &BridgeOpts, op_id: u32) -> Result<PolyMesh, String> {
    if o.cuts == 0 {
        if !o.shape.is_linear() {
            return Err("bridge: interpolation, smoothness, profile and factor shape the cuts; give cuts= too".into());
        }
        return Ok(m.clone());
    }
    let sel: HashSet<(usize, usize)> = rungs.iter().map(|&(a, b)| crate::mesh::edge_key(a, b)).collect();
    subdivide_ring_edges(m, &sel, o.cuts, o.shape, op_id).map(|(out, _)| out)
}

/// A path (open or closed) for [`bridge_paths`].
pub struct WirePath {
    pub pts: Vec<Vec3>,
    pub closed: bool,
}

/// Outcome of bridging paths: faces, or (merge) one path.
pub enum Bridged {
    Mesh(Box<PolyMesh>),
    Path(Vec<Vec3>, bool),
}

/// Bridge paths (Blender: Bridge Edge Loops on wire loops). The first path is the first loop of
/// the chain only for two paths; with more, Blender's spatial order is used.
pub fn bridge_paths(paths: &[WirePath], o: &BridgeOpts, op_id: u32) -> Result<(Bridged, String), String> {
    o.check()?;
    if paths.len() < 2 {
        return Err("bridge: needs two or more paths".into());
    }
    let closed = paths[0].closed;
    if paths.iter().any(|p| p.closed != closed) {
        return Err("bridge: the paths must all be closed or all open".into());
    }
    for p in paths {
        let min = if p.closed { 3 } else { 2 };
        if p.pts.len() < min {
            return Err(format!("bridge: a{} path needs at least {min} points", if p.closed { " closed" } else { "n open" }));
        }
    }
    let order = if paths.len() == 2 { vec![0, 1] } else { chain_order(&paths.iter().map(|p| centre(&p.pts)).collect::<Vec<_>>()) };
    let pr = pairs(&order, o.mode)?;
    if o.merge {
        if paths.len() != 2 || paths[0].pts.len() != paths[1].pts.len() {
            return Err("bridge: merge=true joins two paths with the same number of points".into());
        }
        let idx = align(&paths[0].pts, &paths[1].pts, closed, true, o.twist)?;
        let pts: Vec<Vec3> = paths[0].pts.iter().zip(&idx).map(|(&p, &k)| p.lerp(paths[1].pts[k], o.merge_factor)).collect();
        return Ok((Bridged::Path(pts, closed), format!("bridge: merged two paths at factor {}", o.merge_factor)));
    }
    let mut m = PolyMesh::new();
    let ids: Vec<Vec<usize>> = paths.iter().map(|p| p.pts.iter().map(|&q| m.add_vert(q)).collect()).collect();
    // Each path's running order, fixed by the first pair that uses it.
    let mut fixed: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut rungs = Vec::new();
    // Closed loops face away from the loops' axis: (first face, faces, outward score) per strip.
    let mut strips: Vec<(usize, usize, f64)> = Vec::new();
    for (k, &(i, j)) in pr.iter().enumerate() {
        let a = fixed.entry(i).or_insert_with(|| ids[i].clone()).clone();
        let pa: Vec<Vec3> = a.iter().map(|&v| m.verts[v]).collect();
        let b: Vec<usize> = if let Some(b) = fixed.get(&j) {
            // The closing pair: both orders are fixed, only the start may move.
            let pb: Vec<Vec3> = b.iter().map(|&v| m.verts[v]).collect();
            let idx = align(&pa, &pb, closed, false, if k == 0 { o.twist } else { 0 })?;
            idx.iter().map(|&x| b[x]).collect()
        } else {
            let pb: Vec<Vec3> = ids[j].iter().map(|&v| m.verts[v]).collect();
            let idx = align(&pa, &pb, closed, true, o.twist)?;
            let b: Vec<usize> = idx.iter().map(|&x| ids[j][x]).collect();
            fixed.insert(j, b.clone());
            b
        };
        let f0 = m.faces.len();
        if a.len() == b.len() {
            rungs.extend(strip(&mut m, &a, &b, closed, op_id, 0));
        } else {
            let (la, lb) = (found_order(&ids[i], closed), found_order(&ids[j], closed));
            rungs.extend(zip_strip(&mut m, &a, &la, &lb, closed, o.twist, &|_, _| None, true, op_id, 0));
        }
        if closed {
            let (ca, cb) = (centre(&paths[i].pts), centre(&paths[j].pts));
            strips.push((f0, m.faces.len() - f0, outward_score(&m, f0, ca, cb)));
        }
    }
    if closed {
        // Pairs are separate pieces, each turned on its own; a chain shares its loops, so it turns
        // as a whole.
        let turn = |m: &mut PolyMesh, f0: usize, n: usize| {
            for f in &mut m.faces[f0..f0 + n] {
                f.verts.reverse();
            }
        };
        if o.mode == BridgeMode::Pairs && pr.len() > 1 {
            for &(f0, n, score) in &strips {
                if score < 0.0 {
                    turn(&mut m, f0, n);
                }
            }
        } else if strips.iter().map(|s| s.2).sum::<f64>() < 0.0 {
            let n = m.faces.len();
            turn(&mut m, 0, n);
        }
    }
    let n_strips = pr.len();
    if crate::invariants::MeshInvariants::compute(&m).boundary_edges > 0 {
        crate::surface::mark_surface(&mut m);
    }
    let mut m = add_cuts(&m, &rungs, o, op_id)?;
    finish(&mut m)?;
    let note = format!(
        "bridge: {} path(s) joined by {n_strips} strip(s) ({} faces){}; {}",
        paths.len(),
        m.faces.len(),
        if o.cuts > 0 { format!(", {} cut(s)", o.cuts) } else { String::new() },
        if m.surface { "an open surface" } else { "a closed solid" }
    );
    Ok((Bridged::Mesh(Box::new(m)), note))
}

/// Bridge boundary loops of a surface part with the options (loop indices as `surface::boundary_loops`
/// numbers them; `None` = all). Parts hold faces only, so a loop in the middle of an open or
/// closed chain would get faces on both sides of edges that already have one: on parts only two
/// loops, or `mode="pairs"`, are accepted.
pub fn bridge_part(mesh: &PolyMesh, loops: Option<&[usize]>, o: &BridgeOpts, op_id: u32) -> Result<(PolyMesh, String), String> {
    o.check()?;
    let all = crate::surface::boundary_loops(mesh);
    let picked: Vec<usize> = match loops {
        Some(l) => l.to_vec(),
        None => (0..all.len()).collect(),
    };
    if let Some(&bad) = picked.iter().find(|&&i| i >= all.len()) {
        return Err(format!("bridge: loop {bad} does not exist; this part has {} boundary loop(s)", all.len()));
    }
    if picked.len() > 2 && o.mode != BridgeMode::Pairs {
        return Err(format!(
            "bridge: {} boundary loops: a loop in the middle of a chain would get a second row of faces on edges that already have one (non-manifold). Use mode=\"pairs\", bridge two loops at a time, or bridge paths (circle(r, fill=\"none\") | bridge(...)) for Blender's wire-loop chains",
            picked.len()
        ));
    }
    let centres: Vec<Vec3> = picked.iter().map(|&i| centre(&all[i].iter().map(|&v| mesh.verts[v]).collect::<Vec<_>>())).collect();
    let order: Vec<usize> = if picked.len() == 2 { vec![0, 1] } else { chain_order(&centres) };
    let pr = pairs(&order, if picked.len() == 2 { BridgeMode::Open } else { o.mode })?;
    // Bridge pair by pair; loops are found again by a vertex they hold.
    let mut m = mesh.clone();
    let mut rungs = Vec::new();
    let mut merged = Vec::new();
    for &(i, j) in &pr {
        let (va, vb) = (all[picked[i]][0], all[picked[j]][0]);
        let cur = crate::surface::boundary_loops(&m);
        let find = |v: usize| cur.iter().position(|l| l.contains(&v));
        let (Some(ia), Some(ib)) = (find(va), find(vb)) else {
            return Err("bridge: a loop was used twice".into());
        };
        let (la, lb): (HashSet<usize>, HashSet<usize>) = (cur[ia].iter().copied().collect(), cur[ib].iter().copied().collect());
        let first_new = m.faces.len();
        m = crate::surface::bridge_loops_twist(&m, None, Some((ia, ib)), 0, o.twist, op_id)?;
        if cur[ia].len() != cur[ib].len() {
            // Unequal loops: Blender's joining in place of the zip, facing as the zip faced.
            let (u, v) = (cur[ia][0], cur[ia][1]);
            let zip_faces = m.faces.split_off(first_new);
            let mat = zip_faces.first().map_or(0, |f| f.mat_id);
            let forward = zip_faces.iter().any(|f| {
                let n = f.verts.len();
                (0..n).any(|k| f.verts[k] == u && f.verts[(k + 1) % n] == v)
            });
            let mut half: HashSet<(usize, usize)> = HashSet::default();
            for f in &m.faces {
                let n = f.verts.len();
                for k in 0..n {
                    half.insert((f.verts[k], f.verts[(k + 1) % n]));
                }
            }
            let winding = |p: usize, q: usize| {
                if half.contains(&(p, q)) {
                    Some(true)
                } else if half.contains(&(q, p)) {
                    Some(false)
                } else {
                    None
                }
            };
            zip_strip(&mut m, &cur[ia], &cur[ia], &cur[ib], true, o.twist, &winding, forward, op_id, mat);
        }
        let mut here = Vec::new();
        for f in &m.faces[first_new..] {
            let n = f.verts.len();
            for k in 0..n {
                let (p, q) = (f.verts[k], f.verts[(k + 1) % n]);
                if la.contains(&p) && lb.contains(&q) {
                    here.push((p, q));
                } else if la.contains(&q) && lb.contains(&p) {
                    here.push((q, p));
                }
            }
        }
        here.sort_unstable();
        here.dedup();
        if o.merge {
            if cur[ia].len() != cur[ib].len() {
                return Err("bridge: merge=true welds two loops with the same number of vertices".into());
            }
            merged.push((first_new, here.clone()));
        }
        rungs.extend(here);
    }
    let n_strips = pr.len();
    let mut out = if o.merge {
        // Collapse every rung to the factor point and drop the strip.
        let mut remap: Vec<usize> = (0..m.verts.len()).collect();
        let mut strip_faces = HashSet::default();
        for (first, rs) in &merged {
            for &(a, b) in rs {
                m.verts[a] = m.verts[a].lerp(m.verts[b], o.merge_factor);
                remap[b] = a;
            }
            for f in *first..*first + rs.len() {
                strip_faces.insert(f);
            }
        }
        let mut r = m.clone();
        r.faces = m
            .faces
            .iter()
            .enumerate()
            .filter(|(fi, _)| !strip_faces.contains(fi))
            .map(|(_, f)| {
                let mut f = f.clone();
                for v in f.verts.iter_mut() {
                    *v = remap[*v];
                }
                f
            })
            .collect();
        r.compact_unused_verts();
        r
    } else {
        add_cuts(&m, &rungs, o, op_id)?
    };
    finish(&mut out)?;
    let note = if o.merge {
        format!("bridge: welded {} loop pair(s) at factor {}; {}", n_strips, o.merge_factor, if out.surface { "an open surface" } else { "a closed solid" })
    } else {
        format!(
            "bridge: {n_strips} strip(s){}{}; {}",
            if o.twist != 0 { format!(", twist {}", o.twist) } else { String::new() },
            if o.cuts > 0 { format!(", {} cut(s)", o.cuts) } else { String::new() },
            if out.surface { "an open surface" } else { "a closed solid" }
        )
    };
    Ok((out, note))
}
