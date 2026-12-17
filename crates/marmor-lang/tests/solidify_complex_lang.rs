//! `solidify(mode="complex", ...)` in Marmor-Pipe: Blender's Complex Solidify, which also takes
//! non-manifold input (a grid with a fin, two boxes sharing an edge). Counts and extremes are
//! Blender 5.1's on the same meshes (every vertex is checked against Blender in
//! marmor-core/tests/solidify_complex.rs).

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_core::PolyMesh;
use marmor_lang::pipeline::eval_pipe;

fn run(code: &str) -> Scene {
    let mut s = Scene::new();
    if let Err(e) = eval_pipe(&mut s, code) {
        panic!("{code}: {e}");
    }
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).ok().unwrap_or_else(|| panic!("no part {name}"))
}

/// Write an OBJ to the temp folder; returns its path with forward slashes.
fn obj(tag: &str, verts: &[[f64; 3]], faces: &[&[usize]]) -> String {
    let mut s = String::new();
    for v in verts {
        s += &format!("v {} {} {}\n", v[0], v[1], v[2]);
    }
    for f in faces {
        s += "f";
        for &i in *f {
            s += &format!(" {}", i + 1);
        }
        s += "\n";
    }
    let path = std::env::temp_dir().join(format!("marmor_solx_{tag}_{}.obj", std::process::id()));
    std::fs::write(&path, s).expect("write obj");
    path.to_string_lossy().replace('\\', "/")
}

/// A 4 x 4 warped grid with a fin standing on one inner edge (three faces on that edge).
fn fin() -> String {
    let mut v = Vec::new();
    for j in 0..4 {
        for i in 0..4 {
            let (x, y) = (-1.0 + 2.0 * f64::from(i) / 3.0, -1.0 + 2.0 * f64::from(j) / 3.0);
            v.push([x, y, 0.25 * (1.3 * x + 0.4).fsin() * (1.1 * y).fcos()]);
        }
    }
    let (a, b) = (v[5], v[6]);
    v.push([a[0] + 0.1, a[1], a[2] + 0.6]);
    v.push([b[0] + 0.1, b[1], b[2] + 0.6]);
    let mut f: Vec<Vec<usize>> = Vec::new();
    for j in 0..3 {
        for i in 0..3 {
            let a = j * 4 + i;
            f.push(vec![a, a + 1, a + 5, a + 4]);
        }
    }
    f.push(vec![5, 6, 17, 16]);
    let fr: Vec<&[usize]> = f.iter().map(Vec::as_slice).collect();
    obj("fin", &v, &fr)
}

/// Two unit-ish boxes sharing one vertical edge (four faces on it).
fn boxes() -> String {
    let mut v: Vec<[f64; 3]> = Vec::new();
    let mut f: Vec<Vec<usize>> = Vec::new();
    let vid = |p: [f64; 3], v: &mut Vec<[f64; 3]>| -> usize {
        v.iter().position(|q| *q == p).unwrap_or_else(|| {
            v.push(p);
            v.len() - 1
        })
    };
    for (lo, hi) in [([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]), ([1.0, 1.0, 0.0], [2.0, 1.8, 1.0])] {
        let c = |x: usize, y: usize, z: usize| [if x == 0 { lo[0] } else { hi[0] }, if y == 0 { lo[1] } else { hi[1] }, if z == 0 { lo[2] } else { hi[2] }];
        let corners = [c(0, 0, 0), c(1, 0, 0), c(1, 1, 0), c(0, 1, 0), c(0, 0, 1), c(1, 0, 1), c(1, 1, 1), c(0, 1, 1)];
        for q in [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]] {
            f.push(q.iter().map(|&i| vid(corners[i], &mut v)).collect());
        }
    }
    let fr: Vec<&[usize]> = f.iter().map(Vec::as_slice).collect();
    obj("boxes", &v, &fr)
}

fn z_range(m: &PolyMesh) -> (f64, f64) {
    m.verts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.fmin(v.z), hi.fmax(v.z)))
}

