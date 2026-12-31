//! Laying surfaces on an image: whole faces onto a rectangle of a picture, long faces onto a strip
//! of a trim sheet, large ones onto a texture that tiles at its real size.
//!
//! A selection is first cut into charts: flat stretches (with the bevels around them) seen
//! straight on and upright, and round ones (pipes, tanks, curved roofs) unrolled.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::collections::{BTreeMap, VecDeque};

/// How a selection is cut into charts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wrap {
    /// Flat where broad flat faces make up the surface, unrolled otherwise.
    #[default]
    Auto,
    Flat,
    Round,
}

impl Wrap {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "auto" => Self::Auto,
            "flat" => Self::Flat,
            "round" | "unroll" => Self::Round,
            o => return Err(format!("wrap '{o}' (use \"auto\", \"flat\" or \"round\")")),
        })
    }
}

/// A piece of surface laid out flat: model units, x to the right and y up as seen from outside.
#[derive(Debug, Clone)]
pub struct Chart {
    pub faces: Vec<usize>,
    pub pts: Vec<Vec<[f64; 2]>>,
    pub round: bool,
    /// A surface that closes on itself: from one side of its seam to the other.
    pub closed: Option<[f64; 2]>,
}

impl Chart {
    pub fn bounds(&self) -> [f64; 4] {
        self.pts.iter().flatten().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| [b[0].fmin(p[0]), b[1].fmin(p[1]), b[2].fmax(p[0]), b[3].fmax(p[1])])
    }

    fn rotate(&mut self, sin: f64, cos: f64) {
        for p in self.pts.iter_mut().flatten().chain(&mut self.closed) {
            *p = [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos];
        }
    }

    /// Turn a flat rectangle that lies askew (a brace, a rafter, a tilted plate) by up to 45
    /// degrees, so that its sides run level and upright. Other shapes stay as they are.
    pub fn square(&mut self) {
        if self.round {
            return;
        }
        let area = |q: &[[f64; 2]]| (0..q.len()).map(|i| (q[i], q[(i + 1) % q.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() * 0.5;
        let own: f64 = self.pts.iter().map(|q| area(q)).sum();
        let box_at = |s: f64, c: f64| {
            let b = self.pts.iter().flatten().map(|p| [p[0] * c - p[1] * s, p[0] * s + p[1] * c]).fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| [b[0].fmin(p[0]), b[1].fmin(p[1]), b[2].fmax(p[0]), b[3].fmax(p[1])]);
            (b[2] - b[0]) * (b[3] - b[1])
        };
        // The smallest box round a shape lies along one of its edges: try the longest ones.
        let mut edges: Vec<[f64; 2]> = self.pts.iter().flat_map(|q| (0..q.len()).map(move |i| { let (a, b) = (q[i], q[(i + 1) % q.len()]); [b[0] - a[0], b[1] - a[1]] })).collect();
        edges.sort_by(|a, b| b[0].fhypot(b[1]).total_cmp(&a[0].fhypot(a[1])));
        edges.truncate(24);
        let now = box_at(0.0, 1.0);
        let mut best = (now, 0.0, 1.0);
        for e in edges {
            let l = e[0].fhypot(e[1]);
            if l <= 0.0 {
                continue;
            }
            // Turn the edge onto the nearest axis.
            let (mut x, mut y) = (e[0] / l, e[1] / l);
            if y.abs() > x.abs() {
                (x, y) = (y, -x);
            }
            if x < 0.0 {
                (x, y) = (-x, -y);
            }
            let a = box_at(-y, x);
            if a < best.0 * (1.0 - 1e-6) {
                best = (a, -y, x);
            }
        }
        if best.0 < now * 0.97 && own > best.0 * 0.9 {
            self.rotate(best.1, best.2);
        }
    }

    /// Turn a tube's layout so that the way round it runs level or upright: the picture follows
    /// a slanting pipe.
    fn straighten(&mut self) {
        let Some(d) = self.closed else { return };
        let l = d[0].fhypot(d[1]);
        if l <= 0.0 || d[0].abs().fmin(d[1].abs()) < l * 1e-9 {
            return;
        }
        let (x, y) = (d[0] / l, d[1] / l);
        let (s, c) = if x.abs() >= y.abs() { (-y * x.signum(), x.abs()) } else { (x * y.signum(), y.abs()) };
        self.rotate(s, c);
        self.closed = self.closed.map(|d| if x.abs() >= y.abs() { [d[0], 0.0] } else { [0.0, d[1]] });
    }

    /// Turn by quarter turns, counter-clockwise.
    pub fn turn(&mut self, quarters: i32) {
        for p in self.pts.iter_mut().flatten().chain(&mut self.closed) {
            *p = match quarters.rem_euclid(4) {
                1 => [-p[1], p[0]],
                2 => [-p[0], -p[1]],
                3 => [p[1], -p[0]],
                _ => *p,
            };
        }
    }
}

/// Right and up directions on a surface with normal `n`, as a person looking at it sees them.
/// Floors and roofs are read from above with +Y up, like the top view.
pub fn upright(n: Vec3, up: Option<Vec3>) -> (Vec3, Vec3) {
    let mut u = up.map_or(Vec3::Z, |v| v.normalized());
    if n.dot(u).abs() > 0.95 {
        u = if n.y.abs() > 0.9 { Vec3::Z } else { Vec3::Y };
    }
    let u = (u - n * n.dot(u)).normalized();
    (u.cross(n).normalized(), u)
}

/// Faces that turn less than this from a flat stretch belong to it. Less than one side of a finely
/// divided cylinder turns, or several sides would pass for a wall.
const FLAT_DEG: f64 = 1.0;
/// Surfaces this close in direction look the same way.
const FACING_DEG: f64 = 8.0;
/// Bevels follow the flat stretch beside them up to this angle.
const BEVEL_DEG: f64 = 50.0;

fn cos_deg(d: f64) -> f64 {
    d.to_radians().fcos()
}

struct Links {
    /// Per face: neighbour and the shared edge's corners `(a, b)` in this face and in the neighbour.
    near: Vec<Vec<(usize, [usize; 4])>>,
}

impl Links {
    fn new(mesh: &PolyMesh, inside: &[bool]) -> Self {
        let mut near = vec![Vec::new(); mesh.faces.len()];
        for (_, f, g, [af, bf, ag, bg]) in crate::marks::edge_face_pairs(mesh) {
            if inside[f] && inside[g] {
                near[f].push((g, [af, bf, ag, bg]));
                near[g].push((f, [ag, bg, af, bf]));
            }
        }
        near.iter_mut().for_each(|n| n.sort_unstable());
        Self { near }
    }

    /// Faces reached from `seed` through `open` neighbours that `ok(from, to)` accepts, in order.
    fn grow(&self, seed: usize, open: &mut [bool], ok: impl Fn(usize, usize) -> bool) -> Vec<usize> {
        let mut out = vec![seed];
        open[seed] = false;
        let mut at = 0;
        while at < out.len() {
            let f = out[at];
            at += 1;
            for &(g, _) in &self.near[f] {
                if open[g] && ok(f, g) {
                    open[g] = false;
                    out.push(g);
                }
            }
        }
        out
    }
}

/// Cut `faces` into charts. `smooth_deg`: edges bent more than this always separate charts.
pub fn charts(mesh: &PolyMesh, faces: &[usize], wrap: Wrap, smooth_deg: f64, up: Option<Vec3>) -> Vec<Chart> {
    let n: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
    let mut inside = vec![false; mesh.faces.len()];
    faces.iter().for_each(|&f| inside[f] = true);
    let links = Links::new(mesh, &inside);
    let area: Vec<f64> = (0..mesh.faces.len()).map(|f| if inside[f] { mesh.face_area(f) } else { 0.0 }).collect();
    let mut by_size: Vec<usize> = (0..mesh.faces.len()).filter(|&f| inside[f]).collect();
    by_size.sort_by(|&a, &b| area[b].total_cmp(&area[a]).then(a.cmp(&b)));
    let (flat, smooth) = (cos_deg(FLAT_DEG), cos_deg(smooth_deg));

    // Flat stretches, largest faces first.
    let mut open = inside.clone();
    let mut region = vec![usize::MAX; mesh.faces.len()];
    let mut regions: Vec<Vec<usize>> = Vec::new();
    for &s in &by_size {
        if open[s] {
            let r = links.grow(s, &mut open, |f, g| n[g].dot(n[s]) >= flat && n[f].dot(n[g]) >= flat);
            r.iter().for_each(|&f| region[f] = regions.len());
            regions.push(r);
        }
    }
    let size: Vec<f64> = regions.iter().map(|r| r.iter().map(|&f| area[f]).sum()).collect();

    // Surfaces without a sharp edge inside.
    let mut open = inside;
    let mut out = Vec::new();
    for &s in &by_size {
        if !open[s] {
            continue;
        }
        let whole = links.grow(s, &mut open, |f, g| n[f].dot(n[g]) >= smooth);
        let mut own: Vec<usize> = whole.iter().map(|&f| region[f]).collect();
        own.sort_unstable();
        own.dedup();
        if own.len() == 1 {
            out.push(flat_chart(mesh, whole, &n, &area, up));
            continue;
        }
        // Broad: at least three times as large as what surrounds it, as a wall is beside its bevels.
        let same: crate::hash::HashSet<usize> = own.iter().copied().collect();
        let broad = |r: usize| {
            let mut near: Vec<usize> = regions[r].iter().flat_map(|&f| &links.near[f]).map(|x| region[x.0]).filter(|q| *q != r && same.contains(q)).collect();
            near.sort_unstable();
            near.dedup();
            near.is_empty() || size[r] >= 3.0 * near.iter().map(|&q| size[q]).sum::<f64>() / near.len() as f64
        };
        let wide: Vec<usize> = match wrap {
            Wrap::Round => Vec::new(),
            Wrap::Flat => { let top = own.iter().map(|&r| size[r]).fold(0.0, f64::fmax); own.iter().copied().filter(|&r| broad(r) || size[r] > 0.3 * top).collect() }
            Wrap::Auto => own.iter().copied().filter(|&r| broad(r)).collect(),
        };
        if wide.is_empty() {
            unroll(mesh, whole, &links, &n, up, &mut out);
            continue;
        }
        // Every bevel goes with the flat stretch it turns least from.
        let mut home: BTreeMap<usize, usize> = BTreeMap::new();
        let mut queue: VecDeque<usize> = VecDeque::new();
        for &r in &wide {
            for &f in &regions[r] {
                home.insert(f, r);
                queue.push_back(f);
            }
        }
        let limit = cos_deg(if wrap == Wrap::Flat { 80.0 } else { BEVEL_DEG });
        let lead = |r: usize| n[regions[r][0]];
        while let Some(f) = queue.pop_front() {
            let r = home[&f];
            for &(g, _) in &links.near[f] {
                let fits = n[g].dot(lead(r));
                if region[g] == region[f] && home.contains_key(&g) || n[f].dot(n[g]) < smooth || fits < limit || wide.contains(&region[g]) {
                    continue;
                }
                if home.get(&g).is_none_or(|&q| fits > n[g].dot(lead(q)) + 1e-9) {
                    home.insert(g, r);
                    queue.push_back(g);
                }
            }
        }
        for &r in &wide {
            let list: Vec<usize> = home.iter().filter(|(_, q)| **q == r).map(|(f, _)| *f).collect();
            out.push(flat_chart_facing(mesh, list, lead(r), up));
        }
        let mut rest = vec![false; mesh.faces.len()];
        whole.iter().filter(|f| !home.contains_key(f)).for_each(|&f| rest[f] = true);
        for &f in &whole {
            if rest[f] {
                let part = links.grow(f, &mut rest, |a, b| n[a].dot(n[b]) >= smooth);
                unroll(mesh, part, &links, &n, up, &mut out);
            }
        }
    }
    out
}

fn flat_chart(mesh: &PolyMesh, faces: Vec<usize>, n: &[Vec3], area: &[f64], up: Option<Vec3>) -> Chart {
    let mean = faces.iter().fold(Vec3::ZERO, |s, &f| s + n[f] * area[f]).normalized();
    let mean = if mean.len_sq() > 0.5 { mean } else { n[faces[0]] };
    flat_chart_facing(mesh, faces, mean, up)
}

/// `faces` seen along `n`, placed by their position in the model so that neighbours line up.
fn flat_chart_facing(mesh: &PolyMesh, mut faces: Vec<usize>, n: Vec3, up: Option<Vec3>) -> Chart {
    faces.sort_unstable();
    let (r, u) = upright(n, up);
    let pts = faces.iter().map(|&f| mesh.faces[f].verts.iter().map(|&v| [mesh.verts[v].dot(r), mesh.verts[v].dot(u)]).collect()).collect();
    Chart { faces, pts, round: false, closed: None }
}

/// Unroll a bent surface into the plane, the seam at the back or underneath. What cannot be
/// unrolled (a dome, a bent hose) is laid out as a grid of quads or unwrapped.
fn unroll(mesh: &PolyMesh, faces: Vec<usize>, links: &Links, n: &[Vec3], up: Option<Vec3>, out: &mut Vec<Chart>) {
    let front = Vec3::new(0.0, -0.6, 0.8);
    let seed = faces.iter().copied().fold(faces[0], |b, f| if n[f].dot(front) > n[b].dot(front) + 1e-9 { f } else { b });
    let (r, u) = upright(n[seed], up);
    let mut at: BTreeMap<usize, Vec<[f64; 2]>> = BTreeMap::new();
    at.insert(seed, mesh.faces[seed].verts.iter().map(|&v| [mesh.verts[v].dot(r), mesh.verts[v].dot(u)]).collect());
    let own: crate::hash::HashSet<usize> = faces.iter().copied().collect();
    let mut queue = VecDeque::from([seed]);
    while let Some(f) = queue.pop_front() {
        for &(g, [af, bf, ag, _]) in &links.near[f] {
            if !own.contains(&g) || at.contains_key(&g) {
                continue;
            }
            // Hinge the neighbour about the shared edge until it lies in the plane.
            let (ua, ub) = (at[&f][af], at[&f][bf]);
            let d = [ub[0] - ua[0], ub[1] - ua[1]];
            let len = d[0].fhypot(d[1]).fmax(1e-300);
            let e2 = [d[0] / len, d[1] / len];
            let a = mesh.verts[mesh.faces[g].verts[ag]];
            let e = (mesh.verts[mesh.faces[f].verts[bf]] - a).normalized();
            let side = n[g].cross(e);
            let flat = mesh.faces[g].verts.iter().map(|&v| { let q = mesh.verts[v] - a; let (x, y) = (q.dot(e), q.dot(side)); [ua[0] + e2[0] * x - e2[1] * y, ua[1] + e2[1] * x + e2[0] * y] }).collect();
            at.insert(g, flat);
            queue.push_back(g);
        }
    }
    // Only the seam may come apart.
    let size = mesh.aabb().size().len();
    let (mut torn, mut all) = (0usize, 0usize);
    // The step across the seam, while it is the same everywhere (a tube, not a cone).
    let mut seam: Option<[f64; 2]> = Some([0.0; 2]);
    for &f in &faces {
        for &(g, [af, bf, ag, bg]) in links.near[f].iter().filter(|x| x.0 > f) {
            if let (Some(p), Some(q)) = (at.get(&f), at.get(&g)) {
                all += 1;
                let off = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).fhypot(a[1] - b[1]) > size * 1e-4;
                if off(p[af], q[ag]) || off(p[bf], q[bg]) {
                    torn += 1;
                    let step = [[p[af], q[ag]], [p[bf], q[bg]]].map(|[a, b]| if (b[0] - a[0]) + (b[1] - a[1]) < 0.0 { [a[0] - b[0], a[1] - b[1]] } else { [b[0] - a[0], b[1] - a[1]] });
                    for s in step {
                        seam = seam.filter(|o| *o == [0.0; 2] || !off([o[0], o[1]], s)).map(|_| s);
                    }
                }
            }
        }
    }
    let quads = faces.iter().filter(|&&f| mesh.faces[f].verts.len() == 4).count();
    // A cone hinges flat as a fan, which bends a picture: round its axis it stays straight.
    if torn > 0 && (seam.is_none() || torn * 6 > all.max(6)) {
        if let Some(c) = around(mesh, &faces, n, up) {
            out.push(c);
            return;
        }
    }
    if torn * 6 > all.max(6) {
        let mut w = mesh.clone();
        w.marks = Default::default();
        let grid = quads * 10 >= faces.len() * 9;
        if grid {
            // The rows follow the first quad: a true rectangle, or a mitred one would twist them all.
            let q = &at[&seed];
            let d = |i: usize, j: usize| [q[j][0] - q[i][0], q[j][1] - q[i][1]];
            if q.len() == 4 {
                let (a, b) = (d(0, 1), d(3, 2));
                let l = |v: [f64; 2]| v[0].fhypot(v[1]);
                let (wide, high) = ((l(a) + l(b)) * 0.5, (l(d(1, 2)) + l(d(0, 3))) * 0.5);
                let (x, y) = (a[0] + b[0], a[1] + b[1]);
                let n = x.fhypot(y).fmax(1e-300);
                let (x, y) = (x / n, y / n);
                let o = q[0];
                w.faces[seed].uvs = [[0.0, 0.0], [wide, 0.0], [wide, high], [0.0, high]].iter().map(|p| [(o[0] + p[0] * x - p[1] * y) as f32, (o[1] + p[0] * y + p[1] * x) as f32]).collect();
            } else {
                w.faces[seed].uvs = q.iter().map(|p| [p[0] as f32, p[1] as f32]).collect();
            }
        }
        let done = if grid {
            crate::uv_project::follow_active_quads(&mut w, seed, crate::uv_project::FollowMode::LengthAverage, Some(faces.clone())).is_ok()
        } else {
            crate::uv_unwrap::unwrap_islands(&mut w, &crate::uv_unwrap::UnwrapOptions { faces: Some(faces.clone()), ..Default::default() }).is_ok()
        };
        if done && faces.iter().all(|&f| w.faces[f].uvs.len() == w.faces[f].verts.len()) {
            islands_of(&w, &faces, links, up, n, grid, out);
            return;
        }
    }
    let mut faces = faces;
    faces.sort_unstable();
    let pts = faces.iter().map(|f| at.get(f).cloned().unwrap_or_else(|| flat_chart_facing(mesh, vec![*f], n[*f], up).pts.remove(0))).collect();
    let mut c = Chart { faces, pts, round: true, closed: seam.filter(|_| torn > 0) };
    center(&mut c, n, front, n[seed], r, u);
    c.straighten();
    out.push(c);
}

