//! `scatter`, `scatter_volume`, `points_of`, `inst(align=, rot_random=, scale_random=)`, the
//! sampling functions and part measures (parity backlog N1, N2).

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

fn sc(s: &Scene, k: &str) -> f64 {
    s.get_scalar(k).unwrap_or_else(|| panic!("no scalar {k}"))
}

#[test]
fn scatter_counts_selection_and_determinism() {
    let src = "g = box(4, 4, 0.2)\n\
               _p = scatter(g, 60, seed=3, sel=\"top\")\n\
               n = len(_p)\n\
               zmin = min([pick(pick(_p, i), 2) for i in range(n)])\n\
               zmax = max([pick(pick(_p, i), 2) for i in range(n)])\n\
               sx = sum([pick(pick(_p, i), 0) for i in range(n)])\n\
               _q = scatter(g, 60, seed=4, sel=\"top\")\n\
               sx2 = sum([pick(pick(_q, i), 0) for i in range(n)])\n\
               _r = scatter(g, density=10, sel=\"top\", density_expr=\"ceil(clamp(x, 0, 1))\")\n\
               nr = len(_r)\n\
               xr = min([pick(pick(_r, i), 0) for i in range(nr)])\n\
               _v = scatter_volume(sphere(1, segs=32), 200, seed=2)\n\
               nv = len(_v)\n\
               ball = sphere(1, segs=32)\n\
               rv = min([dist_to(ball, pick(_v, i), signed=true) for i in range(nv)])";
    let a = run(src);
    let b = run(src);
    assert_eq!(sc(&a, "n"), 60.0);
    assert!((sc(&a, "zmin") - 0.1).abs() < 1e-12 && (sc(&a, "zmax") - 0.1).abs() < 1e-12);
    assert_eq!(sc(&a, "sx").to_bits(), sc(&b, "sx").to_bits(), "same seed, same points");
    assert_ne!(sc(&a, "sx"), sc(&a, "sx2"), "another seed, other points");
    assert_eq!(sc(&a, "nr"), 160.0, "density 10 on the 16-unit top face");
    assert!(sc(&a, "xr") > 0.0, "density_expr removed every point at x <= 0");
    assert_eq!(sc(&a, "nv"), 200.0);
    assert!(sc(&a, "rv") < 0.0, "every volume point is inside the ball");
}

#[test]
fn points_of_and_oriented_points_drive_instances() {
    let s = run("b = box(1, 1, 1)\n\
                 nv = len(points_of(b, \"verts\"))\n\
                 ne = len(points_of(b, \"edges\"))\n\
                 nf = len(points_of(b, \"faces\"))\n\
                 nt = len(points_of(b, \"faces\", sel=\"top\"))\n\
                 _rots = scatter(b, 5, seed=1, get=\"rotations\")\n\
                 nrot = len(_rots)\n\
                 ball = sphere(1, segs=24)\n\
                 spike = cone(0.05, 0, 0.2)\n\
                 inst(spike, at=scatter(ball, 40, seed=2, get=\"oriented\"), rot_random=180, scale_random=0.2, seed=5)\n\
                 pin = cyl(0.02, 0.3)\n\
                 inst(pin, at=points_of(b, \"faces\"), align=b)");
    assert_eq!((sc(&s, "nv"), sc(&s, "ne"), sc(&s, "nf"), sc(&s, "nt")), (8.0, 12.0, 6.0, 1.0));
    assert_eq!(sc(&s, "nrot"), 5.0);
    assert_eq!(s.total_instance_count(), 46);
    for k in ["ball", "spike", "pin", "b"] {
        assert!(MeshInvariants::compute(s.get_part(k).unwrap()).is_valid_solid());
    }
}

