//! Quad remesh (parity backlog G7, Blender QuadriFlow counterpart).

use marmor_core::fmath::Fmath;
use marmor_core::bvh::TriBvh;
use marmor_core::invariants::MeshInvariants;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::quad_remesh::{quad_remesh, QuadOpts};
use marmor_core::PolyMesh;

fn opts(faces: usize) -> QuadOpts {
    QuadOpts { faces, sharp_deg: Some(30.0), keep_boundary: true, symmetry: None, seed: 0 }
}

/// Symmetric Hausdorff distance, sampled at vertices and face centres of both meshes.
fn hausdorff(a: &PolyMesh, b: &PolyMesh) -> f64 {
    let one = |x: &PolyMesh, y: &PolyMesh| {
        let bvh = TriBvh::build(y);
        let mut pts: Vec<_> = x.verts.clone();
        // Triangle centres (the vertex average of a concave n-gon can lie off the surface).
        for fi in 0..x.faces.len() {
            for [a, b, c] in x.triangulate_face(fi) {
                pts.push((x.verts[a] + x.verts[b] + x.verts[c]) / 3.0);
            }
        }
        pts.iter().map(|p| bvh.closest_point(*p).map(|h| h.dist).unwrap_or(f64::INFINITY)).fold(0.0, f64::fmax)
    };
    one(a, b).fmax(one(b, a))
}

fn check(name: &str, m: &PolyMesh, faces: usize) -> PolyMesh {
    let t = std::time::Instant::now();
    let (q, rep) = quad_remesh(m, &opts(faces), 1).unwrap_or_else(|e| panic!("{name}: {e}"));
    let inv = MeshInvariants::compute(&q);
    assert!(inv.is_valid_solid(), "{name}: NM={} B={}", inv.non_manifold_edges, inv.boundary_edges);
    let quads = q.faces.iter().filter(|f| f.verts.len() == 4).count();
    let h = hausdorff(m, &q);
    let diag = m.aabb().size().len();
    let dv = q.signed_volume() / m.signed_volume() - 1.0;
    eprintln!(
        "{name}: {} faces (target {faces}), quads {:.3}, irregular {}, hausdorff {:.4} ({:.3}% diag), vol {:+.4}, {:?}",
        q.faces.len(),
        quads as f64 / q.faces.len() as f64,
        rep.irregular,
        h,
        100.0 * h / diag,
        dv,
        t.elapsed()
    );
    assert_eq!(quads, q.faces.len(), "{name}: all quads");
    let n = q.faces.len() as f64;
    assert!(n > 0.5 * faces as f64 && n < 2.0 * faces as f64, "{name}: {n} faces for target {faces}");
    q
}

#[test]
fn box_keeps_its_corners_edges_and_volume() {
    let m = make_box(2.0, 1.0, 0.6, 1);
    let q = check("box", &m, 600);
    // Sharp creases are kept: every original corner is a vertex, the bounding box is unchanged
    // and the volume matches to well under 1%.
    for c in &m.verts {
        assert!(q.verts.iter().any(|v| (*v - *c).len() < 1e-9), "corner {c:?} lost");
    }
    assert!((q.signed_volume() / m.signed_volume() - 1.0).abs() < 1e-6);
    assert!(hausdorff(&m, &q) < 1e-6);
}

#[test]
fn sphere_is_close_to_the_input() {
    let m = make_sphere(1.0, 48, 24, 1);
    let q = check("sphere", &m, 800);
    assert!(hausdorff(&m, &q) < 0.02);
    assert!((q.signed_volume() / m.signed_volume() - 1.0).abs() < 0.02);
}

#[test]
fn cylinder_keeps_its_rims() {
    let m = make_cylinder(0.5, 1.5, 48, 1);
    let q = check("cylinder", &m, 900);
    assert!(hausdorff(&m, &q) < 0.01);
    // Rim vertices stay on the rims: the caps stay flat.
    let top = q.verts.iter().filter(|v| (v.z - 0.75).abs() < 1e-9).count();
    assert!(top >= 24, "{top} vertices on the top cap");
}

#[test]
fn face_count_follows_the_target() {
    let m = make_sphere(1.0, 48, 24, 1);
    let a = check("sphere-300", &m, 300);
    let b = check("sphere-1500", &m, 1500);
    assert!(b.faces.len() > 3 * a.faces.len());
}

#[test]
fn deterministic() {
    let m = make_sphere(1.0, 32, 16, 1);
    let (a, _) = quad_remesh(&m, &opts(400), 1).unwrap();
    let (b, _) = quad_remesh(&m, &opts(400), 1).unwrap();
    assert_eq!(a.verts, b.verts);
}


#[test]
fn box_with_a_bore_stays_clean() {
    use marmor_core::boolean::{boolean_op, BoolOp};
    let b = make_box(2.0, 2.0, 1.0, 1);
    let c = make_cylinder(0.4, 2.0, 32, 2);
    let m = boolean_op(&b, &c, BoolOp::Difference, None, 3).unwrap();
    let q = check("bored box", &m, 1500);
    assert_eq!(MeshInvariants::compute(&q).genus, 1);
    assert!(hausdorff(&m, &q) < 0.01);
}

#[test]
fn symmetric_remesh_is_mirror_symmetric() {
    let m = make_sphere(1.0, 32, 16, 1);
    let (q, _) = quad_remesh(&m, &QuadOpts { symmetry: Some(0), ..opts(600) }, 1).unwrap();
    assert!(MeshInvariants::compute(&q).is_valid_solid());
    assert!(q.faces.iter().all(|f| f.verts.len() == 4));
    // Every vertex has a mirror partner across x = 0.
    for v in &q.verts {
        let mirror = marmor_core::math::Vec3::new(-v.x, v.y, v.z);
        assert!(q.verts.iter().any(|w| (*w - mirror).len() < 1e-9), "{v:?} has no mirror partner");
    }
}
