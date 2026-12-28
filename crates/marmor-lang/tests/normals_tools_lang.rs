//! Blender's Normals menu in Marmor-Pipe: Normals Tools (copy / paste / add / multiply / reset),
//! Smooth Normals Vectors, Rotate Normals, Flip (custom normals only) and Average Normals per
//! smooth fan. Normal ops never move a vertex.

use marmor_core::fmath::Fmath;
use marmor_core::marks;
use marmor_core::math::Vec3;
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

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn near(a: Vec3, b: Vec3, tol: f64) -> bool {
    (a - b).len() < tol
}

/// Every corner as (face normal, vertex position, corner normal).
fn corners(m: &PolyMesh) -> Vec<(Vec3, Vec3, Vec3)> {
    let n = m.compute_corner_normals();
    let mut out = Vec::new();
    for (fi, f) in m.faces.iter().enumerate() {
        let fnorm = m.face_normal(fi).normalized();
        for (ci, &vi) in f.verts.iter().enumerate() {
            out.push((fnorm, m.verts[vi], n[fi][ci]));
        }
    }
    out
}

fn same_geometry(a: &PolyMesh, b: &PolyMesh) {
    assert_eq!(a.verts.len(), b.verts.len());
    assert!(a.verts.iter().zip(&b.verts).all(|(p, q)| (*p - *q).len() == 0.0), "a normal op moved a vertex");
    assert_eq!(a.faces.len(), b.faces.len());
    assert!(a.faces.iter().zip(&b.faces).all(|(f, g)| f.verts == g.verts));
}

#[test]
fn normals_tools_paste_add_multiply_reset_and_copy() {
    let (s, text) = run(
        "src = box(2, 2, 2)\n\
         a = src | normals_tools(\"paste\", vector=(0, 0, 2))\n\
         b = src | normals_tools(\"paste\", vector=(0, 0, 5), absolute=true)\n\
         c = src | normals_tools(\"add\", vector=(1, 0, 0))\n\
         d = src | smooth() | normals_tools(\"multiply\", vector=(1, 0, 0))\n\
         e = src | point_normals(to=(0, 0, 5)) | normals_tools(\"reset\")\n\
         f = src | normals_tools(\"copy\", faces=\"top\")\n\
         g = src | normals_tools(\"paste\", vector=(0, 0, 0))",
    );
    let src = part(&s, "src");
    for name in ["a", "b", "c", "d", "e", "f", "g"] {
        same_geometry(src, part(&s, name));
    }
    assert!(corners(part(&s, "a")).iter().all(|c| near(c.2, Vec3::Z, 1e-3)), "paste sets every selected corner");
    assert!(corners(part(&s, "b")).iter().all(|c| near(c.2, (v(0.0, 0.0, 5.0) - c.1).normalized(), 1e-3)), "absolute points at the vector");
    // Add: the current (face) normal plus the vector, renormalised; on the -x face the sum is
    // zero and the corner keeps its automatic normal, as in Blender.
    for c in corners(part(&s, "c")) {
        let sum = c.0 + Vec3::X;
        let want = if sum.len() < 1e-4 { c.0 } else { sum.normalized() };
        assert!(near(c.2, want, 1e-3), "{c:?}");
    }
    // Multiply per component: (+-1, +-1, +-1)/sqrt(3) * (1, 0, 0) -> (+-1, 0, 0).
    assert!(corners(part(&s, "d")).iter().all(|c| near(c.2, v(c.1.x.signum(), 0.0, 0.0), 1e-3)));
    // Reset: back to the automatic normals (the face normals of an auto-smoothed box).
    assert!(corners(part(&s, "e")).iter().all(|c| near(c.2, c.0, 1e-3)));
    // Copy changes nothing and reports the clipboard; a zero paste is ignored, as in Blender.
    assert!(text.contains("normals_tools: copied (0.000000, 0.000000, 1.000000)"), "{text}");
    assert!(marks::custom_normals_world(part(&s, "f")).is_none());
    assert!(corners(part(&s, "g")).iter().all(|c| near(c.2, c.0, 1e-3)));

    assert!(err("a = box(1,1,1) | normals_tools(\"paste\")").contains("vector="));
    assert!(err("a = box(1,1,1) | normals_tools(\"copy\")").contains("exactly one face"));
    assert!(err("a = box(1,1,1) | normals_tools(\"swap\", vector=(0,0,1))").contains("unknown mode"));
}

