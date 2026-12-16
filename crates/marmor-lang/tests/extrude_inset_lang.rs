//! Language binding of extrude (normals / region / individual, inward = manifold) and region inset
//! (depth, individual, outset) on flat and curved selections, plus usage errors.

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

fn tagged(s: &Scene, name: &str, tag: &str) -> usize {
    s.get_part(name).expect("test fixture is valid").faces.iter().filter(|f| f.tags.iter().any(|t| t == tag)).count()
}

#[test]
fn extrude_modes_from_the_language() {
    let s = run(
        "a = box(2, 2, 1) | extrude(top, 0.5)\n\
         b = box(2, 2, 1) | extrude(\"top or right\", 0.2, mode=\"individual\")\n\
         c = box(2, 2, 1) | extrude(top, 0.5, mode=\"region\", dir=(0, 0, 1))\n\
         d = box(2, 2, 1) | extrude(top, -0.25)\n\
         e = sphere(1, segs=24) | extrude(\"z>0.6\", 0.1)\n\
         f = sphere(1, segs=24) | extrude(\"z>0.6\", -0.1)",
    );
    assert!((solid(&s, "a") - 6.0).abs() < 1e-9);
    // Each face moves out along its own normal: two 2x2/2x1 blocks, nothing shared.
    assert!((solid(&s, "b") - (4.0 + 0.2 * 4.0 + 0.2 * 2.0)).abs() < 1e-9, "{}", solid(&s, "b"));
    assert!((solid(&s, "c") - 6.0).abs() < 1e-9);
    // Inward extrude = extrude manifold: the top sinks, the part keeps one shell.
    assert!((solid(&s, "d") - 3.0).abs() < 1e-9);
    let ball = s.get_part("e").unwrap().aabb().max.z;
    assert!(ball > 1.05, "{ball}");
    let ball0 = run("g = sphere(1, segs=24)");
    let v0 = solid(&ball0, "g");
    assert!(solid(&s, "e") > v0);
    assert!(solid(&s, "f") < v0);
    assert!(tagged(&s, "a", "cap") >= 1 && tagged(&s, "a", "wall") >= 4);
}

#[test]
fn inset_region_depth_and_options_from_the_language() {
    let s = run(
        "a = box(2, 2, 1) | inset(top, 0.3)\n\
         b = box(2, 2, 1) | inset(top, 0.3, depth=-0.2)\n\
         c = box(2, 2, 1) | subdivide(1) | inset(top, 0.2, depth=0.1)\n\
         d = box(2, 2, 1) | subdivide(1) | inset(top, 0.2, individual=true)\n\
         e = box(2, 2, 1) | inset(top, 0.5) | inset(\"inner\", 0.2, depth=0.3, outset=true)\n\
         hull = loft([(z, [((0.8 + 0.3 * cos(z)) * cos(2 * pi * k / 40), (0.6 + 0.2 * cos(z)) * sin(2 * pi * k / 40)) for k in range(40)]) for z in range(-3, 4)], segs=40) | scale(1, 1, 0.5)\n\
         port = hull | tag(\"x>0.5 and z>-0.6 and z<0.6 and y>-0.4 and y<0.4\", \"port\") | inset(\"port\", 0.05, depth=-0.04)\n\
         stbd = hull | tag(\"x<-0.5 and z>-0.6 and z<0.6 and y>-0.4 and y<0.4\", \"stbd\") | inset(\"stbd\", 0.05, depth=0.04)",
    );
    assert!((solid(&s, "a") - 4.0).abs() < 1e-9);
    assert_eq!(tagged(&s, "a", "inner"), 1);
    assert_eq!(tagged(&s, "a", "rim"), 4);
    let frustum = 0.2 / 3.0 * (4.0 + 1.96 + (4.0f64 * 1.96).sqrt());
    assert!((solid(&s, "b") - (4.0 - frustum)).abs() < 1e-9);
    // The subdivided top (4 faces) is inset as one region: one border, 4 rim strips around it.
    assert_eq!(tagged(&s, "c", "inner"), 4);
    assert!(solid(&s, "c") > 4.0);
    // individual=true: every face gets its own border.
    assert!((solid(&s, "d") - 4.0).abs() < 1e-9);
    assert!(s.get_part("d").unwrap().faces.len() > s.get_part("c").unwrap().faces.len());
    assert!(solid(&s, "e") > 4.0);
    assert!((s.get_part("e").unwrap().aabb().max.z - 0.8).abs() < 1e-9);
    let hull = solid(&s, "hull");
    assert!(solid(&s, "port") < hull);
    assert!(solid(&s, "stbd") > hull);
    assert!(tagged(&s, "port", "inner") > 4);
}

