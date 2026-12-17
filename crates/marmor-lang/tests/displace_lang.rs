//! `displace(...)`, `displace(expr=...)` and `set_position(...)` in scripts (D2, N2).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, Texture};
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

#[test]
fn terrain_from_a_grid() {
    let s = run("land = grid(4, 4, nx=24) | displace(0.5, \"marmor_clouds\", scale=0.8, direction=\"z\", octaves=5, seed=3)");
    let g = marmor_core::surface::make_grid(4.0, 4.0, 24, 24, 1).unwrap();
    let land = s.get_part("land").unwrap();
    assert!(land.surface);
    let t = Texture::Clouds { octaves: 5, roughness: 0.5 };
    for (p, q) in g.verts.iter().zip(&land.verts) {
        let want = 0.5 * (t.sample(*p * 0.8, nz::seed_bits(3.0)) - 0.5);
        // Blender computes the offset in float.
        assert!((q.z - want).abs() < 1e-6, "at {p:?}: {} vs {want}", q.z);
    }
    let zs = land.aabb().size().z;
    assert!(zs > 0.05, "flat terrain: {zs}");
}

#[test]
fn rock_from_a_sphere_keeps_strict_invariants() {
    let s = run("rock = icosphere(1, subdivs=3) | displace(0.25, texture=\"marmor_voronoi\", scale=2, feature=\"f1\")\n\
                 dented = box(1, 1, 1) | displace(0.05, \"marmor_noise\", scale=4, subdivs=3, sel=\"top\", falloff=0.3)");
    for name in ["rock", "dented"] {
        let m = s.get_part(name).unwrap();
        let inv = MeshInvariants::compute(m);
        assert!(inv.watertight && inv.boundary_edges == 0 && inv.non_manifold_edges == 0, "{name}: {inv:?}");
    }
    // The selection kept the bottom flat.
    let d = s.get_part("dented").unwrap();
    assert!(d.verts.iter().filter(|p| p.z < -0.49).all(|p| (p.z + 0.5).abs() < 1e-12));
}

#[test]
fn per_vertex_expressions() {
    let s = run("k = 3\n\
                 def bump(a, b) = 0.1 * sin(k * a) * cos(k * b)\n\
                 wavy = grid(2, 2, nx=12) | displace(expr=\"bump(x, y)\", direction=\"z\")\n\
                 shifted = grid(2, 2, nx=4) | set_position(\"(x, y, 0.05 * index)\")\n\
                 lifted = grid(2, 2, nx=4) | set_position(offset=\"(0, 0, x * x)\", sel=\"x>0\")\n\
                 puffed = box(1, 1, 1) | subdivide(2) | displace(0.1, expr=\"1 + 0 * nx\")\n\
                 n = noise(0.1, 0.2, 0.3)");
    let g = marmor_core::surface::make_grid(2.0, 2.0, 12, 12, 1).unwrap();
    let w = s.get_part("wavy").unwrap();
    for (p, q) in g.verts.iter().zip(&w.verts) {
        let want = 0.1 * (3.0 * p.x).fsin() * (3.0 * p.y).fcos();
        assert!((q.z - want).abs() < 1e-6);
    }
    let sh = s.get_part("shifted").unwrap();
    for (i, q) in sh.verts.iter().enumerate() {
        assert!((q.z - 0.05 * i as f64).abs() < 1e-12);
    }
    let g4 = marmor_core::surface::make_grid(2.0, 2.0, 4, 4, 1).unwrap();
    let li = s.get_part("lifted").unwrap();
    for (p, q) in g4.verts.iter().zip(&li.verts) {
        let want = if p.x > 0.0 { p.x * p.x } else { 0.0 };
        assert!((q.z - want).abs() < 1e-12);
    }
    // Uniform push along normals grows the cube.
    let pf = s.get_part("puffed").unwrap();
    assert!(pf.signed_volume() > 1.3);
    // Vertex variables do not leak into the script.
    let mut s2 = Scene::new();
    let e = eval_script(&mut s2, Dialect::Pipe, "g = grid(1, 1, nx=2) | displace(expr=\"nx\")\nq = nx + 1").unwrap_err();
    assert!(e.contains("unknown identifier 'nx'"), "{e}");
    let _ = Vec3::ZERO;
}

