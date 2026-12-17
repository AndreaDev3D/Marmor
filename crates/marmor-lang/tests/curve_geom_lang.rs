//! Curve geometry in Marmor-Pipe (parity backlog C2): radius per point, taper, tilt, fill modes,
//! ribbons and closed sweeps.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::PI;

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err("script must fail")
}

fn solid(s: &Scene, name: &str) -> MeshInvariants {
    let m = s.get_part(name).expect("part");
    let i = MeshInvariants::compute(m);
    assert!(i.is_valid_solid(), "{name}: {i:?}");
    i
}

/// Volume of a frustum of a regular n-gon prism (circumradius r0 -> r1 over height h).
fn ngon_frustum(n: f64, r0: f64, r1: f64, h: f64) -> f64 {
    let k = 0.5 * n * (2.0 * PI / n).fsin();
    h / 3.0 * k * (r0 * r0 + r0 * r1 + r1 * r1)
}

#[test]
fn per_point_radius_and_taper_follow_frustum_volumes() {
    let s = run(r#"
vase = tube([(0,0,0),(0,0,1),(0,0,2)], r=[0.5, 1, 0.5], segs=32)
cone = tube([(0,0,0),(0,0,2)], r=1, taper=[1, 0.5], segs=32)
horn = tube([(0,0,0),(0,0,1),(0,0,2)], r=0.4, taper=[1, 0], segs=24)
plain = tube([(0,0,0),(0,0,2)], r=1, segs=32)
"#);
    let v = solid(&s, "vase").volume;
    let want = 2.0 * ngon_frustum(32.0, 0.5, 1.0, 1.0);
    assert!((v - want).abs() < 1e-9, "vase {v} vs {want}");
    let v = solid(&s, "cone").volume;
    let want = ngon_frustum(32.0, 1.0, 0.5, 2.0);
    assert!((v - want).abs() < 1e-9, "cone {v} vs {want}");
    // Taper to zero at the open end: a pointed horn, still a closed solid.
    let v = solid(&s, "horn").volume;
    let want = ngon_frustum(24.0, 0.4, 0.0, 2.0);
    assert!((v - want).abs() < 1e-9, "horn {v} vs {want}");
    // A plain tube is untouched by the new code path.
    let v = solid(&s, "plain").volume;
    assert!((v - ngon_frustum(32.0, 1.0, 1.0, 2.0)).abs() < 1e-9, "plain {v}");
}

#[test]
fn half_fill_sweep_radius_and_tilt() {
    let s = run(r#"
rail = tube([(0,0,0),(3,0,0)], r=0.5, segs=32, fill="half")
beam = sweep([(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)], [(0,0,0),(0,0,1),(0,0,2)], r=[1, 2, 1])
twisted = sweep([(-0.5,-0.1),(0.5,-0.1),(0.5,0.1),(-0.5,0.1)], [(0,0,0),(0,0,4)], tilt=[0, 90])
"#);
    let i = solid(&s, "rail");
    // Half of a 32-gon of circumradius 0.5, extruded 3 long, round side up.
    let want = 0.5 * 0.5 * 32.0 * 0.25 * (2.0 * PI / 32.0).fsin() * 3.0;
    assert!((i.volume - want).abs() < 1e-9, "rail {} vs {want}", i.volume);
    let bb = s.get_part("rail").expect("rail").aabb();
    assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 0.5).abs() < 1e-9, "rail bbox {bb:?}");
    // Square side 1 scaled 1 -> 2 -> 1: two square frustums.
    let v = solid(&s, "beam").volume;
    let want = 2.0 * (1.0 / 3.0) * (1.0 + 2.0 + 4.0);
    assert!((v - want).abs() < 1e-9, "beam {v} vs {want}");
    // Tilt rotates the profile: at the top the long side runs along Y.
    let m = s.get_part("twisted").expect("twisted");
    solid(&s, "twisted");
    let extent = |z: f64| {
        let ring: Vec<_> = m.verts.iter().filter(|p| (p.z - z).abs() < 1e-9).collect();
        assert_eq!(ring.len(), 4);
        let x = ring.iter().map(|p| p.x.abs()).fold(0.0, f64::fmax);
        let y = ring.iter().map(|p| p.y.abs()).fold(0.0, f64::fmax);
        (x, y)
    };
    let (x0, y0) = extent(0.0);
    let (x1, y1) = extent(4.0);
    assert!((x0 - y1).abs() < 1e-9 && (y0 - x1).abs() < 1e-9, "bottom {x0},{y0} top {x1},{y1}");
    assert!((x0.fmax(y0) - 0.5).abs() < 1e-9 && (x0.fmin(y0) - 0.1).abs() < 1e-9, "bottom {x0},{y0}");
}

