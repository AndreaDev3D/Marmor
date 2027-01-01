//! Lays the islands of a texture atlas out by their outline, not by the box around them: a bent
//! hose lies in the curve of the next one, and small pieces fill what the large ones leave free.
//!
//! The image is a grid of at most 1024 x 1024 cells. Every island is drawn into cells, with half of
//! the gap around it, and takes the lowest free place, large islands first. For every cell the grid
//! knows whether 1, 2, 4, ... cells to the right of it are free, so that a place is tested for a
//! whole row of positions at once. All of it is integer work after the first rounding, and several
//! sizes are tried side by side, always the same ones, so the layout does not depend on the machine.

use super::Island;
use crate::fmath::Fmath;
use crate::hash::HashMap;
use crate::mesh::PolyMesh;
use std::cmp::Reverse;

const WORDS: usize = 16;
/// Cells across at most.
const FINEST: usize = 64 * WORDS;
/// Free runs are known for lengths of 1, 2, 4, ... cells.
const LEVELS: usize = FINEST.ilog2() as usize + 1;
/// Sizes tried at the same time.
const TRIES: usize = 6;

type Row = [u64; WORDS];

pub(super) struct Placement {
    /// Texels per model unit.
    pub scale: f64,
    /// Lower-left pixel of each island and by how many quarters it is turned.
    pub at: Vec<(usize, usize, u8)>,
}

/// A point of an island of this size after some quarter turns, measured from its new lower-left corner.
pub(super) fn turned(p: [f64; 2], size: [f64; 2], quarters: u8) -> [f64; 2] {
    match quarters {
        0 => p,
        1 => [p[1], size[0] - p[0]],
        2 => [size[0] - p[0], size[1] - p[1]],
        _ => [size[1] - p[1], p[0]],
    }
}

/// What the layout needs to know of an island: its triangles from its lower-left corner, their
/// area and the length of its outline.
struct Shape {
    tris: Vec<[[f64; 2]; 3]>,
    size: [f64; 2],
    area: f64,
    outline: f64,
}

fn shape(isl: &Island, targets: &[&PolyMesh]) -> Shape {
    let (mut tris, mut area) = (Vec::new(), 0.0);
    // Sides that two faces of the island share are not outline.
    let mut sides: HashMap<[u64; 4], (u32, f64)> = HashMap::default();
    let at = |i: usize| [isl.pts[i][0] - isl.low[0], isl.pts[i][1] - isl.low[1]];
    let mut n = 0;
    while n < isl.corners.len() {
        let (k, f, _) = isl.corners[n];
        let (m, f) = (targets[k as usize], f as usize);
        for t in m.triangulate_face_corners(f) {
            let t = t.map(|c| at(n + c));
            area += 0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])).abs();
            tris.push(t);
        }
        let len = m.faces[f].verts.len();
        for c in 0..len {
            let (p, q) = (at(n + c), at(n + (c + 1) % len));
            let (a, b) = if (p[0], p[1]) <= (q[0], q[1]) { (p, q) } else { (q, p) };
            let side = sides.entry([a[0].to_bits(), a[1].to_bits(), b[0].to_bits(), b[1].to_bits()]).or_insert((0, (q[0] - p[0]).fhypot(q[1] - p[1])));
            side.0 += 1;
        }
        n += len;
    }
    let mut lone: Vec<f64> = sides.into_values().filter(|s| s.0 == 1).map(|s| s.1).collect();
    // A fixed order: a sum of floats depends on it.
    lone.sort_unstable_by(f64::total_cmp);
    Shape { tris, size: isl.size, area, outline: lone.iter().sum() }
}

/// The cells an island takes: its rows as runs (row, first cell, cells).
#[derive(PartialEq, Eq, Hash, Clone)]
struct Mask {
    w: usize,
    h: usize,
    runs: Vec<(u16, u16, u16)>,
}

