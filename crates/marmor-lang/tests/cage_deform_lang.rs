//! `mesh_deform`, `surface_deform` (D9) and `laplacian_deform` (D10) in scripts.

use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err(src)
}

fn assert_solid(s: &Scene, name: &str) {
    let m = s.get_part(name).expect("test fixture is valid");
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.boundary_edges == 0 && inv.non_manifold_edges == 0 && inv.consistent_winding, "{name}: {inv:?}");
}

#[test]
fn cage_and_surface_deform() {
    let s = run("_cage = box(3, 3, 3) | subdivide(1)\n\
                 _moved = _cage | move(0.5, 0, 0)\n\
                 shifted = box(2, 2, 2) | subdivide(2) | mesh_deform(_cage, _moved)\n\
                 _lifted = _cage | transform(\"z>1.4\", move=(0, 0, 0.8))\n\
                 bulge = box(2, 2, 2) | subdivide(2) | mesh_deform(_cage, _lifted)\n\
                 _sheet = grid(4, 4, nx=8)\n\
                 _arch = _sheet | set_position(\"(x, y, 0.3 - 0.1*x*x)\")\n\
                 rider = box(1, 1, 0.2) | move(0, 0, 0.5) | surface_deform(_sheet, _arch, subdivs=1)");
    for name in ["shifted", "bulge", "rider"] {
        assert_solid(&s, name);
    }
    let shifted = s.get_part("shifted").unwrap();
    assert!((shifted.aabb().min.x + 0.5).abs() < 1e-9 && (shifted.aabb().max.x - 1.5).abs() < 1e-9, "{:?}", shifted.aabb());
    let bulge = s.get_part("bulge").unwrap();
    assert!(bulge.aabb().max.z > 1.2 && (bulge.aabb().min.z + 1.0).abs() < 0.2, "{:?}", bulge.aabb());
    let rider = s.get_part("rider").unwrap();
    assert!((rider.aabb().max.z - 0.9).abs() < 0.05, "{:?}", rider.aabb());
}

#[test]
fn laplacian_deform_anchors() {
    let s = run("col = box(1, 1, 4) | subdivide(3)\n\
                 lean = col | laplacian_deform([(\"z<-1.9\", (0, 0, 0)), (\"z>1.9\", (1, 0, 0))], iterations=3, method=\"uniform\")\n\
                 turn = col | laplacian_deform(anchors=[(\"z<-1.9\", (0, 0, 0)), (\"z>1.9\", (0, 0, 0), (0, 0, 90))], method=\"uniform\")\n\
                 bl_lean = col | laplacian_deform([(\"z<-1.9\", (0, 0, 0)), (\"z>1.9\", (1, 0, 0))], repeat=3)\n\
                 bl_turn = col | laplacian_deform(anchors=[(\"z<-1.9\", (0, 0, 0)), (\"z>1.9\", (0, 0, 0), (0, 0, 90))])");
    for name in ["lean", "turn", "bl_lean", "bl_turn"] {
        assert_solid(&s, name);
    }
    // Blender's solver holds the anchors with weight 1: the top follows its target closely,
    // not exactly.
    let bl = s.get_part("bl_lean").unwrap().aabb();
    assert!(bl.max.x > 1.2 && bl.max.x < 1.6 && bl.min.x > -0.6, "{bl:?}");
    let lean = s.get_part("lean").unwrap();
    assert!((lean.aabb().max.x - 1.5).abs() < 1e-9 && (lean.aabb().min.x + 0.5).abs() < 1e-9, "{:?}", lean.aabb());
    let turn = s.get_part("turn").unwrap();
    let top: Vec<_> = turn.verts.iter().filter(|v| v.z > 1.9).collect();
    assert!(top.iter().all(|v| v.x.abs() <= 0.5 + 1e-9 && v.y.abs() <= 0.5 + 1e-9));
}

#[test]
fn usage_errors() {
    for (src, want) in [
        ("p = box(1,1,1) | mesh_deform(3, 4)", "cage must be a part"),
        ("p = box(1,1,1) | mesh_deform(box(3,3,3))", "missing deformed cage"),
        ("p = box(1,1,1) | mesh_deform(grid(3,3), grid(3,3), method=\"mvc\")", "closed solid"),
        ("p = box(1,1,1) | mesh_deform(box(3,3,3), box(3,3,3), precision=11)", "precision must be"),
        ("p = box(1,1,1) | mesh_deform(box(3,3,3), box(3,3,3), method=\"mvc\", dynamic=true)", "belong to method"),
        ("p = box(1,1,1) | mesh_deform(box(3,3,3), sphere(2))", "same vertices"),
        ("p = box(1,1,1) | surface_deform(grid(3,3), grid(3,3), falloff=50)", "falloff"),
        ("p = box(1,1,1) | laplacian_deform([])", "at least one anchor"),
        ("p = box(1,1,1) | laplacian_deform([(\"z>5\", (0,0,1))])", "matched no vertex"),
        ("p = box(1,1,1) | laplacian_deform([(1, (0,0,1))])", "anchors= must be"),
        ("p = box(1,1,1) | laplacian_deform([(\"top\", (0,0,1))], iterations=0, method=\"uniform\")", "iterations must be 1..=20"),
        ("p = box(1,1,1) | laplacian_deform([(\"top\", (0,0,1))], repeat=51)", "repeat must be 1..=50"),
        ("p = box(1,1,1) | laplacian_deform([(\"top\", (0,0,1))], method=\"cg\")", "method must be"),
    ] {
        let e = err(src);
        assert!(e.contains(want), "{src}\n-> {e}\n(wanted '{want}')");
    }
}
