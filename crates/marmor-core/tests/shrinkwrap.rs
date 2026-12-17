//! Shrinkwrap / conform: fitting a detail ("floater") onto another part's surface.
use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::bvh::TriBvh;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d, make_sphere};
use marmor_core::shrinkwrap::{
    conform, contact_travel, shrinkwrap, subdivide_linear, ShrinkwrapOptions, WrapDir, WrapMode, MAX_WRAP_FACES,
};

const DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);

fn assert_clean_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(
        inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.components == 1,
        "not a clean solid: {inv:?}"
    );
    assert!(!has_self_intersections(m), "self-intersecting");
    assert!(m.signed_volume() > 0.0, "inverted or empty: vol={}", m.signed_volume());
}

/// Boss: r=0.3, h=0.2, base at z=`base_z`.
fn boss(base_z: f64) -> PolyMesh {
    let mut b = make_cylinder(0.3, 0.2, 32, 1);
    let bb = b.aabb();
    b.translate(Vec3::new(0.0, 0.0, base_z - bb.min.z));
    b
}

fn ball() -> PolyMesh {
    make_sphere(1.0, 48, 24, 1)
}

/// Horizontal cylinder along X, radius 1, length 4.
fn log() -> PolyMesh {
    let mut c = make_cylinder(1.0, 4.0, 48, 1);
    c.rotate_deg(0.0, 90.0, 0.0);
    c
}

fn indices_at_z(m: &PolyMesh, z: f64) -> Vec<usize> {
    (0..m.verts.len()).filter(|&i| (m.verts[i].z - z).abs() < 1e-9).collect()
}

fn max_dist(bvh: &TriBvh, m: &PolyMesh, idx: &[usize]) -> f64 {
    idx.iter()
        .map(|&i| bvh.surface_distance(m.verts[i]).expect("target has faces"))
        .fold(0.0, f64::fmax)
}

fn floater_opts() -> ShrinkwrapOptions {
    ShrinkwrapOptions { subdivs: 3, falloff: 0.05, ..Default::default() }
}

/// Wrap a floating boss onto `target` and check: base on the surface, top flat, watertight.
fn check_boss_floater(target: &PolyMesh, base_z: f64) {
    let b = boss(base_z);
    let opts = floater_opts();
    let (out, stats) = shrinkwrap(&b, target, &opts, 2).expect("shrinkwrap");
    assert_eq!(stats.subdivs, 3);
    // Linear subdivision keeps vertex order, so the pre-wrap layout tells base from top.
    let (pre, _) = subdivide_linear(&b, 3, MAX_WRAP_FACES, 2);
    let base = indices_at_z(&pre, base_z);
    let top = indices_at_z(&pre, base_z + 0.2);
    assert!(base.len() > 100, "subdivided base should have interior verts, got {}", base.len());
    let bvh = TriBvh::build(target);
    let gap = max_dist(&bvh, &out, &base);
    assert!(gap < 1e-6, "base sits {gap} off the surface");
    let tz: Vec<f64> = top.iter().map(|&i| out.verts[i].z).collect();
    let (lo, hi) = tz.iter().fold((f64::MAX, f64::MIN), |(a, b), &z| (a.fmin(z), b.fmax(z)));
    assert!(hi - lo < 1e-9, "top must stay flat, z spans {lo}..{hi}");
    // The top rode down with the part: it now sits 0.2 above the contact point.
    let contact = contact_travel(&b, target, DOWN).expect("boss meets target");
    assert!((lo - (base_z + 0.2 - contact)).abs() < 1e-9, "top z={lo}, contact travel={contact}");
    // The fade keeps the side rings apart: no vertex lands on another.
    for i in 0..out.verts.len() {
        for j in i + 1..out.verts.len() {
            assert!((out.verts[i] - out.verts[j]).len() > 1e-6, "verts {i} and {j} coincide");
        }
    }
    assert_clean_solid(&out);
}

#[test]
fn boss_floater_hugs_a_sphere() {
    check_boss_floater(&ball(), 1.05);
}

#[test]
fn boss_floater_hugs_a_cylinder() {
    check_boss_floater(&log(), 1.1);
}

#[test]
fn sunk_boss_is_pulled_out_onto_the_surface() {
    // Base below the sphere's pole: the part overlaps the target and must back out.
    check_boss_floater(&ball(), 0.97);
}

#[test]
fn project_without_subdivs_puts_the_rim_on_the_surface() {
    let target = ball();
    let b = boss(1.05);
    let opts = ShrinkwrapOptions { falloff: 0.05, ..Default::default() };
    let (out, stats) = shrinkwrap(&b, &target, &opts, 2).expect("shrinkwrap");
    let rim = indices_at_z(&b, 1.05);
    assert_eq!(rim.len(), 32);
    assert_eq!(stats.snapped, 32);
    assert!(max_dist(&TriBvh::build(&target), &out, &rim) < 1e-6);
    let inv = MeshInvariants::compute(&out);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
}

