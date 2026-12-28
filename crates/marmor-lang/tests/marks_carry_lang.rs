//! Seams, sharp marks, extra UV maps, custom normals and face strengths carried through
//! topology-changing operations by the attribute carry (marmor_core::marks_layers).

use marmor_core::fmath::Fmath;
use marmor_core::marks::{self, EdgeMark};
use marmor_core::math::Vec3;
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

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn angle_deg(a: Vec3, b: Vec3) -> f64 {
    (a.normalized().dot(b.normalized())).clamp(-1.0, 1.0).facos().to_degrees()
}

#[test]
fn seams_and_sharp_marks_follow_subsurf_and_subdivide() {
    let (s, text) = run(
        "b = box(2, 2, 2) | seam(\"top_rim\") | mark_sharp(\"bottom_rim\")\n\
         s = b | subsurf(2)\n\
         d = b | subdivide(2)\n",
    );
    assert!(!text.contains("dropped"), "{text}");
    for name in ["s", "d"] {
        let m = part(&s, name);
        let seams = marks::edge_marks(m, EdgeMark::Seam);
        let sharp = marks::edge_marks(m, EdgeMark::Sharp);
        // 4 rim edges, each split in 4 by two levels.
        assert_eq!(seams.len(), 16, "{name} seams");
        assert_eq!(sharp.len(), 16, "{name} sharp");
        // Each set is one closed loop of 16 edges around the top (seams) or bottom (sharp).
        for (set, up) in [(&seams, true), (&sharp, false)] {
            let mut deg = std::collections::HashMap::new();
            for &(a, b) in set.iter() {
                *deg.entry(a).or_insert(0) += 1;
                *deg.entry(b).or_insert(0) += 1;
                for v in [a, b] {
                    let z = m.verts[v].z;
                    assert!(if up { z > 0.3 } else { z < -0.3 }, "{name}: mark at z {z}");
                }
            }
            assert_eq!(deg.len(), 16, "{name}: loop vertices");
            assert!(deg.values().all(|&d| d == 2), "{name}: one closed loop");
        }
    }
    // Plain subdivide keeps positions: the marked edges lie exactly on the old rim.
    let d = part(&s, "d");
    for (a, b) in marks::edge_marks(d, EdgeMark::Seam) {
        assert!((d.verts[a].z - 1.0).abs() < 1e-12 && (d.verts[b].z - 1.0).abs() < 1e-12);
        assert!(d.verts[a].x.abs().fmax(d.verts[a].y.abs()) > 1.0 - 1e-12);
    }
}

#[test]
fn custom_normals_survive_subdivide_bevel_boolean_and_loop_cut() {
    let target = Vec3::new(0.0, 0.0, 5.0);
    let (s, text) = run(
        "b = box(2, 2, 2) | smooth() | point_normals(to=(0, 0, 5))\n\
         s1 = b | subdivide(1)\n\
         s2 = b | bevel(\"vertical\", 0.2, 2)\n\
         s3 = b | cut(cyl(0.3, 3))\n\
         s4 = b | loop_cut(\"vertical\", 2)\n",
    );
    assert!(!text.contains("dropped"), "{text}");
    let b = part(&s, "b");
    let orig = marks::custom_normals_world(b).expect("input has custom normals");
    // Corner normal of the input at a position (first corner found there).
    let at = |p: Vec3, fnorm: Vec3| -> Option<Vec3> {
        for (fi, f) in b.faces.iter().enumerate() {
            if b.face_normal(fi).normalized().dot(fnorm) < 0.999 {
                continue;
            }
            for (ci, &v) in f.verts.iter().enumerate() {
                if (b.verts[v] - p).len() < 1e-9 {
                    return Some(orig[fi][ci]);
                }
            }
        }
        None
    };
    for name in ["s1", "s2", "s3", "s4"] {
        let m = part(&s, name);
        let cn = marks::custom_normals_world(m).unwrap_or_else(|| panic!("{name}: custom normals dropped"));
        let mut exact = 0;
        let mut worst = 0.0f64;
        for (fi, f) in m.faces.iter().enumerate() {
            let fnorm = m.face_normal(fi).normalized();
            for (ci, &v) in f.verts.iter().enumerate() {
                let p = m.verts[v];
                let n = cn[fi][ci];
                assert!((n.len() - 1.0).abs() < 1e-6, "{name}: unit normals");
                if let Some(o) = at(p, fnorm) {
                    // A corner that stayed at an old corner keeps its normal.
                    assert!(angle_deg(n, o) < 1e-3, "{name}: kept corner turned by {}", angle_deg(n, o));
                    exact += 1;
                } else if !(name == "s3" && fnorm.z.abs() < 0.5 && (p.x * p.x + p.y * p.y).sqrt() < 0.31) {
                    // (The hole wall comes from the cutter, which has no custom normals.)
                    // Interpolated inside the old face: close to the pointed direction.
                    worst = worst.fmax(angle_deg(n, target - p));
                }
            }
        }
        // (The bevel of every vertical edge moves every old corner.)
        assert!(exact >= 8 || name == "s2", "{name}: {exact} kept corners");
        assert!(worst < 12.0, "{name}: interpolated normals off by {worst} deg");
    }
}

