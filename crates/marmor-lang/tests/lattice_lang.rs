//! `deform("lattice", grid=...)` and Simple Deform `limits=`, `origin=`, `lock=`, `sel=` (D4, D6).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err(src)
}

fn assert_solid(s: &Scene, name: &str) {
    let m = s.get_part(name).expect("test fixture is valid");
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.boundary_edges == 0 && inv.non_manifold_edges == 0 && inv.consistent_winding, "{name}: {inv:?}");
}

#[test]
fn lattice_offsets_points_and_the_old_corner_form() {
    let s = run("a = box(2, 2, 2) | deform(\"lattice\", grid=(3, 3, 3), offsets=[((1, 1, 2), (0, 0, 0.6))], interp=\"linear\", subdivs=3)\n\
                 b = box(2, 2, 2) | deform(\"lattice\", grid=(3, 3, 3), offsets=[((1, 1, 2), (0, 0, 0.6))], subdivs=3)\n\
                 c = box(2, 2, 2) | deform(\"lattice\", corners=[(-1,-1,-1), (1,-1,-1), (-1,1,-1), (1,1,-1), (-0.5,-0.5,1), (0.5,-0.5,1), (-0.5,0.5,1), (0.5,0.5,1)])\n\
                 d = box(2, 2, 2) | deform(\"lattice\", grid=(2, 2, 2), interp=\"linear\", points=[(-1,-1,-1), (1,-1,-1), (-1,1,-1), (1,1,-1), (-0.5,-0.5,1), (0.5,-0.5,1), (-0.5,0.5,1), (0.5,0.5,1)])");
    for name in ["a", "b", "c", "d"] {
        assert_solid(&s, name);
    }
    let (a, b) = (s.get_part("a").unwrap(), s.get_part("b").unwrap());
    // Linear pulls the top centre the full 0.6; the default B-spline (Blender's default too)
    // spreads a smaller bump wider: (2/3)^2 * 5/6 * 0.6 = 0.2222 at the top centre, as in Blender.
    assert!((a.aabb().max.z - 1.6).abs() < 1e-9, "{:?}", a.aabb());
    assert!((b.aabb().max.z - (1.0 + 0.6 * 4.0 / 9.0 * 5.0 / 6.0)).abs() < 1e-9, "{:?}", b.aabb());
    assert!((a.aabb().min.z + 1.0).abs() < 1e-9 && (b.aabb().min.z + 1.0).abs() < 1e-9);
    // The 8-corner form and the linear 2x2x2 points form taper the same box the same way (the
    // default B-spline does not pass through the points, as in Blender).
    let (c, d) = (s.get_part("c").unwrap(), s.get_part("d").unwrap());
    assert!((c.aabb().max.x - 1.0).abs() < 1e-9 && (d.aabb().max.x - 1.0).abs() < 1e-9);
    assert!((c.signed_volume() - d.signed_volume()).abs() < 1e-9, "{} vs {}", c.signed_volume(), d.signed_volume());
}

#[test]
fn lattice_with_selection_and_bounds() {
    let s = run("p = box(2, 1, 1) | deform(\"lattice\", grid=(2, 2, 2), bounds=((0, -1, -1), (2, 1, 1)), \
                 offsets=[((1, 0, 1), (0, 0, 0.3)), ((1, 1, 1), (0, 0, 0.3))], sel=\"x>0\", subdivs=2)");
    assert_solid(&s, "p");
    let p = s.get_part("p").unwrap();
    // Left of x = 0 nothing moves.
    let left_max = p.verts.iter().filter(|v| v.x < -1e-9).map(|v| v.z).fold(f64::MIN, f64::fmax);
    assert!((left_max - 0.5).abs() < 1e-12, "{left_max}");
    assert!(p.aabb().max.z > 0.6);
}

