//! Edit-mode parity round: spin, wire forms (paths), bridge options, face from vertices, rip
//! edge, trim tools, Select All by Trait, and the touching-shell rule for join / array / mirror.
//! Reference numbers from Blender 5.1 (bpy operators where they run headless, bmesh.ops
//! otherwise); see each test.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::collections::BTreeMap;

fn scene(src: &str) -> Scene {
    let mut sc = Scene::new();
    sc.strict_manifold = true;
    eval_script(&mut sc, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    sc
}

fn part(src: &str, name: &str) -> marmor_core::PolyMesh {
    (**scene(src).get_part(name).unwrap_or_else(|e| panic!("{name}: {e}"))).clone()
}

fn err(src: &str) -> String {
    let mut sc = Scene::new();
    sc.strict_manifold = true;
    match eval_script(&mut sc, Dialect::Pipe, src) {
        Ok(_) => panic!("expected an error: {src}"),
        Err(e) => e,
    }
}

fn area(m: &marmor_core::PolyMesh) -> f64 {
    (0..m.faces.len()).map(|f| m.face_area(f)).sum()
}

/// (height, mean radius) per ring of vertices.
fn rings(m: &marmor_core::PolyMesh) -> Vec<(f64, f64)> {
    let mut by: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
    for p in &m.verts {
        by.entry((p.z * 1e4).round() as i64).or_default().push(p.x.fhypot(p.y));
    }
    by.into_iter().map(|(z, r)| (z as f64 * 1e-4, r.iter().sum::<f64>() / r.len() as f64)).collect()
}

fn same_rings(got: &[(f64, f64)], want: &[(f64, f64)], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: {got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g.0 - w.0).abs() < 2e-4 && (g.1 - w.1).abs() < 2e-4, "{what}: ring {g:?}, Blender {w:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Spin
// ---------------------------------------------------------------------------------------------

#[test]
fn spin_a_face_of_a_cube_like_blender() {
    // Blender: cube size 2, +X face, Spin 90 degrees about Y through (1, 0, 1), 4 steps: volume
    // 14.122935 (V=24 F=22: Blender keeps the copies of the two vertices on the axis, so the
    // walls at the axis are quads with two corners in one place; Marmor shares them, and each wall
    // swept by an edge leaving the axis at right angles is one flat 6-sided sector: V=16 F=12).
    // Blender's operator turns the other way round than bmesh.ops.spin / screw; Marmor follows the
    // right-hand rule.
    let m = part("a = box(2,2,2) | spin(\"right\", angle=-90, steps=4, axis=\"y\", center=(1,0,1))", "a");
    assert!(!m.surface);
    assert!((m.signed_volume() - 14.122935).abs() < 1e-5, "{}", m.signed_volume());
    assert_eq!((m.verts.len(), m.faces.len()), (16, 12));
    let mut sizes: Vec<usize> = m.faces.iter().map(|f| f.verts.len()).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 6, 6], "no triangles at the axis");
}

#[test]
fn spin_the_wrong_way_into_the_part_is_refused() {
    let e = err("a = box(2,2,2) | spin(\"right\", angle=90, steps=4, axis=\"y\", center=(1,0,1))");
    assert!(e.contains("spin"), "{e}");
}

#[test]
fn spin_copies_and_edges() {
    // Duplicate mode: 4 copies of a box spun 360 degrees about a far axis stand apart.
    let m = part("a = box(1,1,1) | move(3,0,0) | spin(angle=360, steps=4, copies=true)", "a");
    assert!((m.signed_volume() - 4.0).abs() < 1e-9);
    // Copies that overlap are refused with the op's own wording.
    let e = err("a = box(1,1,1) | move(0.4,0,0) | spin(angle=90, steps=2, copies=true)");
    assert!(e.contains("spin: the copies would overlap in volume"), "{e}");
    // Boundary edges of a surface sweep a sheet: a strip spun a quarter turn about Z.
    let m = part("a = grid(1, 1, 1, 1) | move(2,0,0) | spin(edges=\"x>2.4\", angle=90, steps=8, axis=\"y\", center=(2.5,0,-1))", "a");
    assert!(m.surface);
    assert_eq!(m.faces.len(), 9);
}

