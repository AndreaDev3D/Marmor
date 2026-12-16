//! Vertex tools on a selection: `shear`, `push_pull`, `shrink_fatten`, `merge`, `hook`, `snap`.

use marmor_core::boolean::has_self_intersections;
use marmor_core::edit::{hook, merge, push_pull, shear, shrink_fatten, snap, to_sphere, ElemSel, MergeAt, Pivot, Prop, SnapMode};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;
use marmor_core::selection::VertSelector;
use marmor_core::selector::FaceSelector;

fn assert_clean_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(
        inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding,
        "not a clean solid: {inv:?}"
    );
    assert!(!has_self_intersections(m), "self-intersecting");
    assert!(m.signed_volume() > 0.0);
}

fn faces(s: &str) -> ElemSel {
    ElemSel::Faces(FaceSelector::parse_simple(s).expect("selector"))
}

fn verts(s: &str) -> ElemSel {
    ElemSel::Verts(VertSelector::parse_simple(s).expect("selector"))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn has_vert(m: &PolyMesh, p: Vec3) -> bool {
    m.faces.iter().flat_map(|f| f.verts.iter()).any(|&v| (m.verts[v] - p).len() < 1e-9)
}

#[test]
fn shear_keeps_volume_and_slants_the_sides() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let sel = ElemSel::Verts(VertSelector::All);
    let pivot = Pivot::Point(Vec3::new(0.0, 0.0, -0.5));
    let (out, stats) = shear(&b, &sel, 0.5, Vec3::X, Vec3::Z, pivot, &Prop::default()).expect("shear");
    assert_clean_solid(&out);
    assert_eq!(stats.selected, 8);
    assert_eq!(out.faces.len(), 6, "a shear keeps planar faces planar");
    assert!(close(out.signed_volume(), 4.0), "vol={}", out.signed_volume());
    let bb = out.aabb();
    assert!(close(bb.min.x, -1.0) && close(bb.max.x, 1.5), "{bb:?}");
    // Top corners moved by 0.5 along x, bottom corners stayed.
    assert!(has_vert(&out, Vec3::new(1.5, 1.0, 0.5)));
    assert!(has_vert(&out, Vec3::new(1.0, 1.0, -0.5)));
    // Same direction twice is not a shear.
    assert!(shear(&b, &sel, 0.5, Vec3::X, Vec3::X, pivot, &Prop::default()).is_err());
}

#[test]
fn push_pull_scales_about_the_pivot_by_distance() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let sel = ElemSel::Verts(VertSelector::All);
    // Corners are sqrt(3) from the centre; pulling them out by sqrt(3)/2 scales the cube by 1.5.
    let d = 3f64.sqrt() * 0.5;
    let (out, _) = push_pull(&b, &sel, d, Pivot::Median, &Prop::default()).expect("push_pull");
    assert_clean_solid(&out);
    assert!(close(out.signed_volume(), 27.0), "vol={}", out.signed_volume());
    // Pushing the top face toward its own centre shrinks it into a frustum.
    let (out, _) = push_pull(&make_box(2.0, 2.0, 1.0, 1), &faces("top"), -2f64.sqrt() * 0.5, Pivot::Median, &Prop::default())
        .expect("push_pull");
    assert_clean_solid(&out);
    assert!(close(out.signed_volume(), 7.0 / 3.0), "vol={}", out.signed_volume());
    // Pushing past the pivot turns the part inside out.
    let err = push_pull(&b, &sel, -4.0, Pivot::Median, &Prop::default()).expect_err("inside out");
    assert!(err.contains("push_pull"), "{err}");
}

#[test]
fn shrink_fatten_moves_along_the_normals() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    // A face selection uses the selected faces' normals: the top moves straight up.
    let (out, stats) = shrink_fatten(&b, &faces("top"), 0.25, false, &Prop::default()).expect("fatten");
    assert_clean_solid(&out);
    assert_eq!(stats.selected, 4);
    assert!(close(out.signed_volume(), 5.0), "vol={}", out.signed_volume());
    assert!(close(out.aabb().max.z, 0.75));
    // The whole part with `even`: every face moves out by exactly d (an offset box).
    let (out, _) = shrink_fatten(&b, &faces("all"), 0.1, true, &Prop::default()).expect("fatten");
    assert_clean_solid(&out);
    assert!(close(out.signed_volume(), 2.2 * 2.2 * 1.2), "vol={}", out.signed_volume());
    // Shrinking with `even` offsets inward the same way.
    let (out, _) = shrink_fatten(&b, &faces("all"), -0.1, true, &Prop::default()).expect("shrink");
    assert!(close(out.signed_volume(), 1.8 * 1.8 * 0.8), "vol={}", out.signed_volume());
}