#[test]
fn simple_deform_limits_origin_lock() {
    let s = run("bent = box(0.4, 0.4, 4) | deform(\"bend\", \"y\", 90, limits=(0.5, 1))\n\
                 twisted = box(1, 0.2, 2) | deform(\"twist\", \"z\", 90, origin=(0, 0, -1))\n\
                 flat = box(1, 1, 2) | deform(\"taper\", \"z\", factor=1, lock=\"x\")\n\
                 top_only = box(1, 1, 2) | deform(\"taper\", \"z\", factor=1, sel=\"z>0\")\n\
                 plain = box(0.4, 0.4, 4) | deform(\"bend\", \"y\", 90)\n\
                 old = box(0.4, 0.4, 4) | deform(\"bend\", along=\"z\", angle=90)\n\
                 flat_bar = box(4, 0.4, 0.4) | subdivide(2) | deform(\"bend\", axis=\"z\", angle=90)\n\
                 up_bar = box(4, 0.4, 0.4) | subdivide(2) | deform(\"bend\", axis=\"y\", along=\"x\", angle=90)");
    for name in ["bent", "twisted", "flat", "top_only", "plain", "old", "flat_bar", "up_bar"] {
        assert_solid(&s, name);
    }
    let bent = s.get_part("bent").unwrap();
    let plain = s.get_part("plain").unwrap();
    assert!((bent.aabb().min.z + 2.0).abs() < 1e-9, "the straight lower half stays");
    assert!(bent.aabb().max.z < plain.aabb().max.z + 1.0 && bent.aabb().max.x > 1.0, "{:?}", bent.aabb());
    // axis= is Blender's rotation axis; along= alone keeps the original meaning (the part's axis).
    let old = s.get_part("old").unwrap();
    assert!((old.signed_volume() - plain.signed_volume()).abs() < 1e-12 && (old.aabb().max.x - plain.aabb().max.x).abs() < 1e-12);
    let flat_bar = s.get_part("flat_bar").unwrap();
    assert!(flat_bar.aabb().max.y > 0.8 && (flat_bar.aabb().size().z - 0.4).abs() < 1e-9, "XY plane: {:?}", flat_bar.aabb());
    let up_bar = s.get_part("up_bar").unwrap();
    assert!(up_bar.aabb().max.z > 0.8 && (up_bar.aabb().size().y - 0.4).abs() < 1e-9, "XZ plane: {:?}", up_bar.aabb());
    let flat = s.get_part("flat").unwrap();
    // Blender's taper: factor 1 over a 2-long part scales the ends by 1 -+ 0.5.
    assert!((flat.aabb().size().x - 1.0).abs() < 1e-9 && (flat.aabb().size().y - 1.5).abs() < 1e-9, "{:?}", flat.aabb());
    let top_only = s.get_part("top_only").unwrap();
    let bottom = top_only.verts.iter().filter(|v| v.z < -0.999).all(|v| v.x.abs() <= 0.5 + 1e-9 && v.y.abs() <= 0.5 + 1e-9);
    assert!(bottom, "unselected bottom keeps its size");
}

#[test]
fn deform_usage_errors() {
    for (src, want) in [
        ("p = box(1,1,1) | deform(\"lattice\", grid=(3,3,3))", "exactly one of"),
        ("p = box(1,1,1) | deform(\"lattice\", grid=(3,3,3), points=[(0,0,0)])", "needs 27 points"),
        ("p = box(1,1,1) | deform(\"lattice\", grid=(2,2,2), offsets=[((2,0,0), (0,0,1))])", "outside the 2x2x2 grid"),
        ("p = box(1,1,1) | deform(\"lattice\", grid=(0,2,2), offsets=[])", "1..=64"),
        ("p = box(1,1,1) | deform(\"lattice\", grid=(2,2,2), offsets=[], interp=\"cubicz\")", "unknown lattice interp"),
        ("p = box(1,1,1) | deform(\"bend\", \"z\", 30, limits=(0.8, 0.2))", "limits"),
        ("p = box(1,1,1) | deform(\"taper\", \"z\", factor=1, lock=\"z\")", "deform axis"),
        ("p = box(1,1,1) | deform(\"twist\", \"z\", 30, grid=(2,2,2))", "grid= does not apply"),
        ("p = box(1,1,1) | deform(\"lattice\", grid=(2,2,2), offsets=[], limits=(0, 1))", "limits= does not apply"),
        ("p = box(1,1,1) | deform(\"curve\", path=[(0,0,0),(0,0,1)], fit=true, sel=\"top\")", "path= and axis= only"),
        ("p = box(1,1,1) | deform(\"curve\", path=[(0,0,0),(0,0,1)], limits=(0, 1))", "limits= does not apply"),
        ("p = box(1,1,1) | deform(\"curve\", path=[(0,0,0),(0,0,1),(0,1,1)], tilt=[0, 10])", "one per path point (3)"),
        ("p = box(1,1,1) | deform(\"curve\", bezier=[(0,0,0),(1,0,0),(2,0,0)])", "3k+1 points"),
        ("p = box(1,1,1) | deform(\"bend\", \"z\", 30, lock=\"w\")", "axis letters"),
        ("p = box(1,1,1) | deform(\"bend\", \"z\", 30, along=\"z\")", "along= must differ"),
        ("p = box(1,1,1) | deform(\"twist\", \"z\", 30, along=\"x\")", "only applies to bend"),
        ("p = box(1,1,1) | deform(\"bend\", \"y\", 30, lock=\"x\")", "lock= does not apply to bend"),
    ] {
        let e = err(src);
        assert!(e.contains(want), "{src}\n-> {e}\n(wanted '{want}')");
    }
}
