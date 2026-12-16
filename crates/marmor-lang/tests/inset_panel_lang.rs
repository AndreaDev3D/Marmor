//! Region inset on imprinted curved panels from the language (the border crosses the sphere's
//! tessellation, leaving edges much shorter than the inset width), and the fillet fallback on an
//! extruded panel.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    s
}

fn solid(s: &Scene, name: &str) -> f64 {
    let m = s.get_part(name).expect("part");
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.components == 1, "{name}: {inv:?}");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
    inv.signed_volume
}

#[test]
fn sunk_panels_on_spheres() {
    let s = run(
        "a0 = sphere(1) | imprint([(-0.3,-0.3),(0.3,-0.3),(0.3,0.3),(-0.3,0.3)], dir=(0,0,-1), tag=\"panel\")\n\
         a = a0 | inset(\"tag:panel\", 0.04, depth=-0.03)\n\
         b0 = sphere(1, segs=64) | imprint([(-0.3,-0.3),(0.3,-0.3),(0.3,0.3),(-0.3,0.3)], dir=(0,0,-1), tag=\"panel\")\n\
         b = b0 | inset(\"tag:panel\", 0.03, depth=-0.03)\n\
         c0 = sphere(1, segs=48) | imprint([(0.3*cos(2*pi*i/24)+0.05, 0.3*sin(2*pi*i/24)+0.02) for i in range(24)], dir=(0,0,-1), tag=\"panel\")\n\
         c = c0 | inset(\"tag:panel\", 0.03, depth=-0.02)\n\
         d = c0 | inset(\"tag:panel\", 0.03, depth=0.02)",
    );
    for (base, part) in [("a0", "a"), ("b0", "b"), ("c0", "c")] {
        assert!(solid(&s, part) < solid(&s, base), "{part}");
    }
    assert!(solid(&s, "d") > solid(&s, "c0"));
}

#[test]
fn extruded_panel_bevel_and_fillet() {
    let s = run(
        "P = sphere(1, segs=48) | imprint([(-0.31,-0.3),(0.3,-0.29),(0.3,0.31),(-0.3,0.3)], dir=(0,0,-1), tag=\"panel\")\n\
         a = P | extrude(\"tag:panel\", 0.04) | fillet(0.01, edges=\"convex and z<-0.5\", segs=3)\n\
         b = P | extrude(\"tag:panel\", 0.04) | bevel(\"sharp:30 and z<-0.5\", 0.01, segs=2)",
    );
    solid(&s, "a");
    solid(&s, "b");
}