#[test]
fn sampling_functions_and_measures() {
    let s = run("b = box(2, 1, 0.5)\n\
                 d = raycast(b, (0.3, 0.1, 5), (0, 0, -1), get=\"dist\")\n\
                 hz = pick(raycast(b, (0.3, 0.1, 5), (0, 0, -1), get=\"point\"), 2)\n\
                 nz = pick(pick(raycast(b, (0.3, 0.1, 5), (0, 0, -2)), 2), 2)\n\
                 miss = pick(raycast(b, (5, 0, 5), (0, 0, -1)), 3)\n\
                 pd = proximity(b, (0.2, 2, 0), get=\"dist\")\n\
                 ny = pick(proximity(b, (0.2, 2, 0), get=\"normal\"), 1)\n\
                 dt = dist_to(b, (0, 0, 1.25))\n\
                 ds = dist_to(b, (0, 0, 0.1), signed=true)\n\
                 v = volume(b)\n\
                 a = area(b)\n\
                 cz = pick(centroid(b | move(0, 0, 3)), 2)\n\
                 sx = pick(bbox(b, get=\"size\"), 0)\n\
                 lo = pick(pick(bbox(b), 0), 1)\n\
                 face = sample_surface(b, (0, 0, 3), get=\"face\")\n\
                 e = exp(1)\n\
                 m = min(3, 1, 2) + max([4, 9, 2]) + clamp(5, 0, 2) + pow(2, 3) + floor(2.7) + ceil(2.1) + log(e)");
    assert!((sc(&s, "d") - 4.75).abs() < 1e-12);
    assert!((sc(&s, "hz") - 0.25).abs() < 1e-12);
    assert!((sc(&s, "nz") - 1.0).abs() < 1e-12);
    assert_eq!(sc(&s, "miss"), -1.0);
    assert!((sc(&s, "pd") - 1.5).abs() < 1e-12);
    assert!((sc(&s, "ny") - 1.0).abs() < 1e-12);
    assert!((sc(&s, "dt") - 1.0).abs() < 1e-12);
    assert!((sc(&s, "ds") + 0.15).abs() < 1e-12);
    assert!((sc(&s, "v") - 1.0).abs() < 1e-12);
    assert!((sc(&s, "a") - 7.0).abs() < 1e-12);
    assert!((sc(&s, "cz") - 3.0).abs() < 1e-12);
    assert_eq!((sc(&s, "sx"), sc(&s, "lo")), (2.0, -0.5));
    assert!(sc(&s, "face") >= 0.0);
    assert!((sc(&s, "e") - std::f64::consts::E).abs() < 1e-15);
    assert_eq!(sc(&s, "m"), 1.0 + 9.0 + 2.0 + 8.0 + 2.0 + 3.0 + 1.0);
}

#[test]
fn dist_to_inside_per_vertex_expressions() {
    // Each vertex of the cube moves up by its distance to the plate top (z = 0): the bottom
    // (at 1) goes to 2, the top (at 2) to 4.
    let s = run("plate = box(10, 10, 0.2, at=(0, 0, -0.1))\n\
                 c = box(1, 1, 1, at=(0, 0, 1.5)) | set_position(offset=\"(0, 0, dist_to(plate))\")\n\
                 blob = sphere(1, segs=24, at=(0, 0, 1.3)) | displace(1, expr=\"0.2*exp(-dist_to(plate)*4)\")");
    let c = s.get_part("c").unwrap().aabb();
    assert!((c.min.z - 2.0).abs() < 1e-9 && (c.max.z - 4.0).abs() < 1e-9, "{c:?}");
    let blob = s.get_part("blob").unwrap();
    assert!(MeshInvariants::compute(blob).is_valid_solid());
    // The bottom pole (0.3 above the plate) bulges down by 0.2 * exp(-1.2).
    let bb = blob.aabb();
    assert!((bb.min.z - (0.3 - 0.2 * (-1.2f64).fexp())).abs() < 1e-6, "{bb:?}");
}

#[test]
fn usage_errors() {
    assert!(err("g = box(1,1,1)\np = scatter(g, 5, density=3)").contains("number of points"));
    assert!(err("g = box(1,1,1)\np = scatter(g, 5, mode=\"random\", min_dist=0.1)").contains("poisson"));
    assert!(err("g = box(1,1,1)\np = scatter(g, 5, get=\"colour\")").contains("get="));
    assert!(err("g = box(1,1,1)\np = scatter(g, 5, sel=\"tag:nothing\")").contains("selects no faces"));
    assert!(err("g = plane(1, 1)\np = scatter_volume(g, 5)").contains("closed solid"));
    assert!(err("g = box(1,1,1)\np = scatter_volume(g, 5, mode=\"grid\")").contains("spacing"));
    assert!(err("g = box(1,1,1)\ninst(g, at=[(0,0,0)], align=\"normal\")").contains("oriented points"));
    assert!(err("g = box(1,1,1)\nd = dist_to(g)").contains("needs a point"));
    assert!(err("v = volume(3)").contains("needs a part"));
    assert!(err("v = log(0)").contains("> 0"));
}
