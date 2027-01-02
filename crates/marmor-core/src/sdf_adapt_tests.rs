use super::*;
use crate::sdf_body::{Cone, Cones};
use std::sync::Arc;

fn cone(a: Vec3, ra: f64, b: Vec3, rb: f64) -> Cone {
    Cone { a, ra, b, rb, blend: 0.0, squash: 1.0, cut: false }
}

fn body(list: Vec<Cone>) -> Sdf {
    Sdf::Cones(Arc::new(Cones::new(list, false)))
}

/// `off`: how far a vertex may lie off the surface.
fn made(s: &Sdf, voxel: f64, detail: f64, off: f64) -> PolyMesh {
    let m = mesh(s, s.bounds().expect("bounds"), voxel, detail, 0.0, &[], 1).expect("mesh");
    crate::sdf::sound(&m, voxel).expect("sound");
    assert!(m.faces.iter().all(|f| f.verts.len() <= 4));
    let most = m.verts.iter().fold(0.0f64, |a, v| a.fmax(s.at(*v).abs()));
    assert!(most < off, "a vertex lies {most} off the surface (at most {off}, detail {detail})");
    m
}

/// Mean edge of the faces near a point.
fn edge_near(m: &PolyMesh, at: Vec3, r: f64) -> f64 {
    let mut e = (0.0, 0.0);
    for f in m.faces.iter().filter(|f| (m.verts[f.verts[0]] - at).len() < r) {
        for k in 0..f.verts.len() {
            e = (e.0 + (m.verts[f.verts[k]] - m.verts[f.verts[(k + 1) % f.verts.len()]]).len(), e.1 + 1.0);
        }
    }
    e.0 / e.1.fmax(1.0)
}

#[test]
fn a_ball_is_closed_and_has_its_volume() {
    let m = made(&body(vec![cone(Vec3::ZERO, 1.0, Vec3::ZERO, 1.0)]), 0.2, 0.05, 0.004);
    let v = crate::invariants::MeshInvariants::compute(&m).signed_volume;
    assert!((v - 4.18879).abs() < 0.06, "{v}");
}

#[test]
fn a_thin_spike_on_a_large_body_gets_small_faces() {
    let s = body(vec![cone(Vec3::ZERO, 2.0, Vec3::ZERO, 2.0), cone(Vec3::new(0.0, 0.0, 1.9), 0.05, Vec3::new(0.3, 0.2, 3.5), 0.02)]);
    let m = made(&s, 0.4, 0.02, 0.004);
    let (calm, thin) = (edge_near(&m, Vec3::new(0.0, 0.0, -2.0), 1.0), edge_near(&m, Vec3::new(0.3, 0.2, 3.5), 0.4));
    assert!(calm > 6.0 * thin, "{calm} {thin}");
    assert!(m.aabb().max.z > 3.51, "the tip is there: {}", m.aabb().max.z);
    assert!(m.faces.len() < 20_000, "{}", m.faces.len());
}

#[test]
fn a_hollow_with_a_thin_wall_and_a_hole_keeps_its_wall() {
    let ball = |r| Arc::new(body(vec![cone(Vec3::ZERO, r, Vec3::ZERO, r)]));
    let hole = Arc::new(body(vec![cone(Vec3::ZERO, 0.3, Vec3::new(3.0, 1.0, 0.5), 0.3)]));
    let s = Sdf::Cut(Arc::new(Sdf::Cut(ball(1.0), ball(0.96), 0.0)), hole, 0.0);
    let m = made(&s, 0.3, 0.02, 0.01);
    // One hole in the shell: the outside and the inside are one sphere.
    let (v, f) = (m.verts.len() as i64, m.faces.len() as i64);
    let e = m.faces.iter().map(|f| f.verts.len() as i64).sum::<i64>() / 2;
    assert_eq!(v - e + f, 2);
}

#[test]
fn crossing_plates_at_odd_angles_stay_manifold() {
    let bar = |a: Vec3, b: Vec3| cone(a, 0.11, b, 0.07);
    let mut list = Vec::new();
    for i in 0..14 {
        let t = f64::from(i) * 0.73;
        list.push(bar(Vec3::new(t.fsin(), (1.7 * t).fcos(), 0.2 * t), Vec3::new((2.1 * t).fcos(), t.fcos(), 2.0 - 0.17 * t)));
    }
    for detail in [0.15, 0.06, 0.03] {
        // The bars are thinner than the largest cubes, and in a groove the slope has no one direction.
        made(&body(list.clone()), 0.15, detail, 0.8 * detail);
    }
}

