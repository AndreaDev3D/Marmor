//! Vertex groups in Marmor-Pipe (parity backlog F3): `vgroup` and the weight tools, `vg:`
//! selections, and `vgroup=` / `invert_vgroup=` on deformers.

use marmor_core::attributes as at;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    let text = obs.text;
    (s, text)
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

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn w(m: &PolyMesh, name: &str) -> Vec<f64> {
    at::point_weights(m, name).unwrap_or_else(|| panic!("group {name} missing"))
}

#[test]
fn deformers_scale_their_moves_by_the_group() {
    let (s, text) = run(
        "b = box(2, 2, 2) | subdivide(1) | vgroup(\"g\", expr=\"0.5*z + 0.5\")\n\
         up = b | set_position(offset=\"(0, 0, 1)\", vgroup=\"g\")\n\
         down = b | set_position(offset=\"(0, 0, 1)\", vgroup=\"g\", invert_vgroup=true)\n\
         d = b | displace(0.3, expr=\"1\", direction=\"x\", midlevel=0, vgroup=\"g\")",
    );
    assert!(text.contains("g(vgroup)"), "{text}");
    let b = part(&s, "b");
    let g = w(b, "g");
    for (name, f) in [("up", 1.0), ("down", -1.0)] {
        let m = part(&s, name);
        assert_eq!(m.verts.len(), b.verts.len());
        for (i, (p, q)) in b.verts.iter().zip(&m.verts).enumerate() {
            let k = if f > 0.0 { g[i] } else { 1.0 - g[i] };
            assert!((q.z - p.z - k).abs() < 1e-9, "{name} v{i}: dz {} vs {k}", q.z - p.z);
            assert!((q.x - p.x).abs() < 1e-12 && (q.y - p.y).abs() < 1e-12);
        }
    }
    let d = part(&s, "d");
    // Displace computes its offset in float, as Blender does.
    for (i, (p, q)) in b.verts.iter().zip(&d.verts).enumerate() {
        assert!((q.x - p.x - 0.3 * g[i]).abs() < 1e-6, "displace v{i}");
    }
}

#[test]
fn weight_tools_and_vg_selection() {
    let (s, text) = run(
        "b = box(2, 2, 2) | subdivide(1) | vgroup(\"top\", sel=\"z>0.9\") | vgroup(\"side\", 0.5, sel=\"x>0.9\")\n\
         n = b | vgroup_normalize(\"side\")\n\
         i = b | vgroup_invert(\"top\")\n\
         l = b | vgroup_levels(\"side\", offset=0.1, gain=2)\n\
         a = b | vgroup_normalize()\n\
         k = b | vgroup_limit(1)\n\
         r = b | vgroup_remove(\"side\")\n\
         t = b | transform(verts=\"vg:top\", move=(0, 0, 0.5))\n\
         m = b | vgroup_mirror(\"side\")",
    );
    assert!(text.contains("vgroup: top on 9/26 vertices"), "{text}");
    let b = part(&s, "b");
    let (top, side) = (w(b, "top"), w(b, "side"));
    let n = w(part(&s, "n"), "side");
    let i = w(part(&s, "i"), "top");
    let l = w(part(&s, "l"), "side");
    let (at_, as_) = (w(part(&s, "a"), "top"), w(part(&s, "a"), "side"));
    let (kt, ks) = (w(part(&s, "k"), "top"), w(part(&s, "k"), "side"));
    let mside = w(part(&s, "m"), "side");
    for (v, p) in b.verts.iter().enumerate() {
        assert_eq!(top[v], if p.z > 0.9 { 1.0 } else { 0.0 });
        assert_eq!(side[v], if p.x > 0.9 { 0.5 } else { 0.0 });
        assert!((n[v] - if p.x > 0.9 { 1.0 } else { 0.0 }).abs() < 1e-6);
        assert!((i[v] - if p.z > 0.9 { 0.0 } else { 1.0 }).abs() < 1e-6);
        // Levels change members only (Blender): non-members stay out at 0.
        assert!((l[v] - if p.x > 0.9 { 1.0 } else { 0.0 }).abs() < 1e-6, "levels {}", l[v]);
        // Normalize All: where both groups hold weight they sum to 1.
        let sum = at_[v] + as_[v];
        assert!(sum == 0.0 || (sum - 1.0).abs() < 1e-6);
        if p.z > 0.9 && p.x > 0.9 {
            assert!((at_[v] - 2.0 / 3.0).abs() < 1e-6);
            assert!(kt[v] == 1.0 && ks[v] == 0.0, "limit 1 keeps the largest");
        }
        assert!((mside[v] - if p.x < -0.9 { 0.5 } else { 0.0 }).abs() < 1e-6, "mirror x");
    }
    assert!(at::layer(part(&s, "r"), "side").is_none());
    let t = part(&s, "t");
    for (p, q) in b.verts.iter().zip(&t.verts) {
        assert!((q.z - p.z - if p.z > 0.9 { 0.5 } else { 0.0 }).abs() < 1e-9);
    }
}

#[test]
fn group_weights_follow_subdivision_and_booleans() {
    let (s, _) = run(
        "b = box(2, 2, 2) | vgroup(\"g\", expr=\"0.5*z + 0.5\")\n\
         sub = b | subdivide(2)\n\
         c = b | cut(cyl(0.5, 3))\n\
         f = b | vgroup(\"h\", sel=\"z>0.9\", weight=1, falloff=1.5) | subdivide(2)",
    );
    for name in ["sub", "c"] {
        let m = part(&s, name);
        let g = w(m, "g");
        assert_eq!(at::layer(m, "g").unwrap().role, at::Role::VertexGroup);
        for (i, p) in m.verts.iter().enumerate() {
            assert!((g[i] - (0.5 * p.z + 0.5)).abs() < 1e-6, "{name} v{i}: {} at z={}", g[i], p.z);
        }
    }
    // Falloff: the top keeps 1, the bottom (distance 2 > 1.5) 0, in between a smooth ramp.
    let f = part(&s, "f");
    let h = w(f, "h");
    for (i, p) in f.verts.iter().enumerate() {
        if p.z > 0.9 {
            assert!((h[i] - 1.0).abs() < 1e-6);
        }
        if p.z < -0.9 {
            assert!(h[i].abs() < 1e-6);
        }
        assert!((0.0..=1.0).contains(&h[i]));
    }
}

#[test]
fn vgroup_usage_errors() {
    let e = err("b = box(1,1,1) | displace(0.1, vgroup=\"nope\")");
    assert!(e.contains("no vertex group 'nope'"), "{e}");
    let e = err("b = box(1,1,1) | vgroup(\"g\") | displace(0.1, vgroup=\"g\", subdivs=2)");
    assert!(e.contains("vgroup= needs subdivs=0"), "{e}");
    let e = err("b = box(1,1,1) | vgroup(\"g\") | subdivide(1, vgroup=\"g\")");
    assert!(e.contains("vgroup"), "{e}");
    let e = err("b = box(1,1,1) | vgroup(\"g\", sel=\"z>5\")");
    assert!(e.contains("matched no vertex") || e.contains("matches no vertex"), "{e}");
    let e = err("b = box(1,1,1) | vgroup_invert(\"g\")");
    assert!(e.contains("no vertex group 'g'"), "{e}");
    let e = err("b = box(1,1,1) | attr(\"c\", (1,0,0)) | vgroup_smooth(\"c\")");
    assert!(e.contains("not a vertex group"), "{e}");
}
