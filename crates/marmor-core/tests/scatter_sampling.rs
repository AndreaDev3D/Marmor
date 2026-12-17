//! Point distribution and sampling queries (parity backlog N1, N2).

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::primitives::{make_box, make_sphere};
use marmor_core::sampling::{self as smp, MeshSampler};
use marmor_core::scatter::{self as sc, SurfaceMode, SurfaceOpts, VolumeMode, VolumeOpts};

fn surf(count: Option<usize>, mode: SurfaceMode, min_dist: Option<f64>, seed: f64) -> SurfaceOpts {
    SurfaceOpts { count, density: None, mode, min_dist, seed, faces: None, smooth_normals: false }
}

#[test]
fn random_scatter_is_on_the_surface_exact_count_and_deterministic() {
    let b = make_box(2.0, 1.0, 0.5, 1);
    let s = MeshSampler::new(&b);
    let pts = sc::scatter_surface(&b, &surf(Some(500), SurfaceMode::Random, None, 7.0), |_, _| Ok(1.0)).unwrap();
    assert_eq!(pts.len(), 500);
    for p in &pts {
        let h = s.closest(p.pos).unwrap();
        assert!(h.dist < 1e-9, "point off the surface by {}", h.dist);
        assert!((p.normal.len() - 1.0).abs() < 1e-9);
        // Face normal of a box is axis aligned and points away from the centre.
        assert!(p.normal.dot(p.pos) > 0.0);
    }
    let again = sc::scatter_surface(&b, &surf(Some(500), SurfaceMode::Random, None, 7.0), |_, _| Ok(1.0)).unwrap();
    assert!(pts.iter().zip(&again).all(|(a, b)| a.pos.x.to_bits() == b.pos.x.to_bits() && a.pos.z.to_bits() == b.pos.z.to_bits()));
    let other = sc::scatter_surface(&b, &surf(Some(500), SurfaceMode::Random, None, 8.0), |_, _| Ok(1.0)).unwrap();
    assert!(pts.iter().zip(&other).filter(|(a, b)| a.pos == b.pos).count() < 5);
}

#[test]
fn random_scatter_is_uniform_by_area() {
    // Top + bottom faces are 2*1*2 = 4 of the total 4 + 2*(2*0.5) + 2*(1*0.5) = 7.
    let b = make_box(2.0, 1.0, 0.5, 1);
    let n = 7000;
    let pts = sc::scatter_surface(&b, &surf(Some(n), SurfaceMode::Random, None, 1.0), |_, _| Ok(1.0)).unwrap();
    let caps = pts.iter().filter(|p| p.normal.z.abs() > 0.5).count() as f64 / n as f64;
    assert!((caps - 4.0 / 7.0).abs() < 0.02, "cap fraction {caps}");
    // Within the top face the points spread evenly over x.
    let top: Vec<_> = pts.iter().filter(|p| p.normal.z > 0.5).collect();
    let left = top.iter().filter(|p| p.pos.x < 0.0).count() as f64 / top.len() as f64;
    assert!((left - 0.5).abs() < 0.04, "left half fraction {left}");
}

#[test]
fn selection_and_density_factor_limit_the_points() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let mut top = vec![false; b.faces.len()];
    for (i, f) in b.faces.iter().enumerate() {
        top[i] = f.has_tag("top");
    }
    let o = SurfaceOpts { faces: Some(top), ..surf(Some(200), SurfaceMode::Random, None, 3.0) };
    let pts = sc::scatter_surface(&b, &o, |_, _| Ok(1.0)).unwrap();
    assert_eq!(pts.len(), 200);
    assert!(pts.iter().all(|p| (p.pos.z - 0.5).abs() < 1e-12));
    // Density factor 0 on x < 0 keeps every point on x >= 0.
    let pts = sc::scatter_surface(&b, &o, |p, _| Ok(if p.x < 0.0 { 0.0 } else { 1.0 })).unwrap();
    assert_eq!(pts.len(), 200);
    assert!(pts.iter().all(|p| p.pos.x >= 0.0));
    // Density per area: 50 per unit area on the 4-unit top face.
    let o = SurfaceOpts { count: None, density: Some(50.0), ..o };
    assert_eq!(sc::scatter_surface(&b, &o, |_, _| Ok(1.0)).unwrap().len(), 200);
}

fn min_pair_dist(pts: &[sc::OrientedPoint]) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            best = best.fmin((pts[i].pos - pts[j].pos).len());
        }
    }
    best
}

