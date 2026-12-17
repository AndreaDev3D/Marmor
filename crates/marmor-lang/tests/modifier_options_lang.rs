//! Blender modifier options added from the RNA option audit (generate group):
//! Solidify Simple keywords, Triangulate quad methods, Build, Subdivision Surface
//! type / boundary / creases, Screw merge, Remesh remove-disconnected, Weld vertex
//! group, Edge Split by sharp marks, Array UV offset.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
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

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error: {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

#[test]
fn solidify_blender_simple_keywords() {
    let (s, _) = run(
        "cup = cyl(1, 1, segs=16) | delete(top) | solidify(0.1, even=true, quality_normals=true)\n\
         ball = icosphere(1, subdivs=1) | solidify(0.2, even=true)\n\
         ro = cyl(1, 1, segs=16) | delete(top) | solidify(0.1, rim_only=true)\n\
         fl = cyl(1, 1, segs=16) | delete(top) | solidify(0.1, flip=true, even=true)",
    );
    let cup = inv(&s, "cup");
    assert_eq!((cup.verts, cup.faces), (64, 50));
    assert!(!cup.surface && cup.watertight);
    let ball = inv(&s, "ball");
    assert_eq!((ball.verts, ball.faces, ball.components), (24, 40, 2), "{ball:?}");
    let ro = inv(&s, "ro");
    assert!(ro.surface, "rim_only on an open cup stays a surface");
    assert_eq!((ro.verts, ro.faces), (48, 33));
    assert!(!inv(&s, "fl").surface);
    assert!(err("a = cyl(1,1) | delete(top) | solidify(0.1, even=true, open_top=true)").contains("open_top"));
}

#[test]
fn triangulate_quad_methods() {
    let (s, _) = run(
        "a = box(2,1,0.5) | triangulate(quad_method=\"beauty\")\n\
         b = box(2,1,0.5) | triangulate(quad_method=\"longest\")\n\
         c = box(2,1,0.5) | triangulate(quad_method=\"fixed_alternate\")",
    );
    for n in ["a", "b", "c"] {
        let i = inv(&s, n);
        assert_eq!((i.verts, i.faces), (8, 12), "{n}");
        assert!((i.volume - 1.0).abs() < 1e-9);
    }
    assert!(err("a = box(1,1,1) | triangulate(quad_method=\"zigzag\")").contains("quad_method"));
}

#[test]
fn build_keeps_a_fraction_of_the_faces() {
    let (s, text) = run(
        "bd = grid(3,3,nx=3) | build(0.5)\n\
         bdr = grid(3,3,nx=3) | build(0.5, reverse=true)\n\
         rnd = grid(3,3,nx=3) | build(fraction=0.5, random=true, seed=3)",
    );
    for n in ["bd", "bdr", "rnd"] {
        let i = inv(&s, n);
        assert!(i.surface);
        assert_eq!(i.faces, 4, "{n}");
    }
    assert!(text.contains("build: 4 of 9 faces"), "{text}");
}

#[test]
fn subsurf_type_boundary_and_creases() {
    let (s, _) = run(
        "ss = icosphere(1, subdivs=1) | subsurf(2, type=\"simple\")\n\
         kc = grid(2,2,nx=2) | subsurf(1, boundary=\"keep_corners\")\n\
         nc = box(1,1,1) | attr(\"crease_edge\", 1, domain=\"edge\") | subsurf(1, use_creases=false)\n\
         cc = box(1,1,1) | subsurf(1)",
    );
    let ss = inv(&s, "ss");
    assert_eq!((ss.verts, ss.faces), (242, 240));
    // Simple keeps the flat faces: the icosahedron's volume (radius 1) is unchanged.
    assert!((ss.volume - 2.536).abs() < 1e-3, "{}", ss.volume);
    assert_eq!(inv(&s, "kc").verts, 25);
    let nc = inv(&s, "nc");
    let cc = inv(&s, "cc");
    assert_eq!(nc.verts, 26);
    assert!((nc.volume - cc.volume).abs() < 1e-9, "use_creases=false ignores the creases");
    assert!(err("a = box(1,1,1) | subsurf(1, type=\"simple\", limit_surface=true)").contains("simple"));
}

#[test]
fn subsurf_defaults_to_blenders_limit_surface() {
    let (s, _) = run(
        "lim = box(2,2,2) | subsurf(2)\n\
         cage = box(2,2,2) | subsurf(2, limit_surface=false)\n\
         lay = box(2,2,2) | crease(\"top_rim\", 1) | subsurf(2)\n\
         lay_cage = box(2,2,2) | crease(\"top_rim\", 1) | subsurf(2, limit_surface=false)",
    );
    // Blender 5.1's default Subdivision Surface (Use Limit Surface on): the same vertices to 1e-6;
    // on a 2-unit cube at level 2 its largest x is 0.839506.
    let lim = s.get_part("lim").expect("lim");
    let max_x = lim.verts.iter().map(|v| v.x).fold(f64::MIN, f64::fmax);
    assert!((inv(&s, "lim").volume - 2.453).abs() < 1e-3, "{}", inv(&s, "lim").volume);
    assert!((inv(&s, "cage").volume - 2.796).abs() < 1e-3, "limit_surface=false keeps the old positions");
    assert!((max_x - 0.839506).abs() < 1e-5, "{max_x}");
    assert!(inv(&s, "lay").volume < inv(&s, "lay_cage").volume, "creased parts take the limit surface too");
    // crease=<degrees>: the angle is measured once on the input and the edges keep crease 1 at
    // every level, exactly as an explicit crease layer on the same edges.
    let (s2, _) = run(
        "k = cyl(1, 1, segs=16)\n\
         ang = k | subsurf(3, crease=30)\n\
         lay = k | crease(\"sharp:30\", 1) | subsurf(3)\n\
         ang_c = k | subsurf(2, crease=30, limit_surface=false)\n\
         lay_c = k | crease(\"sharp:30\", 1) | subsurf(2, limit_surface=false)",
    );
    for (a, b) in [("ang", "lay"), ("ang_c", "lay_c")] {
        let (ma, mb) = (s2.get_part(a).expect("a"), s2.get_part(b).expect("b"));
        assert_eq!(ma.verts.len(), mb.verts.len());
        let worst = ma.verts.iter().zip(&mb.verts).map(|(p, q)| (*p - *q).len()).fold(0.0, f64::fmax);
        assert!(worst < 1e-12, "{a} vs {b}: {worst}");
    }
    // The Scene API (and the compact dialect, which calls it) takes the same default.
    let mut c = Scene::new();
    c.add_box("b", 2.0, 2.0, 2.0, marmor_core::math::Vec3::ZERO).expect("box");
    let v = c.subsurf("b", 2).expect("scene subsurf").volume;
    assert!((v - 2.453).abs() < 1e-3, "{v}");
}

#[test]
fn screw_merge_remesh_remove_disconnected() {
    let (s, text) = run(
        "sc = screw([(0.005,0),(1,0),(1,1),(0.005,1)], steps=24, merge=0.01)\n\
         rd = box(1,1,1) | add(sphere(0.2, at=(2,0,0))) | remesh(mode=\"smooth\", depth=5, remove_disconnected=true, threshold=0.5)",
    );
    let sc = inv(&s, "sc");
    // Blender 5.1 Screw, steps 24, Merge 0.01: 50 V / 72 F, volume 3.10583.
    assert_eq!((sc.verts, sc.faces), (50, 72));
    assert!((sc.volume - 3.10583).abs() < 1e-4, "{}", sc.volume);
    let rd = inv(&s, "rd");
    // Blender 5.1 Remesh Smooth depth 5, Remove Disconnected: 728 V / 726 F (812 / 808 with the
    // ball kept); the octree modes are a port of Blender's dualcon.
    assert_eq!((rd.verts, rd.faces, rd.components), (728, 726, 1));
    assert!(text.contains("remesh smooth: depth 5, 728 vertices, 726 faces"), "{text}");
}

#[test]
fn merge_vgroup_edge_split_sharp_array_uv_offset() {
    let (s, _) = run(
        "left = box(1,1,1) | array(2, (1.0005,0,0), union=false) | vgroup(\"g\", expr=\"1 - x\") | merge(0.001, vgroup=\"g\")\n\
         right = box(1,1,1) | array(2, (1.0005,0,0), union=false) | vgroup(\"g\", expr=\"1 - x\") | merge(0.001, vgroup=\"g\", invert_vgroup=true)\n\
         es = box(1,1,1) | mark_sharp(\"top_rim\") | edge_split(by_angle=false)\n\
         es0 = box(1,1,1) | edge_split(by_angle=false)\n\
         au = box(1,1,1) | uv() | array(3, (1.5,0,0), union=false, uv_offset=(1,0))",
    );
    // Copies 0.0005 apart; weight 1 - x is above 0 on both walls (x ~ 0.5): they weld.
    assert_eq!(inv(&s, "left").components, 1);
    // Inverted, the wall's vertices are outside the mask: nothing welds.
    assert_eq!(inv(&s, "right").components, 2);
    // The four sharp top edges split the top face off the box.
    let es = inv(&s, "es");
    assert!(es.surface);
    // Blender 5.1 Edge Split (Edge Angle off, Sharp Edges on): 12 V / 6 F.
    assert_eq!((es.verts, es.faces), (12, 6), "{es:?}");
    assert_eq!(inv(&s, "es0").faces, 6, "no angle split and no marks: unchanged");
    let au = s.get_part("au").unwrap();
    let us: Vec<f32> = au.faces.iter().flat_map(|f| f.uvs.iter().map(|uv| uv[0])).collect();
    let (lo, hi) = us.iter().fold((f32::MAX, f32::MIN), |(a, b), &u| (a.fmin(u), b.fmax(u)));
    assert!(lo >= -1e-6 && hi > 2.0 && hi <= 3.0 + 1e-6, "copies 1 and 2 shift U by 1 and 2: {lo}..{hi}");
}

#[test]
fn subsurf_quality_drops_leftover_semi_sharpness() {
    // Blender 5.1: an all-creased (0.7) 2-unit cube at level 1 (same vertices to 1e-6) has volume
    // 7.153 with Quality 3 (the creases' sharpness 4.9 is refined to level 3, the rest ignored)
    // and 7.761 with Quality 5 (refined until used up); Marmor's volume of the same vertices
    // splits the bent quads differently: 7.188 and 7.772.
    let (s, _) = run(
        "q3 = box(2) | crease(\"all\", 0.7) | subsurf(1)\n\
         q5 = box(2) | crease(\"all\", 0.7) | subsurf(1, quality=5)",
    );
    assert!((inv(&s, "q3").volume - 7.188).abs() < 2e-3, "{}", inv(&s, "q3").volume);
    assert!((inv(&s, "q5").volume - 7.772).abs() < 2e-3, "{}", inv(&s, "q5").volume);
    assert!(err("a = box(2) | subsurf(1, quality=0)").contains("quality"));
}

#[test]
fn primitive_cap_fill_and_torus_dimensions() {
    let (s, _) = run(
        "fan = cyl(1, 2, segs=8, fill=\"fan\")\n\
         open = cyl(1, 2, segs=8, fill=\"none\")\n\
         cfan = cone(1, 0.5, 2, segs=8, fill=\"fan\")\n\
         capex = cone(1, 0, 2, segs=8, fill=\"none\")\n\
         ei = torus(exterior=1.5, interior=0.5, segs=12, rings=6)",
    );
    // Blender's Cylinder / Cone with Cap Fill Type Triangle Fan / Nothing, and its Torus in
    // Exterior/Interior mode.
    let fan = inv(&s, "fan");
    assert_eq!((fan.verts, fan.faces), (18, 24));
    assert!((fan.volume - 5.65685).abs() < 1e-4);
    let open = s.get_part("open").expect("open");
    assert_eq!((open.verts.len(), open.faces.len()), (16, 8));
    assert_eq!(inv(&s, "cfan").faces, 24);
    assert_eq!(s.get_part("capex").expect("capex").faces.len(), 8);
    let ei = inv(&s, "ei");
    assert_eq!(ei.verts, 72);
    assert!((ei.volume - 3.89711).abs() < 2e-3, "{}", ei.volume);
    assert!(err("a = cyl(1, 1, fill=\"star\")").contains("fill"));
    assert!(err("a = torus(exterior=1)").contains("together"));
}

#[test]
fn vertex_random_wireframe_crease_decimate_symmetry() {
    let (s, _) = run(
        "r = box(2) | vertex_random(0.3, seed=0)\n\
         r2 = box(2) | randomize(0.3, seed=0)\n\
         keep = box(2) | vertex_random(0.3, seed=0, sel=\"z>0\")\n\
         w = box(2) | wireframe(0.1, crease=true) | subsurf(1)\n\
         w0 = box(2) | wireframe(0.1) | subsurf(1)\n\
         d = sphere(1, segs=32) | decimate(0.5, symmetry=\"x\")",
    );
    let r = s.get_part("r").expect("r");
    let r2 = s.get_part("r2").expect("r2");
    assert_eq!(r.verts, r2.verts, "randomize is an alias");
    // Blender's first random offset of seed 0 at amount 0.3.
    let b = s.get_part("keep").expect("keep");
    assert!(b.verts.iter().filter(|v| v.z < 0.0).all(|v| (v.x.abs() - 1.0).abs() < 1e-12), "unselected vertices stay");
    // Blender: the creased wire cube subdivides to 0.049, the plain one to 0.268 (same vertices to
    // 1e-6; Marmor's volume formula gives 0.048 and 0.278).
    assert!((inv(&s, "w").volume - 0.048).abs() < 2e-3, "{}", inv(&s, "w").volume);
    assert!((inv(&s, "w0").volume - 0.278).abs() < 2e-3, "{}", inv(&s, "w0").volume);
    let d = s.get_part("d").expect("d");
    let worst = d
        .verts
        .iter()
        .map(|p| d.verts.iter().map(|q| (*q - marmor_core::math::Vec3::new(-p.x, p.y, p.z)).len()).fold(f64::MAX, f64::fmin))
        .fold(0.0, f64::fmax);
    // Blender 5.1 on this mesh at 0.5: 242 V, every vertex on its mirror (3.6e-16).
    assert_eq!(d.verts.len(), 242);
    assert!(worst < 1e-6, "decimate symmetry: {worst}");
    assert!(err("a = sphere(1) | decimate(0.3, symmetry=\"w\")").contains("axis"));
}
