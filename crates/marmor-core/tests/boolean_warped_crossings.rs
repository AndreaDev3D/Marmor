//! A cut through a lofted (warped) wall puts every crossing on the true surfaces: where a tool
//! edge pierces the wall, on the plane of the wall triangle it pierces, not on the plane of the
//! other triangle of the same warped quad.
//!
//! The fast kernel splits a tool triangle by the whole plane of each wall triangle it meets. The
//! two triangles of a fine loft's quad are 1e-4 rad apart, so whichever came first in the cut
//! order (which follows the last bits of the input: Linux's and Windows' `hypot` differ there)
//! set the crossing, up to 4e-6 off the wall, and the clean-up then kept or dropped rim points by
//! that accident: 100 rim points on Windows, 99 on Linux, against 96 true ones.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, BoolOp};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_cylinder, make_loft};
use marmor_core::selector::EdgeSelector;
use std::f64::consts::PI;

/// The lofted hull of `bevel_general.rs`: elliptical sections whose radii swell in the middle.
fn hull() -> PolyMesh {
    let mut secs = Vec::new();
    for i in 0..=8 {
        let z = -2.0 + 0.5 * i as f64;
        let rx = 0.8 + 0.35 * (z * PI / 4.0).fcos();
        let ry = 0.6 + 0.25 * (z * PI / 4.0).fcos();
        let ring: Vec<(f64, f64)> = (0..48)
            .map(|k| {
                let a = 2.0 * PI * k as f64 / 48.0;
                (rx * a.fcos(), ry * a.fsin())
            })
            .collect();
        secs.push((z, ring));
    }
    make_loft(&secs, 48, 1).expect("loft")
}

fn tool() -> PolyMesh {
    let mut c = make_cylinder(0.25, 4.0, 32, 1);
    c.rotate_deg(0.0, 90.0, 0.0);
    c
}

fn tris(m: &PolyMesh) -> Vec<[Vec3; 3]> {
    (0..m.faces.len()).flat_map(|fi| m.triangulate_face(fi).into_iter().map(|[a, b, c]| [m.verts[a], m.verts[b], m.verts[c]])).collect()
}

fn dist_to_tri(p: Vec3, [a, b, c]: [Vec3; 3]) -> f64 {
    // Closest point on a triangle (Ericson).
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.len();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return bp.len();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (p - (a + ab * (d1 / (d1 - d3)))).len();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return cp.len();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (p - (a + ac * (d2 / (d2 - d6)))).len();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return (p - (b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))))).len();
    }
    let denom = 1.0 / (va + vb + vc);
    (p - (a + ab * (vb * denom) + ac * (vc * denom))).len()
}

fn rim(cut: &PolyMesh) -> Vec<(usize, usize)> {
    let mut s = EdgeSelector::Sharp { min_deg: 30.0 };
    for (axis, l, h) in [('x', -3.0, 3.0), ('y', -0.4, 0.4), ('z', -0.4, 0.4)] {
        s = EdgeSelector::And(Box::new(s), Box::new(EdgeSelector::CoordGt { axis, val: l }));
        s = EdgeSelector::And(Box::new(s), Box::new(EdgeSelector::CoordLt { axis, val: h }));
    }
    s.select(cut)
}

/// The rim is exactly the intersection of the two surfaces, worked out independently in rational
/// arithmetic by `fixtures/lofted_hole_rim/truth.py` (from the same input points,
/// `inputs.txt`) into `rim_points.txt`: the 32 cylinder edges piercing the hull's triangles (64
/// points) plus the hull's ring, rung and quad-diagonal edges crossing the cylinder's sides (39),
/// 103 crossings of which 7 pairs coincide (cylinder edges at y or z = +-0.25 meeting a hull
/// edge), so 96 rim points. A crossing of the diagonal a flat cylinder side is cut along is not a
/// rim point: the side is one plane and the rim runs straight across it. Every rim point must
/// match one of the 96 and every one of the 96 must be on the rim (within 1e-9: the input points
/// differ by 1e-15 between platforms' maths), and each lies on both surfaces to rounding.
#[test]
fn every_rim_point_of_a_hole_through_a_lofted_wall_is_on_both_surfaces() {
    let (h, c) = (hull(), tool());
    let cut = boolean_op(&h, &c, BoolOp::Difference, Some("hole"), 2).expect("cut");
    let edges = rim(&cut);
    let mut pts: Vec<usize> = edges.iter().flat_map(|&(a, b)| [a, b]).collect();
    pts.sort_unstable();
    pts.dedup();
    let wall = tris(&h);
    let sides: Vec<(Vec3, f64)> = (0..c.faces.len())
        .filter(|&fi| c.faces[fi].verts.len() == 4)
        .map(|fi| {
            let n = c.face_normal(fi);
            (n, n.dot(c.verts[c.faces[fi].verts[0]]))
        })
        .collect();
    for &v in &pts {
        let p = cut.verts[v];
        let off_wall = wall.iter().map(|&t| dist_to_tri(p, t)).fold(f64::INFINITY, f64::fmin);
        let off_hole = sides.iter().map(|&(n, w)| (n.dot(p) - w).abs()).fold(f64::INFINITY, f64::fmin);
        assert!(off_wall < 1e-12 && off_hole < 1e-12, "rim point {p:?}: {off_wall:e} off the wall, {off_hole:e} off the hole");
    }
    let want: Vec<Vec3> = include_str!("fixtures/lofted_hole_rim/rim_points.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let x: Vec<f64> = l.split_whitespace().take(3).map(|s| s.parse().expect("number")).collect();
            Vec3::new(x[0], x[1], x[2])
        })
        .collect();
    assert_eq!(want.len(), 96);
    let got: Vec<Vec3> = pts.iter().map(|&v| cut.verts[v]).collect();
    let nearest = |p: Vec3, set: &[Vec3]| set.iter().map(|&q| (q - p).len()).fold(f64::INFINITY, f64::fmin);
    let missing: Vec<Vec3> = want.iter().copied().filter(|&p| nearest(p, &got) > 1e-9).collect();
    let extra: Vec<Vec3> = got.iter().copied().filter(|&p| nearest(p, &want) > 1e-9).collect();
    assert!(missing.is_empty() && extra.is_empty(), "rim points missing: {missing:?}\nnot on the true rim: {extra:?}");
    assert_eq!((edges.len(), pts.len()), (96, 96));
}

