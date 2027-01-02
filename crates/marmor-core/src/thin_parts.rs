//! Thin stems and many small pieces of a far level. A stem loses a good share of its volume when it
//! goes from eight sides to three, which looks like a broken shape to the usual check, so a carpet of
//! stems kept thousands of triangles on a level that should have three hundred. Here the surface may
//! lose that volume and gets it back by growing outwards; if that is not enough, the smallest pieces
//! go, as a far level of leaf cards leaves out whole cards.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// Below this a part has nothing to spare: a table would lose a leg.
const LEAST_TARGET: usize = 100;
/// A part of fewer pieces keeps them all.
const MANY: usize = 16;

/// A lighter version of the closed part `m`, about `target` triangles. `None` where no sound one is found.
pub(crate) fn lighten(m: &PolyMesh, target: usize, op: u32) -> Option<PolyMesh> {
    if target < LEAST_TARGET || m.surface {
        return None;
    }
    let mut tri = m.triangulated();
    tri.attrs = Default::default();
    tri.marks = Default::default();
    let (shell, count) = crate::separate::shell_ids(&tri);
    let mut volume = vec![0.0; count];
    for (f, s) in tri.faces.iter().zip(&shell) {
        let [a, b, c] = [0, 1, 2].map(|k| tri.verts[f.verts[k]]);
        volume[*s] += a.dot(b.cross(c)) / 6.0;
    }
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&a, &b| volume[b].total_cmp(&volume[a]).then(a.cmp(&b)));
    let shares: &[f64] = if count < MANY { &[1.0] } else { &[1.0, 0.7, 0.5, 0.35, 0.25] };
    let size = tri.aabb();
    shares.iter().find_map(|share| {
        let mut keep = vec![false; count];
        order.iter().take((count as f64 * share).ceil() as usize).for_each(|&s| keep[s] = true);
        let mut part = tri.clone();
        let mut ids = shell.iter();
        part.faces.retain(|_| ids.next().is_some_and(|&s| keep[s]));
        part.compact_unused_verts();
        let full = part.signed_volume();
        let mut out = if part.faces.len() <= target { part } else { collapse(&part, target, op)? };
        if out.faces.len() > target * 13 / 10 || !sound(&out) || !(0.35..1.25).contains(&(out.signed_volume() / full)) {
            return None;
        }
        let room = size.size().len() * 0.12;
        let now = out.aabb();
        if (size.min - now.min).len() > room || (size.max - now.max).len() > room {
            return None;
        }
        grow(&mut out, full);
        sound(&out).then_some(out)
    })
}

fn sound(m: &PolyMesh) -> bool {
    let i = MeshInvariants::compute(m);
    i.nan_verts == 0 && i.non_manifold_edges == 0 && i.watertight && i.signed_volume > 0.0
}

fn collapse(m: &PolyMesh, target: usize, op: u32) -> Option<PolyMesh> {
    let how = crate::decimate_collapse::CollapseOpts {
        ratio: (target as f64 / m.faces.len() as f64).clamp(0.01, 1.0),
        target_faces: Some(target),
        weights: None,
        symmetry: None,
        triangulate: true,
        edges: None,
        poses: &[],
        keep_uvs: false,
        detail: None,
    };
    crate::decimate_qem::decimate_blender(m, &how, op).ok()
}

/// Move the surface outwards until the part has the volume `full` again, at most by a third of its
/// mean thickness.
fn grow(m: &mut PolyMesh, full: f64) {
    let mut normal = vec![Vec3::ZERO; m.verts.len()];
    let mut area = 0.0;
    for f in &m.faces {
        let [a, b, c] = [0, 1, 2].map(|k| m.verts[f.verts[k]]);
        let n = (b - a).cross(c - a);
        area += n.len() * 0.5;
        f.verts.iter().for_each(|&v| normal[v] += n);
    }
    let volume = m.signed_volume();
    if area <= 0.0 || volume >= full {
        return;
    }
    let way = ((full - volume) / area).fmin(volume / area * 2.0 / 3.0);
    for (v, n) in m.verts.iter_mut().zip(&normal) {
        let l = n.len();
        if l > 0.0 {
            *v += *n * (way / l);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` upright stems side by side, each round and a little thicker than the one before.
    fn stems(n: usize, sides: usize, rings: usize) -> PolyMesh {
        let mut m = PolyMesh::new();
        for i in 0..n {
            let r = 0.05 + 0.0005 * i as f64;
            let first = m.verts.len();
            for k in 0..=rings {
                for s in 0..sides {
                    let a = std::f64::consts::TAU * s as f64 / sides as f64;
                    // A light bend, so that the rings are needed.
                    let z = k as f64 / rings as f64;
                    m.verts.push(Vec3::new(((i * 7) % n) as f64 * 0.3 + r * a.fcos() + 0.1 * (z * 3.0).fsin(), r * a.fsin(), z * 2.0));
                }
            }
            let at = |k: usize, s: usize| first + k * sides + s % sides;
            for k in 0..rings {
                for s in 0..sides {
                    m.faces.push(crate::mesh::Face::new(vec![at(k, s), at(k, s + 1), at(k + 1, s + 1)], 0, 0));
                    m.faces.push(crate::mesh::Face::new(vec![at(k, s), at(k + 1, s + 1), at(k + 1, s)], 0, 0));
                }
            }
            for s in 1..sides - 1 {
                m.faces.push(crate::mesh::Face::new(vec![at(0, 0), at(0, s + 1), at(0, s)], 0, 0));
                m.faces.push(crate::mesh::Face::new(vec![at(rings, 0), at(rings, s), at(rings, s + 1)], 0, 0));
            }
        }
        m
    }

    #[test]
    fn stems_get_light_and_keep_their_volume() {
        let m = stems(40, 8, 10);
        assert!(sound(&m));
        let out = lighten(&m, 1100, 0).expect("a light carpet");
        assert!(out.faces.len() <= 1430, "{} of {}", out.faces.len(), m.faces.len());
        assert!(sound(&out));
        let share = out.signed_volume() / m.signed_volume();
        assert!((0.8..1.2).contains(&share), "{share}");
    }

    #[test]
    fn the_smallest_pieces_go_when_all_of_them_are_too_many() {
        let m = stems(60, 8, 10);
        // 60 closed stems need 240 triangles at the very least.
        let out = lighten(&m, 150, 0).expect("a lighter carpet");
        assert!(out.faces.len() <= 195, "{} of {}", out.faces.len(), m.faces.len());
        let left = crate::separate::shell_ids(&out).1;
        assert!((15..60).contains(&left), "{left} stems");
        assert!((m.aabb().size() - out.aabb().size()).len() < m.aabb().size().len() * 0.2);
    }

    #[test]
    fn a_part_of_few_triangles_or_few_pieces_stays_whole() {
        assert!(lighten(&stems(5, 8, 10), 60, 0).is_none());
        if let Some(p) = lighten(&stems(5, 8, 10), 150, 0) {
            assert_eq!(crate::separate::shell_ids(&p).1, 5);
        }
    }
}
