//! Imports keep the file's vertex order (vertex k of the mesh = the k-th `v` line a face uses),
//! weld by default and keep every point with `weld=false` (OBJ, GLB); STL always welds.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

/// A unit cube whose faces name the vertices out of file order.
const CUBE: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n\
f 5 6 7 8\nf 1 4 3 2\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";

fn scene_with(assets: &[(&str, &[u8])]) -> Scene {
    let mut s = Scene::new();
    for (name, bytes) in assets {
        s.insert_asset(*name, bytes.to_vec());
    }
    s
}

/// Evaluates `src`; an open part (`weld=false` on a file with repeated points) is reported, not refused.
fn eval(s: &mut Scene, src: &str) -> Result<(), String> {
    eval_script(s, Dialect::Pipe, src).map(|_| ())
}

fn file_points(obj: &str) -> Vec<[f64; 3]> {
    obj.lines()
        .filter_map(|l| l.strip_prefix("v "))
        .map(|r| {
            let c: Vec<f64> = r.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            [c[0], c[1], c[2]]
        })
        .collect()
}

fn points(s: &Scene, part: &str) -> Vec<[f64; 3]> {
    s.get_part(part).expect("part").verts.iter().map(|v| [v.x, v.y, v.z]).collect()
}

#[test]
fn obj_vertices_keep_the_file_order() {
    let mut s = scene_with(&[("cube.obj", CUBE.as_bytes())]);
    eval(&mut s, "a = load(\"cube.obj\")").unwrap();
    assert_eq!(points(&s, "a"), file_points(CUBE));
}

#[test]
fn obj_round_trip_keeps_the_indices() {
    let mut s = Scene::new();
    eval(&mut s, "a = sphere(1, segs=12) | bevel(\"all\", 0.05, angle=0)").unwrap();
    let a = s.get_part("a").unwrap();
    let bytes = marmor_core::export::write_obj_bytes(a).unwrap();
    let back = marmor_core::import::read_obj_bytes(&bytes).unwrap();
    assert_eq!(back.verts.len(), a.verts.len());
    for (p, q) in a.verts.iter().zip(&back.verts) {
        assert!((*p - *q).len() < 1e-5, "{p:?} vs {q:?}");
    }
    let fa: Vec<Vec<usize>> = a.faces.iter().map(|f| f.verts.to_vec()).collect();
    let fb: Vec<Vec<usize>> = back.faces.iter().map(|f| f.verts.to_vec()).collect();
    assert_eq!(fa, fb);
}

#[test]
fn two_files_of_one_topology_make_a_shape_key() {
    // The second file: the same faces, the top raised by 0.5.
    let moved: String = CUBE
        .lines()
        .map(|l| match l.strip_prefix("v ") {
            Some(r) => {
                let c: Vec<f64> = r.split_whitespace().map(|x| x.parse().unwrap()).collect();
                format!("v {} {} {}\n", c[0], c[1], if c[2] > 0.5 { 1.5 } else { c[2] })
            }
            None => format!("{l}\n"),
        })
        .collect();
    let mut s = scene_with(&[("a.obj", CUBE.as_bytes()), ("b.obj", moved.as_bytes())]);
    eval(&mut s, "b = load(\"b.obj\")\na = load(\"a.obj\") | shape_key(\"up\", from=b) | shape_mix(\"up\", 1)").unwrap();
    assert_eq!(points(&s, "a"), file_points(&moved));
}

#[test]
fn a_duplicated_point_still_imports_closed_and_weld_false_keeps_it() {
    // Vertex 1 written twice (line 9); the bottom face uses the copy.
    let dup = CUBE.replace("f 1 4 3 2", "f 9 4 3 2").replacen("v 0 1 1\n", "v 0 1 1\nv 0 0 0\n", 1);
    let mut s = scene_with(&[("dup.obj", dup.as_bytes())]);
    eval(&mut s, "a = load(\"dup.obj\")\nb = load(\"dup.obj\", weld=false)").unwrap();
    let a = s.get_part("a").unwrap();
    assert_eq!(a.verts.len(), 8);
    let inv = marmor_core::invariants::MeshInvariants::compute(a);
    assert!(inv.watertight && inv.boundary_edges == 0, "{inv:?}");
    let b = s.get_part("b").unwrap();
    assert_eq!(b.verts.len(), 9, "weld=false keeps the copy");
    assert!(marmor_core::invariants::MeshInvariants::compute(b).boundary_edges > 0);
}

#[test]
fn weld_distance_and_stl() {
    // A point 0.001 off its twin: apart at the default weld, joined at weld=0.01.
    let near = CUBE.replace("f 1 4 3 2", "f 9 4 3 2").replacen("v 0 1 1\n", "v 0 1 1\nv 0.001 0 0\n", 1);
    let mut s = scene_with(&[("near.obj", near.as_bytes())]);
    eval(&mut s, "a = load(\"near.obj\", weld=0.01)").unwrap();
    assert_eq!(s.get_part("a").unwrap().verts.len(), 8);
    let mut s = scene_with(&[("near.obj", near.as_bytes())]);
    eval(&mut s, "a = load(\"near.obj\")").unwrap();
    assert_eq!(s.get_part("a").unwrap().verts.len(), 9);
    // STL stores every triangle's corners apart: always welded.
    let mut s = Scene::new();
    eval(&mut s, "a = box(1, 1, 1)").unwrap();
    let stl = marmor_core::export::write_stl_binary_bytes(s.get_part("a").unwrap()).unwrap();
    let mut s = scene_with(&[("a.stl", &stl)]);
    let e = eval(&mut s, "a = load(\"a.stl\", weld=false)").unwrap_err();
    assert!(e.contains("always welded"), "{e}");
}