#[test]
fn ribbons_are_open_surfaces_with_exact_area() {
    let s = run(r#"
strip = ribbon([(0,0,0),(4,0,0)], w=0.5)
road = ribbon(circle_path(4, segs=64), w=1, tilt=90)
loop = ribbon(circle_path(2, segs=64), w=0.5, twist=360)
"#);
    let strip = s.get_part("strip").expect("strip");
    let i = MeshInvariants::compute(strip);
    assert!(i.is_valid_surface(), "strip {i:?}");
    assert!((i.surface_area - 2.0).abs() < 1e-9, "strip area {}", i.surface_area);
    assert_eq!(i.boundary_loops, 1);
    // Tilted 90 deg the strip lies flat in the XY plane: an annulus between two 64-gons.
    let road = s.get_part("road").expect("road");
    let i = MeshInvariants::compute(road);
    assert!(i.is_valid_surface(), "road {i:?}");
    // Mitred corners keep the width 1 perpendicular to every edge, so the rims are 64-gons of
    // circumradius 4 +- 0.5 / cos(pi / 64).
    let k = 0.5 * 64.0 * (2.0 * PI / 64.0).fsin();
    let a = 0.5 / (PI / 64.0).fcos();
    let want = k * ((4.0 + a).powi(2) - (4.0 - a).powi(2));
    assert!((i.surface_area - want).abs() < 1e-9, "road area {} vs {want}", i.surface_area);
    assert_eq!(i.boundary_loops, 2);
    let bb = road.aabb();
    assert!(bb.max.z - bb.min.z < 1e-9, "road is flat");
    let i = MeshInvariants::compute(s.get_part("loop").expect("loop"));
    assert!(i.is_valid_surface(), "loop {i:?}");
    assert_eq!(i.boundary_loops, 2);
}

#[test]
fn closed_sweep_meets_itself() {
    let s = run(r#"
ring = sweep([(-0.1,-0.1),(0.1,-0.1),(0.1,0.1),(-0.1,0.1)], circle_path(2, segs=48), r=1)
"#);
    let i = solid(&s, "ring");
    assert_eq!(i.genus, 1, "a closed sweep is a torus");
    // Pappus on the 48-gon centreline (mitred corners keep the section): area * perimeter.
    let want = 0.04 * 96.0 * 2.0 * (PI / 48.0).fsin();
    assert!((i.volume - want).abs() < 1e-9, "ring {} vs {want}", i.volume);
}

#[test]
fn curve_geometry_usage_errors() {
    let e = err("x = ribbon(circle_path(2), w=0.5, twist=180)\n");
    assert!(e.contains("multiple of 360"), "{e}");
    let e = err("x = tube([(0,0,0),(0,0,1),(0,0,2)], r=[0.5, 0, 0.5])\n");
    assert!(e.contains("ends"), "{e}");
    let e = err("x = tube([(0,0,0),(1,0,0)], r=0.2, fill=\"third\")\n");
    assert!(e.contains("fill must be"), "{e}");
    let e = err("x = tube([(0,0,0),(1,0,0)], r=0.2, fill=\"half\", caps=\"round\")\n");
    assert!(e.contains("flat caps only"), "{e}");
    let e = err("x = ribbon([(0,0,0),(1,0,0)], w=0)\n");
    assert!(e.contains("w must be > 0"), "{e}");
    let e = err("x = tube([(0,0,0),(1,0,0)], r=[\"a\"])\n");
    assert!(e.contains("r must be"), "{e}");
}