#[test]
fn inactive_uv_maps_and_face_strengths_survive_topology_changes() {
    let (s, text) = run(
        "b = box(2, 2, 2) | seam(\"top_rim\") | unwrap() | uv_map(\"second\") | uv_project(\"cube\") | face_strength(\"top\", \"strong\")\n\
         c = b | loop_cut(\"vertical\", 2)\n\
         d = b | cut(cyl(0.3, 3))\n\
         e = b | subsurf(1)\n",
    );
    assert!(!text.contains("dropped"), "{text}");
    let b = part(&s, "b");
    assert_eq!(b.marks.uv_maps.len(), 2);
    let first = &b.marks.uv_maps[0];
    assert!(!first.uvs.is_empty(), "the first map is inactive and stored");
    for name in ["c", "d", "e"] {
        let m = part(&s, name);
        assert_eq!(m.marks.uv_maps.len(), 2, "{name}: both maps");
        assert_eq!(m.marks.active_uv, 1);
        let inact = &m.marks.uv_maps[0];
        assert_eq!(inact.name, first.name);
        assert_eq!(inact.uvs.len(), m.faces.len(), "{name}: inactive map per face");
        // Corners at an old corner of the same face plane keep that corner's UV.
        let mut kept = 0;
        for (fi, f) in m.faces.iter().enumerate() {
            let fnorm = m.face_normal(fi).normalized();
            for (ci, &v) in f.verts.iter().enumerate() {
                let p = m.verts[v];
                for (gi, g) in b.faces.iter().enumerate() {
                    if b.face_normal(gi).normalized().dot(fnorm) < 0.999 {
                        continue;
                    }
                    if let Some(cj) = g.verts.iter().position(|&w| (b.verts[w] - p).len() < 1e-9) {
                        let (a, o) = (inact.uvs[fi][ci], first.uvs[gi][cj]);
                        assert!((a[0] - o[0]).abs() < 1e-6 && (a[1] - o[1]).abs() < 1e-6, "{name}: uv {a:?} vs {o:?}");
                        kept += 1;
                    }
                }
            }
        }
        if name != "e" {
            assert!(kept >= 20, "{name}: {kept} kept corners");
        }
        // Face strengths: faces of the old top stay strong, the others medium.
        let st = &m.marks.face_strength;
        assert_eq!(st.len(), m.faces.len(), "{name}: strengths per face");
        for (fi, &x) in st.iter().enumerate() {
            let top = m.face_normal(fi).normalized().z > 0.99 && m.face_centroid(fi).z > 0.99;
            if top {
                assert_eq!(x, 3, "{name}: top face strength");
            } else if m.face_normal(fi).normalized().z < 0.5 {
                assert_eq!(x, 2, "{name}: side face strength");
            }
        }
    }
}