/// Move the faces of an unrolled tube to the other side of its seam where needed, so that the
/// seam lies opposite the point a viewer in front looks at.
fn center(c: &mut Chart, n: &[Vec3], front: Vec3, seed: Vec3, r: Vec3, u: Vec3) {
    let Some(d) = c.closed else { return };
    let all = d[0].fhypot(d[1]);
    if all <= 0.0 {
        return;
    }
    let e = [d[0] / all, d[1] / all];
    let way = r * e[0] + u * e[1];
    let axis = seed.cross(way).normalized();
    let ahead = (front - axis * axis.dot(front)).normalized();
    let side = (way - ahead * ahead.dot(way)).normalized();
    if ahead.len_sq() < 0.5 || side.len_sq() < 0.5 {
        return;
    }
    // Per face: how far its normal turns from the viewer, and where it lies round the tube.
    let at: Vec<(f64, f64)> = c.faces.iter().zip(&c.pts).map(|(&f, q)| (n[f].dot(side).fatan2(n[f].dot(ahead)), q.iter().map(|p| p[0] * e[0] + p[1] * e[1]).sum::<f64>() / q.len().max(1) as f64)).collect();
    let left = at.iter().filter(|a| a.0 <= 0.0).fold(None, |b: Option<(f64, f64)>, a| if b.is_none_or(|b| a.0 > b.0 + 1e-9) { Some(*a) } else { b });
    let right = at.iter().filter(|a| a.0 >= 0.0).fold(None, |b: Option<(f64, f64)>, a| if b.is_none_or(|b| a.0 < b.0 - 1e-9) { Some(*a) } else { b });
    let (Some(a), Some(b)) = (left, right) else { return };
    // The seam may run between the two.
    let across = b.1 - a.1 - all * ((b.1 - a.1) / all).round();
    let mid = a.1 + if b.0 - a.0 > 1e-9 { across * (-a.0 / (b.0 - a.0)) } else { 0.0 };
    for (q, a) in c.pts.iter_mut().zip(&at) {
        let k = ((a.1 - mid) / all + 0.5 - 1e-6).floor();
        q.iter_mut().for_each(|p| *p = [p[0] - d[0] * k, p[1] - d[1] * k]);
    }
}

