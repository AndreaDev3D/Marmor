//! Defaults that follow Blender 5.1: each op without arguments against the same op with
//! Blender's values spelled out, and against Blender's own result where Blender is deterministic
//! (counts from Blender 5.1 on the same input, recorded 2026-12-12).

use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    (s, o.text)
}

fn same(s: &Scene, a: &str, b: &str) {
    let (x, y) = (s.get_part(a).expect("a"), s.get_part(b).expect("b"));
    assert_eq!(x.verts, y.verts, "{a} = {b}");
    assert_eq!(x.faces.len(), y.faces.len(), "{a} = {b}");
}

fn irregular(m: &marmor_core::PolyMesh) -> usize {
    let adj = m.build_adjacency();
    let mut val = vec![0usize; m.verts.len()];
    for e in adj.edge_faces.keys() {
        val[e.0] += 1;
        val[e.1] += 1;
    }
    val.iter().filter(|&&k| k != 0 && k != 4).count()
}

#[test]
fn quad_remesh_defaults_are_quadriflows() {
    let (s, _) = run("a = box(2,2,2) | remesh(mode=\"quad\")\n\
                      b = box(2,2,2) | remesh(mode=\"quad\", faces=4000, preserve_sharp=false, preserve_boundary=false, seed=0, smooth_normals=false)");
    same(&s, "a", "b");
    // Blender 5.1 QuadriFlow with no arguments on a 2-unit cube: 4,003 faces, 8 irregular.
    let a = s.get_part("a").expect("a");
    assert!(MeshInvariants::compute(a).is_valid_solid());
    assert!(a.faces.len().abs_diff(4003) <= 200, "{} faces", a.faces.len());
    assert!(irregular(a) <= 16, "{} irregular", irregular(a));
}

#[test]
fn quad_remesh_keeps_an_open_outline_without_preserve_boundary() {
    // Blender keeps a 2 x 2 grid's outline with Preserve Mesh Boundary off.
    let (s, _) = run("g = grid(2, 2, 12, 12) | remesh(mode=\"quad\", faces=400)");
    let g = s.get_part("g").expect("g");
    let size = g.aabb().size();
    assert!((size.x - 2.0).abs() < 1e-6 && (size.y - 2.0).abs() < 1e-6, "{size:?}");
}

#[test]
fn voxel_remesh_default_is_blenders_voxel_size() {
    let (s, text) = run("a = box(2,2,2) | remesh()\n\
                         b = box(2,2,2) | remesh(voxel_size=0.1)\n\
                         c = box(2,2,2) | remesh(voxel_size=\"auto\")\n\
                         d = box(2,2,2) | remesh(voxel_size=0)");
    same(&s, "a", "b");
    same(&s, "c", "d");
    // 20 voxels along each side: 2,400 faces (Blender's OpenVDB remesh gives 2,646).
    assert_eq!(s.get_part("a").expect("a").faces.len(), 2400);
    assert!(text.contains("voxel 0.1000 (Blender's default), 20.0 voxels across"), "{text}");
}

#[test]
fn voxel_remesh_falls_back_where_blenders_size_erases_the_part() {
    let (s, text) = run("a = box(0.1,1,1) | remesh()\nb = box(0.1,1,1) | remesh(voxel_size=\"auto\")");
    same(&s, "a", "b");
    assert!(text.contains("automatic: Blender's default 0.1 would leave"), "{text}");
    assert!(text.contains("the result is coarse; pass voxel_size=\"auto\""), "{text}");
}

#[test]
fn to_mesh_defaults_are_blenders_sdf_grid() {
    let (s, text) = run("a = sdf(sphere(1, segs=64)) | to_mesh()\n\
                         b = sdf(sphere(1, segs=64)) | to_mesh(voxel=0.3, threshold=0.1, adaptivity=0)\n\
                         c = sdf(sphere(1, segs=64)) | to_mesh(voxel=\"auto\", threshold=0)\n\
                         d = sdf(sphere(1, segs=64)) | to_mesh(voxel=0, threshold=0)");
    same(&s, "a", "b");
    same(&s, "c", "d");
    // Blender: Mesh to SDF Grid + Grid to Mesh, no arguments, on a radius-1 sphere: 270 faces,
    // 2.112 across (the 0.1 threshold grows it).
    let a = s.get_part("a").expect("a");
    let w = a.aabb().size().x;
    assert!((w - 2.112).abs() < 0.08, "{w}");
    assert!(a.faces.len().abs_diff(270) <= 60, "{} faces", a.faces.len());
    assert!(text.contains("voxel 0.3000 (Blender's default)"), "{text}");
    assert!(text.contains("the result is coarse; pass voxel=\"auto\""), "{text}");
    assert!(text.contains("threshold 0.1"), "{text}");
}

#[test]
fn to_mesh_falls_back_where_blenders_voxel_erases_the_shape() {
    let (s, text) = run("a = sdf(sphere(0.2)) | to_mesh(threshold=0)\nb = sdf(sphere(0.2)) | to_mesh(voxel=\"auto\", threshold=0)");
    same(&s, "a", "b");
    assert!(text.contains("automatic: Blender's default 0.3 would leave"), "{text}");
}

#[test]
fn scatter_defaults_are_blenders_distribution() {
    // Density 10 per unit area on a 2-unit cube (area 24): 240 points.
    let (s, _) = run("n = len(scatter(box(2,2,2)))\n\
                      m = len(scatter(box(2,2,2), density=10, seed=0, mode=\"random\"))\n\
                      p = len(scatter(box(2,2,2), mode=\"poisson\"))\n\
                      v = len(scatter_volume(box(2,2,2)))\n\
                      g = len(scatter_volume(box(2,2,2), mode=\"grid\"))");
    let get = |k: &str| s.get_scalar(k).unwrap_or_else(|| panic!("{k}"));
    assert_eq!(get("n"), 240.0);
    assert_eq!(get("m"), 240.0);
    // Distance Min 0: the Poisson disk keeps every point.
    assert_eq!(get("p"), 240.0);
    // Distribute Points in Volume: density 1 (volume 8), and the grid at spacing 0.3 (Blender's
    // 343 points on this cube).
    assert_eq!(get("v"), 8.0);
    assert_eq!(get("g"), 343.0);
}

#[test]
fn scale_elements_defaults_change_nothing() {
    let (s, _) = run("a = box(2,2,2) | scale_elements()\nb = box(2,2,2)");
    same(&s, "a", "b");
}