#[test]
fn complex_solidify_on_non_manifold_input() {
    let (fin, boxes) = (fin(), boxes());
    let s = run(&format!(
        "f = load(\"{fin}\") | solidify(0.15, mode=\"complex\")\n\
         b = load(\"{boxes}\") | solidify(0.15, mode=\"complex\")\n\
         c = load(\"{fin}\") | solidify(0.15, mode=\"complex\", boundary=\"flat\", merge_threshold=0)"
    ));
    // Blender 5.1: the fin becomes one closed solid of 38 vertices and 35 faces.
    let f = part(&s, "f");
    assert!(!f.surface, "the fin is closed");
    assert_eq!((f.verts.len(), f.faces.len()), (38, 35));
    let (lo, hi) = z_range(f);
    assert!((lo + 0.3291170).abs() < 1e-5 && (hi - 0.7727439).abs() < 1e-5, "fin z range {lo} .. {hi}");
    // The boxes: two hollow boxes, their shared edge split (32 vertices, 24 faces).
    let b = part(&s, "b");
    assert_eq!((b.verts.len(), b.faces.len()), (32, 24));
    let (lo, hi) = z_range(b);
    assert!((lo + 1e-5).abs() < 1e-7 && (hi - 1.00001).abs() < 1e-6, "boxes z range {lo} .. {hi}");
    // Flat boundary (Blender: the lowest vertex at -0.3378983).
    let c = part(&s, "c");
    assert_eq!((c.verts.len(), c.faces.len()), (38, 35));
    let (lo, _) = z_range(c);
    assert!((lo + 0.3378983).abs() < 1e-5, "flat boundary z {lo}");
    // Even thickness folds the five-sided face where the fin meets the grid, in Blender too:
    // the shells pass through each other and Marmor refuses the result.
    let mut s = Scene::new();
    let e = eval_pipe(&mut s, &format!("c = load(\"{fin}\") | solidify(0.15, mode=\"complex\", thickness_mode=\"even\")")).expect_err("even on the fin");
    assert!(e.contains("pass through each other"), "{e}");
}

#[test]
fn complex_solidify_on_a_cup() {
    let cup = "cyl(1, 2, segs=12) | mat(\"m0\") | mat(\"m1\", faces=\"bottom\") | mat(\"m2\", faces=\"top\") | delete(\"top\")";
    let s = run(&format!(
        "a = {cup} | solidify(0.15, mode=\"complex\", thickness_mode=\"even\", boundary=\"round\")\n\
         b = {cup} | solidify(0.2, mode=\"complex\", boundary=\"round\", material_offset=1, material_offset_rim=2, shell_vgroup=\"shell\", rim_vgroup=\"rim\")\n\
         c = {cup} | solidify(0.2, mode=\"complex\", rim_only=true)"
    ));
    // Blender 5.1: 48 vertices, 38 faces; the bottom moves down to -1.0000262 (Even).
    let a = part(&s, "a");
    assert_eq!((a.verts.len(), a.faces.len()), (48, 38));
    let (lo, hi) = z_range(a);
    assert!((lo + 1.0000262).abs() < 1e-6 && (hi - 1.0).abs() < 1e-6, "cup z range {lo} .. {hi}");
    // Sides 0, bottom 1; their inner copies 1 and 2; the rim 0 + 2.
    let b = part(&s, "b");
    let mut mats: Vec<(usize, u16)> = b.faces.iter().map(|f| (f.verts.len(), f.mat_id)).collect();
    mats.sort_unstable();
    mats.dedup();
    assert_eq!(mats, vec![(4, 0), (4, 1), (4, 2), (12, 1), (12, 2)]);
    for g in ["shell", "rim"] {
        let m = marmor_core::vgroups::members(b, g).unwrap_or_else(|| panic!("no group {g}"));
        assert_eq!(m.iter().filter(|&&x| x).count(), 24, "{g}");
    }
    // Only Rim: Complex mode keeps just the rim band (Blender: 24 vertices, 12 faces).
    let c = part(&s, "c");
    assert!(c.surface, "rim only stays open");
    assert_eq!((c.verts.len(), c.faces.len()), (24, 12));
}

#[test]
fn complex_solidify_option_errors() {
    for (code, want) in [
        ("x = box() | solidify(0.1, mode=\"thick\")", "mode must be \"simple\" or \"complex\""),
        ("x = box() | solidify(0.1, mode=\"complex\", thickness_mode=\"wide\")", "\"fixed\", \"even\" or \"constraints\""),
        ("x = box() | solidify(0.1, mode=\"complex\", boundary=\"soft\")", "\"none\", \"round\" or \"flat\""),
        ("x = box() | solidify(0.1, mode=\"complex\", even=true)", "thickness_mode=\"even\""),
        ("x = box() | solidify(0.1, mode=\"complex\", crease_rim=0.5)", "Simple-mode option"),
        ("x = box() | solidify(0.1, boundary=\"round\")", "add mode=\"complex\""),
        ("x = box() | solidify(0.1, mode=\"complex\", flat_faces=true)", "needs vgroup="),
        ("x = box() | solidify(0.1, mode=\"complex\", merge_threshold=2)", "merge_threshold"),
    ] {
        let mut s = Scene::new();
        let e = eval_pipe(&mut s, code).expect_err(code);
        assert!(e.contains(want), "{code}: {e}");
    }
}