// ---------------------------------------------------------------------------------------------
// Wire forms: paths
// ---------------------------------------------------------------------------------------------

#[test]
fn unfilled_circle_is_a_path_and_wire_ops_build_from_it() {
    let sc = scene(
        "c = circle(1, 8, fill=\"none\")\n\
         f = c | fill()\n\
         x = c | extrude_edges((0,0,0.5))\n\
         s = [(1,0,0),(1,0,1)] | spin(360, 8)\n\
         _o = box(2,2,2)\n\
         _e = extrude_verts(_o, \"nearest((1,1,1))\", (0,0,1))\n\
         w = _e | extrude_edges((1,0,0))",
    );
    let f = sc.get_part("f").expect("f");
    assert!(f.surface && f.faces.len() == 1 && (area(f) - 2.828427).abs() < 1e-5);
    let x = sc.get_part("x").expect("x");
    assert!(x.surface && x.faces.len() == 8 && (area(x) - 3.061467).abs() < 1e-5);
    let s = sc.get_part("s").expect("s");
    assert!(s.surface && s.faces.len() == 8 && (area(s) - 6.122935).abs() < 1e-5);
    let w = sc.get_part("w").expect("w");
    assert!((area(w) - 1.0).abs() < 1e-9 && w.verts.iter().any(|p| (p.z - 2.0).abs() < 1e-12));
    assert!(sc.get_part("c").is_err(), "a path is not a part");
}

// ---------------------------------------------------------------------------------------------
// Bridge options (Blender: Bridge Edge Loops on two 8-vertex wire circles r 1 at z 0 and 1)
// ---------------------------------------------------------------------------------------------

const TWO: &str = "c = circle(1, 8, fill=\"none\")\n_d = circle(1, 8, fill=\"none\", at=(0,0,1))\n_e = circle(0.5, 8, fill=\"none\", at=(0,0,1))\n";

#[test]
fn bridge_cuts_follow_blender_interpolation() {
    let m = part(&format!("{TWO}b = c | bridge(_d, cuts=3, interpolation=\"path\", smoothness=1)"), "b");
    same_rings(&rings(&m), &[(0.0, 1.0), (0.2617, 1.0), (0.5, 1.0), (0.7383, 1.0), (1.0, 1.0)], "path s1");
    let m = part(&format!("{TWO}b = c | bridge(_e, cuts=3, interpolation=\"surface\", smoothness=1)"), "b");
    same_rings(&rings(&m), &[(0.0, 1.0), (0.2647, 0.8756), (0.5, 0.75), (0.7353, 0.6244), (1.0, 0.5)], "surface cone");
    let m = part(&format!("{TWO}b = c | bridge(_d, cuts=3, interpolation=\"path\", factor=0.5)"), "b");
    same_rings(&rings(&m), &[(0.0, 1.0), (0.2617, 1.25), (0.5, 1.5), (0.7383, 1.25), (1.0, 1.0)], "path factor 0.5");
    // The default is Blender's: path, smoothness 1 (the first case above); linear on request.
    let m = part(&format!("{TWO}b = c | bridge(_d, cuts=3)"), "b");
    same_rings(&rings(&m), &[(0.0, 1.0), (0.2617, 1.0), (0.5, 1.0), (0.7383, 1.0), (1.0, 1.0)], "default path");
    let m = part(&format!("{TWO}b = c | bridge(_d, cuts=3, interpolation=\"linear\")"), "b");
    same_rings(&rings(&m), &[(0.0, 1.0), (0.25, 1.0), (0.5, 1.0), (0.75, 1.0), (1.0, 1.0)], "linear");
}

