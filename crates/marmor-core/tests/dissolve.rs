//! Dissolve and clean-up: limited dissolve, dissolve faces / edges / verts, make planar, split
//! non-planar / concave faces, delete loose, degenerate dissolve. Every result must stay a closed
//! manifold without self-intersections; operations that do not move vertices keep the volume.

use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::dissolve::{
    delete_loose, dissolve_degenerate, dissolve_edges, dissolve_faces, dissolve_verts, limited_dissolve, make_planar,
    split_concave, split_nonplanar,
};
use marmor_core::invariants::MeshInvariants;
use marmor_core::knife::knife_plane;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d, make_sphere};

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight, "{name}: not watertight: {inv:?}");
    assert!(inv.consistent_winding, "{name}: inconsistent winding");
    assert_eq!(inv.non_manifold_edges, 0, "{name}: non-manifold edges");
    assert_eq!(inv.boundary_edges, 0, "{name}: boundary edges");
    assert_eq!(inv.degenerate_faces, 0, "{name}: degenerate faces");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn assert_same_volume(name: &str, before: &PolyMesh, after: &PolyMesh) {
    let (v0, v1) = (before.signed_volume(), after.signed_volume());
    assert!((v1 - v0).abs() <= 1e-9 * v0.abs(), "{name}: volume changed {v0} -> {v1}");
}

/// A 2x2x2 box cut by the planes z=0.2 and x=0.3 (every side face split, no tags).
fn knifed_box() -> PolyMesh {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let (m, _) = knife_plane(&b, Vec3::Z, 0.2, None, None, 2).expect("knife z");
    let (m, _) = knife_plane(&m, Vec3::X, 0.3, None, None, 3).expect("knife x");
    m
}

fn faces_where(m: &PolyMesh, pred: impl Fn(Vec3, Vec3) -> bool) -> Vec<usize> {
    (0..m.faces.len()).filter(|&fi| pred(m.face_centroid(fi), m.face_normal(fi))).collect()
}

#[test]
fn limited_dissolve_restores_split_faces_exactly() {
    let m = knifed_box();
    assert!(m.faces.len() > 6);
    let (out, st) = limited_dissolve(&m, 0.0, 9).expect("limited dissolve");
    assert_solid("knifed box", &out);
    assert_same_volume("knifed box", &m, &out);
    assert_eq!(out.faces.len(), 6, "{}", st.summary("limited_dissolve"));
    assert_eq!(out.verts.len(), 8);
}

#[test]
fn limited_dissolve_on_boolean_and_curved_parts() {
    // Plate with a hole: the caps are polygons already (the boolean restores them); limited
    // dissolve keeps them at one or two polygons and the hole wall stays.
    let plate = make_box(4.0, 2.0, 0.4, 1);
    let hole = make_cylinder(0.5, 1.0, 32, 2);
    let m = boolean_op(&plate, &hole, BoolOp::Difference, None, 3).expect("cut");
    let (out, _) = limited_dissolve(&m, 0.0, 9).expect("plate");
    assert_solid("plate", &out);
    assert_same_volume("plate", &m, &out);
    let tops = faces_where(&out, |c, n| c.z > 0.19 && n.z > 0.99);
    assert!(tops.len() <= 2, "top cap should be one or two polygons, got {}", tops.len());
    assert!(out.faces.len() <= m.faces.len());

    // A dense sphere: 10 degrees merges neighbours (shape changes slightly); 0.1 degree does
    // nothing (faces of the first ring around a pole already differ by ~0.27 degrees).
    let s = make_sphere(1.0, 64, 32, 1);
    let (same, st0) = limited_dissolve(&s, 0.1, 9).expect("sphere 0.1");
    assert_eq!(same.faces.len(), s.faces.len(), "{}", st0.summary("x"));
    let (out, st) = limited_dissolve(&s, 10.0, 9).expect("sphere 10");
    assert_solid("sphere", &out);
    assert!(out.faces.len() < s.faces.len() * 2 / 3, "{}", st.summary("limited_dissolve"));
    let (v0, v1) = (s.signed_volume(), out.signed_volume());
    assert!((v1 - v0).abs() < 0.03 * v0, "sphere volume {v0} -> {v1}");
}

#[test]
fn limited_dissolve_keeps_material_and_tag_borders() {
    let mut m = knifed_box();
    for fi in faces_where(&m, |c, n| n.x > 0.99 && c.z > 0.2) {
        m.faces[fi].add_tag("panel");
    }
    let (out, _) = limited_dissolve(&m, 0.0, 9).expect("tagged");
    assert_solid("tagged", &out);
    assert_eq!(out.faces.len(), 7, "the +x side stays split along the tag border");
    assert_eq!(out.faces.iter().filter(|f| f.has_tag("panel")).count(), 1);
}