#[test]
fn script_variables_shadowed_and_restored() {
    let s = run("x = 7\n\
                 g = grid(1, 1, nx=2) | displace(expr=\"x\", direction=\"z\", strength=1)\n\
                 y2 = x");
    assert_eq!(s.get_scalar("y2"), Some(7.0));
}

#[test]
fn displace_errors() {
    assert!(err("a = box(1,1,1) | displace(0.1, \"plasma\")").contains("unknown texture"));
    assert!(err("a = box(1,1,1) | displace(0.1, expr=\"x\", texture=\"noise\")").contains("not both"));
    assert!(err("a = box(1,1,1) | displace(0.1, expr=\"x +\")").contains("expr"));
    assert!(err("a = box(1,1,1) | displace(0.1, expr=\"(x, y)\")").contains("must give a number"));
    assert!(err("a = box(1,1,1) | set_position(\"x\")").contains("must give a point"));
    assert!(err("a = box(1,1,1) | displace(0.1, falloff=0.2)").contains("needs a selection"));
    assert!(err("a = box(1,1,1) | displace(0.1, feature=\"f2\")").contains("voronoi"));
    assert!(err("a = box(1,1,1) | displace(0.1, expr=\"x\", scale=2)").contains("texture setting"));
    assert!(err("a = box(1,1,1) | displace(50, \"random\", subdivs=2)").contains("displace"));
    assert!(err("a = box(1,1,1) | displace(0.1, bogus=1)").contains("unknown keyword argument 'bogus'"));
    // Blender's texture names mean Blender's textures; Marmor's old ones are marmor_*.
    assert!(err("a = box(1,1,1) | displace(0.1, \"noise\")").contains("marmor_noise"));
    assert!(err("a = box(1,1,1) | displace(0.1, \"clouds\", scale=2)").contains("noise_scale"));
    assert!(err("a = box(1,1,1) | displace(0.1, \"marmor_clouds\", noise_scale=2)").contains("Marmor texture"));
    assert!(err("a = box(1,1,1) | displace(0.1, \"wood\", octaves=2)").contains("musgrave"));
    assert!(err("a = box(1,1,1) | wave(noise_scale=2)").contains("texture="));
    assert!(err("a = box(1,1,1) | set_position()").contains("missing expression"));
}

#[test]
fn functional_form() {
    let s = run("a = displace(grid(1, 1, nx=4), 0.2, \"marmor_noise\", direction=\"z\")\nb = set_position(grid(1, 1, nx=2), offset=\"(0, 0, 1)\")");
    assert!(s.get_part("a").unwrap().surface);
    assert!(s.get_part("b").unwrap().verts.iter().all(|p| (p.z - 1.0).abs() < 1e-12));
}

#[test]
fn rgb_xyz_without_a_colour() {
    // An expression is one value: it moves every vertex equally along X, Y and Z.
    let s = run("b = box(1, 1, 1)\nd = b | displace(0.2, expr=\"0.5 + x\", direction=\"rgb_xyz\")");
    let (b, d) = (s.get_part("b").unwrap(), s.get_part("d").unwrap());
    for (p, q) in b.verts.iter().zip(&d.verts) {
        let k = 0.2 * (0.5 + p.x); // midlevel is 0 with expr=
        assert!((*q - *p - Vec3::new(k, k, k)).len() < 1e-6, "{p:?} -> {q:?}");
    }
    // Blender's Displace moves nothing in RGB to XYZ without a texture.
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, "b = box(1, 1, 1)\nd = b | displace(0.3, direction=\"rgb_xyz\")").unwrap();
    assert!(obs.text.contains("moves nothing"), "{}", obs.text);
    assert_eq!(s.get_part("b").unwrap().verts, s.get_part("d").unwrap().verts);
}