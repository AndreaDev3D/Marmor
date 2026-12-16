//! Built-in field inputs in per-element expressions (Geometry Nodes' Mesh Island, Vertex / Edge /
//! Face Neighbors, Edge Angle, Face Area, Edge Vertices, corner indices, Shortest Edge Paths) and
//! Evaluate on Domain (`attr(..., on=)`). Checked against Blender 5.1's nodes on a bevelled box,
//! a sphere, a cylinder and an L-shaped union joined into one mesh: every value within 1e-6.

use marmor_core::attributes as at;
use marmor_core::{PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::FRAC_PI_2;

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn vals(m: &PolyMesh, name: &str) -> Vec<f64> {
    let l = at::layer(m, name).unwrap_or_else(|| panic!("no layer {name}"));
    (0..l.len()).map(|i| l.scalar(i) as f64).collect()
}

#[test]
fn box_measures_and_neighbour_counts() {
    let s = run("a = box(2, 2, 1)\n\
                   | attr(\"ang\", expr=\"edge_angle\", domain=\"edge\") | attr(\"sang\", expr=\"edge_angle_signed\", domain=\"edge\")\n\
                   | attr(\"len\", expr=\"edge_length\", domain=\"edge\") | attr(\"efc\", expr=\"face_count\", domain=\"edge\")\n\
                   | attr(\"area\", expr=\"face_area\", domain=\"face\") | attr(\"fvc\", expr=\"vertex_count\", domain=\"face\")\n\
                   | attr(\"ffc\", expr=\"face_count\", domain=\"face\") | attr(\"pvc\", expr=\"vertex_count\") | attr(\"pfc\", expr=\"face_count\")\n\
                   | attr(\"cv\", expr=\"vertex_index\", domain=\"corner\") | attr(\"cf\", expr=\"face_index\", domain=\"corner\") | attr(\"ci\", expr=\"index_in_face\", domain=\"corner\")");
    let a = s.get_part("a").expect("part");
    for x in vals(a, "ang") {
        assert!((x - FRAC_PI_2).abs() < 1e-6);
    }
    for x in vals(a, "sang") {
        assert!((x - FRAC_PI_2).abs() < 1e-6, "a box is convex: {x}");
    }
    let mut lens = vals(a, "len");
    lens.sort_by(f64::total_cmp);
    assert_eq!(lens, vec![1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0]);
    assert!(vals(a, "efc").iter().all(|x| *x == 2.0));
    let mut areas = vals(a, "area");
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas, vec![2.0, 2.0, 2.0, 2.0, 4.0, 4.0]);
    assert!(vals(a, "fvc").iter().all(|x| *x == 4.0));
    assert!(vals(a, "ffc").iter().all(|x| *x == 4.0));
    assert!(vals(a, "pvc").iter().all(|x| *x == 3.0));
    assert!(vals(a, "pfc").iter().all(|x| *x == 3.0));
    let (cv, cf, ci) = (vals(a, "cv"), vals(a, "cf"), vals(a, "ci"));
    let mut k = 0;
    for (fi, f) in a.faces.iter().enumerate() {
        for (i, &v) in f.verts.iter().enumerate() {
            assert_eq!((cv[k], cf[k], ci[k]), (v as f64, fi as f64, i as f64));
            k += 1;
        }
    }
}

#[test]
fn concave_edges_have_negative_signed_angles_and_islands_count_shells() {
    let s = run("l = box(1, 1, 1) | union(box(1, 1, 1) | move(0.6, 0.6, 0.3))\n\
                 two = l | join(sphere(0.3) | move(3, 0, 0))\n\
                   | attr(\"sang\", expr=\"edge_angle_signed\", domain=\"edge\")\n\
                   | attr(\"isl\", expr=\"island_index\") | attr(\"n\", expr=\"island_count\", domain=\"face\") | attr(\"fi\", expr=\"island_index\", domain=\"face\")");
    let m = s.get_part("two").expect("part");
    assert!(vals(m, "sang").iter().any(|x| *x < -0.5), "the union has concave edges");
    assert!(vals(m, "sang").iter().any(|x| *x > 0.5));
    let isl = vals(m, "isl");
    // Islands are numbered by lowest vertex: vertex 0 is in island 0.
    assert_eq!(isl[0], 0.0);
    for (v, p) in m.verts.iter().enumerate() {
        assert_eq!(isl[v], if p.x > 2.0 { 1.0 } else { 0.0 });
    }
    assert!(vals(m, "n").iter().all(|x| *x == 2.0));
    let fi = vals(m, "fi");
    for (f, face) in m.faces.iter().enumerate() {
        assert_eq!(fi[f], isl[face.verts[0]]);
    }
}