#[test]
fn dissolve_faces_edges_and_verts() {
    let m = knifed_box();
    // Faces: the four pieces of the top merge into one.
    let top = faces_where(&m, |_, n| n.z > 0.99);
    assert!(top.len() >= 2);
    let (out, _) = dissolve_faces(&m, &top, 9).expect("faces");
    assert_solid("faces", &out);
    assert_same_volume("faces", &m, &out);
    assert_eq!(faces_where(&out, |_, n| n.z > 0.99).len(), 1);

    // Edges: every seam edge of the z=0.2 cut; the side faces merge back.
    let seam: Vec<(usize, usize)> = (0..m.faces.len())
        .flat_map(|fi| {
            let f = &m.faces[fi].verts;
            (0..f.len()).map(move |i| (f[i], f[(i + 1) % f.len()]))
        })
        .filter(|&(u, v)| u < v && (m.verts[u].z - 0.2).abs() < 1e-12 && (m.verts[v].z - 0.2).abs() < 1e-12)
        .collect();
    let (out, st) = dissolve_edges(&m, &seam, 9).expect("edges");
    assert_solid("edges", &out);
    assert_same_volume("edges", &m, &out);
    assert!(out.verts.iter().all(|p| (p.z - 0.2).abs() > 1e-9), "seam vertices left: {}", st.summary("dissolve"));

    // Verts: the centre of the top (4 faces meet) and a vertex on a bent edge (kept: it would fold).
    let b = make_box(2.0, 2.0, 2.0, 1);
    let (b, _) = knife_plane(&b, Vec3::X, 0.0, None, None, 2).expect("kx");
    let (b, _) = knife_plane(&b, Vec3::Y, 0.0, None, None, 3).expect("ky");
    let c = (0..b.verts.len()).find(|&v| (b.verts[v] - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-12).expect("centre vertex");
    let (out, st) = dissolve_verts(&b, &[c], 9).expect("verts");
    assert_solid("verts", &out);
    assert_same_volume("verts", &b, &out);
    assert_eq!(faces_where(&out, |_, n| n.z > 0.99).len(), 1, "{}", st.summary("dissolve"));
    assert_eq!(st.skipped, 0);
    let corner = (0..b.verts.len()).find(|&v| (b.verts[v] - Vec3::new(1.0, 0.0, 1.0)).len() < 1e-12).expect("edge vertex");
    // On a 90 degree edge the four faces merge into one bent (non-planar) polygon, as in Blender.
    let (out, st) = dissolve_verts(&b, &[corner], 9).expect("bent vertex");
    assert_solid("bent", &out);
    assert_eq!(st.skipped, 0);
    assert!(out.verts.iter().all(|p| (*p - Vec3::new(1.0, 0.0, 1.0)).len() > 1e-9));
}

fn bent_box() -> PolyMesh {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let v = (0..m.verts.len()).max_by(|&a, &b| {
        let (p, q) = (m.verts[a], m.verts[b]);
        (p.x + p.y + p.z).total_cmp(&(q.x + q.y + q.z))
    });
    m.verts[v.expect("corner")].z += 0.1;
    m
}

#[test]
fn make_planar_and_split_nonplanar() {
    let m = bent_box();
    let (out, _, before, after) = make_planar(&m, 1.0, 50).expect("planar");
    assert_solid("planar", &out);
    assert!(before > 0.01 && after < 1e-3 * before, "planarity {before} -> {after}");

    let (out, st) = split_nonplanar(&m, 1.0, 9).expect("split");
    assert_solid("split", &out);
    assert_same_volume("split", &m, &out);
    assert_eq!(st.targets, 1, "only the top bends (the corner moved within the side planes)");
    assert_eq!(out.faces.len(), 7);
    let (same, st) = split_nonplanar(&m, 20.0, 9).expect("split 20");
    assert_eq!((same.faces.len(), st.targets), (6, 0));
}

#[test]
fn split_concave_gives_convex_pieces() {
    let l = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)];
    let m = make_extrude_2d(&l, 0.0, 1.0, 1).expect("L");
    let (out, st) = split_concave(&m, 9).expect("concave");
    assert_solid("L", &out);
    assert_same_volume("L", &m, &out);
    assert_eq!(st.targets, 2, "the two caps are concave");
    assert_eq!(out.faces.len(), m.faces.len() + 2);
    for fi in 0..out.faces.len() {
        let f = &out.faces[fi].verts;
        let n = out.face_normal(fi);
        for i in 0..f.len() {
            let (a, b, c) = (out.verts[f[i]], out.verts[f[(i + 1) % f.len()]], out.verts[f[(i + 2) % f.len()]]);
            assert!((b - a).cross(c - b).dot(n) >= -1e-12, "face {fi} is still concave");
        }
    }
}

