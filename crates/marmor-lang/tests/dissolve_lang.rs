//! Dissolve and clean-up ops in Marmor-Pipe: limited_dissolve, dissolve, make_planar,
//! split_nonplanar, split_concave, delete_loose, dissolve_degenerate.

use marmor_core::boolean::has_self_intersections;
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

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(
        inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.components == 1,
        "{name}: {inv:?}"
    );
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn same_volume(a: &PolyMesh, b: &PolyMesh) -> bool {
    (a.signed_volume() - b.signed_volume()).abs() <= 1e-9 * a.signed_volume().abs()
}

#[test]
fn dissolve_ops_keep_the_solid_and_report() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
plate = box(4, 2, 0.4) | cut(cyl(0.5, 1))
clean = plate | limited_dissolve(0)
soft = sphere(1, segs=48) | limited_dissolve(angle=10)
k = box(2, 2, 2) | knife(normal=(1,0,0), offset=0.3) | knife(offset=0.2)
joined = k | limited_dissolve()
top1 = k | dissolve("top")
seams = k | dissolve(edges="x>0.29 and x<0.31")
l = extrude2d([(0,0),(2,0),(2,1),(1,1),(1,2),(0,2)], 0, 1)
convex = l | split_concave()
tidy = clean | delete_loose() | dissolve_degenerate()
flat = k | make_planar(factor=1, iterations=5) | split_nonplanar(angle=5)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    for note in ["limited_dissolve: faces", "dissolve: faces", "split_concave: faces", "delete_loose: removed 0", "make_planar"] {
        assert!(obs.text.contains(note), "note '{note}' expected: {}", obs.text);
    }
    for name in ["clean", "soft", "joined", "top1", "seams", "convex", "tidy", "flat"] {
        assert_solid(name, part(&s, name));
    }
    let (plate, clean) = (part(&s, "plate"), part(&s, "clean"));
    assert!(same_volume(plate, clean));
    // (The boolean already gives the plate's polygons back, so there may be nothing left to merge.)
    assert!(clean.faces.len() <= plate.faces.len());
    assert_eq!(part(&s, "joined").faces.len(), 6);
    assert!(same_volume(part(&s, "k"), part(&s, "joined")));
    let k = part(&s, "k");
    let top1 = part(&s, "top1");
    assert_eq!(top1.faces.len(), k.faces.len() - 1, "the two top pieces became one");
    let seams = part(&s, "seams");
    assert!(seams.verts.iter().all(|p| (p.x - 0.3).abs() > 1e-9), "x=0.3 seam left");
    assert!(same_volume(k, seams));
    assert_eq!(part(&s, "convex").faces.len(), part(&s, "l").faces.len() + 2);
    assert_eq!(part(&s, "tidy").faces.len(), clean.faces.len());
    assert!(part(&s, "soft").faces.len() < 48 * 24);
}

#[test]
fn separate_loose_parts_and_materials() {
    let mut s = strict();
    // material_mode="transfer": each operand keeps its own material, which is what is separated
    // (Blender's default "index" gives the added box the target's material).
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
body = box(2, 2, 2) | add(box(1, 1, 1) | move(4, 0, 0)) | add(sphere(0.5) | move(-4, 0, 0))
n = separate("body")
kit = box(1, 1, 1) | mat("steel", color=(0.6,0.6,0.6)) | add(box(1, 1, 1) | move(3, 0, 0) | mat("blue glass", color=(0.2,0.3,0.9)), material_mode="transfer")
separate(kit, by="material", prefix="k")
solo = box(1, 1, 1)
separate("solo")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("separate: 'body' -> body_1, body_2, body_3"), "{}", obs.text);
    assert!(s.get_part("body").is_err(), "the original is replaced");
    let vols: Vec<f64> = ["body_1", "body_2", "body_3"].iter().map(|n| part(&s, n).signed_volume()).collect();
    assert!((vols[0] - 8.0).abs() < 1e-9 && (vols[1] - 1.0).abs() < 1e-9 && vols[2] < 1.0, "{vols:?}");
    for n in ["body_1", "body_2", "body_3", "k_steel", "k_blue_glass", "solo"] {
        assert_solid(n, part(&s, n));
    }
    let glass = part(&s, "k_blue_glass");
    assert!(glass.faces.iter().all(|f| glass.materials[f.mat_id as usize].name == "blue glass"));
    assert!(part(&s, "k_steel").aabb().max.x < 1.0);
    assert!(obs.text.contains("single shell"), "{}", obs.text);
}

#[test]
fn usage_errors() {
    let mut s = strict();
    // material_mode="transfer" in the "mixes materials" case keeps the operand's own materials.
    for (src, needle) in [
        ("a = box(1,1,1) | dissolve()", "missing selection"),
        ("a = box(1,1,1) | dissolve(\"tag:nothing\")", "matches no faces"),
        ("a = box(1,1,1) | dissolve(\"top\", edges=\"top_rim\")", "give the selection once"),
        ("a = box(1,1,1) | limited_dissolve(120)", "between 0 and 90"),
        ("a = box(1,1,1) | limited_dissolve(angel=5)", "unknown keyword"),
        ("a = box(1,1,1) | make_planar(factor=3)", "between 0 and 1"),
        ("a = box(1,1,1) | dissolve_degenerate(5)", "try a smaller dist"),
        ("a = box(1,1,1) | split_concave(1)", "positional"),
        ("separate(\"nothing_here\")", "nothing_here"),
        ("b = box(1,1,1) | add(box(1,1,1) | move(3,0,0))\nseparate(\"b\", by=\"colour\")", "unknown by="),
        ("c = box(1,1,1) | mat(\"red\") | add(box(1,1,1) | move(3,0,0))\nc_1 = box(1,1,1)\nseparate(\"c\")", "already exists"),
        ("d = box(1,1,1) | mat(\"red\") | add(box(1,1,1) | mat(\"blue\", faces=\"top\") | move(3,0,0), material_mode=\"transfer\")\nseparate(\"d\", by=\"material\")", "mixes materials"),
    ] {
        let e = eval_script(&mut s, Dialect::Pipe, src).unwrap_err();
        assert!(e.contains(needle), "{src}: {e}");
    }
}