#[test]
fn poisson_scatter_keeps_the_minimum_distance() {
    let s = make_sphere(1.0, 32, 16, 1);
    let pts = sc::scatter_surface(&s, &surf(Some(150), SurfaceMode::Poisson, Some(0.2), 4.0), |_, _| Ok(1.0)).unwrap();
    assert_eq!(pts.len(), 150, "the target count fits easily (about 0.7 * 12.5 / 0.04 = 220 saturate)");
    assert!(min_pair_dist(&pts) >= 0.2);
    // Without a count the disk packing saturates: many more points, still apart.
    let o = SurfaceOpts { count: None, density: Some(2000.0), ..surf(None, SurfaceMode::Poisson, Some(0.2), 4.0) };
    let full = sc::scatter_surface(&s, &o, |_, _| Ok(1.0)).unwrap();
    assert!(full.len() > 180 && full.len() < 400, "{}", full.len());
    assert!(min_pair_dist(&full) >= 0.2);
    // Count only: the distance comes from the count and the points are better spread than random.
    let p = sc::scatter_surface(&s, &surf(Some(100), SurfaceMode::Poisson, None, 2.0), |_, _| Ok(1.0)).unwrap();
    let r = sc::scatter_surface(&s, &surf(Some(100), SurfaceMode::Random, None, 2.0), |_, _| Ok(1.0)).unwrap();
    assert_eq!(p.len(), 100);
    assert!(min_pair_dist(&p) > 2.0 * min_pair_dist(&r));
}

#[test]
fn volume_scatter_random_and_grid() {
    let s = make_sphere(1.0, 48, 24, 1);
    let sm = MeshSampler::new(&s);
    let o = VolumeOpts { mode: VolumeMode::Random, count: Some(4000), density: None, spacing: None, seed: 5.0 };
    let pts = sc::scatter_volume(&s, &o).unwrap();
    assert_eq!(pts.len(), 4000);
    assert!(pts.iter().all(|p| sm.inside(p.pos) && p.pos.len() < 1.0));
    // Uniform in volume: 1/8 of the points within half the radius, mean at the centre.
    let inner = pts.iter().filter(|p| p.pos.len() < 0.5).count() as f64 / 4000.0;
    assert!((inner - 0.125).abs() < 0.02, "inner fraction {inner}");
    let mean = pts.iter().fold(Vec3::ZERO, |a, p| a + p.pos) / 4000.0;
    assert!(mean.len() < 0.05);
    assert_eq!(sc::scatter_volume(&s, &o).unwrap(), pts);
    // Grid of spacing 0.25 in a 1 x 1 x 1 box: 5 nodes per axis fit, all strictly inside.
    let b = make_box(1.1, 1.1, 1.1, 1);
    let g = VolumeOpts { mode: VolumeMode::Grid, count: None, density: None, spacing: Some(0.25), seed: 0.0 };
    let gp = sc::scatter_volume(&b, &g).unwrap();
    assert_eq!(gp.len(), 125);
    assert!(gp.iter().all(|p| p.pos.x.abs() <= 0.5 + 1e-12));
    // Blender 5.1's Distribute Points in Volume (Grid) on a 2 x 2 x 2 cube: 125 / 343 / 27 points
    // for spacing 0.5 / 0.3 / 0.7 (the lattice is centred and points on the surface count, so the
    // 0.5 lattice keeps its layers at +-1 on every side).
    let cube = make_box(2.0, 2.0, 2.0, 1);
    for (h, n, extent) in [(0.5, 125, 1.0), (0.3, 343, 0.9), (0.7, 27, 0.7)] {
        let gp = sc::scatter_volume(&cube, &VolumeOpts { spacing: Some(h), ..g.clone() }).unwrap();
        assert_eq!(gp.len(), n, "spacing {h}");
        let max = gp.iter().map(|p| p.pos.x.fmax(p.pos.y).fmax(p.pos.z)).fold(f64::MIN, f64::fmax);
        let min = gp.iter().map(|p| p.pos.x.fmin(p.pos.y).fmin(p.pos.z)).fold(f64::MAX, f64::fmin);
        assert!((max - extent).abs() < 1e-9 && (min + extent).abs() < 1e-9, "spacing {h}: {min}..{max}");
        // The same box elsewhere gets the same lattice, moved with it.
        let mut moved = cube.clone();
        moved.translate(Vec3::new(0.37, -1.3, 2.0));
        assert_eq!(sc::scatter_volume(&moved, &VolumeOpts { spacing: Some(h), ..g.clone() }).unwrap().len(), n);
    }
    // An L-shaped part: grid nodes only inside the material.
    let l = marmor_core::boolean::boolean_op(&make_box(2.0, 2.0, 1.0, 1), &{
        let mut c = make_box(1.0, 1.0, 2.0, 2);
        c.translate(Vec3::new(0.5, 0.5, 0.0));
        c
    }, marmor_core::boolean::BoolOp::Difference, None, 3)
    .unwrap();
    let lp = sc::scatter_volume(&l, &VolumeOpts { spacing: Some(0.2), ..g }).unwrap();
    assert!(lp.iter().all(|p| !(p.pos.x > 0.0 && p.pos.y > 0.0)));
    assert!(!lp.is_empty());
    assert!(sc::scatter_volume(&marmor_core::surface::make_plane(1.0, 1.0, 1).unwrap(), &o).is_err());
}

