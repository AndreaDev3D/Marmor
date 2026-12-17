//! `fillet` (and `bevel` with a broad selector) on the seam where round parts meet: a pipe tee at
//! equal radii (the seam flattens out to tangency at two saddle points, under the `concave`
//! selector's 35 degrees), unequal radii, a 60-degree branch, a cylinder on a sphere and on a
//! plate. Inputs are auto-smooth shaded (the default). The round follows the whole seam: no
//! clamp, no bead ends, no slivers, the same mesh on every run.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (PolyMesh, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    (PolyMesh::clone(s.get_part("t").expect("part t")), obs.warnings)
}

/// Smallest face area and smallest corner angle (degrees) of the mesh.
fn quality(m: &PolyMesh) -> (f64, f64) {
    let mut min_area = f64::INFINITY;
    let mut min_ang = 180.0f64;
    for (fi, f) in m.faces.iter().enumerate() {
        min_area = min_area.fmin(m.face_area(fi));
        let k = f.verts.len();
        for i in 0..k {
            let p = m.verts[f.verts[i]];
            let a = m.verts[f.verts[(i + k - 1) % k]] - p;
            let b = m.verts[f.verts[(i + 1) % k]] - p;
            let c = (a.dot(b) / (a.len() * b.len())).clamp(-1.0, 1.0);
            min_ang = min_ang.fmin(c.facos().to_degrees());
        }
    }
    (min_area, min_ang)
}

const TEE: &str = "cyl(0.3, 3, segs=32, axis=x) | add(cyl(0.3, 1.5, segs=32) | move(0,0,0.75))";

fn check(name: &str, src: &str, min_angle: f64) -> PolyMesh {
    let (m, w) = run(src);
    assert!(w.iter().all(|x| !x.contains("clamped")), "{name}: {w:?}");
    let (area, ang) = quality(&m);
    assert!(area > 1e-7, "{name}: face area {area}");
    assert!(ang > min_angle, "{name}: corner angle {ang}");
    // Deterministic: the same mesh again.
    let (again, _) = run(src);
    assert_eq!(m.verts, again.verts, "{name}: vertices differ between runs");
    assert_eq!(m.faces.len(), again.faces.len(), "{name}");
    m
}

fn near(m: &PolyMesh, p: Vec3) -> f64 {
    m.verts.iter().map(|&v| (v - p).len()).fold(f64::INFINITY, f64::fmin)
}

#[test]
fn equal_radius_tee_fillets_the_whole_seam() {
    let m = check("tee", &format!("t = {TEE} | fillet(0.05, edges=\"concave\")"), 6.0);
    // Where the branch meets the pipe square on (y = 0) the round has its full radius: tangent
    // to the branch wall at z = 0.35 and to the pipe top at x = 0.35.
    for p in [Vec3::new(0.3, 0.0, 0.35), Vec3::new(0.35, 0.0, 0.3), Vec3::new(-0.3, 0.0, 0.35), Vec3::new(-0.35, 0.0, 0.3)] {
        assert!(near(&m, p) < 4e-3, "no fillet border near {p:?}: {}", near(&m, p));
    }
    // Towards the saddle points (0, +-0.3, 0) the parts become tangent: the round keeps the
    // tangent length of its sharpest bend there and blends over the saddle (no open band ends).
    for p in [Vec3::new(0.0, 0.3, 0.0), Vec3::new(0.0, -0.3, 0.0)] {
        assert!(near(&m, p) > 1e-6, "the round stops at the saddle point {p:?}");
    }
}

#[test]
fn other_round_joints_fillet_without_clamping() {
    let cases = [
        ("unequal radii", "t = cyl(1.0, 3, segs=64, axis=x) | add(cyl(0.3, 1.0, segs=32) | move(0,0,1.2)) | fillet(0.05, edges=\"concave\")", 8.0),
        ("60 degrees", "t = cyl(0.3, 3, segs=32, axis=x) | add(cyl(0.3, 1.5, segs=32) | move(0,0,0.75) | rot(0,30,0)) | fillet(0.05, edges=\"concave\")", 4.0),
        ("on a sphere", "t = sphere(1, segs=48) | add(cyl(0.3, 1.0, segs=32) | move(0,0,1.2)) | fillet(0.05, edges=\"concave\")", 4.0),
        ("on a plate", "t = box(3, 3, 0.2) | add(cyl(0.3, 1.0, segs=32) | move(0,0,0.6)) | fillet(0.05, edges=\"concave\")", 30.0),
    ];
    for (name, src, min_angle) in cases {
        check(name, src, min_angle);
    }
}

#[test]
fn bevel_with_a_broad_selector_follows_the_seam_through() {
    // `concave` stops at 35 degrees; the bevel closes the seam past its flat stretches instead of
    // leaving open band ends at the saddle points.
    let (m, w) = run(&format!("t = {TEE} | bevel(\"concave\", 0.05, segs=4)"));
    assert!(w.iter().all(|x| !x.contains("clamped")), "{w:?}");
    let (area, _) = quality(&m);
    assert!(area > 1e-7, "face area {area}");
    // The same as selecting the whole seam (`concave:1`, every bend) explicitly.
    let (whole, _) = run(&format!("t = {TEE} | bevel(\"concave:1\", 0.05, segs=4, angle=0)"));
    assert_eq!(m.faces.len(), whole.faces.len());
    assert_eq!(m.verts, whole.verts);
    // A selection narrowed by place is left as given.
    let (part, _) = run(&format!("t = {TEE} | bevel(\"concave and z>0.1\", 0.05, segs=4)"));
    assert!(part.faces.iter().filter(|f| f.has_tag("bevel")).count() < m.faces.iter().filter(|f| f.has_tag("bevel")).count());
}
