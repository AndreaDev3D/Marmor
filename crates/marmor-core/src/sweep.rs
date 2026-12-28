//! `clearance_sweep`: how close a jointed part comes to its neighbours on the way from one limit of
//! its joint to the other. What hangs on the part moves along.

use crate::animation::axis_quat;
use crate::fmath::Fmath;
use crate::instancing::quat_to_mat3;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::rig::JointKind;
use crate::scene::Scene;
use crate::spatial::{clearance_prepared, ClearanceReport, Prepared};

/// The parts at one place of the joint.
struct Sample {
    at: f64,
    /// Which of the moving parts comes nearest, or reaches in deepest.
    who: usize,
    found: ClearanceReport,
}

impl Sample {
    fn clear(&self) -> bool {
        !self.found.touching && !self.found.intersecting
    }
}

/// A stretch of the way on which two parts touch.
#[derive(Debug, Clone, PartialEq)]
pub struct Touch {
    pub from: f64,
    pub to: f64,
    /// How deep they reach into each other at most, and where; `None` when they only touch.
    pub deepest: Option<(f64, f64)>,
}

/// One neighbour of the moving part.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepRow {
    /// The part itself, or the one hanging on it that comes nearest.
    pub part: String,
    pub other: String,
    pub touches: Vec<Touch>,
    /// The smallest gap and where it is, when nothing touches.
    pub gap: (f64, f64),
}

/// What [`Scene::clearance_sweep`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Sweep {
    pub part: String,
    pub kind: JointKind,
    pub limits: (f64, f64),
    pub steps: usize,
    /// Overlaps first, the deepest on top, then what touches, then the gaps, the smallest on top.
    pub rows: Vec<SweepRow>,
}

/// Rows and touching stretches that [`Sweep::summary`] shows.
const MAX_ROWS: usize = 40;
const MAX_TOUCHES: usize = 6;

