//! `vcolor`, `face_set`, `sculpt_mask`, `shape_key`, `shape_mix` in Marmor-Pipe (parity F3).

use marmor_core::attributes as at;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_core::shape_keys as sk;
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

#[test]
fn colours_face_sets_and_masks() {
    let (s, text) = run(
        "b = box(2, 2, 2) | subdivide(1) | vcolor(\"paint\", (0, 0, 1)) | vcolor(\"paint\", expr=\"(1, 0.5*z + 0.5, 0)\", sel=\"z>0.5\")\n\
         c = b | face_set(\"top\", 2) | face_set(\"bottom\", 3) | sculpt_mask(\"z<-0.5\", 0.75)\n\
         t = c | transform(\"attr:face_set=2\", move=(0, 0, 0.5))",
    );
    assert!(text.contains("paint(point color)"), "{text}");
    let b = part(&s, "b");
    let paint = at::layer(b, "paint").unwrap();
    for (v, p) in b.verts.iter().enumerate() {
        let c = paint.get(v);
        if p.z > 0.5 {
            assert_eq!(c, [1.0, 1.0, 0.0, 1.0]);
        } else {
            assert_eq!(c, [0.0, 0.0, 1.0, 1.0]);
        }
    }
    assert_eq!(sk::corner_colors(b).unwrap().len(), b.faces.iter().map(|f| f.verts.len()).sum::<usize>());
    let c = part(&s, "c");
    let fs = at::layer(c, sk::FACE_SET).unwrap();
    for fi in 0..c.faces.len() {
        let nz = c.face_normal(fi).z;
        let want = if nz > 0.5 { 2.0 } else if nz < -0.5 { 3.0 } else { 0.0 };
        assert_eq!(fs.get(fi)[0], want);
    }
    let mask = at::point_weights(c, sk::SCULPT_MASK).unwrap();
    for (v, p) in c.verts.iter().enumerate() {
        assert_eq!(mask[v], if p.z < -0.5 { 0.75 } else { 0.0 });
    }
    let t = part(&s, "t");
    assert!((t.aabb().max.z - 1.5).abs() < 1e-9, "face set selection moved the top");
    let e = err("b = box(1,1,1) | vcolor(\"c\", (1, 0, 0), domain=\"face\")");
    assert!(e.contains("point") && e.contains("corner"), "{e}");
}

#[test]
fn shape_keys_from_parts_and_expressions() {
    let (s, text) = run(
        "b = box(2, 2, 2) | subdivide(1)\n\
         tall = b | set_position(offset=\"(0, 0, 0.5*(z + 1))\")\n\
         k = b | shape_key(\"tall\", from=tall) | shape_key(\"wide\", offset=\"(0.25*x, 0, 0)\")\n\
         m = k | shape_mix(\"tall\", 0.5, \"wide\", 1)\n\
         m2 = k | shape_mix([(\"tall\", 1)])\n\
         mir = k | move(1.5, 0, 0) | mirror(\"x\")",
    );
    assert!(text.contains("tall(shape key)"), "{text}");
    let (b, m, m2, tall) = (part(&s, "b"), part(&s, "m"), part(&s, "m2"), part(&s, "tall"));
    for i in 0..b.verts.len() {
        let (p, q) = (b.verts[i], m.verts[i]);
        assert!((q.z - (p.z + 0.25 * (p.z + 1.0))).abs() < 1e-9);
        assert!((q.x - 1.25 * p.x).abs() < 1e-9);
        assert!((m2.verts[i] - tall.verts[i]).len() < 1e-9);
    }
    // Mirrored copies: the "wide" key pushes each half outwards along its own x.
    let mir = part(&s, "mir");
    let wide = sk::shape_keys(mir).into_iter().find(|k| k.0 == "wide").unwrap().1;
    for (p, o) in mir.verts.iter().zip(&wide) {
        if p.x.abs() > 1e-9 {
            let src_x = p.x.abs() - 1.5; // local x of the source vertex
            assert!((o.x - 0.25 * src_x * p.x.signum()).abs() < 1e-6, "at {p:?}: {o:?}");
        }
    }
    let e = err("b = box(1,1,1) | shape_key(\"k\", from=box(1,1,1) | subdivide(1))");
    assert!(e.contains("same vertices"), "{e}");
    let e = err("b = box(1,1,1) | shape_mix(\"nope\", 1)");
    assert!(e.contains("no shape key 'nope'"), "{e}");
}