impl Mask {
    fn cells(&self) -> usize {
        self.runs.iter().map(|r| usize::from(r.2)).sum()
    }
}

/// Overlapping and touching runs of a row become one. `runs`: (row, first, one past the last).
fn merged(mut runs: Vec<(u16, u16, u16)>) -> Vec<(u16, u16, u16)> {
    runs.sort_unstable();
    runs.dedup_by(|b, a| a.0 == b.0 && b.1 <= a.2 && { a.2 = a.2.max(b.2); true });
    runs
}

#[expect(clippy::cast_possible_truncation, reason = "a mask is no larger than the grid of 1024 cells, checked before it is drawn")]
fn mask(s: &Shape, scale: f64, quarters: u8, half: usize) -> Mask {
    let across = |v: f64| ((v * scale).ceil() as usize).max(1);
    let (w, h) = (across(s.size[usize::from(quarters % 2)]), across(s.size[usize::from(1 - quarters % 2)]));
    let mut runs: Vec<(u16, u16, u16)> = Vec::new();
    for t in &s.tris {
        let t = t.map(|p| turned(p, s.size, quarters).map(|v| v * scale));
        let (lo, hi) = (t[0][1].fmin(t[1][1]).fmin(t[2][1]), t[0][1].fmax(t[1][1]).fmax(t[2][1]));
        for y in (lo.fmax(0.0) as usize).min(h - 1)..=(hi.fmax(0.0) as usize).min(h - 1) {
            // Where the triangle runs through this row, from its sides.
            let (y0, y1) = (y as f64, y as f64 + 1.0);
            let (mut l, mut r) = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..3 {
                let (p, q) = (t[i], t[(i + 1) % 3]);
                let (p, q) = if p[1] <= q[1] { (p, q) } else { (q, p) };
                if p[1] > y1 || q[1] < y0 {
                    continue;
                }
                let rise = q[1] - p[1];
                let x = |y: f64| if rise > 0.0 { p[0] + (q[0] - p[0]) * ((y - p[1]) / rise).clamp(0.0, 1.0) } else { p[0] };
                let ends = if rise > 0.0 { [x(y0), x(y1)] } else { [p[0], q[0]] };
                l = l.fmin(ends[0]).fmin(ends[1]);
                r = r.fmax(ends[0]).fmax(ends[1]);
            }
            if l <= r {
                let (l, r) = ((l.fmax(0.0) as usize).min(w - 1), (r.fmax(0.0) as usize).min(w - 1));
                runs.push((y as u16, l as u16, r as u16 + 1));
            }
        }
    }
    let grow = 2 * half as u16;
    let runs = merged(runs);
    let runs = if grow == 0 { runs } else { merged(runs.iter().flat_map(|&(y, l, r)| (y..=y + grow).map(move |y| (y, l, r + grow))).collect()) };
    Mask { w: w + 2 * half, h: h + 2 * half, runs: runs.into_iter().map(|(y, l, r)| (y, l, r - l)).collect() }
}

/// The cells from `by` on, moved to the start of the row.
#[inline]
fn moved(a: &Row, by: usize) -> Row {
    let (w, b) = (by / 64, by % 64);
    let mut o = [0; WORDS];
    for (i, o) in o.iter_mut().enumerate().take(WORDS - w) {
        let next = a.get(i + w + 1).copied().unwrap_or(0);
        *o = if b == 0 { a[i + w] } else { a[i + w] >> b | next << (64 - b) };
    }
    o
}

/// The 64 cells from bit `b` of word `w` on.
#[inline]
fn cells(a: &Row, w: usize, b: u32) -> u64 {
    let at = |w: usize| a.get(w).copied().unwrap_or(0);
    // Twice, as a shift by 64 is none.
    at(w) >> b | at(w + 1) << 1 << (63 - b)
}