/// A place on the way, without needless zeros.
fn place(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

impl Sweep {
    /// The smallest distance on the way, 0 when something touches.
    pub fn least(&self) -> f64 {
        self.rows.iter().map(|r| if r.touches.is_empty() { r.gap.0 } else { 0.0 }).fold(f64::INFINITY, f64::fmin)
    }

    fn row(&self, r: &SweepRow) -> String {
        if r.touches.is_empty() {
            return format!("{:.4} at {}", r.gap.0, place(r.gap.1));
        }
        let mut say: Vec<String> = r
            .touches
            .iter()
            .take(MAX_TOUCHES)
            .map(|t| {
                let way = match (t.from <= self.limits.0, t.to >= self.limits.1) {
                    (true, true) => "all the way".to_string(),
                    _ if place(t.from) == place(t.to) => format!("at {}", place(t.from)),
                    _ => format!("from {} to {}", place(t.from), place(t.to)),
                };
                match t.deepest {
                    Some((d, at)) => format!("INTERSECTING {way}, deepest {d:.4} at {}", place(at)),
                    None => format!("CONTACT {way}"),
                }
            })
            .collect();
        if r.touches.len() > MAX_TOUCHES {
            say.push(format!("+{} more", r.touches.len() - MAX_TOUCHES));
        }
        say.join("; ")
    }

    pub fn summary(&self) -> String {
        let (lo, hi) = self.limits;
        let unit = if self.kind == JointKind::Revolute { " deg" } else { "" };
        let head = format!("clearance_sweep({}, {} to {}{unit}, {} steps)", self.part, place(lo), place(hi), self.steps);
        if let [r] = self.rows.as_slice() {
            return format!("{head}: {} - {}: {}", r.part, r.other, self.row(r));
        }
        let inside = self.rows.iter().filter(|r| r.touches.iter().any(|t| t.deepest.is_some())).count();
        let clear = self.rows.iter().filter(|r| r.touches.is_empty()).count();
        let mut text = format!("{head} against {} parts: {inside} INTERSECTING, {} CONTACT, {clear} CLEAR", self.rows.len(), self.rows.len() - inside - clear);
        for r in self.rows.iter().take(MAX_ROWS) {
            text += &format!("\n  {} - {}: {}", r.part, r.other, self.row(r));
        }
        if self.rows.len() > MAX_ROWS {
            text += &format!("\n  +{} parts farther away", self.rows.len() - MAX_ROWS);
        }
        text
    }
}

/// The samples of one neighbour as a row.
fn row_of(names: &[String], other: &str, way: &[Sample]) -> SweepRow {
    let mut touches: Vec<Touch> = Vec::new();
    let mut worst = &way[0];
    let mut open = false;
    for s in way {
        let (a, b) = (&s.found, &worst.found);
        if (a.intersecting, a.depth, a.touching).partial_cmp(&(b.intersecting, b.depth, b.touching)) == Some(std::cmp::Ordering::Greater) || s.clear() && worst.clear() && a.min_distance < b.min_distance {
            worst = s;
        }
        if s.clear() {
            open = false;
            continue;
        }
        if !open {
            touches.push(Touch { from: s.at, to: s.at, deepest: None });
            open = true;
        }
        if let Some(t) = touches.last_mut() {
            t.to = s.at;
            if a.intersecting && t.deepest.is_none_or(|d| a.depth > d.0) {
                t.deepest = Some((a.depth, s.at));
            }
        }
    }
    SweepRow { part: names[worst.who].clone(), other: other.to_string(), touches, gap: (worst.found.min_distance, worst.at) }
}

impl Scene {
    /// A part and all that hangs on it, without lower levels of detail.
    pub fn moves_with(&self, part: &str) -> Vec<String> {
        let above = |n: &str| self.part_rig(n).and_then(|r| r.parent.clone());
        let hangs = |n: &str| std::iter::successors(above(n), |p| above(p)).take(64).any(|p| p == part);
        let mut out: Vec<String> = self.part_names().into_iter().filter(|n| n != part && hangs(n) && !self.is_secondary(n)).collect();
        out.insert(0, part.to_string());
        out
    }

    /// Turn or slide a jointed part through the limits of its joint in `steps`, and measure it
    /// against every one of `others`. Between two steps the nearest approach and the ends of a
    /// touching stretch are looked for more closely.
    pub fn clearance_sweep(&self, part: &str, others: &[(&str, &PolyMesh)], steps: usize) -> Result<Sweep, String> {
        self.get_part(part).map_err(|e| e.to_string())?;
        let rig = self.part_rig(part);
        let Some(joint) = rig.and_then(|r| r.joint).filter(|j| j.kind != JointKind::Fixed) else {
            return Err(format!("part '{part}' has no joint to move on: add | joint(\"parent\", \"revolute\", axis=\"x\", limits=(0, 90), pivot=(x,y,z))"));
        };
        let limits = match (joint.limits, joint.kind) {
            (Some((a, b)), kind) if kind != JointKind::Revolute || (b - a).abs() < 360.0 => (a.fmin(b), a.fmax(b)),
            // A wheel or a drum, also one that may turn a hundred times.
            (_, JointKind::Revolute) => (0.0, 360.0),
            _ => return Err(format!("the joint of '{part}' slides without an end: give it limits=(from, to)")),
        };
        let names = self.moves_with(part);
        let meshes: Vec<&PolyMesh> = names.iter().map(|n| self.get_part(n).map(|m| &**m)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        let pivot = rig.and_then(|r| r.pivot).unwrap_or(Vec3::ZERO);
        let rest: Vec<Prepared> = crate::par::each(meshes.len(), |i| Prepared::new(meshes[i]));
        let on_the_way = |v: f64| {
            let turn = quat_to_mat3(axis_quat(joint.axis, v));
            move |p: Vec3| if joint.kind == JointKind::Revolute { (p - pivot).mul_mat3(&turn) + pivot } else { p + joint.axis * v }
        };
        let still = crate::par::each(others.len(), |i| Prepared::new(others[i].1));
        let nearest = |at: f64, ready: &[Prepared], other: &Prepared| -> Sample {
            let mut best: Option<Sample> = None;
            for (who, m) in ready.iter().enumerate() {
                let found = clearance_prepared(m, other);
                let rank = |r: &ClearanceReport| (r.intersecting, r.depth, r.touching, -r.min_distance);
                if best.as_ref().is_none_or(|b| rank(&found) > rank(&b.found)) {
                    best = Some(Sample { at, who, found });
                }
            }
            best.unwrap_or_else(|| Sample { at, who: 0, found: clearance_prepared(other, other) })
        };
        let look = |at: f64, i: usize| {
            // It comes to the same whether the parts turn or the other one turns back.
            if still[i].size() < rest.iter().map(Prepared::size).sum() {
                return nearest(at, &rest, &still[i].moved(on_the_way(-at)));
            }
            let ready: Vec<Prepared> = rest.iter().map(|m| m.moved(on_the_way(at))).collect();
            nearest(at, &ready, &still[i])
        };
        let steps = if limits.1 > limits.0 { steps.max(1) } else { 0 };
        let mut ways: Vec<Vec<Sample>> = others.iter().map(|_| Vec::new()).collect();
        for k in 0..=steps {
            let at = if k == steps { limits.1 } else { limits.0 + (limits.1 - limits.0) * k as f64 / steps as f64 };
            let ready = crate::par::each(rest.len(), |who| rest[who].moved(on_the_way(at)));
            let found = crate::par::each(others.len(), |i| nearest(at, &ready, &still[i]));
            ways.iter_mut().zip(found).for_each(|(w, s)| w.push(s));
        }
        let more = crate::par::each(others.len(), |i| closer(&ways[i], |at| look(at, i)));
        let mut rows: Vec<(f64, bool, SweepRow)> = ways
            .into_iter()
            .zip(more)
            .zip(others)
            .map(|((mut way, more), (other, _))| {
                way.extend(more);
                way.sort_by(|a, b| a.at.total_cmp(&b.at));
                let row = row_of(&names, other, &way);
                (row.touches.iter().filter_map(|t| t.deepest).map(|d| d.0).fold(-1.0, f64::fmax), row.touches.is_empty(), row)
            })
            .collect();
        rows.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.gap.0.total_cmp(&y.2.gap.0)));
        Ok(Sweep { part: part.to_string(), kind: joint.kind, limits, steps, rows: rows.into_iter().map(|r| r.2).collect() })
    }
}

