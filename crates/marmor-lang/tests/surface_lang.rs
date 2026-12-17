//! Open-surface parts in Marmor-Pipe (parity backlog F4): primitives, surface ops, closing ops
//! and the solid-only refusals.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn run(src: &str) -> Scene {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn err(src: &str) -> String {
    eval_script(&mut strict(), Dialect::Pipe, src).expect_err("script must fail")
}

fn surface(s: &Scene, name: &str, boundary: usize) -> MeshInvariants {
    let m = part(s, name);
    let i = MeshInvariants::compute(m);
    assert!(m.surface && i.is_valid_surface(), "{name}: {i:?}");
    assert_eq!(i.boundary_edges, boundary, "{name}: {i:?}");
    i
}

fn solid(s: &Scene, name: &str, vol: f64) {
    let m = part(s, name);
    let i = MeshInvariants::compute(m);
    assert!(!m.surface && i.is_valid_solid(), "{name}: {i:?}");
    assert!((i.volume - vol).abs() < 1e-6, "{name}: vol={} expected {vol}", i.volume);
}

#[test]
fn primitives_place_like_solids_and_report_kind_surface() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
floor = plane(4, 2, at=(0, 0, 1))
lid = circle(0.5, segs=12, fill="fan") | rot(90, 0, 0)
mesh = grid(2, 2, nx=4, ny=2) | move(5, 0, 0) | mat("steel")
tiles = plane(1) | array(3, step=(1, 0, 0))
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("- floor: kind=surface V=4 F=1 S=ok NM=0 B=4 loops=1 area=8.000"), "{}", obs.text);
    assert!(obs.text.contains("+floor (surface area=8.000)"), "{}", obs.text);

    let floor = surface(&s, "floor", 4);
    assert_eq!(floor.bbox_min[2], 1.0);
    let lid = surface(&s, "lid", 12);
    assert_eq!(lid.faces, 12);
    assert!(lid.size[2] > 0.99 && lid.size[1].abs() < 1e-12, "rotated into the XZ plane: {:?}", lid.size);
    let g = surface(&s, "mesh", 12);
    assert_eq!((g.faces, g.bbox_min[0]), (8, 4.0));
    let tiles = surface(&s, "tiles", 8);
    assert_eq!((tiles.verts, tiles.components), (8, 1), "array merges touching copies");

    assert!(err("p = plane(0, 1)").contains("plane"));
    assert!(err("c = circle(1, segs=2)").contains("circle"));
    assert!(err("c = circle(1, fill=\"quads\")").contains("fill"));
}

#[test]
fn delete_fill_round_trip_and_fill_modes() {
    let s = run(r#"
cup = box(1, 1, 1) | delete(top)
lidded = box(1, 1, 1) | delete(top) | fill()
fanned = box(1, 1, 1) | delete(top) | fill("fan")
tube = box(1, 1, 1) | delete(faces="top or bottom")
half = box(1, 1, 1) | delete(faces="top or bottom") | fill(loops=[0])
"#);
    surface(&s, "cup", 4);
    solid(&s, "lidded", 1.0);
    solid(&s, "fanned", 1.0);
    let tube = surface(&s, "tube", 8);
    assert_eq!(tube.boundary_loops, 2);
    surface(&s, "half", 4);

    assert!(err("b = box(1, 1, 1) | fill()").contains("no open boundary"));
    assert!(err("b = box(1, 1, 1) | delete(faces=\"z>5\")").contains("delete"));
    assert!(err("b = box(1, 1, 1) | delete(all)").contains("delete"));
}

#[test]
fn extrude_edges_thicken_and_bridge_build_solids_from_sheets() {
    // fill="ngon": the circles are disc sheets (the default circle is a path since 2026-12-12).
    let s = run(r#"
tray = plane(2) | extrude_edges((0, 0, 0.5))
box2 = plane(2) | extrude_edges((0, 0, 0.5)) | fill()
brim = plane(2) | extrude_edges(0.25)
slab = grid(2, 1, nx=4, ny=2) | thicken(0.1)
slab2 = plane(2) | solidify(0.2)
can = circle(1, segs=24, fill="ngon") | bridge(circle(1, segs=24, fill="ngon") | move(0, 0, 2))
rings = circle(1, segs=24, fill="ngon") | bridge(circle(1, segs=24, fill="ngon") | move(0, 0, 2), cuts=2)
cone = circle(1, segs=24, fill="ngon") | bridge(circle(0.5, segs=12, fill="ngon") | move(0, 0, 1))
"#);
    let tray = surface(&s, "tray", 4);
    assert!((tray.surface_area - 8.0).abs() < 1e-9);
    solid(&s, "box2", 2.0);
    let brim = surface(&s, "brim", 4);
    assert_eq!(brim.size, [2.5, 2.5, 0.0]);
    solid(&s, "slab", 0.2);
    solid(&s, "slab2", 0.8);
    let area24 = 0.5 * 24.0 * (2.0 * std::f64::consts::PI / 24.0).fsin();
    solid(&s, "can", area24 * 2.0);
    solid(&s, "rings", area24 * 2.0);
    assert_eq!(part(&s, "rings").faces.iter().filter(|f| f.has_tag("bridge")).count(), 24 * 3);
    let cone = MeshInvariants::compute(part(&s, "cone"));
    assert!(cone.is_valid_solid() && cone.volume > 1.0 && cone.volume < 3.2, "{cone:?}");

    assert!(err("p = plane(1) | bridge()").contains("two"));
    assert!(err("p = plane(1) | extrude_edges((0, 0, 0))").contains("extrude_edges"));
}

#[test]
fn solid_only_ops_refuse_surfaces_with_a_way_out() {
    // fill="ngon": a disc sheet (the default circle is a path since 2026-12-12).
    for (src, needle) in [
        ("p = plane(2) | cut(cyl(0.3, 1))", "cut() needs a closed solid"),
        ("b = box(1, 1, 1) | cut(plane(2))", "the operand is an open surface"),
        ("p = plane(2) | shell(0.1)", "shell() needs a closed solid"),
        ("p = plane(2) | extrude(top, 1)", "extrude_edges(d)"),
        ("c = circle(1, fill=\"ngon\") | add(box(1, 1, 1))", "add() needs a closed solid"),
    ] {
        let e = err(src);
        assert!(e.contains(needle) && e.contains("solidify(t)"), "{src}: {e}");
    }

    // Surface + mirror welds the seam; mirrored sheets that would close into nothing are refused.
    let s = run("half = plane(1) | move(0.5, 0, 0) | mirror(x)");
    let h = surface(&s, "half", 6);
    assert_eq!((h.verts, h.faces), (6, 2));
}

#[test]
fn smooth_subsurf_and_deform_keep_the_surface_kind() {
    // fill="ngon": a disc sheet (the default circle is a path since 2026-12-12).
    let s = run(r#"
soft = grid(2, 2, nx=2, ny=2) | subsurf(2)
bent = grid(4, 1, nx=8, ny=2) | deform("bend", axis="y", along="x", angle=60)
shaded = circle(1, fill="ngon") | smooth()
"#);
    let soft = surface(&s, "soft", 32);
    assert!(soft.surface_area > 3.0 && soft.surface_area < 4.0);
    let bent = surface(&s, "bent", MeshInvariants::compute(part(&s, "bent")).boundary_edges);
    assert!(bent.size[2] > 0.1, "bend lifts the sheet: {:?}", bent.size);
    surface(&s, "shaded", 32);
}