/// The case found: the cylinder edge at 22.5 degrees pierces wall quad (ring 4, step 1) 1.9e-4
/// from the quad's diagonal, on its second triangle. Its point C is on that triangle's plane;
/// P, where the rim crosses the diagonal, stays (the rim bends there, from one triangle's plane
/// to the other's); and the rim goes on from P along the first triangle's plane.
#[test]
fn a_crossing_beside_a_warped_quads_diagonal_is_on_the_triangle_it_pierces() {
    let (h, c) = (hull(), tool());
    let cut = boolean_op(&h, &c, BoolOp::Difference, Some("hole"), 2).expect("cut");
    // The quad's corners (loft points are ring-major, 48 per ring) and its two triangles, split
    // along its shorter diagonal 1-3.
    let q = [4 * 48 + 1, 4 * 48 + 2, 5 * 48 + 2, 5 * 48 + 1].map(|i| h.verts[i]);
    assert!((q[0] - q[2]).len() > (q[1] - q[3]).len());
    let plane = |a: Vec3, b: Vec3, c: Vec3| {
        let n = (b - a).cross(c - a).normalized();
        (n, n.dot(a))
    };
    let (n013, w013) = plane(q[0], q[1], q[3]);
    let (n123, w123) = plane(q[1], q[2], q[3]);
    // C: the cylinder edge (y, z) = 0.25 (cos, sin) 22.5 deg, along x, on triangle 1-2-3's plane.
    let (y, z) = (0.25 * (PI / 8.0).fcos(), 0.25 * (PI / 8.0).fsin());
    let cx = (w123 - n123.y * y - n123.z * z) / n123.x;
    let want_c = Vec3::new(cx, y, z);
    let near = |p: Vec3| cut.verts.iter().map(|&v| (v - p).len()).fold(f64::INFINITY, f64::fmin);
    assert!(near(want_c) < 1e-12, "C missing: nearest point {:e} away", near(want_c));
    // Not on the other triangle's plane, 7.6e-8 away along the edge (Windows put it there).
    let wrong_c = Vec3::new((w013 - n013.y * y - n013.z * z) / n013.x, y, z);
    assert!((want_c - wrong_c).len() > 5e-8 && near(wrong_c) > 5e-8);
    // P: on the diagonal and on the rim, with the rim's next point off the line C-P (a bend).
    let edges = rim(&cut);
    let ci = (0..cut.verts.len()).min_by(|&a, &b| (cut.verts[a] - want_c).len().total_cmp(&(cut.verts[b] - want_c).len())).expect("points");
    let next = |from: usize, not: usize| edges.iter().find_map(|&(a, b)| if a == from && b != not { Some(b) } else if b == from && a != not { Some(a) } else { None });
    let mut pi = None;
    for &(a, b) in &edges {
        for (u, v) in [(a, b), (b, a)] {
            if u == ci {
                let d = cut.verts[v] - q[1];
                let diag = q[3] - q[1];
                if d.cross(diag).len() / diag.len() < 1e-12 {
                    pi = Some(v);
                }
            }
        }
    }
    let pi = pi.expect("the rim point P on the diagonal next to C");
    let qi = next(pi, ci).expect("the rim goes on from P");
    let (pc, pp, pq) = (cut.verts[ci], cut.verts[pi], cut.verts[qi]);
    let off_line = (pp - pc).cross(pq - pc).len() / (pq - pc).len();
    assert!(off_line > 1e-8, "the rim must bend at P (off the line C-Q by {off_line:e})");
    // From P on the rim lies on triangle 0-1-3's plane.
    assert!((n013.dot(pq) - w013).abs() < 1e-12, "the rim after P is {:e} off triangle 0-1-3", (n013.dot(pq) - w013).abs());
}
