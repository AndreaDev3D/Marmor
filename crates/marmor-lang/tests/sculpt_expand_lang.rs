//! `sculpt_expand(...)`: Blender's Expand on the sculpt mask and the face sets in Marmor-Pipe (the
//! engine is checked against Blender 5.1 in marmor-core's sculpt_expand_blender test), and the one
//! kind of layer every mask writer leaves.

use marmor_core::attributes as at;
use marmor_core::shape_keys as sk;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    (s, o.text)
}

fn mask(s: &Scene, k: &str) -> Vec<f64> {
    at::point_weights(s.get_part(k).expect("part"), sk::SCULPT_MASK).expect("mask layer")
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

#[test]
fn expand_masks_what_is_nearer_the_start_than_the_end() {
    let (s, text) = run("a = sphere(1) | sculpt_expand(from=(0, 0, 1), to=(1, 0, 0))");
    assert!(text.contains("sculpt_expand: geodesic from vertex"), "{text}");
    let p = s.get_part("a").expect("part");
    let m = mask(&s, "a");
    // The end is on the equator, so the cap above it is masked.
    for (v, w) in m.iter().enumerate() {
        let z = p.verts[v].z;
        if z > 0.2 {
            assert_eq!(*w, 1.0, "vertex at z={z}");
        }
        if z < -0.01 {
            assert_eq!(*w, 0.0, "vertex at z={z}");
        }
    }
    assert!(at::summary(p).expect("attrs").contains("sculpt_mask(point float)"));
    // Invert masks the rest; the gradient runs from 1 at the start to 0 at the end.
    let (s, _) = run("a = sphere(1) | sculpt_expand(from=(0, 0, 1), to=(1, 0, 0), invert=true)\n\
                      b = sphere(1) | sculpt_expand(from=(0, 0, 1), to=(1, 0, 0), use_falloff_gradient=true)");
    let (inv, grad) = (mask(&s, "a"), mask(&s, "b"));
    for v in 0..m.len() {
        assert_eq!(inv[v] > 0.0, m[v] == 0.0);
        assert!(grad[v] <= m[v] && (grad[v] > 0.0) == (m[v] > 0.0));
    }
    assert!(grad.iter().any(|&g| g > 0.9) && grad.iter().any(|&g| g > 0.0 && g < 0.5));
}

#[test]
fn every_falloff_runs_and_names_itself() {
    for f in ["geodesic", "topology", "topology_diagonals", "normals", "spherical", "boundary_topology", "boundary_face_set", "active_face_set"] {
        let (s, text) = run(&format!(
            "a = box(2, 2, 2) | subdivide(2) | face_set(\"top\", 2) | sculpt_expand(from=(0, 0, 1), to=(0, -1, 0), falloff_type=\"{f}\")"
        ));
        assert!(text.contains(&format!("sculpt_expand: {f} from")), "{f}: {text}");
        // A closed part has no open boundary: Blender's boundary falloff is 0 everywhere, so
        // nothing is enabled.
        assert_eq!(mask(&s, "a").iter().any(|&w| w > 0.0), f != "boundary_topology", "{f}");
    }
}

#[test]
fn face_sets_target_makes_a_new_set_or_grows_the_active_one() {
    let (s, text) = run("a = sphere(1) | sculpt_expand(from=(0, 0, 1), to=(1, 0, 0), target=\"face_sets\")");
    assert!(text.contains("-> face set 2"), "{text}");
    let p = s.get_part("a").expect("part");
    let fs = at::layer(p, sk::FACE_SET).expect("face sets");
    assert!(fs.data.contains(&2.0) && fs.data.contains(&1.0));
    // No mask is written for the face set target.
    assert!(at::layer(p, sk::SCULPT_MASK).is_none());
    // Modify Active grows set 2 (picked by face_set=) instead of making set 3.
    let (s, text) = run("a = box(2, 2, 2) | subdivide(2) | face_set(\"top\", 2) | sculpt_expand(from=(0, 0, 1), to=(0, -1, 0), target=\"face_sets\", use_modify_active=true, face_set=2)");
    assert!(text.contains("-> face set 2"), "{text}");
    let fs = at::layer(s.get_part("a").expect("part"), sk::FACE_SET).expect("face sets");
    assert!(!fs.data.contains(&3.0));
}

#[test]
fn symmetry_masks_the_mirror_side_too() {
    let (s, _) = run("a = sphere(1) | sculpt_expand(from=(0.7, -0.1, 0.7), to=(0.7, -0.1, 0.3), symmetry=\"x\")");
    let p = s.get_part("a").expect("part");
    let m = mask(&s, "a");
    let mut mirrored = 0;
    for v in 0..m.len() {
        let q = p.verts[v];
        let u = (0..m.len())
            .min_by(|&a, &b| {
                let d = |i: usize| (p.verts[i].x + q.x).powi(2) + (p.verts[i].y - q.y).powi(2) + (p.verts[i].z - q.z).powi(2);
                d(a).total_cmp(&d(b))
            })
            .expect("vertex");
        assert_eq!(m[v], m[u], "vertex {v} and its mirror {u}");
        if m[v] > 0.0 && q.x < -0.1 {
            mirrored += 1;
        }
    }
    assert!(mirrored > 0);
}

#[test]
fn arguments_are_checked() {
    assert!(err("a = sphere(1) | sculpt_expand(to=(0, 0, 0))").contains("from="));
    assert!(err("a = sphere(1) | sculpt_expand(from=(0, 0, 1), target=\"colors\")").contains("\"mask\" or \"face_sets\""));
    assert!(err("a = sphere(1) | sculpt_expand(from=(0, 0, 1), falloff_type=\"radial\")").contains("geodesic, topology"));
    assert!(err("a = sphere(1) | sculpt_expand(from=(0, 0, 1), normal_falloff_smooth=11)").contains("0..10"));
    assert!(err("a = sphere(1) | sculpt_expand(from=(0, 0, 1), target=\"face_sets\", face_set=7)").contains("face set 7"));
    assert!(err("a = sphere(1) | sculpt_expand(from=(0, 0, 1), symmetry=\"w\")").contains("symmetry="));
}

/// Main's request (2026-12-16): `vgroup("sculpt_mask", ...)` and `sculpt_mask(...)` leave the
/// same kind of layer, so every reader sees the same mask.
#[test]
fn both_mask_routes_leave_the_same_layer_and_the_same_result() {
    let (s, _) = run("a = sphere(1) | vgroup(\"sculpt_mask\", 1, sel=\"z>0.3\")\n\
                      b = sphere(1) | sculpt_mask(\"z>0.3\", 1)\n\
                      fa = a | mask_filter(\"smooth\")\n\
                      fb = b | mask_filter(\"smooth\")\n\
                      da = a | displace(0.1, expr=\"1\", vgroup=\"sculpt_mask\")\n\
                      db = b | displace(0.1, expr=\"1\", vgroup=\"sculpt_mask\")\n\
                      ea = a | sculpt_expand(from=(0, 0, -1), to=(0, 0, -0.5), use_mask_preserve=true)\n\
                      eb = b | sculpt_expand(from=(0, 0, -1), to=(0, 0, -0.5), use_mask_preserve=true)\n\
                      va = a | vgroup_smooth(\"sculpt_mask\", 0.5)\n\
                      vb = b | vgroup_smooth(\"sculpt_mask\", 0.5)");
    for (x, y) in [("a", "b"), ("fa", "fb"), ("da", "db"), ("ea", "eb"), ("va", "vb")] {
        let (px, py) = (s.get_part(x).expect("part"), s.get_part(y).expect("part"));
        let (lx, ly) = (at::summary(px).expect("attrs"), at::summary(py).expect("attrs"));
        assert_eq!(lx, ly, "{x} / {y}");
        assert!(lx.contains("sculpt_mask(point float)"), "{x}: {lx}");
        assert_eq!(mask(&s, x), mask(&s, y), "{x} / {y}");
        assert_eq!(px.verts, py.verts, "{x} / {y}");
        // The mask keeps no hidden membership layer.
        assert!(px.attrs.layers.iter().all(|l| l.name != at::members_name(sk::SCULPT_MASK)), "{x}");
    }
    // The mask is not listed as a vertex group.
    assert!(at::vertex_groups(s.get_part("a").expect("part")).is_empty());
}

/// Main's request (2026-12-16): `vgroup="sculpt_mask"` reads the mask as weights in every reader,
/// shape keys included, whichever op wrote it.
#[test]
fn every_mask_writer_feeds_vgroup_readers() {
    let routes = [
        "sphere(1) | vgroup(\"sculpt_mask\", 0.6, sel=\"z>0.3\")",
        "sphere(1) | sculpt_mask(\"z>0.3\", 0.6)",
        "sphere(1) | sculpt([(0, 0, 1)], brush=\"mask\", radius=0.6)",
        "sphere(1) | sculpt_mask(\"z>0.3\", 1) | mask_filter(\"smooth\")",
        "sphere(1) | sculpt_expand(from=(0, 0, 1), to=(0, 0.7, 0.7), use_falloff_gradient=true)",
    ];
    for r in routes {
        let (s, _) = run(&format!(
            "a = {r}\n\
             k = a | shape_key(\"up\", offset=\"(0, 0, 0.1)\", vgroup=\"sculpt_mask\") | shape_mix(\"up\", 1)\n\
             d = a | displace(0.1, expr=\"1\", direction=\"z\", midlevel=0, vgroup=\"sculpt_mask\")"
        ));
        let a = s.get_part("a").expect("part");
        let m = mask(&s, "a");
        assert!(m.iter().any(|&w| w > 0.0) && m.contains(&0.0), "{r}");
        for part in ["k", "d"] {
            let p = s.get_part(part).expect("part");
            for (v, w) in m.iter().enumerate() {
                let dz = p.verts[v].z - a.verts[v].z;
                // Layers are single precision.
                assert!((dz - 0.1 * w.clamp(0.0, 1.0)).abs() < 1e-6, "{r} / {part}: vertex {v} moved {dz}, mask {w}");
            }
        }
    }
}
