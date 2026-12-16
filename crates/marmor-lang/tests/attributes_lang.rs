//! Stored data layers in Marmor-Pipe (parity backlog F3): `attr`, `attr_remove`, attribute
//! reads in expressions, `attr:` selections, and the carry through other operations.

use marmor_core::attributes as at;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn run(src: &str) -> (Scene, String) {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    let text = obs.text;
    (s, text)
}

fn err(src: &str) -> String {
    let mut s = strict();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn w(m: &PolyMesh, name: &str) -> Vec<f64> {
    at::point_weights(m, name).unwrap_or_else(|| panic!("layer {name} missing"))
}

const LINEAR: &str = "b = box(2, 2, 2) | attr(\"w\", expr=\"0.5*z + 0.5\")\n";

#[test]
fn attr_writes_layers_without_moving_geometry() {
    let (s, text) = run(&format!(
        "{LINEAR}c = b | attr(\"tint\", (1, 0, 0), domain=\"face\", sel=\"top\") | attr(\"id\", 3, type=\"int\", domain=\"face\") | attr(\"hot\", true, sel=\"z>0\")"
    ));
    assert!(text.contains("attrs: w(point float) tint(face vec3) id(face int) hot(point bool)"), "{text}");
    let (b, c) = (part(&s, "b"), part(&s, "c"));
    assert_eq!(b.verts, c.verts, "data layers never move vertices");
    let wv = w(c, "w");
    for (i, p) in c.verts.iter().enumerate() {
        assert!((wv[i] - (0.5 * p.z + 0.5)).abs() < 1e-6);
    }
    let tint = at::layer(c, "tint").unwrap();
    for fi in 0..c.faces.len() {
        let top = c.face_normal(fi).z > 0.5;
        assert_eq!(tint.get(fi)[0], if top { 1.0 } else { 0.0 });
    }
    assert!(at::layer(c, "id").unwrap().data.iter().all(|&x| x == 3.0));
    let hot = w(c, "hot");
    for (i, p) in c.verts.iter().enumerate() {
        assert_eq!(hot[i], if p.z > 0.0 { 1.0 } else { 0.0 });
    }
}

#[test]
fn expressions_read_attributes_and_selections_test_them() {
    let (s, _) = run(&format!(
        "{LINEAR}d = b | displace(1, expr=\"w*0.25\", direction=\"z\")\nt = b | transform(verts=\"attr:w>0.5\", move=(0, 0, 1))\nf = b | attr(\"k\", expr=\"w*2\", domain=\"face\")"
    ));
    let d = part(&s, "d");
    for p in &d.verts {
        // Top vertices (w = 1) rise by 0.25, bottom ones (w = 0) stay.
        let want = if p.z > 0.0 { 1.25 } else { -1.0 };
        assert!((p.z - want).abs() < 1e-9, "{p:?}");
    }
    let t = part(&s, "t");
    assert!((t.aabb().max.z - 2.0).abs() < 1e-9 && (t.aabb().min.z + 1.0).abs() < 1e-9);
    let k = at::layer(part(&s, "f"), "k").unwrap();
    let f = part(&s, "f");
    for fi in 0..f.faces.len() {
        // w averaged over the face corners, times 2: top 2, bottom 0, sides 1.
        let nz = f.face_normal(fi).z;
        let want = if nz > 0.5 { 2.0 } else if nz < -0.5 { 0.0 } else { 1.0 };
        assert!((k.scalar(fi) as f64 - want).abs() < 1e-6);
    }
}

#[test]
fn layers_follow_topology_changes_exactly_on_the_old_surface() {
    // w is linear in z, so every vertex that stays on the old surface must keep w = 0.5z + 0.5.
    let (s, _) = run(&format!(
        "{LINEAR}c = b | cut(cyl(0.4, 3), at=[(0.5, 0, 0), (-0.5, 0, 0)])\nk = b | knife(normal=(0, 0, 1), offset=0.3)\nd = b | subdivide(2)\nv = b | bevel(\"top_rim\", 0.2, 1)\ni = b | inset(\"sides\", 0.2)\nu = b | add(box(1, 1, 1, at=(0, 0, 1)))\nl = b | triangulate()"
    ));
    for name in ["c", "k", "d", "v", "i", "u", "l"] {
        let m = part(&s, name);
        let wv = w(m, "w");
        let mut checked = 0;
        for (i, p) in m.verts.iter().enumerate() {
            if p.z > 1.0 + 1e-9 {
                continue; // the union's new box above the old top face
            }
            assert!((wv[i] - (0.5 * p.z + 0.5)).abs() < 1e-5, "{name}: vertex {p:?} w={}", wv[i]);
            checked += 1;
        }
        assert!(checked >= 8, "{name}");
    }
}

#[test]
fn copies_carry_their_values_mirror_array_and_subsurf() {
    let (s, _) = run(
        "b = box(1, 1, 1, at=(2, 0, 0)) | attr(\"w\", expr=\"x\")\nm = b | mirror(\"x\")\na = b | array(3, (0, 3, 0))\nss = b | subsurf(1)",
    );
    let m = part(&s, "m");
    let wm = w(m, "w");
    for (i, p) in m.verts.iter().enumerate() {
        // The mirrored copy keeps the value of the vertex it was copied from.
        assert!((wm[i] - p.x.abs()).abs() < 1e-6, "mirror: {p:?} w={}", wm[i]);
    }
    let a = part(&s, "a");
    let wa = w(a, "w");
    assert_eq!(a.verts.len(), 24);
    for (i, p) in a.verts.iter().enumerate() {
        assert!((wa[i] - p.x).abs() < 1e-6, "array: {p:?}");
    }
    let ss = part(&s, "ss");
    let ws = w(ss, "w");
    // Bilinear rule: values stay between the cage's (1.5 .. 2.5) and the original corners keep theirs.
    assert!(ws.iter().all(|x| (1.5 - 1e-9..=2.5 + 1e-9).contains(x)));
    let mean: f64 = ws.iter().sum::<f64>() / ws.len() as f64;
    assert!((mean - 2.0).abs() < 1e-6, "{mean}");
}

#[test]
fn crease_layer_changes_subsurf_volume() {
    let (s, _) = run(
        "a = box(2, 2, 2) | attr(\"keep\", 1) | subsurf(2)\nc = box(2, 2, 2) | attr(\"crease_edge\", 1, domain=\"edge\") | subsurf(2)\nh = box(2, 2, 2) | attr(\"crease_edge\", 0.3, domain=\"edge\") | subsurf(2)",
    );
    let va = part(&s, "a").signed_volume();
    let vc = part(&s, "c").signed_volume();
    let vh = part(&s, "h").signed_volume();
    assert!((vc - 8.0).abs() < 1e-9, "{vc}");
    assert!(va < 3.0 && vh > va && vh < vc, "{va} {vh} {vc}");
    // The plain subsurf of a part without layers is unchanged.
    let (s2, _) = run("a = box(2, 2, 2) | subsurf(2)");
    assert_eq!(part(&s2, "a").verts, part(&s, "a").verts);
}

#[test]
fn usage_errors() {
    assert!(err("b = box(1) | attr(\"w\")").contains("give a value or expr="));
    assert!(err("b = box(1) | attr(\"w\", 1) | attr(\"w\", 1, domain=\"face\")").contains("already exists"));
    assert!(err("b = box(1) | attr_remove(\"nope\")").contains("no attribute 'nope'"));
    assert!(err("b = box(1) | attr(\"a b\", 1)").contains("may not contain spaces"));
    assert!(err("b = box(1) | attr(\"w\", 1, sel=\"z>5\")").contains("matches no vertex"));
    assert!(err("b = box(1) | attr(\"w\", 1, domain=\"volume\")").contains("unknown domain"));
    assert!(err("b = box(1) | attr(\"w\", 1) | displace(0.1, expr=\"w\", subdivs=1)").contains("needs subdivs=0"));
    let (s, text) = run("b = box(1) | attr(\"w\", 1) | attr_remove(\"w\")");
    assert!(!text.contains("attrs:"));
    assert!(at::layers(part(&s, "b")).is_empty());
}

#[test]
fn separate_keeps_each_shells_values() {
    let (s, _) = run(
        "two = box(1, 1, 1) | add(box(1, 1, 1), at=(3, 0, 0)) | attr(\"w\", expr=\"x\")\nseparate(\"two\")",
    );
    for name in ["two_1", "two_2"] {
        let m = part(&s, name);
        let wv = w(m, "w");
        for (i, p) in m.verts.iter().enumerate() {
            assert!((wv[i] - p.x).abs() < 1e-6, "{name} v{i}: {} vs x={}", wv[i], p.x);
        }
    }
}