#[test]
fn extrude_and_inset_usage_errors_are_clear() {
    for (src, needle) in [
        ("p = box(1, 1, 1) | extrude(top, 0.2, mode=\"sideways\")", "unknown mode"),
        ("p = box(1, 1, 1) | extrude(top, 0)", "non-zero"),
        ("p = box(1, 1, 1) | extrude(top, -2)", "nothing would remain"),
        ("p = box(1, 1, 1) | extrude(\"top or bottom\", 0.1, mode=\"region\")", "zero average normal"),
        ("p = box(1, 1, 1) | inset(top, 0.2, individual=true, outset=true)", "outset"),
        ("p = box(1, 1, 1) | inset(top, 0.6)", "does not fit"),
        ("p = box(1, 1, 1) | inset(all, 0.1)", "whole closed surface"),
        ("p = box(1, 1, 1) | inset(top, 0.1, side=2)", "unknown keyword"),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let e = eval_script(&mut s, Dialect::Pipe, src).unwrap_err();
        assert!(e.contains(needle), "{src}: {e}");
    }
}

/// Rim corners read the inset face's UV map whether the inset is flat, raised or sunk, as Blender
/// interpolates the rim loops in the inset face. Blender 5.1 `bpy.ops.mesh.inset(thickness=0.2,
/// depth=-0.3)` on the cube top: (-1,-1,1) gets (0.875, 0.75) and (-0.8,-0.8,0.7) (0.85, 0.725);
/// the sunk rim used to read the side faces ((0.625, 0) and (0.5875, 0.025)).
#[test]
fn inset_rim_reads_the_inset_faces_uvs_raised_or_sunk() {
    let top_map = |m: &marmor_core::mesh::PolyMesh| {
        let fi = (0..m.faces.len()).find(|&f| m.face_normal(f).z > 0.99).expect("top face");
        let f = &m.faces[fi];
        assert_eq!(f.uvs.len(), f.verts.len(), "box top has UVs");
        let p: Vec<(f64, f64, f64, f64)> =
            f.verts.iter().zip(&f.uvs).map(|(&v, uv)| (m.verts[v].x, m.verts[v].y, f64::from(uv[0]), f64::from(uv[1]))).collect();
        // Affine map (x, y) -> uv through three corners of the top face.
        let (a, b, c) = (p[0], p[1], p[2]);
        let det = (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1);
        move |x: f64, y: f64| {
            let s = ((x - a.0) * (c.1 - a.1) - (c.0 - a.0) * (y - a.1)) / det;
            let t = ((b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1)) / det;
            (a.2 + s * (b.2 - a.2) + t * (c.2 - a.2), a.3 + s * (b.3 - a.3) + t * (c.3 - a.3))
        }
    };
    let base = run("a = box()");
    let want = top_map(base.get_part("a").expect("box"));
    for opts in ["", ", individual=true"] {
        for depth in [-0.3, 0.0, 0.3] {
            let src = format!("a = box() | inset(\"top\", 0.2, depth={depth}{opts})");
            let s = run(&src);
            let m = s.get_part("a").expect("part");
            assert_eq!(tagged(&s, "a", "rim"), 4, "{src}");
            let mut corners = 0;
            for f in m.faces.iter().filter(|f| f.has_tag("rim")) {
                assert_eq!(f.uvs.len(), f.verts.len(), "{src}: rim without UVs");
                for (&v, uv) in f.verts.iter().zip(&f.uvs) {
                    let p = m.verts[v];
                    let (u, w) = want(p.x, p.y);
                    let got = (f64::from(uv[0]), f64::from(uv[1]));
                    assert!((got.0 - u).abs() < 1e-6 && (got.1 - w).abs() < 1e-6, "{src}: corner {p:?} has {got:?}, the inset face gives ({u}, {w})");
                    corners += 1;
                }
            }
            assert_eq!(corners, 16, "{src}");
        }
    }
    // Blender's numbers for the sunk rim.
    for (x, y, uv) in [(-1.0, -1.0, (0.875, 0.75)), (-0.8, -0.8, (0.85, 0.725))] {
        let (u, w) = want(x, y);
        assert!((u - uv.0).abs() < 1e-6 && (w - uv.1).abs() < 1e-6, "({x}, {y}): ({u}, {w}) vs Blender {uv:?}");
    }
}
