//! Sculpt round 3: layer brushes (mask, draw_face_sets, paint, smear), displacement smear,
//! auto-masking, dyntopo detail modes, grab / thumb with dyntopo and the fold refusals.

use marmor_core::fmath::Fmath;
use marmor_core::attributes as at;
use marmor_core::invariants::MeshInvariants;
use marmor_core::shape_keys as sk;
use marmor_core::{PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, k: &str) -> &'a PolyMesh {
    let m = s.get_part(k).expect("part exists");
    assert!(MeshInvariants::compute(m).is_valid_solid(), "{k}");
    m
}

#[test]
fn mask_brush_writes_the_sculpt_mask_and_subtract_lowers_it() {
    let s = run("a = sphere(1) | sculpt([(1, 0, 0)], brush=\"mask\", radius=0.4)\n\
                 b = a | sculpt([(1, 0, 0)], brush=\"mask\", radius=0.2, direction=\"subtract\")");
    let a = part(&s, "a");
    let m = at::point_weights(a, sk::SCULPT_MASK).expect("mask layer");
    assert_eq!(a.verts, sphere_verts(&s, "a"));
    for (v, p) in a.verts.iter().enumerate() {
        let d = (*p - marmor_core::math::Vec3::new(1.0, 0.0, 0.0)).len();
        if d >= 0.4 {
            assert_eq!(m[v], 0.0);
        }
        assert!((0.0..=1.0).contains(&m[v]));
    }
    let centre = (0..a.verts.len()).min_by(|&i, &j| (a.verts[i].x - 1.0).abs().total_cmp(&(a.verts[j].x - 1.0).abs())).expect("a vertex");
    // Blender: mask += fade * strength^2 * overlap, at strength 1 one dab at the centre.
    assert!(m[centre] > 0.15, "{}", m[centre]);
    let mb = at::point_weights(part(&s, "b"), sk::SCULPT_MASK).expect("mask layer");
    assert!(mb[centre] < m[centre]);
}

fn sphere_verts(s: &Scene, k: &str) -> Vec<marmor_core::math::Vec3> {
    s.get_part(k).expect("part exists").verts.clone()
}

#[test]
fn draw_face_sets_new_set_per_stroke_or_given_id() {
    let s = run("a = sphere(1) | sculpt([[(1, 0, 0)], [(-1, 0, 0)]], brush=\"draw_face_sets\", radius=0.4)\n\
                 b = a | sculpt([(0, 0, 1)], brush=\"draw_face_sets\", radius=0.4, face_set=7)\n\
                 c = b | sculpt([(0, 0, 1), (0, 0.3, 0.95)], brush=\"draw\", radius=0.5, automask=\"face_sets\")");
    let a = part(&s, "a");
    let fs = at::layer(a, sk::FACE_SET).expect("face sets");
    let ids: std::collections::BTreeSet<i64> = (0..a.faces.len()).map(|f| fs.get(f)[0] as i64).collect();
    assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec![0, 1, 2]);
    for f in 0..a.faces.len() {
        let c = a.face_centroid(f);
        let id = fs.get(f)[0];
        if id == 1.0 {
            assert!(c.x > 0.5);
        }
        if id == 2.0 {
            assert!(c.x < -0.5);
        }
    }
    let b = part(&s, "b");
    let fb = at::layer(b, sk::FACE_SET).expect("face sets");
    assert!((0..b.faces.len()).any(|f| fb.get(f)[0] == 7.0));
    // Auto-masked by the face set under the stroke: nothing outside set 7's faces moves.
    let c = part(&s, "c");
    let mut in_set = vec![false; b.verts.len()];
    for (f, face) in b.faces.iter().enumerate() {
        if fb.get(f)[0] == 7.0 {
            for &v in &face.verts {
                in_set[v] = true;
            }
        }
    }
    let mut moved_in = 0;
    for (v, inside) in in_set.iter().enumerate() {
        if (c.verts[v] - b.verts[v]).len() > 0.0 {
            assert!(*inside, "vertex {v} outside the face set moved");
            moved_in += 1;
        }
    }
    assert!(moved_in > 5);
}