/// Unroll a tank, a bottle or a bevelled tube about its axis. `None` when the surface is not round
/// or would be stretched too much (a dome).
fn around(mesh: &PolyMesh, faces: &[usize], n: &[Vec3], up: Option<Vec3>) -> Option<Chart> {
    let area: Vec<f64> = faces.iter().map(|&f| mesh.face_area(f)).collect();
    let total: f64 = area.iter().sum();
    // The axis is the direction the normals have least of: iterate on (1 - N).
    let mut m = [[0.0; 3]; 3];
    for (&f, a) in faces.iter().zip(&area) {
        let v = [n[f].x, n[f].y, n[f].z];
        (0..9).for_each(|i| m[i / 3][i % 3] += v[i / 3] * v[i % 3] * a / total);
    }
    let apply = |v: Vec3| Vec3::new(m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z, m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z, m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z);
    let axis = [Vec3::X, Vec3::Y, Vec3::Z]
        .map(|s| (0..64).fold(s, |v, _| (v - apply(v)).normalized()))
        .into_iter()
        .map(|a| (a.dot(apply(a)), a))
        .fold((f64::INFINITY, Vec3::Z), |b, c| if c.0 < b.0 - 1e-9 { c } else { b });
    if axis.0 > 0.15 {
        return None;
    }
    let axis = axis.1;
    // Its place: the circle through the points as seen along the axis.
    let e1 = if axis.x.abs() < 0.8 { Vec3::X } else { Vec3::Y };
    let e1 = (e1 - axis * axis.dot(e1)).normalized();
    let e2 = axis.cross(e1);
    let mut used: Vec<usize> = faces.iter().flat_map(|&f| mesh.faces[f].verts.iter().copied()).collect();
    used.sort_unstable();
    used.dedup();
    let mid = used.iter().fold(Vec3::ZERO, |s, &v| s + mesh.verts[v]) * (1.0 / used.len() as f64);
    let flat = |v: usize| { let d = mesh.verts[v] - mid; [d.dot(e1), d.dot(e2)] };
    let (mut a, mut b) = ([[0.0; 2]; 2], [0.0; 2]);
    let mean = used.iter().map(|&v| flat(v)).map(|p| p[0] * p[0] + p[1] * p[1]).sum::<f64>() / used.len() as f64;
    for p in used.iter().map(|&v| flat(v)) {
        let q = p[0] * p[0] + p[1] * p[1] - mean;
        for i in 0..2 {
            b[i] += p[i] * q * 0.5;
            (0..2).for_each(|j| a[i][j] += p[i] * p[j]);
        }
    }
    let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
    if det.abs() < 1e-12 * a[0][0].fmax(a[1][1]).fmax(1e-300) * a[0][0].fmax(a[1][1]) {
        return None;
    }
    let c = [(b[0] * a[1][1] - b[1] * a[0][1]) / det, (b[1] * a[0][0] - b[0] * a[1][0]) / det];
    let center = mid + e1 * c[0] + e2 * c[1];
    // What a viewer in front sees: the seam goes to the far side.
    let front = Vec3::new(0.0, -0.6, 0.8);
    let f0 = front - axis * axis.dot(front);
    let f0 = if f0.len_sq() > 1e-6 { f0.normalized() } else { e1 };
    let (r, u) = upright(f0, up);
    let level = axis.dot(r).abs() > axis.dot(u).abs();
    let axis = if axis.dot(if level { r } else { u }) < 0.0 { -axis } else { axis };
    let side = if level { u } else { r };
    let side = (side - axis * axis.dot(side)).normalized();
    let polar = |p: Vec3| { let d = p - center; let (x, y) = (d.dot(f0), d.dot(side)); (y.fatan2(x), x.fhypot(y), p.dot(axis)) };
    let radius = faces.iter().zip(&area).map(|(&f, a)| polar(mesh.face_centroid(f)).1 * a).sum::<f64>() / total;
    // Height along the surface: a rim rolled inwards goes on beyond the end, a cone keeps its slant.
    let half = { let (lo, hi) = used.iter().map(|&v| polar(mesh.verts[v]).2).fold((f64::INFINITY, f64::NEG_INFINITY), |r, h| (r.0.fmin(h), r.1.fmax(h))); (lo + hi) * 0.5 };
    let widest = used.iter().map(|&v| polar(mesh.verts[v]).1).fold(0.0, f64::fmax);
    let mut faces = faces.to_vec();
    faces.sort_unstable();
    let mut rises: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    for &f in &faces {
        let v = &mesh.faces[f].verts;
        for i in 0..v.len() {
            let (a, b) = (v[i], v[(i + 1) % v.len()]);
            let ((_, r0, h0), (_, r1, h1)) = (polar(mesh.verts[a]), polar(mesh.verts[b]));
            let (dh, dr) = (h1 - h0, r1 - r0);
            let up = if dh.abs() > widest * 1e-6 { dh.signum() } else { -dr.signum() * if h0 < half { -1.0 } else { 1.0 } };
            let d = dh.fhypot(dr) * up;
            rises.entry(a).or_default().push((b, d));
            rises.entry(b).or_default().push((a, -d));
        }
    }
    let mut along: BTreeMap<usize, f64> = BTreeMap::new();
    for &s in rises.keys() {
        if along.contains_key(&s) {
            continue;
        }
        along.insert(s, polar(mesh.verts[s]).2);
        let mut queue = VecDeque::from([s]);
        while let Some(a) = queue.pop_front() {
            for &(b, d) in &rises[&a] {
                if !along.contains_key(&b) {
                    along.insert(b, along[&a] + d);
                    queue.push_back(b);
                }
            }
        }
    }
    let (mut stretched, mut turns) = (0.0, Vec::new());
    let mut pts = Vec::with_capacity(faces.len());
    for &f in &faces {
        let t0 = polar(mesh.face_centroid(f)).0;
        let q: Vec<[f64; 2]> = mesh.faces[f].verts.iter().map(|&v| {
            let (t, r, _) = polar(mesh.verts[v]);
            let t = if r < widest * 1e-6 { t0 } else { t0 + (t - t0) - std::f64::consts::TAU * ((t - t0) / std::f64::consts::TAU).round() };
            let h = along[&v];
            turns.push(t);
            if level { [h, t * radius] } else { [t * radius, h] }
        }).collect();
        let twice: f64 = (0..q.len()).map(|i| (q[i], q[(i + 1) % q.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
        let a = mesh.face_area(f);
        stretched += a * (twice.abs() * 0.5 / a.fmax(1e-300)).clamp(0.05, 20.0).fln().abs();
        pts.push(q);
    }
    if stretched / total > 0.35 {
        return None;
    }
    turns.sort_by(f64::total_cmp);
    let gap = turns.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::fmax);
    let closed = turns.last().zip(turns.first()).is_some_and(|(b, a)| b - a > std::f64::consts::TAU * 0.99) && gap < 1.6;
    let all = std::f64::consts::TAU * radius;
    Some(Chart { faces, pts, round: true, closed: closed.then_some(if level { [0.0, all] } else { [all, 0.0] }) })
}

/// The UV islands of `w` as charts at their true size, turned so that up is up. `grid`: rows of
/// quads (a bent hose), which stay level or upright, so that the picture follows them.
fn islands_of(w: &PolyMesh, faces: &[usize], links: &Links, up: Option<Vec3>, n: &[Vec3], grid: bool, out: &mut Vec<Chart>) {
    let mut open = vec![false; w.faces.len()];
    faces.iter().for_each(|&f| open[f] = true);
    let uv = |f: usize, c: usize| w.faces[f].uvs[c];
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
    for &s in faces {
        if !open[s] {
            continue;
        }
        let mut isl = links.grow(s, &mut open, |f, g| links.near[f].iter().any(|(h, c)| *h == g && near(uv(f, c[0]), uv(g, c[2])) && near(uv(f, c[1]), uv(g, c[3]))));
        isl.sort_unstable();
        let mut pts: Vec<Vec<[f64; 2]>> = isl.iter().map(|&f| w.faces[f].uvs.iter().map(|p| [p[0] as f64, p[1] as f64]).collect()).collect();
        let twice = |q: &[[f64; 2]]| (0..q.len()).map(|i| (q[i], q[(i + 1) % q.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>();
        let (a2, a3) = (pts.iter().map(|q| twice(q).abs() * 0.5).sum::<f64>(), isl.iter().map(|&f| w.face_area(f)).sum::<f64>());
        let k = (a3 / a2.fmax(1e-300)).sqrt();
        // Slope of "up" over the layout, summed by area.
        let mut g = [0.0; 2];
        for (&f, q) in isl.iter().zip(&pts) {
            let (_, u) = upright(n[f], up);
            let v = &w.faces[f].verts;
            for i in 1..v.len() - 1 {
                let (h1, h2) = ((w.verts[v[i]] - w.verts[v[0]]).dot(u), (w.verts[v[i + 1]] - w.verts[v[0]]).dot(u));
                let (p1, p2) = ([q[i][0] - q[0][0], q[i][1] - q[0][1]], [q[i + 1][0] - q[0][0], q[i + 1][1] - q[0][1]]);
                // Gradient times twice the area.
                g[0] += h1 * p2[1] - h2 * p1[1];
                g[1] += h2 * p1[0] - h1 * p2[0];
            }
        }
        let len = g[0].fhypot(g[1]);
        let (mut s, mut c) = if len > 1e-12 { (g[0] / len, g[1] / len) } else { (0.0, 1.0) };
        if grid {
            // The rows' own direction, whichever of the four quarter turns: by the angle times four.
            let (mut x4, mut y4) = (0.0, 0.0);
            for q in &pts {
                for i in 0..q.len() {
                    let (a, b) = (q[i], q[(i + 1) % q.len()]);
                    let (x, y) = (b[0] - a[0], b[1] - a[1]);
                    let t = 4.0 * y.fatan2(x);
                    x4 += x.fhypot(y) * t.fcos();
                    y4 += x.fhypot(y) * t.fsin();
                }
            }
            let rows = y4.fatan2(x4) / 4.0;
            let quarter = std::f64::consts::FRAC_PI_2;
            let t = s.fatan2(c);
            (s, c) = (((t + rows) / quarter).round() * quarter - rows).fsin_cos();
        }
        for p in pts.iter_mut().flatten() {
            *p = [(p[0] * c - p[1] * s) * k, (p[0] * s + p[1] * c) * k];
        }
        // The step across its seam, when it is the same all along.
        let place: BTreeMap<usize, usize> = isl.iter().enumerate().map(|(i, &f)| (f, i)).collect();
        let size = w.aabb().size().len();
        let mut seam: Option<Option<[f64; 2]>> = None;
        for (&f, &i) in place.iter().filter(|_| grid) {
            for (g, e) in links.near[f].iter().filter(|x| x.0 > f) {
                let Some(&j) = place.get(g) else { continue };
                for (a, b) in [(pts[i][e[0]], pts[j][e[2]]), (pts[i][e[1]], pts[j][e[3]])] {
                    let d = [b[0] - a[0], b[1] - a[1]];
                    if d[0].fhypot(d[1]) > size * 1e-3 {
                        let d = if d[0] + d[1] < 0.0 { [-d[0], -d[1]] } else { d };
                        let same = |o: [f64; 2]| (o[0] - d[0]).fhypot(o[1] - d[1]) < size * 1e-3;
                        seam = Some(match seam { None => Some(d), Some(o) => o.filter(|o| same(*o)) });
                    }
                }
            }
        }
        let mut chart = Chart { faces: isl, pts, round: true, closed: seam.flatten() };
        chart.straighten();
        out.push(chart);
    }
}

/// Join the flat charts that look the same way: they are laid out by their place in the model, so
/// together they show one picture.
pub fn join_facing(mesh: &PolyMesh, charts: Vec<Chart>) -> Vec<Chart> {
    let mut out: Vec<(Option<Vec3>, Chart)> = Vec::new();
    for c in charts {
        let largest = c.faces.iter().copied().fold(c.faces[0], |b, f| if mesh.face_area(f) > mesh.face_area(b) { f } else { b });
        let n = (!c.round).then(|| mesh.face_normal(largest));
        match out.iter_mut().find(|(m, _)| m.zip(n).is_some_and(|(a, b)| a.dot(b) > cos_deg(FACING_DEG))) {
            Some((_, o)) => {
                o.faces.extend(c.faces);
                o.pts.extend(c.pts);
            }
            None => out.push((n, c)),
        }
    }
    out.into_iter().map(|x| x.1).collect()
}

/// How a picture rectangle is fitted to a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// The rectangle fills the face exactly, stretched if the proportions differ.
    Stretch,
    /// Unstretched, as large as fits in the face: around it the face shows what lies next to the rectangle.
    Contain,
    /// Unstretched, just large enough to fill the face: what does not fit is cut off.
    Cover,
}

impl Fit {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "stretch" | "fill" => Self::Stretch,
            "contain" => Self::Contain,
            "cover" => Self::Cover,
            o => return Err(format!("fit '{o}' (use \"stretch\", \"contain\" or \"cover\")")),
        })
    }
}

fn write(mesh: &mut PolyMesh, c: &Chart, f: impl Fn([f64; 2]) -> [f64; 2]) {
    for (&fi, pts) in c.faces.iter().zip(&c.pts) {
        mesh.faces[fi].uvs = pts.iter().map(|p| f(*p).map(|v| v as f32)).collect();
    }
}

/// Lay each chart on the image rectangle `rect` (u0, v0, u1, v1). `aspect`: image width over height.
/// Returns the most the picture is pulled out of proportion (1: not at all, 2: twice as wide or high).
pub fn lay_rect(mesh: &mut PolyMesh, charts: &[Chart], rect: [f64; 4], aspect: f64, fit: Fit, mirror: bool) -> f64 {
    let (rw, rh) = (rect[2] - rect[0], rect[3] - rect[1]);
    let mut worst = 1.0f64;
    for c in charts {
        let b = c.bounds();
        let (w, h) = ((b[2] - b[0]).fmax(1e-300), (b[3] - b[1]).fmax(1e-300));
        // Image size of the rectangle over the size of the face, per direction.
        let (kx, ky) = (rw * aspect / w, rh / h);
        let (kx, ky) = match fit {
            Fit::Stretch => (kx, ky),
            Fit::Contain => (kx.fmax(ky), kx.fmax(ky)),
            Fit::Cover => (kx.fmin(ky), kx.fmin(ky)),
        };
        worst = worst.fmax((kx / ky).abs()).fmax((ky / kx).abs());
        let (cx, cy) = ((b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5);
        let side = if mirror { -1.0 } else { 1.0 };
        write(mesh, c, |p| [(rect[0] + rect[2]) * 0.5 + side * (p[0] - cx) * kx / aspect, (rect[1] + rect[3]) * 0.5 + (p[1] - cy) * ky]);
    }
    worst
}

/// Factor on lengths that makes `d` a whole number of `size`.
fn whole_repeats(d: f64, size: f64) -> f64 {
    let d = d.abs();
    if d < size * 1e-6 { 1.0 } else { (d / size).round().fmax(1.0) * size / d }
}

/// Lay each chart on a texture that repeats every `size` model units, by its position in the model.
pub fn lay_tile(mesh: &mut PolyMesh, charts: &[Chart], size: [f64; 2], turn_deg: f64, offset: [f64; 2]) {
    let (s, c) = turn_deg.to_radians().fsin_cos();
    let quarter = (turn_deg / 90.0).round();
    let square = (turn_deg - quarter * 90.0).abs() < 1e-9;
    for ch in charts {
        // Around a tube the picture repeats a whole number of times, so that its ends meet.
        let mut k = [1.0; 2];
        if let Some(d) = ch.closed.filter(|_| square) {
            let across = if quarter as i64 % 2 == 0 { size } else { [size[1], size[0]] };
            k = [0, 1].map(|i| whole_repeats(d[i], across[i]));
        }
        write(mesh, ch, |p| { let p = [p[0] * k[0], p[1] * k[1]]; [((p[0] * c + p[1] * s) + offset[0]) / size[0], ((p[1] * c - p[0] * s) + offset[1]) / size[1]] });
    }
}

/// Which way a strip runs over a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Along {
    /// Along the longer side.
    #[default]
    Long,
    /// Left to right.
    Level,
    /// Bottom to top.
    Up,
    /// Along a ribbon of quads, whichever way it bends: [`crate::uv_rectify::uv_ribbon`].
    Grid,
}

impl Along {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "long" | "auto" => Self::Long,
            "level" | "across" | "x" => Self::Level,
            "up" | "z" => Self::Up,
            "grid" | "ribbon" => Self::Grid,
            o => return Err(format!("along '{o}' (use \"long\", \"level\", \"up\" or \"grid\")")),
        })
    }
}

