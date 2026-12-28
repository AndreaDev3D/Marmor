//! Parts that hang in the air: loose pieces that touch nothing, though they belong to a larger
//! object. An agent sees a gold ball a hand's width above its post only from the right side; the
//! geometry knows it from every side.

use crate::bvh::TriBvh;
use crate::fmath::Fmath;
use crate::invariants::{LintFinding, LintReport, LintSeverity};
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::scene::Scene;
use crate::spatial::{gap_between, Prepared};
use std::borrow::Cow;

/// Loose pieces looked at. A scene with more is left out: the check may not cost more than the build.
const MAX_PIECES: usize = 1024;
/// A part of more loose pieces than this (gravel, fur, leaves) counts as one piece.
const MAX_SHELLS: usize = 96;
/// A piece this large, measured by the largest one, is an object of its own and not an ornament.
const OWN_OBJECT: f64 = 0.5;
/// The same for a piece further away than this share of the largest one.
const FAR: f64 = 0.25;
/// Nobody sees a gap below this share of the piece itself: a leaf 0.2 mm off its bowl, a hook with play.
const SLACK: f64 = 0.02;
/// How far from its middle a piece may be held, measured by its own size.
const REACH: f64 = 1.5;

struct Piece<'a> {
    part: &'a str,
    mesh: Cow<'a, PolyMesh>,
    bb: Aabb,
}

fn find(group: &mut [usize], mut x: usize) -> usize {
    while group[x] != x {
        group[x] = group[group[x]];
        x = group[x];
    }
    x
}

fn box_gap(a: &Aabb, b: &Aabb) -> f64 {
    let d = |lo: f64, hi: f64| lo.fmax(hi).fmax(0.0);
    Vec3::new(d(a.min.x - b.max.x, b.min.x - a.max.x), d(a.min.y - b.max.y, b.min.y - a.max.y), d(a.min.z - b.max.z, b.min.z - a.max.z)).len()
}

/// The 26 ways to the neighbours of a cube, one of each opposite pair.
fn ways() -> impl Iterator<Item = Vec3> {
    (0..13).map(|k| Vec3::new((k % 3) as f64 - 1.0, (k / 3 % 3) as f64 - 1.0, (k / 9) as f64 - 1.0).normalized())
}

/// Has the box something on two opposite sides, no further than its own size: a pin in a bore with
/// clearance, a ball in its bearing, a wheel in its fork?
fn is_held(bb: &Aabb, others: &[&TriBvh]) -> bool {
    let (mid, reach) = (bb.center(), REACH * bb.size().len());
    let hits = |way: Vec3| others.iter().any(|t| t.raycast_range(mid, way, 0.0, reach, None).is_some());
    ways().any(|w| hits(w) && hits(w * -1.0))
}

/// Does another piece run through this one: seen from its middle, first the other, then itself? So
/// hangs the last link of a chain, and a ring with play on its rod.
fn is_threaded(bb: &Aabb, own: &[&TriBvh], others: &[&TriBvh]) -> bool {
    let (mid, reach) = (bb.center(), bb.size().len());
    let first = |of: &[&TriBvh], way: Vec3| of.iter().filter_map(|t| t.raycast_range(mid, way, 0.0, reach, None)).map(|h| h.t).fold(f64::INFINITY, f64::fmin);
    ways().flat_map(|w| [w, w * -1.0]).any(|w| {
        let mine = first(own, w);
        mine.is_finite() && first(others, w) < mine
    })
}

/// The loose pieces of a mesh, each as a piece of its own.
fn take_apart<'a>(out: &mut Vec<Piece<'a>>, part: &'a str, mesh: Cow<'a, PolyMesh>) {
    let shells = if mesh.surface { 1 } else { crate::shell_contact::shells(&mesh).1 };
    if (2..=MAX_SHELLS).contains(&shells) {
        out.extend(crate::separate::split_shells(&mesh).into_iter().map(|m| Piece { part, bb: m.aabb(), mesh: Cow::Owned(m) }));
    } else {
        out.push(Piece { part, bb: mesh.aabb(), mesh });
    }
}

