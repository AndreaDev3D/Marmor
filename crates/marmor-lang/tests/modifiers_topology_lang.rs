//! Generate modifiers in Marmor-Pipe, part 2: screw, poke, tris_to_quads, beautify, decimate
//! modes, edge_split, skin.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn run(src: &str) -> (Scene, String) {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{}", obs.text);
    (s, obs.text)
}

fn inv(s: &Scene, name: &str) -> MeshInvariants {
    let m = s.get_part(name).unwrap_or_else(|_| panic!("no part {name}"));
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid(), "{name}: {inv:?}");
    inv
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn err(src: &str) -> String {
    let mut s = strict();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Err(e) => e,
        Ok(o) if !o.ok => o.text,
        Ok(o) => panic!("expected an error for {src}\n{}", o.text),
    }
}

#[test]
fn screw_profiles() {
    let (s, _) = run(
        "ring = screw([(1.75,-0.25), (2.25,-0.25), (2.25,0.25), (1.75,0.25), (1.75,-0.25)], steps=64)\n\
         coil = screw([(1.75,-0.25), (2.25,-0.25), (2.25,0.25), (1.75,0.25), (1.75,-0.25)], screw=1, iterations=3, at=(10,0,0))\n\
         band = screw([(1,0), (1,1)], angle=90)\n\
         bowl = screw([(0,0), (1,0), (1,1)], axis=\"z\")\n\
         side = screw([(0,0,1), (0,1,1)], axis=(1,0,0), origin=(0,0,0), angle=180, steps=8)",
    );
    let ring = inv(&s, "ring");
    assert!(!s.get_part("ring").unwrap().surface);
    assert_eq!(ring.genus, 1);
    let coil = inv(&s, "coil");
    assert!(close(coil.size[2], 3.5, 1e-9) && close(coil.bbox_min[0], 7.75, 0.01), "{coil:?}");
    let band = s.get_part("band").unwrap();
    assert!(band.surface);
    assert_eq!(inv(&s, "band").boundary_loops, 1);
    // The bottom reaches the axis, the rim does not: a cup surface (one open rim).
    assert!(s.get_part("bowl").unwrap().surface);
    assert_eq!(inv(&s, "bowl").boundary_loops, 1);
    let side = inv(&s, "side");
    assert!(close(side.bbox_min[2], -1.0, 1e-9), "{side:?}");
}

#[test]
fn poke_quads_beautify() {
    let (s, text) = run(
        "a = box(2,2,2) | poke()\n\
         b = box(2,2,2) | poke(top, offset=0.5)\n\
         c = box(1,2,3) | triangulate() | tris_to_quads()\n\
         d = sphere(1) | triangulate() | beautify(angle=20)\n\
         e = tris_to_quads(box(1,1,1) | triangulate(), angle=10, shape=10)",
    );
    let a = inv(&s, "a");
    assert_eq!((a.faces, a.verts), (24, 14));
    let b = inv(&s, "b");
    assert!(close(b.volume, 8.0 + 4.0 * 0.5 / 3.0, 1e-9) && close(b.size[2], 2.5, 1e-12), "{b:?}");
    assert_eq!(inv(&s, "c").faces, 6);
    inv(&s, "d");
    assert_eq!(inv(&s, "e").faces, 6);
    assert!(text.contains("poke: 1 face(s) poked"), "{text}");
}

#[test]
fn decimate_modes() {
    let (s, text) = run(
        "a = box(2,2,2) | subdivide(2) | decimate(mode=\"unsubdivide\", iterations=2)\n\
         b = box(2,2,2) | subdivide(1) | decimate(iterations=1)\n\
         c = cyl(1, 1, segs=48) | decimate(mode=\"planar\", angle=10)\n\
         d = box(1,1,1) | subdivide(1) | decimate(0.5)\n\
         e = grid(2, nx=4) | subdivide(1) | decimate(mode=\"unsubdivide\", iterations=1)",
    );
    let a = inv(&s, "a");
    assert_eq!((a.faces, a.verts), (6, 8));
    assert!(close(a.volume, 8.0, 1e-12));
    assert_eq!(inv(&s, "b").faces, 6);
    let c = inv(&s, "c");
    assert!(c.faces < 48 && c.verts < 96, "{c:?}");
    inv(&s, "d");
    // Surfaces too: the 8x8 grid goes back to 4x4.
    assert!(s.get_part("e").unwrap().surface);
    assert_eq!(inv(&s, "e").faces, 16);
    assert!(text.contains("decimate unsubdivide: 2 level(s) removed"), "{text}");
}

