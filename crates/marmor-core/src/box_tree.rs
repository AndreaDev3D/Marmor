//! A tree of boxes round anything that has a distance: finds the nearest of thousands of plates
//! or limbs without asking all of them. The answer is the same as from asking them one by one.

use crate::math::{Aabb, Vec3};

/// Things in one leaf.
const LEAF: usize = 4;
/// Below this many things a plain walk over the list is as fast.
pub(crate) const WORTH: usize = 12;

#[derive(Debug, Clone, PartialEq)]
struct Node {
    b: Aabb,
    /// A leaf holds `order[at..at + n]`; otherwise (`n == 0`) the children are `at` and `at + 1`.
    at: u32,
    n: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BoxTree {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

/// Squared distance from a point to a box, 0 inside.
fn outside(b: &Aabb, p: Vec3) -> f64 {
    (b.min - p).max(p - b.max).max(Vec3::ZERO).len_sq()
}

impl BoxTree {
    pub(crate) fn new(boxes: &[Aabb]) -> Self {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let mut nodes = vec![Node { b: Aabb::empty(), at: 0, n: 0 }];
        let mut todo = vec![(0usize, 0usize, boxes.len())];
        while let Some((node, lo, hi)) = todo.pop() {
            let (mut b, mut mids) = (Aabb::empty(), Aabb::empty());
            for &i in &order[lo..hi] {
                let x = &boxes[i as usize];
                b.include(x.min);
                b.include(x.max);
                mids.include((x.min + x.max) * 0.5);
            }
            let size = mids.size();
            if hi - lo <= LEAF || size.len_sq() <= 0.0 {
                nodes[node] = Node { b, at: lo as u32, n: (hi - lo) as u32 };
                continue;
            }
            let key = |i: u32| {
                let m = boxes[i as usize].min + boxes[i as usize].max;
                if size.x >= size.y && size.x >= size.z { m.x } else if size.y >= size.z { m.y } else { m.z }
            };
            let mid = (lo + hi) / 2;
            order[lo..hi].sort_by(|&a, &b| key(a).total_cmp(&key(b)).then(a.cmp(&b)));
            let at = nodes.len();
            nodes[node] = Node { b, at: at as u32, n: 0 };
            nodes.push(Node { b: Aabb::empty(), at: 0, n: 0 });
            nodes.push(Node { b: Aabb::empty(), at: 0, n: 0 });
            todo.push((at, lo, mid));
            todo.push((at + 1, mid, hi));
        }
        Self { nodes, order }
    }

    /// Asks `see` for every thing whose box is not further away than what `see` last answered
    /// (its best distance so far); near boxes come first.
    pub(crate) fn nearest(&self, p: Vec3, mut see: impl FnMut(usize) -> f64) {
        let mut best = f64::INFINITY;
        // The halves are equal, so 32 levels hold more things than there are numbers for them.
        let mut stack = [(0u32, 0.0f64); 40];
        stack[0] = (0, outside(&self.nodes[0].b, p));
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (i, d2) = stack[top];
            // A point inside a box is always worth a look: distances are negative in there.
            if d2 > 0.0 && best < 0.0 || d2 > best * best * (1.0 + 1e-12) {
                continue;
            }
            let node = &self.nodes[i as usize];
            if node.n > 0 {
                for &k in &self.order[node.at as usize..(node.at + node.n) as usize] {
                    best = see(k as usize);
                }
                continue;
            }
            let (a, b) = (node.at, node.at + 1);
            let (da, db) = (outside(&self.nodes[a as usize].b, p), outside(&self.nodes[b as usize].b, p));
            let (far, near) = if da <= db { ((b, db), (a, da)) } else { ((a, da), (b, db)) };
            stack[top] = far;
            stack[top + 1] = near;
            top += 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::fmath::Fmath;
    use super::*;
    use crate::sdf_body::{Cone, Cones, Plates};

    /// Numbers that look random and are the same in every run.
    fn dice(n: &mut u64) -> f64 {
        *n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (*n >> 33) as f64 / (1u64 << 31) as f64
    }
    fn point(n: &mut u64, size: f64) -> Vec3 {
        Vec3::new(dice(n) * size, dice(n) * size, dice(n) * size)
    }

    #[test]
    fn many_plates_answer_like_each_of_them_alone() {
        let n = &mut 7;
        let outlines: Vec<Vec<Vec3>> = (0..300)
            .map(|_| {
                let c = point(n, 10.0);
                (0..3).map(|_| c + point(n, 1.0)).collect()
            })
            .collect();
        let all = Plates::new(&outlines, 0.05, 0.1, false).expect("plates");
        let one: Vec<Plates> = outlines.iter().map(|o| Plates::new(std::slice::from_ref(o), 0.05, 0.1, false).expect("plate")).collect();
        for _ in 0..2000 {
            let p = point(n, 12.0);
            assert_eq!(all.at(p), one.iter().fold(1e9, |d, s| s.at(p).fmin(d)), "{p:?}");
        }
    }

    #[test]
    fn a_long_list_of_cones_answers_like_the_plain_sum() {
        let n = &mut 11;
        let mut at = Vec3::ZERO;
        let list: Vec<Cone> = (0..900)
            .map(|i| {
                let a = if i % 30 == 0 { point(n, 20.0) } else { at };
                at = a + point(n, 1.0) - Vec3::splat(0.5);
                Cone { a, ra: 0.1 + 0.2 * dice(n), b: at, rb: 0.1 + 0.2 * dice(n), blend: 0.05, squash: 1.0, cut: false }
            })
            .collect();
        let all = Cones::new(list.clone(), false);
        // Lists this short walk over their cones without any short cut.
        let parts: Vec<Cones> = list.chunks(16).map(|c| Cones::new(c.to_vec(), false)).collect();
        for _ in 0..3000 {
            let p = point(n, 22.0);
            let (d, least) = (all.at(p), parts.iter().fold(f64::INFINITY, |m, c| m.fmin(c.at(p))));
            // A blend only ever adds, and never more than a quarter of its width for each limb near it.
            assert!(d <= least + 1e-9 && d > least - 0.05, "{p:?}: {d} against {least}");
        }
    }

    #[test]
    fn nearest_visits_what_it_must() {
        let n = &mut 3;
        let boxes: Vec<Aabb> = (0..500)
            .map(|_| {
                let a = point(n, 10.0);
                Aabb { min: a, max: a + point(n, 0.5) }
            })
            .collect();
        let tree = BoxTree::new(&boxes);
        for _ in 0..1000 {
            let p = point(n, 12.0);
            let (mut best, mut seen) = (f64::INFINITY, 0);
            tree.nearest(p, |i| {
                seen += 1;
                best = best.fmin(outside(&boxes[i], p).sqrt());
                best
            });
            assert_eq!(best, boxes.iter().fold(f64::INFINITY, |m, b| m.fmin(outside(b, p).sqrt())));
            assert!(seen < 200, "{seen} of 500 boxes looked at");
        }
    }
}