#[test]
fn blocks_of_cones_give_the_field_of_the_plain_list() {
    for cuts in [false, true] {
        let mut list = Vec::new();
        for i in 0..240 {
            let t = f64::from(i) * 0.21;
            let p = |t: f64| Vec3::new(t.fcos(), t.fsin(), 0.05 * t) * (1.0 + 0.02 * t);
            let (a, b) = (p(t), p(t + 0.3));
            let squash = 0.5 + 0.1 * f64::from(i % 9);
            list.push(Cone { a, ra: 0.12, b, rb: 0.05, blend: 0.02 * f64::from(i % 4), squash, cut: cuts && i % 17 == 5 });
        }
        let c = Cones::new(list.clone(), false);
        for i in 0..4000 {
            let u = f64::from(i);
            let p = Vec3::new((u * 0.913).fsin(), (u * 0.717).fcos(), 0.4 + 0.6 * (u * 0.331).fsin()) * 2.0;
            let plain = list.iter().fold(1e9f64, |d, c| {
                let one = Cones::new(vec![Cone { cut: false, ..c.clone() }], false).at(p);
                let (x, y) = if c.cut { (d, -one) } else { (-d, -one) };
                let h = (c.blend - (x - y).abs()).fmax(0.0);
                let top = x.fmax(y) + if h > 0.0 { h * h / (4.0 * c.blend) } else { 0.0 };
                if c.cut { top } else { -top }
            });
            assert!((c.at(p) - plain).abs() < 1e-5, "{} {plain}", c.at(p));
        }
    }
}

#[test]
fn a_detail_larger_than_the_voxel_is_refused() {
    let s = body(vec![cone(Vec3::ZERO, 1.0, Vec3::ZERO, 1.0)]);
    assert!(mesh(&s, s.bounds().expect("bounds"), 0.1, 0.2, 0.0, &[], 1).is_err());
}

#[test]
fn crumbs_are_dropped_and_real_pieces_stay() {
    let ball = |x: f64, r: f64| cone(Vec3::new(x, 0.0, 0.0), r, Vec3::new(x, 0.0, 0.0), r);
    let m = made(&body(vec![ball(0.0, 1.0), ball(1.6, 0.08), ball(2.6, 0.4)]), 0.2, 0.05, 0.02);
    assert!(m.verts.iter().any(|v| v.x > 2.5), "the small ball is a piece of its own");
    assert!(!m.verts.iter().any(|v| v.x > 1.3 && v.x < 1.9), "the crumb is still there");
}

#[test]
fn crumbs_can_be_made_larger() {
    let ball = |x: f64, r: f64| cone(Vec3::new(x, 0.0, 0.0), r, Vec3::new(x, 0.0, 0.0), r);
    let s = body(vec![ball(0.0, 1.0), ball(1.6, 0.2), ball(2.6, 0.4)]);
    let most = |crumbs: f64| mesh(&s, s.bounds().expect("bounds"), 0.2, 0.05, crumbs, &[], 1).expect("mesh").verts.iter().filter(|v| v.x > 1.3).fold((false, false), |a, v| (a.0 || v.x < 1.9, a.1 || v.x > 2.1));
    assert_eq!(most(0.0), (true, true));
    assert_eq!(most(0.5), (false, true));
}

#[test]
fn sealed_slits_are_dropped_and_real_hollows_stay() {
    // Six thick walls round a flat hollow: 1.6 x 1.6 x 0.3 inside, volume about 0.77 (0.92 on a side).
    let bar = |a: Vec3, b: Vec3, r: f64| cone(a, r, b, r);
    let mut walls = Vec::new();
    for k in 0..9 {
        let y = -1.0 + 0.25 * f64::from(k);
        walls.push(bar(Vec3::new(-1.0, y, 0.4), Vec3::new(1.0, y, 0.4), 0.25));
        walls.push(bar(Vec3::new(-1.0, y, -0.4), Vec3::new(1.0, y, -0.4), 0.25));
    }
    for (x, y) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        let d = if y == 0.0 { Vec3::new(0.0, 1.0, 0.0) } else { Vec3::new(1.0, 0.0, 0.0) };
        walls.push(bar(Vec3::new(x, y, 0.0) - d, Vec3::new(x, y, 0.0) + d, 0.35));
    }
    let s = body(walls);
    let inside = |crumbs: f64| mesh(&s, s.bounds().expect("bounds"), 0.2, 0.05, crumbs, &[], 1).expect("mesh").verts.iter().any(|v| v.x.abs() < 0.5 && v.y.abs() < 0.5 && v.z.abs() < 0.3);
    assert!(inside(0.0), "the hollow is there");
    assert!(inside(0.3), "a real hollow stays although it is flat");
    assert!(!inside(1.2), "a hollow smaller than the crumbs is filled");
}

#[test]
fn a_fold_through_the_surface_is_eased_away() {
    let s = body(vec![cone(Vec3::ZERO, 1.0, Vec3::ZERO, 1.0)]);
    let mut m = made(&s, 0.2, 0.1, 0.01);
    let faces: Vec<Vec<u32>> = m.faces.iter().map(|f| f.verts.iter().map(|v| *v as u32).collect()).collect();
    // One point is pushed past its neighbours, so that its faces cross theirs.
    let top = (0..m.verts.len()).max_by(|a, b| m.verts[*a].z.total_cmp(&m.verts[*b].z)).expect("vertex");
    m.verts[top] += Vec3::new(0.35, 0.05, -0.03);
    assert!(crate::sdf::sound(&m, 0.1).is_err(), "the fold crosses the surface");
    untangle(&mut m, &faces, 0.1).expect("eased");
    crate::sdf::sound(&m, 0.1).expect("sound");
    let most = m.verts.iter().fold(0.0f64, |a, v| a.fmax(s.at(*v).abs()));
    assert!(most < 0.1, "a point lies {most} off the surface");
}