#[test]
fn offset_stands_the_base_off_the_surface() {
    let target = ball();
    let opts = ShrinkwrapOptions { offset: 0.01, ..floater_opts() };
    let (out, _) = shrinkwrap(&boss(1.05), &target, &opts, 2).expect("shrinkwrap");
    let (pre, _) = subdivide_linear(&boss(1.05), 3, MAX_WRAP_FACES, 2);
    let bvh = TriBvh::build(&target);
    for i in indices_at_z(&pre, 1.05) {
        let d = bvh.surface_distance(out.verts[i]).expect("faces");
        assert!((d - 0.01).abs() < 2e-3, "offset base vertex at {d}");
    }
    assert_clean_solid(&out);
}

#[test]
fn nearest_mode_snaps_the_base() {
    let target = ball();
    let opts = ShrinkwrapOptions { mode: WrapMode::Nearest, ..floater_opts() };
    let (out, stats) = shrinkwrap(&boss(1.05), &target, &opts, 2).expect("shrinkwrap");
    assert!(stats.snapped > 100);
    let (pre, _) = subdivide_linear(&boss(1.05), 3, MAX_WRAP_FACES, 2);
    assert!(max_dist(&TriBvh::build(&target), &out, &indices_at_z(&pre, 1.05)) < 1e-6);
    assert_clean_solid(&out);
}

#[test]
fn drape_bends_a_plate_and_keeps_its_thickness() {
    // A 1.2 x 0.6 x 0.05 badge above the horizontal cylinder, bent across its curvature (Y).
    let target = log();
    let mut plate = make_box(0.6, 1.2, 0.05, 1);
    plate.translate(Vec3::new(0.0, 0.0, 1.2));
    let opts = ShrinkwrapOptions { mode: WrapMode::Drape, subdivs: 3, ..Default::default() };
    let (out, stats) = shrinkwrap(&plate, &target, &opts, 2).expect("drape");
    assert_eq!(stats.missed, 0);
    let (pre, _) = subdivide_linear(&plate, 3, MAX_WRAP_FACES, 2);
    let bottom = indices_at_z(&pre, 1.2 - 0.025);
    assert!(max_dist(&TriBvh::build(&target), &out, &bottom) < 1e-6);
    // Every vertex moved straight down by its footprint's drop: thickness along Z is kept.
    for i in 0..pre.verts.len() {
        let moved = out.verts[i] - pre.verts[i];
        assert!(moved.x.abs() < 1e-12 && moved.y.abs() < 1e-12, "drape moves along dir only");
    }
    for &i in &indices_at_z(&pre, 1.2 + 0.025) {
        let p = pre.verts[i];
        let j = bottom
            .iter()
            .copied()
            .find(|&j| (pre.verts[j].x - p.x).abs() < 1e-12 && (pre.verts[j].y - p.y).abs() < 1e-12)
            .expect("each top vertex has a bottom twin");
        assert!((out.verts[i].z - out.verts[j].z - 0.05).abs() < 1e-9);
    }
    // The plate is now curved: its edges dropped below its middle.
    let bb = out.aabb();
    assert!(bb.size().z > 0.15, "plate should bend, bbox z size = {}", bb.size().z);
    assert_clean_solid(&out);
}

#[test]
fn closed_solids_that_collapse_are_refused() {
    // A plate wrapped without falloff: both faces would land on the sphere.
    let target = ball();
    let mut plate = make_box(0.4, 0.4, 0.02, 1);
    plate.translate(Vec3::new(0.0, 0.0, 1.1));
    let err = shrinkwrap(&plate, &target, &ShrinkwrapOptions::default(), 2).expect_err("collapse is refused");
    assert!(err.contains("collapsed flat"), "{err}");
    let drape = ShrinkwrapOptions { mode: WrapMode::Drape, ..Default::default() };
    assert!(shrinkwrap(&plate, &target, &drape, 2).is_ok());
}

#[test]
fn open_patch_projects_along_its_normals() {
    // An open 4x4 grid patch above the sphere, facing up: each vertex is cast along its own normal
    // (missing upward; Negative casts it back down, as in Blender) and lands on the sphere.
    let mut patch = PolyMesh::new();
    let n = 4;
    for j in 0..=n {
        for i in 0..=n {
            patch.add_vert(Vec3::new(-0.3 + 0.6 * i as f64 / n as f64, -0.3 + 0.6 * j as f64 / n as f64, 1.2));
        }
    }
    let id = |i: usize, j: usize| j * (n + 1) + i;
    for j in 0..n {
        for i in 0..n {
            patch.add_face(vec![id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)], 1, None);
        }
    }
    let target = ball();
    let opts = ShrinkwrapOptions { dir: WrapDir::Normal, offset: 0.005, negative: true, ..Default::default() };
    let (out, stats) = shrinkwrap(&patch, &target, &opts, 2).expect("normal projection");
    assert_eq!(stats.snapped, 25);
    let bvh = TriBvh::build(&target);
    for p in &out.verts {
        let d = bvh.surface_distance(*p).expect("faces");
        assert!((d - 0.005).abs() < 1e-3, "patch vertex {d} off the sphere");
    }
}

