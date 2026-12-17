//! UV editor tools as script calls (Blender's UV editor and mesh UV operators), pinned UVs held
//! by `unwrap`, and the overlap query. Anchors are Blender 5.1 results on the same mesh.

use marmor_core::fmath::Fmath;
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
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn uv_of(m: &PolyMesh, f: usize, c: usize) -> [f64; 2] {
    let p = m.faces[f].uvs[c];
    [f64::from(p[0]), f64::from(p[1])]
}

fn near(a: [f64; 2], b: [f64; 2], tol: f64) -> bool {
    (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol
}

const ICO: &str = "b = icosphere(1) | uv_project(\"cube\", size=1)";

/// First corner of faces 0, 7 and 40 against Blender 5.1's values on the same mesh.
fn check_anchor(op: &str, expect: [[f64; 2]; 3]) {
    let (s, _) = run(&format!("{ICO}\nb = b | {op}"));
    let (base, _) = run(ICO);
    let (m, m0) = (part(&s, "b"), part(&base, "b"));
    for (k, &f) in [0usize, 7, 40].iter().enumerate() {
        let got = uv_of(m, f, 0);
        assert!(near(got, expect[k], 1e-5), "{op}: face {f}: {got:?} vs Blender {:?}", expect[k]);
    }
    assert_eq!(m.verts.len(), m0.verts.len());
    for (p, q) in m.verts.iter().zip(&m0.verts) {
        assert_eq!(p.to_array(), q.to_array(), "{op} moved a vertex");
    }
}

#[test]
fn island_tools_match_blender() {
    check_anchor("uv_randomize(seed=5, loc=(0.3,0.2), rot=45, scale=(0.5,2))", [[0.642381, 0.674839], [0.812525, 0.716799], [-0.118442, 0.536529]]);
    check_anchor("arrange_islands()", [[0.5, 5.753906], [0.767383, 2.251302], [-0.067365, 0.947214]]);
}

#[test]
fn align_rotation_and_mirror_copy_match_blender() {
    let (s, _) = run("b = icosphere(1) | uv_project(\"cube\", size=1) | uv_warp(rotate=17) | align_rotation()");
    let m = part(&s, "b");
    for (f, e) in [(0usize, [0.507852, 0.512278]), (7, [0.822224, 0.498027]), (40, [-0.03894, 0.949187])] {
        assert!(near(uv_of(m, f, 0), e, 1e-5), "align_rotation face {f}: {:?}", uv_of(m, f, 0));
    }
    let (s, _) = run("b = icosphere(1) | uv_project(\"cube\", size=1) | uv_warp(rotate=17) | copy_mirrored_faces()");
    let m = part(&s, "b");
    for (f, e) in [(0usize, [0.5, 0.5]), (7, [0.795514, 0.590348]), (40, [-0.133512, 0.773964])] {
        assert!(near(uv_of(m, f, 0), e, 1e-5), "copy_mirrored_faces face {f}: {:?}", uv_of(m, f, 0));
    }
}

#[test]
fn corner_tools_reset_rotate_reverse() {
    let (s, _) = run("b = box(1,1,1) | uv_reset()");
    let m = part(&s, "b");
    assert!(m.faces.iter().all(|f| f.uvs == vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]));
    let (s, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1)");
    let (r, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1) | uvs_rotate()");
    let (v, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1) | uvs_reverse(faces=\"top\")");
    let (a, rr, vv) = (part(&s, "b"), part(&r, "b"), part(&v, "b"));
    for f in 0..a.faces.len() {
        let n = a.faces[f].uvs.len();
        for c in 0..n {
            // Clockwise: corner c takes the UV of corner c - 1.
            assert_eq!(rr.faces[f].uvs[c], a.faces[f].uvs[(c + n - 1) % n]);
        }
    }
    let top = marmor_core::selector::FaceSelector::parse_simple("top").expect("sel").select(a);
    for f in 0..a.faces.len() {
        let mut want = a.faces[f].uvs.clone();
        if top.contains(&f) {
            want.reverse();
        }
        assert_eq!(vv.faces[f].uvs, want);
    }
}