#[test]
fn paint_and_smear_write_colour_layers() {
    let s = run("a = sphere(1) | sculpt([(1, 0, 0), (0.7, 0.7, 0)], brush=\"paint\", color=(1, 0, 0), radius=0.3)\n\
                 b = sphere(1) | vcolor(\"c\", (0, 0, 1), sel=\"z>0\")\n\
                 d = b | sculpt([(1, 0, 0.25), (1, 0, -0.5)], brush=\"smear\", radius=0.4, layer=\"c\")\n\
                 e = sphere(1) | vcolor(\"k\", (0, 1, 0), domain=\"corner\") | sculpt([(1, 0, 0)], brush=\"paint\", color=(1, 1, 0), layer=\"k\", radius=0.3)");
    let a = part(&s, "a");
    let col = at::layer(a, "Color").expect("a new Color layer");
    assert_eq!(col.domain, at::Domain::Point);
    let hit = (0..a.verts.len()).min_by(|&i, &j| (a.verts[i] - marmor_core::math::Vec3::X).len().total_cmp(&(a.verts[j] - marmor_core::math::Vec3::X).len())).expect("a vertex");
    let c = col.get(hit);
    assert!(c[0] == 1.0 && c[1] < 0.5 && c[2] < 0.5, "{c:?}");
    let far = (0..a.verts.len()).find(|&v| a.verts[v].x < -0.5).expect("a vertex");
    assert_eq!(col.get(far), [1.0, 1.0, 1.0, 1.0]);
    // Smear drags the blue (from white: red falls) down below z = 0 along the stroke.
    let (b, d) = (part(&s, "b"), part(&s, "d"));
    let (cb, cd) = (at::layer(b, "c").expect("layer"), at::layer(d, "c").expect("layer"));
    let below: Vec<usize> = (0..b.verts.len()).filter(|&v| b.verts[v].z < 0.0 && b.verts[v].z > -0.3 && b.verts[v].x > 0.9).collect();
    assert!(!below.is_empty());
    assert!(below.iter().any(|&v| cd.get(v)[0] < cb.get(v)[0] - 0.05), "smear moved no colour");
    // Corner layers are painted per corner.
    let e = part(&s, "e");
    let k = at::layer(e, "k").expect("layer");
    assert_eq!(k.domain, at::Domain::Corner);
    assert!((0..k.len()).any(|i| k.get(i)[0] > 0.5));
}

#[test]
fn automask_topology_and_boundary() {
    // Two loose shells: a stroke on one leaves the other alone with automask topology.
    let s = run("two = sphere(0.5) | move(-0.6, 0, 0) | join(sphere(0.5) | move(0.6, 0, 0))\n\
                 a = two | sculpt([(0, 0, 0.3)], brush=\"draw\", radius=0.9, strength=1)\n\
                 b = two | sculpt([(-0.1, 0, 0.3)], brush=\"draw\", radius=0.9, strength=1, automask=\"topology\")\n\
                 g = grid(2, 2, 8, 8) | sculpt([(1, 0, 0)], brush=\"draw\", radius=0.5, strength=1, automask=\"boundary\")");
    let two = s.get_part("two").expect("part");
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    let moved = |m: &PolyMesh, right: bool| (0..two.verts.len()).filter(|&v| (two.verts[v].x > 0.0) == right && (m.verts[v] - two.verts[v]).len() > 0.0).count();
    assert!(moved(a, true) > 0 && moved(a, false) > 0);
    assert!(moved(b, false) > 0);
    assert_eq!(moved(b, true), 0);
    let g = s.get_part("g").expect("part");
    for p in &g.verts {
        if (p.x - 1.0).abs() < 1e-9 {
            assert_eq!(p.z, 0.0, "a boundary vertex moved");
        }
    }
    assert!(g.verts.iter().any(|p| p.z > 0.01));
}

#[test]
fn automask_cavity_spares_the_cavities() {
    let s = run("base = box(2, 2, 1) | subdivide(3) | sculpt([(0, 0, 0.5)], brush=\"draw\", radius=0.5, strength=1, direction=\"subtract\")\n\
                 a = base | sculpt([(0, 0, 0.45)], brush=\"inflate\", radius=1.2, strength=0.5)\n\
                 b = base | sculpt([(0, 0, 0.45)], brush=\"inflate\", radius=1.2, strength=0.5, automask=\"cavity\")\n\
                 c = base | sculpt([(0, 0, 0.45)], brush=\"inflate\", radius=1.2, strength=0.5, automask=\"cavity_inverted\")");
    let base = part(&s, "base");
    // The bottom of the dent: the top centre vertex.
    let pit = (0..base.verts.len()).find(|&v| base.verts[v].x.abs() < 1e-9 && base.verts[v].y.abs() < 1e-9 && base.verts[v].z > 0.0).expect("a vertex");
    assert!(base.verts[pit].z < 0.45);
    let mv = |k: &str| (part(&s, k).verts[pit] - base.verts[pit]).len();
    assert!(mv("b") < mv("a"), "cavity should spare the pit: {} vs {}", mv("b"), mv("a"));
    assert!(mv("c") > mv("b"));
}

#[test]
fn displacement_smear_needs_multires_and_moves_detail() {
    assert!(err("a = sphere(1) | sculpt([(1,0,0), (0.8,0.6,0)], brush=\"displacement_smear\")").contains("multires"));
    let s = run("m = sphere(1) | multires(2) | displace(0.05, \"marmor_noise\", scale=4)\n\
                 a = m | sculpt([(1, 0, 0), (0.7, 0.7, 0)], brush=\"displacement_smear\", radius=0.4)");
    let (m, a) = (part(&s, "m"), part(&s, "a"));
    assert_eq!(m.verts.len(), a.verts.len());
    assert!(m.verts.iter().zip(&a.verts).any(|(x, y)| (*x - *y).len() > 1e-4));
}

