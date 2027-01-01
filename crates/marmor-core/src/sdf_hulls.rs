//! Fields of bodies with flat faces: broken stone, ice, crystals. Each body is the convex hull of
//! its corners, with round edges; the distance is exact outside, so edges keep their radius.

use crate::box_tree::{BoxTree, WORTH};
use crate::bvh::closest_pt_on_tri;
use crate::fmath::Fmath;
use crate::hull::convex_hull_points_ex;
use crate::math::{Aabb, Vec3};

#[derive(Debug, Clone, PartialEq)]
struct Body {
    /// Faces of the kernel, the body without its round skin: normal, offset, triangles.
    faces: Vec<(Vec3, f64, Vec<[Vec3; 3]>)>,
    b: Aabb,
}

/// Bodies with flat faces side by side.
#[derive(Debug, Clone, PartialEq)]
pub struct Hulls {
    bodies: Vec<Body>,
    round: f64,
    mirror: bool,
    tree: Option<BoxTree>,
}

/// Flat faces of the hull of `points`: normal, offset, corners in order.
fn faces(points: &[Vec3]) -> Result<Vec<(Vec3, f64, Vec<Vec3>)>, String> {
    let m = convex_hull_points_ex(points, 0, true)?;
    Ok(m.faces
        .iter()
        .filter_map(|f| {
            let c: Vec<Vec3> = f.verts.iter().map(|&v| m.verts[v]).collect();
            let n = (1..c.len() - 1).fold(Vec3::ZERO, |n, i| n + (c[i] - c[0]).cross(c[i + 1] - c[0]));
            (n.len() > 1e-18).then(|| n.normalized()).map(|n| (n, c.iter().map(|p| p.dot(n)).fold(f64::NEG_INFINITY, Fmath::fmax), c))
        })
        .collect())
}

/// The corners of the body whose faces lie `d` further in, by the hull of the dual points.
fn shrunk(f: &[(Vec3, f64, Vec<Vec3>)], middle: Vec3, d: f64) -> Result<Vec<Vec3>, String> {
    let mut dual = Vec::with_capacity(f.len());
    for (n, o, _) in f {
        let h = o - middle.dot(*n) - d;
        if h <= 1e-9 {
            return Err(format!("round={d} is too much: a face lies only {:.4} from the middle", h + d));
        }
        dual.push(*n / h);
    }
    Ok(faces(&dual)?.iter().map(|(n, o, _)| middle + *n / *o).collect())
}

impl Hulls {
    pub fn new(corners: &[Vec<Vec3>], round: f64, mirror: bool) -> Result<Self, String> {
        let mut bodies = Vec::with_capacity(corners.len());
        for (i, c) in corners.iter().enumerate() {
            if c.len() < 4 {
                return Err(format!("body {i} has {} corners, a body needs four", c.len()));
            }
            let at = |e: String| format!("body {i}: {e}");
            let mut f = faces(c).map_err(at)?;
            if round > 0.0 {
                let all: Vec<Vec3> = f.iter().flat_map(|x| x.2.iter().copied()).collect();
                let middle = all.iter().fold(Vec3::ZERO, |s, p| s + *p) / all.len() as f64;
                f = faces(&shrunk(&f, middle, round).map_err(at)?).map_err(at)?;
            }
            let mut b = Aabb::empty();
            f.iter().flat_map(|x| &x.2).for_each(|p| b.include(*p));
            let b = Aabb { min: b.min - Vec3::splat(round), max: b.max + Vec3::splat(round) };
            bodies.push(Body { faces: f.into_iter().map(|(n, o, c)| (n, o, (1..c.len() - 1).map(|k| [c[0], c[k], c[k + 1]]).collect())).collect(), b });
        }
        if bodies.is_empty() {
            return Err("needs at least one body".into());
        }
        let tree = (bodies.len() >= WORTH).then(|| BoxTree::new(&bodies.iter().map(|s| s.b).collect::<Vec<_>>()));
        Ok(Self { bodies, round, mirror, tree })
    }

    fn one(&self, i: usize, p: Vec3) -> f64 {
        let faces = &self.bodies[i].faces;
        let inside = faces.iter().map(|(n, o, _)| p.dot(*n) - o).fold(f64::NEG_INFINITY, Fmath::fmax);
        if inside <= 0.0 {
            return inside - self.round;
        }
        // Only faces that look at the point can be the nearest ones.
        let near = faces.iter().filter(|(n, o, _)| p.dot(*n) > *o).flat_map(|f| &f.2).map(|t| (closest_pt_on_tri(p, t[0], t[1], t[2]) - p).len_sq());
        near.fold(f64::INFINITY, Fmath::fmin).sqrt() - self.round
    }