impl Scene {
    /// The part of [`Scene::lint`] that a build of a whole scene always runs: only what is wrong in
    /// any model, so it stays silent for one whose parts overlap on purpose.
    pub fn lint_floating(&self) -> LintReport {
        let findings = self.floating_parts(crate::LintOptions::default().grazing_ratio);
        LintReport { clean: findings.is_empty(), findings, contacts: Vec::new(), allowed: 0 }
    }

    /// One finding for each group of loose pieces that touches nothing and is neither held from two
    /// sides, nor standing on the ground, nor an object of its own. Joints and `parent=` say that a
    /// part hangs on another one, so rigged parts are left out.
    ///
    /// `grazing_ratio` is that of [`crate::LintOptions`]: a smaller gap counts as contact.
    pub(crate) fn floating_parts(&self, grazing_ratio: f64) -> Vec<LintFinding> {
        let mut pieces: Vec<Piece> = Vec::new();
        for (name, mesh) in self.full_parts() {
            take_apart(&mut pieces, name, Cow::Borrowed(mesh));
        }
        for (set, list) in &self.instances {
            if list.len() > MAX_PIECES {
                return Vec::new();
            }
            for inst in list {
                take_apart(&mut pieces, set.as_str(), Cow::Owned(inst.trs.transform_mesh(&inst.mesh)));
            }
        }
        pieces.retain(|p| p.bb.is_valid());
        let n = pieces.len();
        if !(2..=MAX_PIECES).contains(&n) {
            return Vec::new();
        }

        // Pieces in touch belong together. Neighbours by their boxes, the closest boxes first, and
        // never a pair that is already together: most scenes are one group after a few looks.
        let ready: Vec<Prepared> = crate::par::each(n, |i| Prepared::new(&pieces[i].mesh));
        let near = |a: &Aabb, b: &Aabb| {
            let mut both = *a;
            both.include(b.min);
            both.include(b.max);
            grazing_ratio * both.size().len()
        };
        let mut group: Vec<usize> = (0..n).collect();
        for i in 0..n {
            for j in i + 1..n {
                let close = near(&pieces[i].bb, &pieces[j].bb);
                if box_gap(&pieces[i].bb, &pieces[j].bb) > close {
                    continue;
                }
                let (a, b) = (find(&mut group, i), find(&mut group, j));
                if a != b && gap_between(&ready[i], &ready[j]).0 <= close {
                    group[a.max(b)] = a.min(b);
                }
            }
        }
        let of: Vec<usize> = (0..n).map(|i| find(&mut group, i)).collect();
        let mut groups: Vec<(Vec<usize>, Aabb)> = Vec::new();
        for g in 0..n {
            let members: Vec<usize> = (0..n).filter(|&i| of[i] == g).collect();
            if let Some(&first) = members.first() {
                let mut bb = pieces[first].bb;
                for &i in &members {
                    bb.include(pieces[i].bb.min);
                    bb.include(pieces[i].bb.max);
                }
                groups.push((members, bb));
            }
        }
        let size = |g: &(Vec<usize>, Aabb)| g.1.size().len();
        let main = groups.iter().map(size).fold(0.0, f64::fmax);
        let ground = groups.iter().map(|g| g.1.min.z).fold(f64::INFINITY, f64::fmin);
        let on_ground = |bb: &Aabb| ground.abs() < 1e-3 * main && bb.min.z < ground + 1e-3 * main;
        let rigged = |i: &usize| self.part_rigs.get(pieces[*i].part).is_some_and(|r| r.parent.is_some() || r.joint.is_some());

        // Who may hang in the air: only what is seated itself holds another piece, so whatever is
        // held leaves the list and the rest is asked again.
        let mut loose: Vec<usize> = (0..groups.len())
            .filter(|&g| size(&groups[g]) < OWN_OBJECT * main && !on_ground(&groups[g].1) && !groups[g].0.iter().any(rigged))
            .collect();
        if loose.is_empty() {
            return Vec::new();
        }
        let trees: Vec<Option<TriBvh>> = crate::par::each(n, |i| {
            let wanted = loose.iter().any(|&g| box_gap(&groups[g].1, &pieces[i].bb) < REACH * size(&groups[g]));
            wanted.then(|| TriBvh::build(&pieces[i].mesh))
        });
        let around = |g: usize, seated: &dyn Fn(usize) -> bool| -> Vec<&TriBvh> {
            let (members, bb) = &groups[g];
            let own = of[members[0]];
            (0..n).filter(|&j| of[j] != own && seated(of[j]) && box_gap(bb, &pieces[j].bb) < REACH * size(&groups[g])).filter_map(|j| trees[j].as_ref()).collect()
        };
        loose.retain(|&g| {
            let own: Vec<&TriBvh> = groups[g].0.iter().filter_map(|&i| trees[i].as_ref()).collect();
            !is_threaded(&groups[g].1, &own, &around(g, &|_| true))
        });
        loop {
            let roots: Vec<usize> = loose.iter().map(|&g| of[groups[g].0[0]]).collect();
            let before = loose.len();
            loose.retain(|&g| !is_held(&groups[g].1, &around(g, &|root| !roots.contains(&root))));
            if loose.len() == before {
                break;
            }
        }

        // One finding for all copies of the same parts: (names, nearest part, pieces, gap, way) of the widest gap.
        let mut found: Vec<(String, &str, usize, f64, Vec3)> = Vec::new();
        for &g in &loose {
            let (members, bb) = &groups[g];
            let own = of[members[0]];
            let mut others: Vec<(f64, usize)> = (0..n).filter(|&j| of[j] != own).map(|j| (box_gap(bb, &pieces[j].bb), j)).collect();
            others.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut best = (FAR * main, usize::MAX, Vec3::ZERO);
            for &(least, j) in &others {
                if least >= best.0 {
                    break;
                }
                for &i in members {
                    if box_gap(&pieces[i].bb, &pieces[j].bb) < best.0 {
                        let (gap, from, to) = gap_between(&ready[i], &ready[j]);
                        if gap < best.0 {
                            best = (gap, j, to - from);
                        }
                    }
                }
            }
            if best.1 == usize::MAX || best.0 < SLACK * size(&groups[g]) {
                continue;
            }
            let mut names: Vec<&str> = members.iter().map(|&i| pieces[i].part).collect();
            names.sort_unstable();
            names.dedup();
            let more = names.len().saturating_sub(3);
            names.truncate(3);
            let names = if more > 0 { format!("{}+{more} more", names.join("+")) } else { names.join("+") };
            let to = pieces[best.1].part;
            match found.iter_mut().find(|f| f.0 == names) {
                Some(f) => {
                    f.2 += 1;
                    if best.0 > f.3 {
                        (f.1, f.3, f.4) = (to, best.0, best.2);
                    }
                }
                None => found.push((names, to, 1, best.0, best.2)),
            }
        }
        found
            .into_iter()
            .map(|(names, to, count, gap, way)| {
                let near = if to == names { "the rest of it".to_string() } else { to.to_string() };
                // Three figures that count, at any scale, and no minus in front of a zero.
                let places = (0..9).find(|&p| gap * 10f64.powi(p) >= 99.5).unwrap_or(9);
                let r = |v: f64| format!("{:.*}", places as usize, if v.abs() * 10f64.powi(places) < 0.5 { 0.0 } else { v });
                let message = if count == 1 {
                    format!("touches nothing; {near} is nearest, {} away: move({}, {}, {}) brings them together", r(gap), r(way.x), r(way.y), r(way.z))
                } else {
                    format!("{count} pieces touch nothing; {near} is nearest, up to {} away", r(gap))
                };
                LintFinding { severity: LintSeverity::Warn, code: "FLOATING_PART".into(), part: names, message }
            })
            .collect()
    }
}