struct Grid {
    side: usize,
    /// `free[level * FINEST + y]`: the cells of row `y` with 2^level free ones from there on.
    free: Vec<Row>,
    /// The longest free run of each row.
    longest: Vec<usize>,
}

impl Grid {
    fn new(side: usize) -> Grid {
        let mut free = Vec::with_capacity(LEVELS * FINEST);
        for level in 0..LEVELS {
            let mut row = [0u64; WORDS];
            for x in 0..(side + 1).saturating_sub(1 << level) {
                row[x / 64] |= 1 << (x % 64);
            }
            free.extend(std::iter::repeat_n(row, FINEST));
        }
        Grid { side, free, longest: vec![side; side] }
    }

    /// The lowest place for `m` from row `from` on, and there the leftmost; it must end by `top`.
    fn find(&self, m: &Mask, from: usize, top: usize) -> Option<(usize, usize)> {
        let last = top.min(self.side).checked_sub(m.h)?;
        let room = self.side.checked_sub(m.w)?;
        // The longest runs are the hardest to place: they come first. Of runs about as long, rows far
        // from each other: neighbours leave the same places open.
        let mut runs = m.runs.clone();
        runs.sort_unstable_by_key(|r| (Reverse(r.2.ilog2()), r.0.reverse_bits(), r.1));
        let mut start = [0u64; WORDS];
        for x in 0..=room {
            start[x / 64] |= 1 << (x % 64);
        }
        let words = room / 64 + 1;
        // A run of `len` cells is free where two runs of the next lower power of two are: one from
        // its first cell on, one up to its last.
        let runs: Vec<_> = runs
            .iter()
            .map(|&(row, x, len)| {
                let (x, len) = (usize::from(x), usize::from(len));
                let level = len.ilog2() as usize;
                let part = |x: usize| (x / 64, (x % 64) as u32);
                (level * FINEST + usize::from(row), usize::from(row), [part(x), part(x + len - (1 << level))], len)
            })
            .collect();
        'rows: for y in from..=last {
            if runs.iter().any(|r| r.3 > self.longest[y + r.1]) {
                continue;
            }
            let mut ok = start;
            for &(row, _, [(w0, b0), (w1, b1)], _) in &runs {
                let free = &self.free[row + y];
                let mut any = 0;
                for (i, ok) in ok[..words].iter_mut().enumerate() {
                    if *ok != 0 {
                        *ok &= cells(free, i + w0, b0) & cells(free, i + w1, b1);
                        any |= *ok;
                    }
                }
                if any == 0 {
                    continue 'rows;
                }
            }
            let w = ok.iter().position(|w| *w != 0)?;
            return Some((w * 64 + ok[w].trailing_zeros() as usize, y));
        }
        None
    }

    fn take(&mut self, m: &Mask, x: usize, y: usize) {
        for runs in m.runs.chunk_by(|a, b| a.0 == b.0) {
            let y = y + usize::from(runs[0].0);
            let row = &mut self.free[y];
            for &(_, l, len) in runs {
                for c in x + usize::from(l)..x + usize::from(l) + usize::from(len) {
                    row[c / 64] &= !(1 << (c % 64));
                }
            }
            let (mut best, mut run) = (0, 0);
            for w in *row {
                if w == !0 {
                    run += 64;
                } else {
                    let mut left = w;
                    let mut bits = 64;
                    while bits > 0 {
                        let ones = (left.trailing_ones() as usize).min(bits);
                        run += ones;
                        best = best.max(run);
                        bits -= ones;
                        if bits == 0 {
                            break;
                        }
                        left = left.checked_shr(ones as u32).unwrap_or(0);
                        let zeros = (left.trailing_zeros() as usize).min(bits);
                        run = 0;
                        bits -= zeros;
                        left = left.checked_shr(zeros as u32).unwrap_or(0);
                    }
                }
                best = best.max(run);
            }
            self.longest[y] = best;
            for level in 1..LEVELS {
                let a = self.free[(level - 1) * FINEST + y];
                let b = moved(&a, 1 << (level - 1));
                let row = &mut self.free[level * FINEST + y];
                (0..WORDS).for_each(|i| row[i] = a[i] & b[i]);
            }
        }
    }
}