#[test]
fn edge_split_and_skin() {
    let (s, text) = run(
        "a = box(1,1,1) | edge_split()\n\
         b = cyl(1, 2) | edge_split(angle=30)\n\
         c = box(1,1,1) | edge_split(100)\n\
         y = skin([(0,0,0), (0,0,1), (0.6,0,1.6), (-0.6,0,1.6)], edges=[(0,1), (1,2), (1,3)], radius=[0.25, 0.2, 0.12, 0.12])\n\
         rod = skin([(0,0,0), (2,0,0)], radius=0.2, z0=0, method=\"volume\")\n\
         bar = skin([(0,0,0), (2,0,0)], radius=0.2, z0=0)",
    );
    let a = inv(&s, "a");
    assert!(s.get_part("a").unwrap().surface);
    assert_eq!((a.components, a.verts), (6, 24));
    assert_eq!(inv(&s, "b").components, 3);
    assert!(!s.get_part("c").unwrap().surface);
    let y = inv(&s, "y");
    assert_eq!((y.components, y.genus), (1, 0));
    let rod = inv(&s, "rod");
    assert!(close(rod.size[0], 2.4, 0.02) && close(rod.bbox_min[2], 0.0, 1e-12), "{rod:?}");
    // Volume of a capsule: cylinder + sphere.
    let cap = std::f64::consts::PI * 0.04 * 2.0 + 4.0 / 3.0 * std::f64::consts::PI * 0.008;
    assert!(close(rod.volume, cap, cap * 0.05), "{} vs {cap}", rod.volume);
    // Blender's cage on two points: a box from point to point, radius 0.2 each side (the edge is
    // cut into frames about one radius apart).
    let bar = inv(&s, "bar");
    assert_eq!((bar.verts, bar.faces), (28, 26));
    assert!(close(bar.volume, 2.0 * 0.4 * 0.4, 1e-9) && close(bar.size[0], 2.0, 1e-9), "{bar:?}");
    assert!(text.contains("edge_split: split 12 edge(s)"), "{text}");
}

#[test]
fn topology_usage_errors() {
    assert!(err("a = screw([(1,0)])").contains("at least 2"));
    assert!(err("a = screw([(1,0),(1,1)], angle=400)").contains("overlap"));
    assert!(err("a = screw([(1,0),(1,1)], axis=\"w\")").contains("axis"));
    assert!(err("a = box(1,1,1) | poke(\"z>5\")").contains("matched no faces"));
    assert!(err("a = box(1,1,1) | tris_to_quads(angle=270)").contains("0..180"));
    // iterations=1: Blender's default 0 is a no-op, so nothing would be refused.
    assert!(err("a = box(1,1,1) | decimate(mode=\"unsubdivide\", iterations=1)").contains("pattern"));
    assert!(err("a = box(1,1,1) | decimate(mode=\"wavy\")").contains("unknown decimate mode"));
    assert!(err("a = box(1,1,1) | decimate(mode=\"planar\", iterations=2)").contains("belongs to"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], edges=[(0,5)])").contains("does not exist"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], edges=[(0,5)], method=\"volume\")").contains("does not exist"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], radius=[0.1], method=\"volume\")").contains("radii"));
    assert!(err("a = skin([(0,0,0),(1,0,0),(2,0,0)], radius=[0.1, 0.2, 0.3, 0.4])").contains("radius list has 4 entries for 3 points"));
}

#[test]
fn remesh_modes() {
    let (s, text) = run(
        "b = box(2,1.5,1) | cut(cyl(0.4, 2)) | remesh(mode=\"blocks\", depth=4)\n\
         h = box(2,1.5,1) | cut(cyl(0.4, 2)) | remesh(mode=\"sharp\", depth=5)\n\
         m = box(2,1.5,1) | remesh(mode=\"smooth\", voxel_size=0.1)\n\
         v = box(2,1.5,1) | remesh(0.1)",
    );
    assert_eq!(inv(&s, "b").genus, 1);
    let h = inv(&s, "h");
    assert_eq!(h.genus, 1);
    let hole = std::f64::consts::PI * 0.16;
    assert!(close(h.volume, 3.0 - hole, 0.02), "{}", h.volume);
    // Blender's float output: 2.0000013.
    assert!(close(h.size[0], 2.0, 2e-6), "{:?}", h.size);
    inv(&s, "m");
    inv(&s, "v");
    assert!(text.contains("remesh blocks: depth 4, "), "{text}");
    assert!(err("a = box(1,1,1) | remesh(mode=\"hexa\")").contains("unknown remesh mode"));
    assert!(err("a = box(1,1,1) | remesh(mode=\"sharp\", depth=12)").contains("depth"));
    assert!(err("a = box(1,1,1) | remesh(0.1, depth=3)").contains("not both"));
}