/// A strip of a sheet: `v0..v1` of the image height, `height` in model units.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub name: String,
    pub v0: f64,
    pub v1: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct StripOptions {
    pub along: Along,
    /// The strip's top edge at the bottom.
    pub flip: bool,
    /// Keep the strip's real size and show its middle, instead of fitting its height to the face.
    pub real: bool,
    /// Shift along the strip, model units.
    pub offset: f64,
}

/// Lay each chart on a strip that repeats every `size` model units. Returns how much the strip was
/// scaled on each chart (1: real size, 2: twice as large, so half as sharp).
pub fn lay_strip(mesh: &mut PolyMesh, charts: &mut [Chart], strip: &Strip, size: f64, o: &StripOptions) -> Vec<f64> {
    charts
        .iter_mut()
        .map(|c| {
            let b = c.bounds();
            let (w, h) = (b[2] - b[0], b[3] - b[1]);
            if o.along == Along::Up || o.along == Along::Long && h > w * 1.001 {
                c.turn(3);
            }
            let b = c.bounds();
            let high = (b[3] - b[1]).fmax(1e-300);
            // A face taller than the strip would show the strips next to it.
            let grow = if o.real && high <= strip.height { 1.0 } else { high / strip.height };
            let mid = (b[1] + b[3]) * 0.5;
            let (dv, vm) = ((strip.v1 - strip.v0) / (strip.height * grow), (strip.v0 + strip.v1) * 0.5);
            let side = if o.flip { -1.0 } else { 1.0 };
            let k = c.closed.map_or(1.0, |d| whole_repeats(d[0] / grow, size));
            write(mesh, c, |p| [(p[0] * k / grow + o.offset) / size, vm + side * (p[1] - mid) * dv]);
            grow
        })
        .collect()
}