/// The `n`th way to line the islands up: by width, length, area, box, or both sides together; from
/// the fifth on the same with every size a little off, always by the same amounts.
#[expect(clippy::cast_possible_truncation, reason = "sizes in cells of a grid of at most 1024")]
fn order_by(shapes: &[Shape], guess: f64, n: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..shapes.len()).collect();
    order.sort_by_cached_key(|&i| {
        let s = &shapes[i];
        let (a, b) = (s.size[0].fmin(s.size[1]) * guess, s.size[0].fmax(s.size[1]) * guess);
        let off = if n < 5 {
            1.0
        } else {
            let mix = ((i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (n as u64).wrapping_mul(0xd1b5_4a32_d192_ed03)).wrapping_mul(0x94d0_49bb_1331_11eb);
            0.75 + 0.5 * (mix >> 48) as f64 / 65536.0
        };
        let (first, then) = match n % 5 {
            0 => (a.ceil(), b),
            1 => (b.ceil(), a),
            2 => (s.area * guess * guess, 0.0),
            3 => (a * b, 0.0),
            _ => (b + 3.0 * a, 0.0),
        };
        (Reverse((first * off * 16.0) as u64), Reverse(then as u64), i)
    });
    order
}

/// Every island at `scale` cells per unit on a grid of `side` cells, or `None` when one is left over.
fn try_at(shapes: &[Shape], order: &[usize], side: usize, half: usize, scale: f64) -> Option<Vec<(usize, usize, u8)>> {
    // What takes more cells than there are does not fit, and need not be tried.
    let mut flat: Vec<Option<Mask>> = Vec::with_capacity(shapes.len());
    let mut room = side * side;
    for s in shapes {
        if (s.size[0].fmax(s.size[1]) * scale).ceil() as usize + 2 * half > side {
            return None;
        }
        let m = mask(s, scale, 0, half);
        room = room.checked_sub(m.cells())?;
        flat.push(Some(m));
    }
    let mut at = vec![(0, 0, 0); shapes.len()];
    let mut grid = Grid::new(side);
    // Where the search for a mask ended: nothing below it has become free since.
    let mut from: HashMap<Mask, usize> = HashMap::default();
    for &i in order {
        let s = &shapes[i];
        let mut best: Option<(usize, usize, usize, u8, Mask)> = None;
        // Head to tail, tapered strips fill what a row of them leaves open.
        for quarters in 0..4 {
            let m = flat[i].take().unwrap_or_else(|| mask(s, scale, quarters, half));
            // Below the place found so far, or no better.
            let top = best.as_ref().map_or(side, |b| b.0);
            let start = from.get(&m).copied().unwrap_or(0);
            let hit = grid.find(&m, start, top);
            from.insert(m.clone(), hit.map_or(start.max((top + 1).saturating_sub(m.h)), |h| h.1));
            if let Some((x, y)) = hit {
                if best.as_ref().is_none_or(|b| (y + m.h, x) < (b.0, b.1)) {
                    best = Some((y + m.h, x, y, quarters, m));
                }
            }
        }
        let (_, x, y, quarters, m) = best?;
        grid.take(&m, x, y);
        at[i] = (x + half, y + half, quarters);
    }
    Some(at)
}

/// Cells per unit at which the islands and the gaps around them take `share` of the grid.
fn scale_for(shapes: &[Shape], side: usize, half: usize, share: f64) -> f64 {
    let gap = (2 * half + 1) as f64;
    let (area, outline) = shapes.iter().fold((0.0, 0.0), |s, i| (s.0 + i.area, s.1 + i.outline));
    // area s^2 + outline s gap / 2 + 0.8 gap^2 per island = room
    let (b, room) = (outline * gap * 0.5, share * (side * side) as f64 - 0.8 * gap * gap * shapes.len() as f64);
    let root = (b * b + 4.0 * area * room.fmax(0.0)).sqrt();
    (root - b) / (2.0 * area).fmax(1e-300)
}