/// Rung pairs (bottom index, top index) by angle step.
fn rung_pairs(m: &marmor_core::PolyMesh) -> Vec<(usize, usize)> {
    let idx = |p: marmor_core::math::Vec3| ((p.y.fatan2(p.x) / std::f64::consts::TAU * 8.0).round() as i64).rem_euclid(8) as usize;
    let mut out = Vec::new();
    for f in &m.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (m.verts[f.verts[k]], m.verts[f.verts[(k + 1) % n]]);
            if (a.z - b.z).abs() > 0.5 {
                let (lo, hi) = if a.z < b.z { (a, b) } else { (b, a) };
                out.push((idx(lo), idx(hi)));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[test]
fn bridge_twist_and_merge_like_blender() {
    // Blender twist_offset 0: (i, i); twist 1 turns by two steps: (i, i+2) = Marmor twist=2.
    let m = part(&format!("{TWO}b = c | bridge(_d)"), "b");
    assert_eq!(rung_pairs(&m), (0..8).map(|i| (i, i)).collect::<Vec<_>>());
    let m = part(&format!("{TWO}b = c | bridge(_d, twist=2)"), "b");
    assert_eq!(rung_pairs(&m), (0..8).map(|i| (i, (i + 2) % 8)).collect::<Vec<_>>());
    let m = part(&format!("{TWO}b = c | bridge(_d, twist=-1)"), "b");
    assert_eq!(rung_pairs(&m), (0..8).map(|i| (i, (i + 7) % 8)).collect::<Vec<_>>());
    // Merge: Blender merge_factor 0.25 leaves one loop at z 0.25 (a path here).
    let sc = scene(&format!("{TWO}_m = c | bridge(_d, merge=true, merge_factor=0.25)\nb = _m | fill()"));
    let b = sc.get_part("b").expect("b");
    assert!(b.verts.iter().all(|p| (p.z - 0.25).abs() < 1e-12));
}

#[test]
fn bridge_several_paths_open_closed_pairs_like_blender() {
    // Four circles made in the order z = 0, 2, 1, 3: Blender chains them by position.
    // Open: F=24; pairs: F=16 (closed made a zero-volume overlap in Blender, refused here).
    let src = "_a = circle(1, 8, fill=\"none\")\n_b = circle(1, 8, fill=\"none\", at=(0,0,2))\n_c = circle(1, 8, fill=\"none\", at=(0,0,1))\n_d = circle(1, 8, fill=\"none\", at=(0,0,3))\n";
    for (mode, faces) in [("open", 24), ("pairs", 16)] {
        let b = part(&format!("{src}b = _a | bridge([_b, _c, _d], mode=\"{mode}\")"), "b");
        assert_eq!(b.faces.len(), faces, "{mode}");
        assert!(b.surface, "{mode}");
    }
    let e = err(&format!("{src}b = _a | bridge([_b, _c, _d], mode=\"closed\")"));
    assert!(e.contains("not a valid"), "{e}");
    // Closed round a ring of eight circles: a torus, F = 8 x 8.
    let ring: Vec<String> = (1..8).map(|k| format!("circle(0.5, 8, fill=\"none\", rot=(90,0,{}), at=({:.12},{:.12},0))", 45 * k, 3.0 * (k as f64 * std::f64::consts::FRAC_PI_4).fcos(), 3.0 * (k as f64 * std::f64::consts::FRAC_PI_4).fsin())).collect();
    let b = part(&format!("_a = circle(0.5, 8, fill=\"none\", rot=(90,0,0), at=(3,0,0))\nb = _a | bridge([{}], mode=\"closed\")", ring.join(", ")), "b");
    assert!(!b.surface && b.faces.len() == 64 && b.signed_volume() > 0.0);
}

#[test]
fn bridge_options_on_parts() {
    let src = "_t = cyl(1, 1, 8) | delete(\"top or bottom\")\n_u = _t | move(0,0,2)\n";
    let m = part(&format!("{src}b = _t | bridge(_u, loops=(1,2), cuts=2, interpolation=\"surface\")"), "b");
    assert!(m.surface && m.faces.len() == 40);
    let m = part(&format!("{src}b = _t | bridge(_u, loops=(1,2), merge=true, merge_factor=0.25)"), "b");
    assert!(m.surface && m.faces.len() == 16 && m.verts.len() == 24);
    let m = part(&format!("{src}b = _t | bridge(join(_u, _t | move(0,0,4)), loops=(1,2,3,4), mode=\"pairs\")"), "b");
    assert!(m.surface && m.faces.len() == 40);
    let e = err(&format!("{src}b = _t | bridge(join(_u, _t | move(0,0,4)), loops=(1,2,3), mode=\"open\")"));
    assert!(e.contains("non-manifold") && e.contains("mode=\"pairs\""), "{e}");
    // fill="ngon": two disc faces bridged into a solid (the default circle is a path since 2026-12-12).
    let m = part("a = circle(1, 8, fill=\"ngon\")\n_b = circle(1, 8, fill=\"ngon\", at=(0,0,1))\nb = a | bridge(_b, twist=1)", "b");
    assert!(!m.surface && m.faces.len() == 10);
}

// ---------------------------------------------------------------------------------------------
// Face from vertices, rip edge
// ---------------------------------------------------------------------------------------------

#[test]
fn face_from_verts_like_blender() {
    // Blender (contextual_create on a cube of size 2 without its top): three rim vertices make a
    // triangle (F=6, 3 boundary edges, area 22); all four close it (volume 8).
    let src = "_o = box(2,2,2) | delete(\"top\")\n";
    let a = part(&format!("{src}a = _o | face_from(\"z>0.9 and not (x<-0.9 and y<-0.9)\")"), "a");
    assert!(a.surface && a.faces.len() == 6 && (area(&a) - 22.0).abs() < 1e-9);
    let b = part(&format!("{src}b = _o | face_from(\"z>0.9\")"), "b");
    assert!(!b.surface && (b.signed_volume() - 8.0).abs() < 1e-9);
    // Two vertices make an edge: the shared face is split (as connect).
    let c = part("c = box(2,2,2) | face_from(\"nearest((1,1,1)) or nearest((-1,-1,1))\")", "c");
    assert_eq!(c.faces.len(), 7);
    let e = err("c = box(2,2,2) | face_from(\"top\")");
    assert!(e.contains("interior face"), "{e}");
}

#[test]
fn rip_edge_extends_a_boundary_vertex() {
    let r = part("r = box(2,2,2) | delete(\"top\") | rip_edge(\"nearest((1,1,1))\", (0.5,0.5,0.6))", "r");
    assert!(r.surface && r.verts.len() == 9 && r.faces.len() == 5);
    // A solid as Blender (cube corner, measured): V 9, F 6, still closed; the new vertex sits at
    // the offset on the edge pointing most along it.
    let c = part("c = box(2,2,2) | rip_edge(\"nearest((1,1,1))\", (0.2,0.3,0.5))", "c");
    assert!(!c.surface && c.verts.len() == 9 && c.faces.len() == 6);
    assert!(c.verts.iter().any(|p| (p.x - 1.2).abs() < 1e-9 && (p.y - 1.3).abs() < 1e-9 && (p.z - 1.5).abs() < 1e-9));
}

// ---------------------------------------------------------------------------------------------
// Trim tools
// ---------------------------------------------------------------------------------------------

#[test]
fn trim_tools_one_call_each() {
    for (op, vol) in [
        ("lasso_trim([(-0.5,-0.5),(0.5,-0.5),(0,0.5)])", 7.0),
        ("box_trim((-0.5,-0.5),(0.5,0.5), depth=0.5)", 7.5),
        ("box_trim((-0.5,-0.5),(0.5,0.5), mode=\"union\", depth=0.5)", 8.5),
        ("box_trim((-0.5,-0.5),(0.5,0.5), dir=\"front\")", 6.0),
        ("line_project((-1,-1),(1,1))", 4.0),
        ("line_project((-1,-1),(1,1), flip=true)", 4.0),
    ] {
        let m = part(&format!("a = box(2,2,2) | {op}"), "a");
        assert!((m.signed_volume() - vol).abs() < 1e-9, "{op}: {}", m.signed_volume());
    }
    let e = err("a = box(2,2,2) | box_trim((-0.5,-0.5),(0.5,0.5), mode=\"join\")");
    assert!(e.contains("trim: with mode=\"join\""), "{e}");
}

// ---------------------------------------------------------------------------------------------
// Select All by Trait
// ---------------------------------------------------------------------------------------------

#[test]
fn trait_selectors() {
    use marmor_core::selection::VertSelector;
    use marmor_core::selector::{EdgeSelector, FaceSelector};
    let open = part("o = box(2,2,2) | delete(\"top\")", "o");
    assert_eq!(EdgeSelector::parse_simple("non_manifold").unwrap().select(&open).len(), 4);
    assert_eq!(VertSelector::parse_simple("non_manifold").unwrap().select(&open).len(), 4);
    // Faces only when every edge is non-manifold (Blender, face mode): none of the open sides.
    assert_eq!(FaceSelector::parse_simple("non_manifold").unwrap().select(&open).len(), 0);
    assert!(FaceSelector::parse_simple("interior").unwrap().select(&open).is_empty());
    let solid = part("s = box(2,2,2)", "s");
    for s in ["non_manifold", "loose", "interior"] {
        assert!(EdgeSelector::parse_simple(s).unwrap().select(&solid).is_empty(), "{s}");
        assert!(FaceSelector::parse_simple(s).unwrap().select(&solid).is_empty(), "{s}");
    }
    let two = part("t = join(grid(1,1,1,1), grid(1,1,1,1) | move(3,0,0) | subdivide())", "t");
    assert_eq!(FaceSelector::parse_simple("loose").unwrap().select(&two).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Touching shells
// ---------------------------------------------------------------------------------------------

#[test]
fn shells_touching_along_an_edge_are_kept() {
    let m = part("a = box(1,1,1)\nb = join(a, box(1,1,1) | move(1,1,0))", "b");
    assert!((m.signed_volume() - 2.0).abs() < 1e-9);
    let m = part("a = box(1,1,1) | array(3, (1,1,0), union=false)", "a");
    assert!((m.signed_volume() - 3.0).abs() < 1e-9);
    // Meeting at a point only.
    let m = part("a = box(1,1,1) | array(2, (1,1,1), union=false)", "a");
    assert!((m.signed_volume() - 2.0).abs() < 1e-9);
}

#[test]
fn shells_sharing_a_wall_or_overlapping_are_refused_by_name() {
    let e = err("a = box(1,1,1)\nb = join(a, box(1,1,1) | move(1,0,0))");
    assert!(e.contains("join: the joined parts would share a wall") && e.contains("Ways out"), "{e}");
    let e = err("a = box(1,1,1)\nb = join(a, box(1,1,1) | move(0.5,0,0))");
    assert!(e.contains("join: the joined parts would overlap in volume"), "{e}");
    let e = err("a = box(1,1,1) | array(3, (1,0,0), union=false)");
    assert!(e.contains("array: with union=false the copies would share a wall"), "{e}");
    let e = err("a = box(1,1,1) | move(0.5,0,0) | mirror(\"x\", union=false)");
    assert!(e.contains("mirror: with union=false the reflection and the original would share a wall") && e.contains("bisect=true"), "{e}");
    let e = err("a = box(1,1,1) | move(0.3,0,0) | mirror(\"x\", union=false)");
    assert!(e.contains("would overlap in volume"), "{e}");
    // Apart: kept.
    let m = part("a = box(1,1,1) | move(1,0,0) | mirror(\"x\", union=false)", "a");
    assert!((m.signed_volume() - 2.0).abs() < 1e-9);
}

/// Rungs (index on the lower circle, index on the upper) of a bridge between circles of `n0`
/// and `n1` vertices at z 0 and 1.
fn rungs_of(m: &marmor_core::PolyMesh, n0: usize, n1: usize) -> Vec<(usize, usize)> {
    let idx = |p: marmor_core::math::Vec3, n: usize| ((p.y.fatan2(p.x) / std::f64::consts::TAU * n as f64).round() as i64).rem_euclid(n as i64) as usize;
    let mut out = Vec::new();
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (m.verts[f.verts[i]], m.verts[f.verts[(i + 1) % k]]);
            if (a.z - b.z).abs() > 0.99 {
                let (lo, hi) = if a.z < b.z { (a, b) } else { (b, a) };
                out.push((idx(lo, n0), idx(hi, n1)));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[test]
fn bridge_unequal_loops_like_blender() {
    // Blender 5.1 bridge_edge_loops rungs (lower index, upper index) on circles r 1 at z 0 and 1.
    type Case = (usize, usize, &'static [(usize, usize)]);
    let cases: [Case; 3] = [
        (6, 8, &[(0, 0), (0, 1), (0, 7), (1, 1), (1, 2), (2, 2), (2, 3), (3, 3), (3, 4), (3, 5), (4, 5), (4, 6), (5, 6), (5, 7)]),
        (8, 10, &[(0, 0), (0, 1), (0, 9), (1, 1), (1, 2), (2, 2), (2, 3), (3, 3), (3, 4), (4, 4), (4, 5), (4, 6), (5, 6), (5, 7), (6, 7), (6, 8), (7, 8), (7, 9)]),
        (3, 8, &[(0, 0), (0, 1), (0, 7), (1, 1), (1, 2), (1, 3), (1, 4), (2, 4), (2, 5), (2, 6), (2, 7)]),
    ];
    // Circles as closed point lists from angle 0 (Blender's test loops), not circle() paths.
    let ring = |n: usize, z: f64| -> String {
        let p: Vec<String> = (0..=n).map(|i| {
            let t = std::f64::consts::TAU * (i % n) as f64 / n as f64;
            format!("({:.15}, {:.15}, {z})", t.fcos(), t.fsin())
        }).collect();
        format!("[{}]", p.join(", "))
    };
    for (n0, n1, want) in cases {
        let src = format!("a = {}\n_t = {}\nb = a | bridge(_t)", ring(n0, 0.0), ring(n1, 1.0));
        let m = part(&src, "b");
        assert_eq!(m.faces.len(), n0 + n1, "{n0}/{n1}");
        assert_eq!(rungs_of(&m, n0, n1), want.to_vec(), "{n0}/{n1}");
        // Blender's beautify undoes a twist between unequal loops.
        let t = part(&format!("{src}\nc = a | bridge(_t, twist=2)"), "c");
        assert_eq!(rungs_of(&t, n0, n1), want.to_vec(), "{n0}/{n1} twist");
    }
    // Cuts slice each triangle into quads and a corner triangle (Blender: 6/8, 1 cut: V 28, F 28
    // = 14 quads + 14 triangles; 3 cuts path to r 0.6 at z 1.5: V 56, F 56).
    let m = part(&format!("a = {}\nb = a | bridge({}, cuts=1, interpolation=\"path\")", ring(6, 0.0), ring(8, 1.0)), "b");
    assert_eq!((m.verts.len(), m.faces.len()), (28, 28));
    assert_eq!(m.faces.iter().filter(|f| f.verts.len() == 3).count(), 14);
    assert!(m.verts.iter().any(|p| (p.x - 0.25).abs() < 1e-9 && (p.y - 0.933013).abs() < 1e-6 && (p.z - 0.5).abs() < 1e-9), "Blender's point (0.25, 0.93301, 0.5)");
    let m = part(&format!("a = {}\nb = a | bridge(circle(0.6, 8, fill=\"none\", at=(0,0,1.5)), cuts=3, interpolation=\"path\")", ring(6, 0.0)), "b");
    assert_eq!((m.verts.len(), m.faces.len()), (56, 56));
    // Parts: two discs of 6 and 8 sides close into a solid, with cuts too.
    let m = part("a = circle(1, 6, fill=\"ngon\")\n_b = circle(1, 8, fill=\"ngon\", at=(0,0,1))\nb = a | bridge(_b, cuts=2)", "b");
    assert!(!m.surface && m.signed_volume() > 0.0, "a closed solid");
    assert_eq!(m.faces.len(), 2 + 14 * 3);
    let m = part("a = circle(1, 6, fill=\"ngon\")\n_b = circle(1, 8, fill=\"ngon\", at=(0,0,1))\nb = a | bridge(_b)", "b");
    assert!(!m.surface && m.faces.len() == 2 + 14 && m.faces.iter().filter(|f| f.verts.len() == 3).count() == 14);
}