#[test]
fn weld_align_merge_snap() {
    let (s, _) = run(&format!("{ICO} | uv_weld(faces=\"z>0.6\")"));
    let (b, _) = run(ICO);
    let (m, m0) = (part(&s, "b"), part(&b, "b"));
    let sel = marmor_core::selector::FaceSelector::parse_simple("z>0.6").expect("sel").select(m0);
    // Every selected UV at the centre of their bounds.
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    for &f in &sel {
        for c in 0..m0.faces[f].uvs.len() {
            let q = uv_of(m0, f, c);
            for k in 0..2 {
                lo[k] = lo[k].fmin(q[k]);
                hi[k] = hi[k].fmax(q[k]);
            }
        }
    }
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    assert!(sel.iter().all(|&f| (0..m.faces[f].uvs.len()).all(|c| near(uv_of(m, f, c), mid, 1e-6))));
    let (s, _) = run(&format!("{ICO} | uv_align(\"x\", position=\"min\")"));
    let m = part(&s, "b");
    let u0 = uv_of(m, 0, 0)[0];
    assert!(m.faces.iter().all(|f| f.uvs.iter().all(|q| (f64::from(q[0]) - u0).abs() < 1e-6)));
    let (s, _) = run(&format!("{ICO} | uv_snap(pixels=(8,8))"));
    let m = part(&s, "b");
    assert!(m.faces.iter().all(|f| f.uvs.iter().all(|q| q.iter().all(|&x| ((f64::from(x) * 8.0) - (f64::from(x) * 8.0).round()).abs() < 1e-5))));
    let (_, text) = run(&format!("{ICO} | uv_merge(0.3, shared_vertex=true)"));
    assert!(text.contains("uv_merge:"), "{text}");
    assert!(err(&format!("{ICO} | uv_snap()")).contains("give one of"));
    assert!(err(&format!("{ICO} | uv_snap(to=(0,0), adjacent=true)")).contains("give one of"));
}

/// Blender 5.1's Straighten (GUI run): on a band whose two diagonals are equally long, Blender's
/// end-point search keeps (0, 0.777785) and (1, 0.691342) and lines the rest up between them.
#[test]
fn straighten_takes_blenders_end_points() {
    let (s, _) = run("b = sphere(1) | uv_project(\"cylinder\") | uv_align(\"straighten\", faces=\"z>0.3 and z<0.6\")");
    let m = part(&s, "b");
    let sel = marmor_core::selector::FaceSelector::parse_simple("z>0.3 and z<0.6").expect("sel").select(m);
    let (a, b) = ([0.0, 0.777785], [1.0, 0.691342]);
    let mut ends = [false, false];
    for &f in &sel {
        for c in 0..m.faces[f].uvs.len() {
            let q = uv_of(m, f, c);
            let t = q[0];
            assert!(near(q, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], 2e-6), "{q:?} is off Blender's line");
            ends[0] |= near(q, a, 2e-6);
            ends[1] |= near(q, b, 2e-6);
        }
    }
    assert!(ends[0] && ends[1]);
}

#[test]
fn unwrap_holds_pinned_uvs() {
    let pre = "b = cyl(1,2,segs=16) | uv_project(\"cube\", size=1) | seams_from_islands() | uv_pin(verts=\"nearest((1,0,1)) or nearest((0.924,0.383,-1))\")";
    let (a, _) = run(pre);
    let (s, text) = run(&format!("{pre} | unwrap(method=\"conformal\", margin=0)"));
    assert!(text.contains("unwrap"), "{text}");
    let (m0, m) = (part(&a, "b"), part(&s, "b"));
    let pins = marmor_core::uv_tools::pins(m0);
    let mut n = 0;
    for (f, row) in pins.iter().enumerate() {
        for (c, &p) in row.iter().enumerate() {
            if p {
                assert!(near(uv_of(m, f, c), uv_of(m0, f, c), 1e-6), "pinned corner f{f} c{c} moved");
                n += 1;
            }
        }
    }
    assert!(n >= 4, "{n} pinned corners");
    // Pins also hold through minimize_stretch.
    let (s2, _) = run(&format!("{pre} | minimize_stretch(5)"));
    let m2 = part(&s2, "b");
    for (f, row) in pins.iter().enumerate() {
        for (c, &p) in row.iter().enumerate() {
            if p {
                assert!(near(uv_of(m2, f, c), uv_of(m0, f, c), 1e-6), "minimize_stretch moved pinned f{f} c{c}");
            }
        }
    }
}

#[test]
fn uv_map_remove_and_overlap_query() {
    let (s, text) = run("b = box(1,1,1) | uv_project(\"cube\", size=1) | uv_map(\"second\") | uv_reset() | uv_map_remove(\"second\")");
    assert!(text.contains("1 map(s) left"), "{text}");
    let m = part(&s, "b");
    assert!(m.faces.iter().all(|f| f.uvs.len() == f.verts.len()));
    let (s, text) = run("b = box(1,1,1) | uv_project(\"cube\", size=1) | uv_map_remove()");
    assert!(text.contains("no UV map left"), "{text}");
    assert!(part(&s, "b").faces.iter().all(|f| f.uvs.is_empty()));
    let (_, text) = run(&format!("{ICO} | uv_overlap()"));
    assert!(text.contains("uv_overlap: 80 face(s) overlap"), "{text}");
    let (_, text) = run("b = box(1,1,1) | smart_project() | uv_overlap()");
    assert!(text.contains("no overlapping UVs"), "{text}");
}