#[test]
fn delete_loose_and_degenerate_dissolve() {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    m.verts.push(Vec3::new(5.0, 5.0, 5.0));
    m.verts.push(Vec3::new(6.0, 5.0, 5.0));
    let (out, st) = delete_loose(&m).expect("loose");
    assert_eq!((out.verts.len(), st.targets), (8, 2));

    // A knife just under the top leaves a band of 1e-7 thin faces; dissolving degenerate
    // geometry below 1e-6 collapses it back to a plain box.
    let b = make_box(2.0, 2.0, 2.0, 1);
    let (thin, _) = knife_plane(&b, Vec3::Z, 1.0 - 1e-7, None, None, 2).expect("thin knife");
    assert!(thin.faces.len() > 6);
    let (out, st) = dissolve_degenerate(&thin, 1e-6).expect("degenerate");
    assert_solid("degenerate", &out);
    assert_eq!((out.faces.len(), out.verts.len()), (6, 8), "{}", st.summary("dissolve_degenerate"));
    assert!((out.signed_volume() - 8.0).abs() < 1e-6);
    // Too large a distance destroys the part and is refused.
    assert!(dissolve_degenerate(&b, 5.0).is_err());
}

#[test]
fn random_knives_and_booleans_then_dissolve() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let shapes = [
        make_box(2.0, 1.5, 1.0, 1),
        make_cylinder(0.8, 1.2, 24, 1),
        make_sphere(1.0, 24, 12, 1),
        boolean_op(&make_box(2.0, 2.0, 1.0, 1), &make_cylinder(0.4, 2.0, 20, 2), BoolOp::Difference, None, 3).expect("plate"),
    ];
    for case in 0..40 {
        let base = &shapes[case % shapes.len()];
        let mut m = base.clone();
        for k in 0..3 {
            let n = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5);
            if n.len() < 0.1 {
                continue;
            }
            let (cut, _) = knife_plane(&m, n, (rnd() - 0.5) * 0.6, None, None, 10 + k).expect("knife");
            m = cut;
        }
        let what = format!("case {case}");
        let (flat, _) = limited_dissolve(&m, 0.0, 20).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_solid(&what, &flat);
        assert_same_volume(&what, &m, &flat);
        assert!(flat.faces.len() <= base.faces.len(), "{what}: knife seams were not all dissolved");
        for angle in [5.0, 25.0] {
            match limited_dissolve(&m, angle, 21) {
                Ok((out, _)) => {
                    let w = format!("{what} angle {angle}");
                    assert_solid(&w, &out);
                    assert!(out.faces.len() <= flat.faces.len(), "{w}: more faces than at angle 0");
                    // Bent n-gons: split_concave must not change their shape either.
                    let (sc, _) = split_concave(&out, 23).unwrap_or_else(|e| panic!("{w} concave: {e}"));
                    assert_solid(&w, &sc);
                    assert_same_volume(&w, &out, &sc);
                }
                Err(e) => assert!(e.starts_with("limited_dissolve:"), "{what}: {e}"),
            }
        }
        let (sc, _) = split_concave(&flat, 22).unwrap_or_else(|e| panic!("{what} concave: {e}"));
        assert_solid(&what, &sc);
        assert_same_volume(&what, &m, &sc);
    }
}

#[test]
fn bad_input_is_rejected() {
    let mut open = make_box(2.0, 2.0, 2.0, 1);
    open.faces.pop();
    assert!(limited_dissolve(&open, 5.0, 1).unwrap_err().contains("closed manifold"));
    let b = make_box(1.0, 1.0, 1.0, 1);
    assert!(limited_dissolve(&b, 120.0, 1).is_err());
    assert!(make_planar(&b, 2.0, 1).is_err());
    assert!(dissolve_degenerate(&b, -1.0).is_err());
    // Nothing to do is not an error.
    let (same, _) = limited_dissolve(&b, 5.0, 1).expect("box");
    assert_eq!(same.faces.len(), 6);
}