/// More samples where the gap is smallest between the steps, and where touching begins and ends.
fn closer(way: &[Sample], look: impl Fn(f64) -> Sample) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    if way.len() < 2 {
        return out;
    }
    // (from, clear there, to): the state changes in between.
    let mut edges: Vec<(f64, bool, f64)> = way.windows(2).filter(|w| w[0].clear() != w[1].clear()).map(|w| (w[0].at, w[0].clear(), w[1].at)).collect();
    let gap = |i: usize| way[i].found.min_distance;
    for i in (0..way.len()).filter(|&i| way[i].clear()) {
        let (before, after) = (i.saturating_sub(1), (i + 1).min(way.len() - 1));
        if !way[before].clear() || !way[after].clear() || gap(before) < gap(i) || gap(after) < gap(i) || before < i && gap(before) == gap(i) {
            continue;
        }
        let (mut a, mut mid, mut b) = (way[before].at, (way[i].at, gap(i)), way[after].at);
        for _ in 0..8 {
            let at = if b - mid.0 > mid.0 - a { (mid.0 + b) / 2.0 } else { (a + mid.0) / 2.0 };
            let s = look(at);
            if !s.clear() {
                // They do touch between two steps: both ends are in the stretch from a to b.
                edges.extend([(a, true, at), (at, false, b)]);
                out.push(s);
                break;
            }
            let (d, right) = (s.found.min_distance, at > mid.0);
            out.push(s);
            match (d < mid.1, right) {
                (true, true) => (a, mid) = (mid.0, (at, d)),
                (true, false) => (b, mid) = (mid.0, (at, d)),
                (false, true) => b = at,
                (false, false) => a = at,
            }
        }
    }
    for (mut a, clear, mut b) in edges {
        for _ in 0..5 {
            let s = look((a + b) / 2.0);
            if s.clear() == clear { a = s.at } else { b = s.at }
            out.push(s);
        }
    }
    out
}