#[test]
fn points_of_elements() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let v = sc::points_of(&b, sc::Element::Verts, None);
    let e = sc::points_of(&b, sc::Element::Edges, None);
    let f = sc::points_of(&b, sc::Element::Faces, None);
    assert_eq!((v.len(), e.len(), f.len()), (8, 12, 6));
    // Vertex normals of a cube point along the diagonals, edge normals between two faces.
    assert!(v.iter().all(|p| (p.normal.dot(p.pos.normalized()) - 1.0).abs() < 1e-9));
    assert!(e.iter().all(|p| (p.normal.len() - 1.0).abs() < 1e-9 && (p.pos.len() - 0.5f64.sqrt()).abs() < 1e-9));
    assert!(f.iter().all(|p| (p.pos - p.normal * 0.5).len() < 1e-12));
}

#[test]
fn sampling_queries_and_measures() {
    let b = make_box(2.0, 1.0, 0.5, 1);
    let s = MeshSampler::new(&b);
    let h = s.raycast(Vec3::new(0.3, 0.1, 5.0), Vec3::new(0.0, 0.0, -2.0)).unwrap();
    assert!((h.point - Vec3::new(0.3, 0.1, 0.25)).len() < 1e-12);
    assert!((h.dist - 4.75).abs() < 1e-12);
    assert!((h.normal - Vec3::Z).len() < 1e-12);
    assert!(s.raycast(Vec3::new(3.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0)).is_none());
    let c = s.closest(Vec3::new(0.2, 2.0, 0.0)).unwrap();
    assert!((c.dist - 1.5).abs() < 1e-12 && (c.normal - Vec3::Y).len() < 1e-12);
    assert!(s.inside(Vec3::new(0.9, 0.4, 0.2)) && !s.inside(Vec3::new(1.1, 0.0, 0.0)));
    assert!((smp::volume(&b) - 1.0).abs() < 1e-12);
    assert!((smp::area(&b) - 7.0).abs() < 1e-12);
    let mut m = make_box(1.0, 1.0, 1.0, 1);
    m.translate(Vec3::new(1.0, 2.0, 3.0));
    assert!((smp::centroid(&m) - Vec3::new(1.0, 2.0, 3.0)).len() < 1e-12);
    // Sphere: smooth normals at a sampled point are radial.
    let sp = make_sphere(1.0, 32, 16, 1);
    let ss = MeshSampler::new(&sp);
    let q = ss.closest(Vec3::new(0.3, 0.5, 2.0)).unwrap();
    assert!(q.smooth_normal.dot(q.point.normalized()) > 0.999);
}

#[test]
fn alignment_and_euler_round_trip() {
    for n in [Vec3::Z, -Vec3::Z, Vec3::X, Vec3::new(0.3, -0.5, 0.8).normalized(), Vec3::new(-0.2, 0.1, -0.97).normalized()] {
        let r = smp::align_z_to(n);
        assert!((Vec3::Z.mul_mat3(&r) - n).len() < 1e-12, "align {n:?}");
        let e = sc::euler_xyz_deg(&r);
        let back = Vec3::euler_xyz_deg_matrix(e.x, e.y, e.z);
        for i in 0..3 {
            for j in 0..3 {
                assert!((back[i][j] - r[i][j]).abs() < 1e-9, "{n:?}");
            }
        }
    }
    // The instance transform puts the prototype's +Z along the normal at the point.
    let n = Vec3::new(1.0, 1.0, 0.0).normalized();
    let j = sc::InstanceJitter { rot: Vec3::new(0.0, 0.0, 180.0), scale: (0.5, 1.5), seed: 3.0 };
    let t = sc::instance_trs(Vec3::new(1.0, 2.0, 3.0), Some(n), Vec3::ZERO, Vec3::splat(1.0), Some((&j, 4))).unwrap();
    let q = t.rotation;
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    // Rotate +Z by the quaternion.
    let rz = Vec3::new(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y));
    assert!((rz - n).len() < 1e-9);
    assert!((0.5..1.5).contains(&t.scale[0]) && (t.scale[0] - t.scale[2]).abs() < 1e-9, "{:?}", t.scale);
    assert_eq!(t.translation, [1.0, 2.0, 3.0]);
}
