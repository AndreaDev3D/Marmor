//! Cage deformation (D9: `mesh_deform`, `surface_deform`) and `laplacian_deform` (D10).

use marmor_core::fmath::Fmath;
use marmor_core::deformers::{self as df, Anchor, Influence};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::subdivide;
use marmor_core::selection::VertSelector;
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn cube(size: f64, levels: usize) -> PolyMesh {
    subdivide(&marmor_core::primitives::make_box(size, size, size, 1), levels, BUDGET, 1).expect("test fixture is valid")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
}

fn mapped(m: &PolyMesh, f: impl Fn(Vec3) -> Vec3) -> PolyMesh {
    let mut out = m.clone();
    for p in &mut out.verts {
        *p = f(*p);
    }
    out
}

fn close(a: &PolyMesh, b: &PolyMesh, tol: f64) {
    assert_eq!(a.verts.len(), b.verts.len());
    for (p, q) in a.verts.iter().zip(&b.verts) {
        assert!((*p - *q).len() < tol, "{p:?} vs {q:?}");
    }
}

#[test]
fn mesh_deform_reproduces_affine_cage_moves() {
    let part = cube(2.0, 2);
    let cage = cube(3.0, 1);
    let same = df::mesh_deform(&part, &cage, &cage, 0, &Influence::all(), BUDGET, 2).unwrap();
    close(&same, &part, 1e-9);
    let shift = |p: Vec3| p + Vec3::new(0.5, -0.25, 1.0);
    let moved = df::mesh_deform(&part, &cage, &mapped(&cage, shift), 0, &Influence::all(), BUDGET, 2).unwrap();
    close(&moved, &mapped(&part, shift), 1e-9);
    let stretch = |p: Vec3| Vec3::new(2.0 * p.x, p.y, 0.5 * p.z + 0.1 * p.x);
    let st = df::mesh_deform(&part, &cage, &mapped(&cage, stretch), 0, &Influence::all(), BUDGET, 2).unwrap();
    close(&st, &mapped(&part, stretch), 1e-9);
}

#[test]
fn mesh_deform_follows_a_bent_cage() {
    let part = cube(2.0, 2);
    let cage = cube(3.0, 1);
    // Lift the cage's top centre vertex: the part's top bulges up, the bottom barely moves.
    let lifted = mapped(&cage, |p| if p.z > 1.4 && p.x.abs() < 1e-9 && p.y.abs() < 1e-9 { p + Vec3::new(0.0, 0.0, 1.0) } else { p });
    let out = df::mesh_deform(&part, &cage, &lifted, 0, &Influence::all(), BUDGET, 2).unwrap();
    assert_solid(&out);
    let top = out.verts.iter().zip(&part.verts).find(|(_, p)| (**p - Vec3::new(0.0, 0.0, 1.0)).len() < 1e-12).unwrap().0;
    assert!(top.z > 1.1, "{top:?}");
    let bottom = out.verts.iter().zip(&part.verts).find(|(_, p)| (**p - Vec3::new(0.0, 0.0, -1.0)).len() < 1e-12).unwrap().0;
    assert!(top.z - 1.0 > 3.0 * (bottom.z + 1.0), "{top:?} {bottom:?}");
    // Selection: only the upper half follows.
    let infl = Influence { sel: Some(VertSelector::parse_simple("z>0").unwrap()), ..Default::default() };
    let half = df::mesh_deform(&part, &cage, &lifted, 0, &infl, BUDGET, 2).unwrap();
    assert!(half.verts.iter().zip(&part.verts).all(|(q, p)| p.z > 0.0 || q == p));
    // Errors.
    let open = marmor_core::surface::make_grid(3.0, 3.0, 2, 2, 1).unwrap();
    assert!(df::mesh_deform(&part, &open, &open, 0, &Influence::all(), BUDGET, 2).unwrap_err().contains("closed solid"));
    let other = cube(3.0, 2);
    assert!(df::mesh_deform(&part, &cage, &other, 0, &Influence::all(), BUDGET, 2).unwrap_err().contains("same vertices"));
}