    pub fn at(&self, mut p: Vec3) -> f64 {
        if self.mirror {
            p.x = p.x.abs();
        }
        let mut d = 1e9f64;
        let mut see = |i: usize| {
            let b = &self.bodies[i].b;
            let o = (b.min - p).max(p - b.max).max(Vec3::ZERO).len();
            if o <= 0.0 || o < d {
                d = d.fmin(self.one(i, p));
            }
            d
        };
        match &self.tree {
            Some(t) => t.nearest(p, see),
            None => (0..self.bodies.len()).for_each(|i| {
                see(i);
            }),
        }
        d
    }

    pub(crate) fn bounds(&self) -> Aabb {
        let mut b = Aabb::empty();
        for s in &self.bodies {
            b.include(s.b.min);
            b.include(s.b.max);
        }
        if self.mirror {
            let w = b.max.x.abs().fmax(b.min.x.abs());
            (b.min.x, b.max.x) = (-w, w);
        }
        b
    }

    /// The thinnest body, measured across its flattest side.
    pub(crate) fn thinnest(&self) -> f64 {
        let across = |b: &Body| {
            let points = || b.faces.iter().flat_map(|f| f.2.iter().flatten());
            b.faces.iter().map(|(n, o, _)| o - points().map(|p| p.dot(*n)).fold(f64::INFINITY, Fmath::fmin)).fold(f64::INFINITY, Fmath::fmin)
        };
        self.bodies.iter().map(across).fold(f64::INFINITY, Fmath::fmin) + 2.0 * self.round
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(at: Vec3, h: f64) -> Vec<Vec3> {
        (0..8).map(|i| at + Vec3::new(if i & 1 == 0 { -h } else { h }, if i & 2 == 0 { -h } else { h }, if i & 4 == 0 { -h } else { h })).collect()
    }

    #[test]
    fn a_round_cube_has_flat_faces_and_round_edges() {
        let c = Hulls::new(&[cube(Vec3::ZERO, 1.0)], 0.2, false).expect("cube");
        let near = |p: Vec3, d: f64| assert!((c.at(p) - d).abs() < 1e-9, "{p:?}: {} instead of {d}", c.at(p));
        near(Vec3::new(1.0, 0.3, 0.2), 0.0);
        near(Vec3::new(3.0, 0.0, 0.0), 2.0);
        near(Vec3::ZERO, -1.0);
        // On the edge the skin is 0.2 from the line where the faces of the kernel meet.
        near(Vec3::new(1.0, 1.0, 0.0), 0.2 * 2f64.sqrt() - 0.2);
        near(Vec3::new(1.0, 1.0, 1.0), 0.2 * 3f64.sqrt() - 0.2);
        assert!((c.thinnest() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn many_bodies_give_what_each_gives_alone() {
        let rows: Vec<Vec<Vec3>> = (0..40).map(|i| cube(Vec3::new((i % 7) as f64 * 1.3, (i % 5) as f64 * 1.1, (i / 9) as f64 * 1.7), 0.3 + 0.01 * i as f64)).collect();
        let all = Hulls::new(&rows, 0.05, false).expect("all");
        let one: Vec<Hulls> = rows.iter().map(|r| Hulls::new(std::slice::from_ref(r), 0.05, false).expect("one")).collect();
        for i in 0..400 {
            let t = i as f64;
            let p = Vec3::new((t * 0.37) % 11.0 - 1.0, (t * 0.73) % 7.0 - 1.0, (t * 0.19) % 9.0 - 1.0);
            let want = one.iter().map(|h| h.at(p)).fold(f64::INFINITY, Fmath::fmin);
            assert!((all.at(p) - want).abs() < 1e-9 || (want < 0.0 && all.at(p) < 0.0), "{p:?}: {} instead of {want}", all.at(p));
        }
    }

    #[test]
    fn too_round_or_flat_is_refused() {
        assert!(Hulls::new(&[cube(Vec3::ZERO, 1.0)], 1.5, false).unwrap_err().contains("round"));
        assert!(Hulls::new(&[vec![Vec3::ZERO, Vec3::X, Vec3::Y]], 0.0, false).is_err());
    }
}