#[test]
fn merge_at_centre_first_last_point_and_collapse() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    // The top face merges to its centre: a square pyramid.
    let (out, stats) = merge(&b, &faces("top"), MergeAt::Center).expect("merge");
    assert_clean_solid(&out);
    assert_eq!(stats.merged, 3);
    assert_eq!(out.faces.len(), 5);
    assert!(close(out.signed_volume(), 1.0 / 3.0), "vol={}", out.signed_volume());
    assert!(has_vert(&out, Vec3::new(0.0, 0.0, 0.5)));
    // At a point: the apex lands there (an oblique pyramid of height 1.5).
    let (out, _) = merge(&b, &faces("top"), MergeAt::Point(Vec3::new(0.5, 0.5, 1.0))).expect("merge");
    assert_clean_solid(&out);
    assert!(has_vert(&out, Vec3::new(0.5, 0.5, 1.0)));
    assert!(close(out.signed_volume(), 0.5), "vol={}", out.signed_volume());
    // First / last: the lowest / highest of the selected vertices in (x, y, z) order.
    let sel = verts("x>0.4 and z>0.4");
    let (first, _) = merge(&b, &sel, MergeAt::First).expect("merge first");
    let (last, _) = merge(&b, &sel, MergeAt::Last).expect("merge last");
    for (m, keep, gone) in [
        (&first, Vec3::new(0.5, -0.5, 0.5), Vec3::new(0.5, 0.5, 0.5)),
        (&last, Vec3::new(0.5, 0.5, 0.5), Vec3::new(0.5, -0.5, 0.5)),
    ] {
        assert_clean_solid(m);
        assert!(has_vert(m, keep) && !has_vert(m, gone));
        assert!(close(m.signed_volume(), 5.0 / 6.0), "vol={}", m.signed_volume());
    }
    // Collapse: each connected group merges on its own (two opposite edges -> two midpoints).
    let sel = verts("(x>0.4 and z>0.4) or (x<-0.4 and z<-0.4)");
    let (out, stats) = merge(&b, &sel, MergeAt::Collapse).expect("collapse");
    assert_clean_solid(&out);
    assert_eq!(stats.merged, 2);
    assert!(has_vert(&out, Vec3::new(0.5, 0.0, 0.5)) && has_vert(&out, Vec3::new(-0.5, 0.0, -0.5)));
    // Everything at one point is not a solid; one vertex is nothing to merge.
    assert!(merge(&b, &faces("all"), MergeAt::Center).is_err());
    let err = merge(&b, &verts("x>0.4 and y>0.4 and z>0.4"), MergeAt::Center).expect_err("one vertex");
    assert!(err.contains("only one vertex"), "{err}");
}

#[test]
fn hook_pulls_the_selection_to_a_target() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let (out, _) = hook(&b, &faces("top"), Vec3::new(0.0, 0.0, 1.5), 1.0, &Prop::default()).expect("hook");
    assert_clean_solid(&out);
    assert!(close(out.aabb().max.z, 1.5) && close(out.signed_volume(), 8.0));
    let (out, _) = hook(&b, &faces("top"), Vec3::new(0.0, 0.0, 1.5), 0.5, &Prop::default()).expect("hook");
    assert!(close(out.aabb().max.z, 1.0) && close(out.signed_volume(), 6.0));
    // With a falloff the neighbourhood follows.
    let tall = make_box(1.0, 1.0, 4.0, 1);
    let tall = marmor_core::deform::subdivide_for_deform(&tall, 'z', 8, 1);
    let prop = Prop::new(1.5, marmor_core::edit::Falloff::Linear);
    let (out, stats) = hook(&tall, &verts("z>1.9"), Vec3::new(0.5, 0.0, 2.0), 1.0, &prop).expect("hook falloff");
    assert_clean_solid(&out);
    assert!(stats.influenced > 0, "{stats:?}");
}

#[test]
fn snap_selection_onto_another_part() {
    let base = make_box(4.0, 4.0, 1.0, 1); // top at z = 0.5
    let mut plate = make_box(1.0, 1.0, 1.0, 2);
    plate.translate(Vec3::new(0.0, 0.0, 2.0)); // bottom at z = 1.5
    for mode in [SnapMode::Project(Vec3::new(0.0, 0.0, -1.0)), SnapMode::Nearest] {
        let (out, stats) = snap(&plate, &faces("bottom"), &base, mode, 0.0, &Prop::default()).expect("snap");
        assert_clean_solid(&out);
        assert_eq!(stats.selected, 4);
        assert!(close(out.aabb().min.z, 0.5), "{mode:?}: {:?}", out.aabb());
        assert!(close(out.signed_volume(), 2.0), "vol={}", out.signed_volume());
    }
    // Stand-off along the surface normal.
    let (out, _) = snap(&plate, &faces("bottom"), &base, SnapMode::Nearest, 0.1, &Prop::default()).expect("snap");
    assert!(close(out.aabb().min.z, 0.6));
    // A projection that never meets the target is an error.
    let err = snap(&plate, &faces("bottom"), &base, SnapMode::Project(Vec3::X), 0.0, &Prop::default())
        .map(|_| ())
        .expect_err("miss");
    assert!(err.contains("reaches the target"), "{err}");
}

#[test]
fn to_sphere_rounds_a_subdivided_cube() {
    let cube = marmor_core::mesh_tools::subdivide(&make_box(2.0, 2.0, 2.0, 1), 2, 100_000, 1).expect("subdivide");
    let sel = faces("all");
    let (out, stats) = to_sphere(&cube, &sel, 1.0, Pivot::Median, &Prop::default()).expect("to_sphere");
    assert_clean_solid(&out);
    assert_eq!(stats.selected, cube.verts.len());
    let d: Vec<f64> = out.verts.iter().map(|p| p.len()).collect();
    let r = d[0];
    assert!(d.iter().all(|x| (x - r).abs() < 1e-9), "all vertices on one sphere");
    assert!(r > 1.0 && r < 3f64.sqrt(), "radius {r} is the mean distance");
    // Half way: between the cube and the sphere.
    let (half, _) = to_sphere(&cube, &sel, 0.5, Pivot::Median, &Prop::default()).expect("to_sphere");
    assert_clean_solid(&half);
    let (v0, v1, vh) = (cube.signed_volume(), out.signed_volume(), half.signed_volume());
    assert!((vh - v0) * (vh - v1) < 0.0, "{vh} lies between {v0} and {v1}");
    assert!(to_sphere(&cube, &sel, 1.5, Pivot::Median, &Prop::default()).is_err());
}