#[test]
fn smooth_rotate_and_flip_custom_normals() {
    let (s, _) = run(
        "src = box(2, 2, 2)\n\
         a = src | smooth_normals()\n\
         b = src | smooth_normals(0)\n\
         c = src | smooth() | smooth_normals(1)\n\
         d = src | rotate_normals(90, axis=\"z\")\n\
         e = src | rotate_normals(90, axis=(0, 0, 2))\n\
         f = src | point_normals(to=(0, 0, 5)) | flip_normals(only_clnors=true)\n\
         g = src | flip_normals()",
    );
    let src = part(&s, "src");
    for name in ["a", "b", "c", "d", "e", "f", "g"] {
        same_geometry(src, part(&s, name));
    }
    // Smooth Normals Vectors: half way from the face normal to the sum of every corner normal of
    // the faces around the vertex (here the diagonal), renormalised.
    for c in corners(part(&s, "a")) {
        let diag = v(c.1.x.signum(), c.1.y.signum(), c.1.z.signum()).normalized();
        assert!(near(c.2, (c.0 * 0.5 + diag * 0.5).normalized(), 1e-3), "{c:?}");
    }
    assert!(corners(part(&s, "b")).iter().all(|c| near(c.2, c.0, 1e-3)), "factor 0 keeps the normals");
    for c in corners(part(&s, "c")) {
        assert!(near(c.2, v(c.1.x.signum(), c.1.y.signum(), c.1.z.signum()).normalized(), 1e-3));
    }
    // Rotate 90 degrees counter-clockwise about +z: +x becomes +y, +z stays.
    for name in ["d", "e"] {
        for c in corners(part(&s, name)) {
            assert!(near(c.2, v(-c.0.y, c.0.x, c.0.z), 1e-3), "{name} {c:?}");
        }
    }
    for c in corners(part(&s, "f")) {
        assert!(near(c.2, -(v(0.0, 0.0, 5.0) - c.1).normalized(), 1e-3));
    }
    // Flip with only custom normals on a part without them leaves it as it is (Blender too).
    assert!(corners(part(&s, "g")).iter().all(|c| near(c.2, c.0, 1e-3)));
    assert!(marks::custom_normals_world(part(&s, "g")).is_none());

    assert!(err("a = box(1,1,1) | flip_normals(only_clnors=false)").contains("inside out"));
    assert!(err("a = box(1,1,1) | smooth_normals(2)").contains("between 0 and 1"));
    assert!(err("a = box(1,1,1) | rotate_normals(30, axis=(0,0,0))").contains("non-zero axis"));
    assert!(err("a = box(1,1,1) | rotate_normals(30, axis=\"w\")").contains("unknown axis"));
}

#[test]
fn average_normals_works_per_smooth_fan() {
    let (s, _) = run(
        "src = box(2, 2, 2)\n\
         a = src | average_normals(mode=\"face_area\")\n\
         b = src | smooth() | average_normals(mode=\"face_area\")\n\
         c = box(4, 2, 1) | smooth() | average_normals(mode=\"face_area\", weight=100)",
    );
    // Auto smooth at 30: every box corner is its own fan, so nothing is averaged (Blender too).
    assert!(corners(part(&s, "a")).iter().all(|c| near(c.2, c.0, 1e-6)));
    for c in corners(part(&s, "b")) {
        assert!(near(c.2, v(c.1.x.signum(), c.1.y.signum(), c.1.z.signum()).normalized(), 1e-6));
    }
    // Weight 100: only the largest faces count (the 4 x 2 top and bottom).
    for c in corners(part(&s, "c")) {
        assert!(near(c.2, v(0.0, 0.0, c.1.z.signum()), 1e-4), "{c:?}");
    }
}

/// Angle in degrees between two directions.
fn deg(a: Vec3, b: Vec3) -> f64 {
    (a.dot(b) / (a.len() * b.len())).clamp(-1.0, 1.0).facos().to_degrees()
}

#[test]
fn the_log_counts_the_normals_that_changed_and_says_why_none_did() {
    let (_, t) = run("a = box(1,1,1) | set_normals_from_faces(\"top\", keep_sharp=true)");
    assert!(t.contains("set_normals_from_faces: no normal changed: every edge of these faces is sharp") && t.contains("smooth(angle=)"), "{t}");
    // Of the four points of the top each has a corner on three faces; those of the top stay as they were.
    let (_, t) = run("a = box(1,1,1) | set_normals_from_faces(\"top\")");
    assert!(t.contains("set_normals_from_faces: 8 corner normal(s) changed, largest turn 90.0deg"), "{t}");
}

#[test]
fn custom_normals_go_through_blenders_normal_space_encoding() {
    // Anchors from Blender 5.1 on a displaced bevelled box (Smooth by Angle 30): the corners where
    // Marmor was furthest from Blender before it stored custom normals the way Blender does. The
    // displacement is a smooth function of position (not the "random" texture, whose white noise
    // hashes the exact bits of each position, so a 1e-16 change in the bevel moved every vertex);
    // anchors re-measured on this mesh 2026-12-14.
    let (s, _) = run(
        "b = box(1,1,1) | bevel(\"all\", 0.2, segs=2, harden_normals=false) | displace(0.03, expr=\"sin(9*x + 7*y + 5*z)\")\n\
         k = b | set_normals_from_faces(\"z>0.3\", keep_sharp=true)\n\
         r = b | rotate_normals(30, axis=\"z\")\n",
    );
    let (b, k, r) = (part(&s, "b"), part(&s, "k"), part(&s, "r"));
    same_geometry(b, k);
    same_geometry(b, r);
    // Keep Sharp sets the corners at the ends of smooth selected edges, widened to their whole
    // fan, to the vertex's selected-face normal (Marmor was 27.8 degrees off here).
    // The corner of face 10 (a corner-patch quad) at that vertex: found by position, since the
    // patch quad's first corner follows Blender's grid order.
    let kn = k.compute_corner_normals();
    let ci = k.faces[10].verts.iter().position(|&x| near(k.verts[x], v(-0.455206, -0.455206, 0.303415), 1e-5)).expect("face 10 holds the anchor vertex");
    let want = v(-0.653_806_7, -0.659_032_1, 0.371_770_7);
    assert!(deg(kn[10][ci], want) < 0.05, "keep_sharp: {:?} is {:.3} deg from Blender", kn[10][ci], deg(kn[10][ci], want));
    // Rotate: Blender snaps the stored normal onto the fan's reference edge when it lies within
    // 0.81 degrees of it around the fan normal (Marmor was 0.39 degrees off here).
    let rn = r.compute_corner_normals();
    let p = r.verts[r.faces[1].verts[3]];
    assert!(near(p, v(0.294619, 0.470983, -0.294619), 1e-5), "{p:?}");
    let want = v(-0.327_269_1, 0.922_714_1, -0.203_700_1);
    assert!(deg(rn[1][3], want) < 0.05, "rotate: {:?} is {:.3} deg from Blender", rn[1][3], deg(rn[1][3], want));
}