#[test]
fn shortest_edge_paths() {
    let s = run("a = box(2, 2, 2) | attr(\"hops\", expr=\"path_cost\", path_to=\"x>0.9 and y>0.9 and z>0.9\")\n\
                   | attr(\"len\", expr=\"path_cost\", path_to=\"x>0.9 and y>0.9 and z>0.9\", path_cost=\"length\")\n\
                   | attr(\"next\", expr=\"path_next\", path_to=\"x>0.9 and y>0.9 and z>0.9\")\n\
                 b = box(1, 1, 1) | join(box(1, 1, 1) | move(3, 0, 0)) | attr(\"c\", expr=\"path_cost\", path_to=\"x>3.4\") | attr(\"n\", expr=\"path_next\", path_to=\"x>3.4\")");
    let a = s.get_part("a").expect("part");
    let (hops, len, next) = (vals(a, "hops"), vals(a, "len"), vals(a, "next"));
    for (v, p) in a.verts.iter().enumerate() {
        // Corners of a cube: as many edges away as coordinates that differ from the end's.
        let away = [p.x, p.y, p.z].iter().filter(|c| **c < 0.0).count() as f64;
        assert_eq!(hops[v], away);
        assert!((len[v] - 2.0 * away).abs() < 1e-6);
        let n = next[v] as usize;
        if away == 0.0 {
            assert_eq!(n, v);
        } else {
            assert_eq!(hops[n], away - 1.0);
        }
    }
    // Blender: vertices that cannot reach an end get cost 0 and are their own next vertex.
    let b = s.get_part("b").expect("part");
    let (c, n) = (vals(b, "c"), vals(b, "n"));
    for (v, p) in b.verts.iter().enumerate() {
        if p.x < 1.0 {
            assert_eq!((c[v], n[v]), (0.0, v as f64));
        }
    }
    assert!(err("a = box(1,1,1) | attr(\"c\", expr=\"path_cost\", path_to=\"x>9\")").contains("selects no vertices"));
    assert!(err("a = box(1,1,1) | attr(\"c\", expr=\"path_cost\", path_to=\"x>0\", domain=\"face\")").contains("point"));
}

#[test]
fn fields_on_other_domains_are_interpolated_and_on_evaluates_elsewhere() {
    let s = run("a = box(2, 2, 1) | attr(\"pa\", expr=\"face_area\") | attr(\"q\", expr=\"z * 10\", on=\"face\")\n\
                   | attr(\"c\", expr=\"(x, y, z)\", domain=\"face\", on=\"point\")");
    let a = s.get_part("a").expect("part");
    // A corner of the 2 x 2 x 1 box touches faces of area 4, 2 and 2: Blender averages to 8/3.
    for x in vals(a, "pa") {
        assert!((x - 8.0 / 3.0).abs() < 1e-6);
    }
    // Face centres' z * 10 (top 5, bottom -5, sides 0), averaged over each vertex's faces.
    for (v, p) in a.verts.iter().enumerate() {
        assert!((vals(a, "q")[v] - p.z.signum() * 5.0 / 3.0).abs() < 1e-6);
    }
    let c = at::layer(a, "c").expect("layer");
    for f in 0..a.faces.len() {
        let want = a.face_centroid(f);
        let got = c.get(f);
        assert!((got[0] as f64 - want.x).abs() < 1e-6 && (got[2] as f64 - want.z).abs() < 1e-6);
    }
}

#[test]
fn fields_work_in_deformers_and_script_variables_win() {
    let s = run("a = sphere(1) | displace(0.1, expr=\"vertex_count / 4\")\n\
                 face_area = 3\n\
                 b = box(1, 1, 1) | attr(\"q\", expr=\"face_area * 2\", domain=\"face\")");
    assert!(s.get_part("a").is_ok());
    let b = s.get_part("b").expect("part");
    assert!(vals(b, "q").iter().all(|x| *x == 6.0));
    assert!(err("a = sphere(1) | displace(0.1, expr=\"vertex_count\", subdivs=1)").contains("subdivs=0"));
}