#[test]
fn dyntopo_detail_modes() {
    let s = run("a = sphere(1) | sculpt([(1, 0, 0)], radius=0.4, dyntopo=0.1)\n\
                 b = sphere(1) | sculpt([(1, 0, 0)], radius=0.4, dyntopo=25, detail=\"brush\")\n\
                 c = sphere(1) | sculpt([(1, 0, 0)], radius=0.4, dyntopo=0.1 / 3.4641016151377544 * 100, detail=\"relative\")");
    // 25% of the radius 0.4 is 0.1; 0.1 is 2.887% of the sphere's bounding-box diagonal.
    let (a, b, c) = (part(&s, "a"), part(&s, "b"), part(&s, "c"));
    assert_eq!(a.faces.len(), b.faces.len());
    assert_eq!(a.verts, b.verts);
    assert_eq!(a.faces.len(), c.faces.len());
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], detail=\"brush\")").contains("dyntopo"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], dyntopo=25, detail=\"screen\")").contains("detail mode"));
}

#[test]
fn grab_with_dyntopo_follows_a_long_pull_on_a_coarse_mesh() {
    let s = run("a = box(1, 1, 1) | sculpt([(0.5, 0, 0), (1.0, 0, 0)], brush=\"grab\", radius=0.3)\n\
                 b = box(1, 1, 1) | sculpt([(0.5, 0, 0), (1.0, 0, 0)], brush=\"grab\", radius=0.3, dyntopo=0.06)\n\
                 c = sphere(1) | sculpt([(0, 0, 1), (0.3, 0, 1.6)], brush=\"thumb\", radius=0.4, dyntopo=0.08)");
    // Without dyntopo no box vertex is under the brush; with it the face gains vertices and the
    // grab pulls them out by strength 0.4 * 0.5.
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    assert_eq!(a.verts.len(), 8);
    let max_x = b.verts.iter().map(|p| p.x).fold(f64::MIN, f64::fmax);
    assert!((max_x - 0.7).abs() < 0.01, "{max_x}");
    part(&s, "c");
}

#[test]
fn folding_drags_are_refused_with_a_hint() {
    let e = err("a = grid(2, 2, 8, 8) | sculpt([(0, 0, 0), (0.4, 0, 0)], brush=\"grab\", radius=0.3, strength=1)");
    assert!(e.contains("overtakes") && e.contains("radius of at least"), "{e}");
    let e = err("a = sphere(1) | sculpt([(1, 0, 0), (-1.5, 0, 0)], brush=\"grab\", radius=0.5, strength=1)");
    assert!(e.contains("pushes the surface"), "{e}");
    // The suggested radius works.
    run("a = grid(2, 2, 8, 8) | sculpt([(0, 0, 0), (0.4, 0, 0)], brush=\"grab\", radius=0.64, strength=1)");
}

#[test]
fn layer_brush_option_errors() {
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], color=(1,0,0))").contains("paint"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"draw\", face_set=2)").contains("draw_face_sets"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"paint\", color=(2,0,0))").contains("0..1"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], automask=\"face_sets\")").contains("face sets"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], automask=\"wobbly\")").contains("automask"));
    assert!(err("a = sphere(1) | vcolor(\"k\", (0,1,0), domain=\"corner\") | sculpt([(1,0,0), (0,1,0)], brush=\"smear\", layer=\"k\")").contains("corner"));
    assert!(err("a = sphere(1) | sculpt([(1,0,0)], brush=\"twist\")").contains("unknown brush"));
}

#[test]
fn scene_glb_keeps_each_parts_own_paint() {
    // Two unchanged spheres painted differently: the scene export must not share one mesh
    // buffer between them (COLOR_0 is per mesh), while plain copies still share one.
    let s = run("a = sphere(1) | sculpt([(1, 0, 0)], brush=\"paint\", color=(1, 0, 0), radius=0.4)\n\
                 b = sphere(1) | sculpt([(0, 0, 1)], brush=\"paint\", color=(0, 0, 1), radius=0.4) | move(3, 0, 0)\n\
                 c = sphere(1) | move(6, 0, 0)\n\
                 d = sphere(1) | move(9, 0, 0)");
    let parts: Vec<(String, std::sync::Arc<PolyMesh>)> = ["a", "b", "c", "d"].iter().map(|k| (k.to_string(), std::sync::Arc::clone(s.get_part(k).expect("part")))).collect();
    let nodes: Vec<(&str, &std::sync::Arc<PolyMesh>, [f64; 3])> = parts.iter().map(|(k, m)| (k.as_str(), m, [0.0; 3])).collect();
    let glb = marmor_core::export::write_scene_glb_bytes(&nodes, true).expect("glb");
    let len = u32::from_le_bytes(glb[12..16].try_into().expect("chunk length")) as usize;
    let json = std::str::from_utf8(&glb[20..20 + len]).expect("json chunk");
    let meshes = json.split("\"meshes\"").nth(1).expect("meshes array");
    let n = meshes.matches("\"primitives\"").count();
    assert_eq!(n, 3, "a and b keep their own meshes, c and d share one: {json}");
}