/// Blender 5.1's Skin modifier on the same graphs (bl/sk.py): vertex and face counts and volumes.
/// Every vertex matches Blender within 7e-7 (the comparison script in the parity scratch); here the
/// counts and volumes pin it.
#[test]
fn skin_builds_blenders_cage() {
    let (s, text) = run(
        "chain = skin([(0,0,0),(1,0,0),(2,0.5,0),(3,0.5,1)], radius=0.25)\n\
         chain_r = skin([(0,0,0),(1,0,0),(2,0.5,0),(3,0.5,1)], radius=[(0.3,0.2),(0.25,0.25),(0.2,0.1),(0.15,0.15)])\n\
         y = skin([(0,0,0),(0,0,1),(-0.8,0,1.8),(0.8,0,1.8)], edges=[(0,1),(1,2),(1,3)], radius=0.25)\n\
         cross = skin([(0,0,0),(1,0,0),(-1,0,0),(0,1,0),(0,-1,0)], edges=[(0,1),(0,2),(0,3),(0,4)])\n\
         ring = skin([(0,0,0),(1,0,0),(1,1,0),(0,1,0)], edges=[(0,1),(1,2),(2,3),(3,0)])\n\
         loose = skin([(0,0,0),(1,0,0),(2,0.5,0),(3,0.5,1)], loose=[1])\n\
         root3 = skin([(0,0,0),(1,0,0),(2,0.5,0),(3,0.5,1)], root=3)\n\
         ybs = skin([(0,0,0),(0,0,1),(-0.8,0,1.8),(0.8,0,1.8)], edges=[(0,1),(1,2),(1,3)], branch_smoothing=0.5, smooth=true)\n\
         ysym = skin([(0,0,0),(0,0,1),(-0.8,0,1.8),(0.8,0,1.8)], edges=[(0,1),(1,2),(1,3)], symmetry=\"none\")\n\
         dot = skin([(0,0,0)])",
    );
    // (name, V, F, Blender volume, genus)
    for (name, v, f, vol, g) in [
        ("chain", 40, 38, 0.870514, 0),
        ("chain_r", 48, 46, 0.543303, 0),
        ("y", 34, 34, 0.796797, 0),
        ("cross", 40, 38, 0.909722, 0),
        ("ring", 48, 48, 0.902369, 1),
        ("loose", 40, 38, 0.870514, 0),
        ("root3", 40, 38, 0.870514, 0),
        ("dot", 8, 6, 0.125, 0),
    ] {
        let m = inv(&s, name);
        assert_eq!((m.verts, m.faces, m.genus, m.components), (v, f, g, 1), "{name}: {m:?}");
        // Vertices agree within 7e-7; bent quads are split differently for the volume (5e-4).
        assert!(close(m.volume, vol, 5e-4), "{name}: {} vs Blender {vol}", m.volume);
    }
    // Branch smoothing pulls the branch hull in (Blender 0.72617; the flat hull patch is split
    // into triangles differently, so the smoothed vertices differ by up to 0.05).
    let ybs = inv(&s, "ybs");
    assert!(ybs.volume < 0.79 && close(ybs.volume, 0.72617, 5e-3), "{}", ybs.volume);
    assert_eq!(s.get_part("ybs").unwrap().smooth_angle_deg, Some(180.0));
    assert_eq!(s.get_part("y").unwrap().smooth_angle_deg, None);
    assert!(close(inv(&s, "ysym").volume, 0.796797, 5e-4));
    assert!(text.contains("skin: Blender cage, 1 branch point(s)"), "{text}");
    assert!(err("a = skin([(0,0,0),(1,0,0)], symmetry=\"w\")").contains("symmetry"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], method=\"blob\")").contains("method"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], method=\"volume\", root=0)").contains("belongs to Blender's cage"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], root=4)").contains("does not exist"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], branch_smoothing=2)").contains("0..1"));
    assert!(err("a = skin([(0,0,0),(1,0,0)], radius=0)").contains("must be > 0"));
}

/// Blender's Remesh Sharpness (sharp mode): a feature vertex further than `sharpness` cells
/// outside its cell falls back to the mean of the crossings. Blender 5.1 on its cone (depth 4,
/// scale 0.9): volume 2.0818 at sharpness 0, 2.0905 from 0.5 up (the exact cone: 2.0809).
/// A rotated cube used to fail at depth 4 (the ambiguity fill reached the grid's edge).
#[test]
fn remesh_sharpness_and_rotated_cube() {
    let vol = |s: f64| {
        let (sc, _) = run(&format!("a = cone() | remesh(mode=\"sharp\", depth=4, sharpness={s})"));
        inv(&sc, "a").volume
    };
    let (v0, v05, v1, v4) = (vol(0.0), vol(0.5), vol(1.0), vol(4.0));
    assert!(v0 < v05 - 0.005, "{v0} {v05}");
    assert!(close(v1, v4, 1e-9) && v05 <= v1 + 1e-9, "{v05} {v1} {v4}");
    // Blender's default is 1.
    let (sc, _) = run("a = cone() | remesh(mode=\"sharp\", depth=4)");
    assert!(close(inv(&sc, "a").volume, v1, 1e-12));
    for mode in ["sharp", "smooth", "blocks"] {
        let (sc, _) = run(&format!("a = box() | rot(17.188734, 28.647890, 11.459156) | remesh(mode=\"{mode}\", depth=4)"));
        let i = inv(&sc, "a");
        assert!(i.is_valid_solid() && close(i.volume, 8.0, 0.6), "{mode}: {i:?}");
    }
    assert!(err("a = cone() | remesh(mode=\"smooth\", depth=4, sharpness=1)").contains("sharpness= belongs to mode=\"sharp\""));
    assert!(err("a = cone() | remesh(mode=\"sharp\", depth=4, sharpness=-1)").contains("sharpness must be >= 0"));
}