#[test]
fn bad_options_are_reported() {
    let target = ball();
    let b = boss(1.05);
    for (opts, needle) in [
        (ShrinkwrapOptions { falloff: -1.0, ..Default::default() }, "falloff"),
        (ShrinkwrapOptions { subdivs: 9, ..Default::default() }, "subdivs"),
        (ShrinkwrapOptions { dir: WrapDir::Axis(Vec3::ZERO), ..Default::default() }, "dir"),
        (ShrinkwrapOptions { dir: WrapDir::Normal, falloff: 0.1, ..Default::default() }, "normal"),
        (ShrinkwrapOptions { mode: WrapMode::Drape, falloff: 0.1, ..Default::default() }, "drape"),
        (ShrinkwrapOptions { dir: WrapDir::Axis(Vec3::Z), falloff: 0.05, ..Default::default() }, "never touches"),
    ] {
        let err = shrinkwrap(&b, &target, &opts, 2).expect_err("bad options");
        assert!(err.contains(needle), "{needle}: {err}");
    }
}

#[test]
fn conform_drops_onto_a_sphere_and_backs_out_of_overlap() {
    let target = ball();
    for start in [1.5, 0.9] {
        let mut b = boss(start);
        let travel = conform(&mut b, &target, DOWN, 0.0).expect("conform");
        // The flat base touches the sphere's pole vertex (z = 1).
        assert!((b.aabb().min.z - 1.0).abs() < 1e-9, "start={start} travel={travel} min z={}", b.aabb().min.z);
    }
    let mut b = boss(1.5);
    conform(&mut b, &target, DOWN, 0.02).expect("conform with gap");
    assert!((b.aabb().min.z - 1.02).abs() < 1e-9);
}

#[test]
fn conform_finds_edge_on_edge_contact() {
    // A long triangular ridge along X (apex z=1) and a box rotated 45 deg about Z above it:
    // neither part's vertices land on the other's faces, only the edges cross.
    let mut ridge = make_extrude_2d(&[(-0.5, 0.0), (0.5, 0.0), (0.0, 1.0)], -3.0, 3.0, 1).expect("ridge");
    ridge.rotate_deg(90.0, 0.0, 0.0);
    ridge.rotate_deg(0.0, 0.0, 90.0);
    let rb = ridge.aabb();
    assert!((rb.max.z - 1.0).abs() < 1e-9 && rb.size().x > 5.0, "ridge bbox {rb:?}");
    let mut plate = make_box(0.4, 0.4, 0.1, 1);
    plate.rotate_deg(0.0, 0.0, 45.0);
    plate.translate(Vec3::new(0.0, 0.0, 2.0));
    let lowest = plate.aabb().min.z;
    let travel = conform(&mut plate, &ridge, DOWN, 0.0).expect("conform");
    assert!((travel - (lowest - 1.0)).abs() < 1e-9, "travel={travel}, expected {}", lowest - 1.0);
}

#[test]
fn conform_reports_a_miss() {
    let target = ball();
    let mut b = boss(1.5);
    b.translate(Vec3::new(5.0, 0.0, 0.0));
    let err = conform(&mut b, &target, DOWN, 0.0).expect_err("miss");
    assert!(err.contains("never touches"), "{err}");
    // Moving away from the target never meets it either (no wrap-around to its far side).
    let mut up = boss(1.5);
    let err = conform(&mut up, &target, Vec3::Z, 0.0).expect_err("target is behind");
    assert!(err.contains("never touches"), "{err}");
}

#[test]
fn linear_subdivision_keeps_shape_and_watertightness() {
    let b = boss(0.0);
    let (s, applied) = subdivide_linear(&b, 2, MAX_WRAP_FACES, 2);
    assert_eq!(applied, 2);
    assert!(s.faces.len() > b.faces.len() * 10);
    assert!((s.signed_volume() - b.signed_volume()).abs() < 1e-12);
    let bb0 = b.aabb();
    let bb1 = s.aabb();
    assert!((bb0.min - bb1.min).len() < 1e-12 && (bb0.max - bb1.max).len() < 1e-12);
    assert_clean_solid(&s);
    // Concave caps go through triangulation and stay watertight too.
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.6), (0.6, 0.6), (0.6, 2.0), (0.0, 2.0)], 0.0, 0.5, 1)
        .expect("L");
    let (ls, _) = subdivide_linear(&l, 2, MAX_WRAP_FACES, 2);
    assert!((ls.signed_volume() - l.signed_volume()).abs() < 1e-12);
    assert_clean_solid(&ls);
    // The face budget stops refinement early.
    let (_, capped) = subdivide_linear(&b, 6, 5_000, 2);
    assert!(capped < 6);
}