#[test]
fn mirrored_copies_turn_their_custom_normals() {
    let (s, _) = run("m = box(2, 2, 2) | move(1.5, 0, 0) | smooth() | point_normals(to=(3, 0, 5)) | mirror(x, union=false)\n");
    let m = part(&s, "m");
    let cn = marks::custom_normals_world(m).expect("custom normals kept");
    let mut checked = 0;
    for (fi, f) in m.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = m.verts[v];
            let want = if p.x > 0.0 { Vec3::new(3.0, 0.0, 5.0) - p } else { Vec3::new(-3.0, 0.0, 5.0) - p };
            // Within Blender's 16-bit custom normal encoding.
            assert!(angle_deg(cn[fi][ci], want) < 0.05, "corner at {p:?}: {:?}", cn[fi][ci]);
            checked += 1;
        }
    }
    assert_eq!(checked, 48);
}

/// Stored normals of each corner by its place, to compare a part with its mirror image.
fn normals_at(m: &PolyMesh) -> Vec<(Vec3, Vec3, Vec3)> {
    let cn = marks::custom_normals_world(m).expect("custom normals kept");
    let corners = |(fi, f): (usize, &marmor_core::mesh::Face)| {
        let n = m.face_normal(fi).normalized();
        f.verts.iter().zip(&cn[fi]).map(|(&v, w)| (m.verts[v], *w, n)).collect::<Vec<_>>()
    };
    m.faces.iter().enumerate().flat_map(corners).collect()
}

/// `scale(-1, 1, 1)` and the other mirroring scales give the mirror image, its shading included.
#[test]
fn a_mirroring_scale_mirrors_the_custom_normals_and_keeps_the_marks() {
    let made = "box(1, 0.6, 0.3) | bevel(all, 0.08, 3) | move(1, 0, 0)";
    for (op, by) in [
        ("scale(-1, 1, 1)", Vec3::new(-1.0, 1.0, 1.0)),
        ("scale(1, -1, 1)", Vec3::new(1.0, -1.0, 1.0)),
        ("scale(-1, -1, -1)", Vec3::new(-1.0, -1.0, -1.0)),
        ("transform(\"all\", scale=(-1, 1, 1), pivot=(0, 0, 0))", Vec3::new(-1.0, 1.0, 1.0)),
    ] {
        let (s, out) = run(&format!("a = {made}\nb = {made} | mark_sharp(\"all\") | seam(\"all\") | {op}\n"));
        assert!(!out.contains("dropped"), "{op}: {out}");
        let (a, b) = (part(&s, "a"), part(&s, "b"));
        let (from, to) = (normals_at(a), normals_at(b));
        assert_eq!(from.len(), to.len());
        let image = |v: Vec3| Vec3::new(v.x * by.x, v.y * by.y, v.z * by.z);
        for (p, w, n) in &from {
            let near = |q: &&(Vec3, Vec3, Vec3)| (q.0 - image(*p)).len() < 1e-9 && angle_deg(q.2, image(*n)) < 0.01;
            let (_, got, _) = to.iter().find(near).unwrap_or_else(|| panic!("{op}: no corner at the image of {p:?}"));
            assert!(angle_deg(*got, image(*w)) < 0.05, "{op}: at {p:?} {got:?} is not the image of {w:?}");
        }
        for kind in [marks::EdgeMark::Seam, marks::EdgeMark::Sharp] {
            assert_eq!(marks::edge_marks(b, kind), marks::mesh_edges(b), "{op}: {kind:?}");
        }
    }
}

/// A sheet turned over shows the shade of its other side: the normals are reversed, not mirrored.
#[test]
fn a_surface_turned_over_reverses_its_custom_normals() {
    let (s, _) = run("m = box(2, 2, 2) | smooth() | point_normals(to=(3, 0, 5))\n");
    let m = part(&s, "m");
    let mut over = m.clone();
    over.flip_winding();
    let (a, b) = (marks::custom_normals_world(m).expect("custom"), marks::custom_normals_world(&over).expect("custom"));
    for (x, y) in a.iter().zip(&b) {
        assert!(x.iter().rev().zip(y).all(|(x, y)| angle_deg(*x, *y * -1.0) < 0.05), "{x:?} {y:?}");
    }
}