/// Cells per unit above which the islands take more cells than there are, but no more than `most`.
fn roomy(shapes: &[Shape], side: usize, half: usize, most: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, most);
    for _ in 0..5 {
        let mid = (lo + hi) * 0.5;
        let cells = crate::par::runs(shapes.len(), 256, |r| shapes[r].iter().map(|s| mask(s, mid, 0, half).cells()).sum::<usize>());
        if cells.into_iter().sum::<usize>() <= side * side { lo = mid } else { hi = mid }
    }
    hi
}

/// Lay the islands out at the largest common scale. `gap`: free pixels between them. By default it
/// is 1/256 of the side: the smaller images that a level seen at a third of its size uses keep the
/// colours of neighbours apart. An image of more than 2048 pixels is laid out in steps of 4.
pub(super) fn lay_out(islands: &[Island], targets: &[&PolyMesh], side: usize, gap: Option<usize>) -> Result<Placement, String> {
    let shapes: Vec<Shape> = crate::par::runs(islands.len(), 64, |r| islands[r].iter().map(|i| shape(i, targets)).collect::<Vec<_>>()).into_iter().flatten().collect();
    let longest = shapes.iter().fold(0.0f64, |a, i| a.fmax(i.size[0]).fmax(i.size[1]));
    if longest <= 0.0 {
        return Err("the parts have no surface to unwrap".into());
    }
    // The size of a cell, the cells across, half the gap in cells, and how many islands of a single
    // cell there is room for: more of them never fit.
    let on = |side: usize| {
        let gap = gap.unwrap_or((side / 256).max(4));
        let cell = side.div_ceil(FINEST);
        let (grid, half) = (side / cell, gap.div_ceil(2 * cell));
        (cell, grid, half, (grid / (2 * half + 1)).pow(2), gap)
    };
    let (cell, grid, half, room, gap) = on(side);
    let refused = || {
        let larger = if on(2 * side).3 > room { "a larger resolution, " } else { "" };
        Err(format!("{} UV islands with {gap} px padding do not fit in {side} px; use {larger}less padding, or fewer and larger pieces", islands.len()))
    };
    if shapes.len() > room {
        return refused();
    }
    let guess = scale_for(&shapes, grid, half, 0.95);
    let order = order_by(&shapes, guess, 0);
    let most = (grid.saturating_sub(2 * half) as f64 / longest).fmin(scale_for(&shapes, grid, half, 1.05));
    let mut best = None;
    // Of many islands one knows beforehand how they fill the image, and every try takes its time.
    let (low, near) = if shapes.len() > 800 { (0.87, 0.03) } else { (0.75, 0.012) };
    let (mut lo, mut hi) = (most * low, most);
    for round in 0..40 {
        if hi <= 0.0 || best.is_some() && (hi - lo) < near * hi {
            break;
        }
        // The ends too in the first round; after that one of them is known.
        let ends = round == 0;
        let sizes: Vec<f64> = (0..TRIES).map(|i| if ends { lo + (hi - lo) * i as f64 / (TRIES - 1) as f64 } else { lo + (hi - lo) * (i + usize::from(best.is_some())) as f64 / (TRIES + usize::from(best.is_some())) as f64 }).collect();
        let mut made = crate::par::each(TRIES, |i| try_at(&shapes, &order, grid, half, sizes[i]));
        match made.iter().rposition(Option::is_some) {
            Some(i) => {
                best = made[i].take().map(|at| (sizes[i], at));
                lo = sizes[i];
                hi = sizes.get(i + 1).copied().unwrap_or(if ends { lo } else { hi });
            }
            None if best.is_some() => hi = sizes[0],
            None => {
                hi = roomy(&shapes, grid, half, lo);
                lo = hi * 0.6;
            }
        }
    }
    // Which order fills the image best differs from model to model: others get a try at a slightly
    // larger size, and the one that fits goes on from there.
    let mut idle = 0;
    let mut next = 1;
    while let Some((s, _)) = best.as_ref().filter(|b| idle < if shapes.len() > 800 { 1 } else { 5 } && b.0 < most * 0.999) {
        let s = *s;
        let made = crate::par::each(TRIES, |i| try_at(&shapes, &order_by(&shapes, guess, next + i), grid, half, (s * 1.006).fmin(most)));
        idle += 1;
        if let Some(i) = made.iter().position(Option::is_some) {
            idle = 0;
            let order = order_by(&shapes, guess, next + i);
            let sizes: Vec<f64> = (0..TRIES).map(|k| (s * (1.006 + 0.008 * k as f64)).fmin(most)).collect();
            let mut up = crate::par::each(TRIES, |k| try_at(&shapes, &order, grid, half, sizes[k]));
            let k = up.iter().rposition(Option::is_some).unwrap_or(0);
            best = up[k].take().map(|at| (sizes[k], at)).or(best);
        }
        next += TRIES;
    }
    match best {
        Some((s, at)) => Ok(Placement { scale: s * cell as f64, at: at.into_iter().map(|(x, y, t)| (x * cell, y * cell, t)).collect() }),
        None => refused(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    /// Flat pieces as a mesh and as islands: each piece a row of quads between two lines.
    fn pieces(list: &[Vec<([f64; 2], [f64; 2])>]) -> (PolyMesh, Vec<Island>) {
        let (mut m, mut out) = (PolyMesh::new(), Vec::new());
        for rungs in list {
            let all = || rungs.iter().flat_map(|r| [r.0, r.1]);
            let low = [0, 1].map(|k| all().fold(f64::INFINITY, |a, p| a.fmin(p[k])));
            let high = [0, 1].map(|k| all().fold(f64::NEG_INFINITY, |a, p| a.fmax(p[k])));
            let mut isl = Island { corners: Vec::new(), pts: Vec::new(), size: [high[0] - low[0], high[1] - low[1]], low };
            for r in rungs.windows(2) {
                let q = [r[0].0, r[1].0, r[1].1, r[0].1];
                let f = m.faces.len() as u32;
                let v: Vec<usize> = q.iter().map(|p| m.add_vert(Vec3::new(p[0], p[1], 0.0))).collect();
                m.add_face(v, 0, None);
                for (c, p) in q.into_iter().enumerate() {
                    isl.corners.push((0, f, c as u32));
                    isl.pts.push(p);
                }
            }
            out.push(isl);
        }
        (m, out)
    }

    fn bar(w: f64, h: f64) -> Vec<([f64; 2], [f64; 2])> {
        vec![([0.0, 0.0], [0.0, h]), ([w, 0.0], [w, h])]
    }

    /// A strip bent through a third of a circle, as a hose unwraps.
    fn bow(r: f64, w: f64) -> Vec<([f64; 2], [f64; 2])> {
        (0..=16).map(|i| (0.5 + 2.1 * i as f64 / 16.0).fsin_cos()).map(|(s, c)| ([r * c, r * s], [(r + w) * c, (r + w) * s])).collect()
    }

    /// Where every triangle ended up, in pixels.
    fn placed(m: &PolyMesh, isl: &[Island], p: &Placement) -> Vec<Vec<[[f64; 2]; 3]>> {
        isl.iter()
            .zip(&p.at)
            .map(|(i, &(x, y, quarters))| {
                let s = shape(i, &[m]);
                let put = |q: [f64; 2]| {
                    let q = turned(q, i.size, quarters);
                    [x as f64 + q[0] * p.scale, y as f64 + q[1] * p.scale]
                };
                s.tris.iter().map(|t| t.map(put)).collect()
            })
            .collect()
    }

    /// Distance of two triangles that do not overlap.
    fn apart(a: &[[f64; 2]; 3], b: &[[f64; 2]; 3]) -> f64 {
        let to = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| {
            let (d, e) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
            let t = ((d[0] * e[0] + d[1] * e[1]) / (d[0] * d[0] + d[1] * d[1]).fmax(1e-300)).clamp(0.0, 1.0);
            (e[0] - t * d[0]).fhypot(e[1] - t * d[1])
        };
        (0..9).fold(f64::INFINITY, |d, i| {
            let (p, k) = (i / 3, i % 3);
            d.fmin(to(a[p], b[k], b[(k + 1) % 3])).fmin(to(b[p], a[k], a[(k + 1) % 3]))
        })
    }

    fn fill(m: &PolyMesh, isl: &[Island], p: &Placement, side: usize) -> f64 {
        isl.iter().map(|i| shape(i, &[m]).area).sum::<f64>() * p.scale * p.scale / (side * side) as f64
    }

    #[test]
    fn islands_keep_the_gap_and_bent_ones_nest() {
        let list: Vec<_> = (0..40).map(|i| bow(1.0 + 0.05 * f64::from(i % 7), 0.12)).chain((0..60).map(|i| bar(0.02 + 0.004 * f64::from(i), 0.3))).collect();
        let (m, isl) = pieces(&list);
        for (side, gap, least) in [(256, None, 0.22), (1024, Some(9), 0.3), (3000, None, 0.42), (4096, Some(0), 0.55)] {
            let p = lay_out(&isl, &[&m], side, gap).expect("fits");
            let tris = placed(&m, &isl, &p);
            let want = gap.unwrap_or((side / 256).max(4)) as f64;
            for (i, a) in tris.iter().enumerate() {
                assert!(a.iter().flatten().flatten().all(|v| (0.0..=side as f64).contains(v)), "{i} leaves the image");
                for (j, b) in tris[..i].iter().enumerate() {
                    for (s, t) in a.iter().flat_map(|s| b.iter().map(move |t| (s, t))) {
                        assert!(!crate::uv_unwrap::tris_overlap(s, t), "{i} lies on {j} at {side}");
                        assert!(apart(s, t) >= want - 1e-6, "{i} and {j} at {side}");
                    }
                }
            }
            // The boxes around the bows alone would fill the image to 22 %, and those have no gaps.
            let share = fill(&m, &isl, &p, side);
            assert!(share > least, "{share} at {side}");
        }
    }

    #[test]
    fn one_square_takes_the_whole_image_and_too_many_pieces_are_refused() {
        let (m, isl) = pieces(&[bar(3.0, 3.0)]);
        let p = lay_out(&isl, &[&m], 512, None).expect("fits");
        assert!((p.scale * 3.0 - 508.0).abs() < 1e-6 && p.at == [(2, 2, 0)], "{} {:?}", p.scale, p.at);
        let (m, isl) = pieces(&vec![bar(1.0, 0.1); 600]);
        let e = lay_out(&isl, &[&m], 64, None).err().expect("no room");
        assert!(e.contains("600 UV islands") && e.contains("larger resolution"), "{e}");
        // From 1024 px on the gap grows with the image, which is then no way out.
        let (m, isl) = pieces(&vec![bar(1.0, 0.1); 42_000]);
        let e = lay_out(&isl, &[&m], 1024, None).err().expect("no room");
        assert!(!e.contains("larger resolution") && e.contains("less padding"), "{e}");
        // Close to the last island that fits, they still get their places.
        let (m, isl) = pieces(&vec![bar(1.0, 0.1); 144]);
        let p = lay_out(&isl, &[&m], 64, None).expect("fits");
        assert!(p.at.len() == 144, "{}", p.scale);
    }
}
