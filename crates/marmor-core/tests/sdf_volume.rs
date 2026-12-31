//! Signed distance fields and `offset` (parity backlog N3).

use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, BoolOp};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::primitives::{make_box, make_sphere};
use marmor_core::sampling::MeshSampler;
use marmor_core::sdf::{self as sd, Sdf, ToMeshOpts};
use std::f64::consts::PI;
use std::sync::Arc;

fn solid(m: &marmor_core::PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "NM={} B={} vol={}", inv.non_manifold_edges, inv.boundary_edges, inv.signed_volume);
}

fn mesh(s: &Sdf, voxel: f64) -> marmor_core::PolyMesh {
    let m = sd::to_mesh(s, &ToMeshOpts { voxel: Some(voxel), adaptivity: 0.0, ..Default::default() }, &mut |_, _| Ok(0.0), 1).expect("test fixture is valid");
    solid(&m);
    m
}

fn part(m: &marmor_core::PolyMesh) -> Arc<Sdf> {
    Arc::new(Sdf::part(m).expect("test fixture is valid"))
}

#[test]
fn outward_offset_of_a_box_matches_the_rounded_box_volume() {
    let (a, b, c, d) = (1.0, 0.6, 0.4, 0.15);
    let m = sd::offset(&make_box(a, b, c, 1), d, None, 2).unwrap();
    solid(&m);
    let exact = a * b * c + 2.0 * d * (a * b + b * c + c * a) + PI * d * d * (a + b + c) + 4.0 / 3.0 * PI * d * d * d;
    let v = m.signed_volume();
    assert!((v / exact - 1.0).abs() < 0.01, "volume {v} vs {exact}");
    // Every vertex lies at distance d from the box (Hausdorff within a fraction of a voxel).
    let s = MeshSampler::new(&make_box(a, b, c, 1));
    let worst = m.verts.iter().map(|p| (s.closest(*p).unwrap().dist - d).abs()).fold(0.0, f64::fmax);
    assert!(worst < 0.01, "max |dist - d| = {worst}");
    let bb = m.aabb().size();
    assert!((bb.x - (a + 2.0 * d)).abs() < 0.01 && (bb.z - (c + 2.0 * d)).abs() < 0.01, "{bb:?}");
}

#[test]
fn inward_offset_shrinks_and_too_far_is_refused() {
    let m = sd::offset(&make_box(1.0, 1.0, 1.0, 1), -0.2, None, 2).unwrap();
    solid(&m);
    let v = m.signed_volume();
    assert!((v - 0.216).abs() < 0.005, "volume {v}");
    let bb = m.aabb().size();
    assert!((bb.x - 0.6).abs() < 0.01, "{bb:?}");
    let e = sd::offset(&make_box(1.0, 1.0, 0.2, 1), -0.15, None, 2).unwrap_err();
    assert!(e.contains("removes the whole part"), "{e}");
    assert!(sd::offset(&marmor_core::surface::make_plane(1.0, 1.0, 1).unwrap(), 0.1, None, 1).is_err());
}

#[test]
fn sdf_booleans_match_the_mesh_booleans() {
    let a = make_sphere(1.0, 64, 32, 1);
    let mut b = make_sphere(0.8, 64, 32, 2);
    b.translate(Vec3::new(1.0, 0.0, 0.0));
    let h = 0.03;
    for (op, sop) in [(BoolOp::Union, 0), (BoolOp::Difference, 1), (BoolOp::Intersect, 2)] {
        let exact = boolean_op(&a, &b, op, None, 3).unwrap().signed_volume();
        let s = match sop {
            0 => Sdf::Union(part(&a), part(&b), 0.0),
            1 => Sdf::Cut(part(&a), part(&b), 0.0),
            _ => Sdf::Intersect(part(&a), part(&b), 0.0),
        };
        let v = mesh(&s, h).signed_volume();
        assert!((v / exact - 1.0).abs() < 0.015, "{op:?}: {v} vs {exact}");
    }
    // A blended union adds a fillet: more volume than the sharp union, but not much more.
    let sharp = mesh(&Sdf::Union(part(&a), part(&b), 0.0), h).signed_volume();
    let soft = mesh(&Sdf::Union(part(&a), part(&b), 0.3), h).signed_volume();
    assert!(soft > sharp * 1.005 && soft < sharp * 1.15, "{soft} vs {sharp}");
    // Disjoint intersection is empty.
    let mut far = make_box(1.0, 1.0, 1.0, 4);
    far.translate(Vec3::new(10.0, 0.0, 0.0));
    let e = sd::to_mesh(&Sdf::Intersect(part(&a), part(&far), 0.0), &ToMeshOpts { voxel: None, adaptivity: 0.0, ..Default::default() }, &mut |_, _| Ok(0.0), 1);
    assert!(e.is_err());
}

#[test]
fn shell_smooth_and_displace() {
    let s = make_sphere(1.0, 64, 32, 1);
    let true_v = s.signed_volume();
    // Hollow with a 0.2 wall: the inner sphere of radius ~0.8 is gone.
    let shell = mesh(&Sdf::Shell(part(&s), 0.2), 0.03);
    let v = shell.signed_volume();
    let exact = true_v * (1.0 - 0.8f64.powi(3));
    assert!((v / exact - 1.0).abs() < 0.02, "{v} vs {exact}");
    assert_eq!(MeshInvariants::compute(&shell).components, 2);
    // Smoothing rounds the cube's corners: volume a bit below the cube's.
    let cube = mesh(&Sdf::Smooth(part(&make_box(1.0, 1.0, 1.0, 1)), 0.15), 0.025);
    let cv = cube.signed_volume();
    assert!(cv < 0.995 && cv > 0.9, "{cv}");
    // Noise displacement: deterministic, valid, close to the base volume.
    let t = sd::SdfTexture { texture: marmor_core::noise::Texture::parse("noise").unwrap(), strength: 0.1, scale: 3.0, midlevel: 0.5, seed: 7 };
    let d1 = mesh(&Sdf::Displace(part(&s), t.clone()), 0.04);
    let d2 = mesh(&Sdf::Displace(part(&s), t), 0.04);
    assert_eq!(d1.verts, d2.verts);
    assert!((d1.signed_volume() / true_v - 1.0).abs() < 0.2);
    // A callback displacement grows uniformly: the same as an offset.
    let grown = sd::to_mesh(&Sdf::Expr(part(&s), "g".into(), 0.1), &ToMeshOpts { voxel: Some(0.03), adaptivity: 0.0, ..Default::default() }, &mut |_, _| Ok(0.1), 1).unwrap();
    let off = mesh(&Sdf::Offset(part(&s), 0.1), 0.03);
    assert!((grown.signed_volume() / off.signed_volume() - 1.0).abs() < 1e-9);
}

#[test]
fn adaptivity_reduces_faces_and_stays_solid() {
    let s = Sdf::Offset(part(&make_box(1.0, 1.0, 1.0, 1)), 0.1);
    let fine = mesh(&s, 0.03);
    let coarse = sd::to_mesh(&s, &ToMeshOpts { voxel: Some(0.03), adaptivity: 0.8, ..Default::default() }, &mut |_, _| Ok(0.0), 1).unwrap();
    solid(&coarse);
    assert!(coarse.faces.len() < fine.faces.len() / 2, "{} vs {}", coarse.faces.len(), fine.faces.len());
    assert!((coarse.signed_volume() / fine.signed_volume() - 1.0).abs() < 0.02);
}