#[test]
fn surface_deform_follows_rigid_and_bent_targets() {
    let target = marmor_core::surface::make_grid(4.0, 4.0, 8, 8, 1).unwrap();
    let part = mapped(&cube(1.0, 1), |p| Vec3::new(p.x, p.y, 0.2 * p.z + 0.5));
    let same = df::surface_deform(&part, &target, &target, 4.0, 0, &Influence::all(), BUDGET, 2).unwrap();
    close(&same, &part, 1e-9);
    let (s, c) = (30f64.to_radians().fsin(), 30f64.to_radians().fcos());
    let rigid = |p: Vec3| Vec3::new(c * p.x - s * p.y + 1.0, s * p.x + c * p.y, p.z - 0.5);
    let out = df::surface_deform(&part, &target, &mapped(&target, rigid), 4.0, 0, &Influence::all(), BUDGET, 2).unwrap();
    close(&out, &mapped(&part, rigid), 1e-9);
    assert_solid(&out);
    // Bend the target into an arch: the part rides on it.
    let arch = |p: Vec3| Vec3::new(p.x, p.y, p.z + 0.3 - 0.1 * p.x * p.x);
    let bent = df::surface_deform(&part, &target, &mapped(&target, arch), 4.0, 0, &Influence::all(), BUDGET, 2).unwrap();
    assert_solid(&bent);
    assert!((bent.aabb().max.z - 0.9).abs() < 0.05, "{:?}", bent.aabb());
    assert!(df::surface_deform(&part, &target, &target, 20.0, 0, &Influence::all(), BUDGET, 2).unwrap_err().contains("falloff"));
}

#[test]
fn laplacian_deform_keeps_detail_between_anchors() {
    let part = mapped(&cube(2.0, 3), |p| Vec3::new(p.x * 0.5, p.y * 0.5, p.z * 2.0));
    let sel = |s: &str| VertSelector::parse_simple(s).unwrap();
    // Both ends moved the same way: the whole part translates.
    let d = Vec3::new(1.0, 0.0, 0.5);
    let anchors = vec![Anchor { sel: sel("z<-1.9"), offset: d, rot_deg: Vec3::ZERO }, Anchor { sel: sel("z>1.9"), offset: d, rot_deg: Vec3::ZERO }];
    let out = df::laplacian_deform(&part, &anchors, 1, BUDGET, 0, 2).unwrap();
    close(&out, &mapped(&part, |p| p + d), 1e-6);
    // Top moved sideways, bottom held: the column leans smoothly.
    let anchors = vec![
        Anchor { sel: sel("z<-1.9"), offset: Vec3::ZERO, rot_deg: Vec3::ZERO },
        Anchor { sel: sel("z>1.9"), offset: Vec3::new(1.0, 0.0, 0.0), rot_deg: Vec3::ZERO },
    ];
    let lean = df::laplacian_deform(&part, &anchors, 3, BUDGET, 0, 2).unwrap();
    assert_solid(&lean);
    for (p, q) in part.verts.iter().zip(&lean.verts) {
        if p.z < -1.9 {
            assert!((*p - *q).len() < 1e-12);
        }
        if p.z > 1.9 {
            assert!((*q - (*p + Vec3::new(1.0, 0.0, 0.0))).len() < 1e-12);
        }
    }
    let mid: Vec<f64> = part.verts.iter().zip(&lean.verts).filter(|(p, _)| p.z.abs() < 1e-9).map(|(p, q)| q.x - p.x).collect();
    let avg = mid.iter().sum::<f64>() / mid.len() as f64;
    assert!(avg > 0.2 && avg < 0.8, "middle moves part way: {avg}");
    assert!((lean.signed_volume() / part.signed_volume() - 1.0).abs() < 0.1);
    // Errors.
    assert!(df::laplacian_deform(&part, &[], 1, BUDGET, 0, 2).unwrap_err().contains("at least one anchor"));
    let none = vec![Anchor { sel: sel("z>10"), offset: Vec3::ZERO, rot_deg: Vec3::ZERO }];
    assert!(df::laplacian_deform(&part, &none, 1, BUDGET, 0, 2).unwrap_err().contains("matched no vertex"));
    let all = vec![Anchor { sel: sel("z>-10"), offset: Vec3::ZERO, rot_deg: Vec3::ZERO }];
    assert!(df::laplacian_deform(&part, &all, 1, BUDGET, 0, 2).unwrap_err().contains("every vertex is anchored"));
}