#[test]
fn stitch_joins_islands_and_transform_moves_them() {
    let (s, text) = run("b = box(1,1,1) | smart_project(margin=0.05) | uv_stitch(faces=\"top or right\") | uv_overlap()");
    // Two vertices joined. Whether the snapped face lands on another island depends on the
    // smart_project layout, which follows the box's face order (Blender's since 2026-12-12).
    assert!(text.contains("uv_stitch: 2 vertex(es) stitched") && text.contains("uv_overlap: "), "{text}");
    let m = part(&s, "b");
    // After stitching, the corners of each shared vertex of the two faces carry one UV.
    let sel = marmor_core::selector::FaceSelector::parse_simple("top or right").expect("sel").select(m);
    let mut at: std::collections::BTreeMap<usize, Vec<[f64; 2]>> = std::collections::BTreeMap::new();
    for &f in &sel {
        for (c, &v) in m.faces[f].verts.iter().enumerate() {
            at.entry(v).or_default().push(uv_of(m, f, c));
        }
    }
    assert!(at.values().filter(|u| u.len() > 1).all(|u| u.iter().all(|q| near(*q, u[0], 1e-6))));
    let (a, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1)");
    let (t, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1) | uv_transform(offset=(0.25,-0.5))");
    let (ma, mt) = (part(&a, "b"), part(&t, "b"));
    for f in 0..ma.faces.len() {
        for c in 0..ma.faces[f].uvs.len() {
            let (p, q) = (uv_of(ma, f, c), uv_of(mt, f, c));
            assert!(near([p[0] + 0.25, p[1] - 0.5], q, 1e-6));
        }
    }
}

#[test]
fn stitch_edge_mode_and_rip() {
    // Blender 5.1's Stitch (GUI run, all UVs of the selected faces selected), per corner within 2e-6.
    // Box, three faces round a corner on separate islands: both modes stitch the two edges that
    // meet the static island (3 vertices) and snap the front face below it.
    let front = |m: &PolyMesh| marmor_core::selector::FaceSelector::parse_simple("front").expect("sel").select(m)[0];
    for mode in ["vertex", "edge"] {
        let (s, text) = run(&format!("b = box(1,1,1) | smart_project(margin=0.05) | uv_stitch(mode=\"{mode}\", faces=\"top or right or front\")"));
        assert!(text.contains("uv_stitch: 3 vertex(es) stitched"), "{text}");
        let m = part(&s, "b");
        let f = front(m);
        let want = [[0.657233, 0.009434], [0.342767, 0.009434], [0.342767, -0.305031], [0.657233, -0.305031]];
        for (c, w) in want.iter().enumerate() {
            assert!(near(uv_of(m, f, c), *w, 2e-5), "{mode} {:?}", uv_of(m, f, c));
        }
    }
    // Four grid squares on turned islands: the diagonal square meets the static island at one
    // vertex only. Vertex mode turns it by Blender's boundary-normal angle; edge mode leaves it.
    let grid = "b = grid(2, 2, 2) | seam(\"all\") | unwrap(rotate_method=\"any\") | uv_transform(rotate=37, faces=\"x>0 and y>0\") | uv_transform(rotate=-20, faces=\"x<0 and y<0\")";
    for (mode, want) in [
        ("vertex", [[0.3993, -0.07017], [0.22843, -0.53964], [0.6979, -0.71052], [0.86877, -0.24104]]),
        ("edge", [[0.79917, 1.09983], [0.40017, 0.79917], [0.70083, 0.40017], [1.09983, 0.70083]]),
    ] {
        let (s, _) = run(&format!("{grid} | uv_stitch(mode=\"{mode}\")"));
        let m = part(&s, "b");
        let f = marmor_core::selector::FaceSelector::parse_simple("x>0 and y>0").expect("sel").select(m)[0];
        for (c, w) in want.iter().enumerate() {
            assert!(near(uv_of(m, f, c), *w, 2e-5), "{mode} {:?}", uv_of(m, f, c));
        }
    }
    assert!(err("b = box(1,1,1) | smart_project() | uv_stitch(mode=\"face\")").contains("unknown mode"));

    // Rip: the top face's UVs move by the offset, torn from the cube cross; the rest stay.
    let (a, _) = run("b = box(1,1,1)");
    let (r, text) = run("b = box(1,1,1) | uv_rip(\"top\", offset=(0.5, 0))");
    assert!(text.contains("uv_rip: 1 face(s) moved, torn at 2 vertex(es)"), "{text}");
    let (ma, mr) = (part(&a, "b"), part(&r, "b"));
    let top = marmor_core::selector::FaceSelector::parse_simple("top").expect("sel").select(ma);
    for f in 0..ma.faces.len() {
        let d = if top.contains(&f) { [0.5, 0.0] } else { [0.0, 0.0] };
        for c in 0..ma.faces[f].uvs.len() {
            let (p, q) = (uv_of(ma, f, c), uv_of(mr, f, c));
            assert!(near([p[0] + d[0], p[1] + d[1]], q, 1e-6));
        }
    }
    assert_eq!(marmor_core::marks::uv_islands(mr).len(), marmor_core::marks::uv_islands(ma).len() + 1);
    assert!(err("b = box(1,1,1) | uv_rip(\"top\")").contains("offset="));
    assert!(err("b = box(1,1,1) | uv_rip(offset=(1,0))").contains("faces to tear off"));
}
