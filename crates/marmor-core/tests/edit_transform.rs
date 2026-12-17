//! `transform`: move / rotate / scale a face, edge or vertex selection with proportional falloff.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::edit::{transform, ElemSel, Falloff, Orient, Pivot, Prop, TransformOpts};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d, make_sphere};
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};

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

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn move_top_face_up_extends_the_box() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let opts = TransformOpts { translate: Vec3::new(0.0, 0.0, 0.5), ..Default::default() };
    let (out, stats) = transform(&b, &faces("top"), &opts).expect("transform");
    assert_clean_solid(&out);
    assert_eq!(stats.selected, 4);
    assert_eq!(out.faces.len(), 6, "a straight move keeps every face planar");
    assert!(close(out.signed_volume(), 6.0), "vol={}", out.signed_volume());
    assert!(close(out.aabb().max.z, 1.0));
    // The input is untouched.
    assert!(close(b.aabb().max.z, 0.5));
}

#[test]
fn scale_top_face_makes_a_frustum() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let opts = TransformOpts { scale: Vec3::new(0.5, 0.5, 1.0), ..Default::default() };
    let (out, _) = transform(&b, &faces("top"), &opts).expect("transform");
    assert_clean_solid(&out);
    // Square frustum: h/3 (A0 + A1 + sqrt(A0 A1)) = 1/3 (4 + 1 + 2).
    assert!(close(out.signed_volume(), 7.0 / 3.0), "vol={}", out.signed_volume());
    let top: Vec<Vec3> = out.verts.iter().copied().filter(|p| p.z > 0.4).collect();
    assert!(top.iter().all(|p| close(p.x.abs(), 0.5) && close(p.y.abs(), 0.5)), "{top:?}");
}

#[test]
fn twisting_the_top_keeps_the_bent_sides_as_quads() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let opts = TransformOpts { rot_deg: Vec3::new(0.0, 0.0, 30.0), ..Default::default() };
    let (out, stats) = transform(&b, &faces("top"), &opts).expect("transform");
    assert_clean_solid(&out);
    // The sides are bent out of plane but still valid quads: kept as they are, as in Blender
    // (they used to be split into two triangles each).
    assert_eq!(stats.triangulated, 0, "{stats:?}");
    assert_eq!(out.faces.len(), 6);
    assert!(out.faces.iter().all(|f| f.verts.len() == 4));
    assert_eq!(out.faces.iter().filter(|f| f.has_tag("front")).count(), 1);
    // The top square turned 30 degrees about its centre.
    let c = (30f64).to_radians();
    let expect = Vec3::new(c.fcos() - c.fsin(), c.fsin() + c.fcos(), 0.5);
    assert!(out.verts.iter().any(|p| (*p - expect).len() < 1e-9), "{:?}", out.verts);
}

#[test]
fn pivot_point_and_center() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    // Scale the top about a corner: the far corner moves twice as far.
    let opts = TransformOpts { scale: Vec3::new(1.5, 1.5, 1.0), pivot: Pivot::Point(Vec3::new(1.0, 1.0, 0.5)), ..Default::default() };
    let (out, _) = transform(&b, &faces("top"), &opts).expect("transform");
    assert_clean_solid(&out);
    let bb = out.aabb();
    assert!(close(bb.min.x, -2.0) && close(bb.max.x, 1.0), "{bb:?}");
    // Tilt the top of a cylinder about its centre: the rim rises on one side, drops on the other.
    let c = make_cylinder(1.0, 2.0, 24, 1);
    let opts = TransformOpts { rot_deg: Vec3::new(20.0, 0.0, 0.0), pivot: Pivot::Center, ..Default::default() };
    let (out, _) = transform(&c, &faces("top"), &opts).expect("tilt");
    assert_clean_solid(&out);
    let bb = out.aabb();
    assert!(close(bb.max.z, 1.0 + (20f64).to_radians().fsin()), "{bb:?}");
}

#[test]
fn along_normal_moves_a_side_face_outward() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let opts = TransformOpts { translate: Vec3::new(0.0, 0.0, 0.3), orient: Orient::Normal, ..Default::default() };
    let (out, _) = transform(&b, &faces("right"), &opts).expect("transform");
    assert_clean_solid(&out);
    assert!(close(out.aabb().max.x, 1.3), "{:?}", out.aabb());
    // Flatten along the normal: scale z = 0 in the normal frame of a tilted face pair keeps it valid.
    let opts = TransformOpts { scale: Vec3::new(1.0, 1.0, 0.0), orient: Orient::Normal, ..Default::default() };
    let (out, _) = transform(&b, &faces("top"), &opts).expect("flatten in place");
    assert!(close(out.signed_volume(), 4.0));
}

#[test]
fn edge_and_vertex_selections() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let e = ElemSel::Edges(EdgeSelector::parse_simple("top_rim and x>0.4").expect("edges"));
    let opts = TransformOpts { translate: Vec3::new(0.3, 0.0, 0.0), ..Default::default() };
    let (out, stats) = transform(&b, &e, &opts).expect("edge move");
    assert_clean_solid(&out);
    assert_eq!(stats.selected, 2);
    // A wedge added on the +x side: 0.5 * 0.3 * 1 * 1.
    assert!(close(out.signed_volume(), 1.15), "vol={}", out.signed_volume());

    let v = ElemSel::Verts(VertSelector::parse_simple("x>0.4 and y>0.4 and z>0.4").expect("verts"));
    let opts = TransformOpts { translate: Vec3::new(0.0, 0.0, 0.5), ..Default::default() };
    let (out, stats) = transform(&b, &v, &opts).expect("vertex move");
    assert_clean_solid(&out);
    assert_eq!(stats.selected, 1);
    assert!(close(out.aabb().max.z, 1.0));
}

#[test]
fn proportional_falloff_follows_the_curve() {
    let s = make_sphere(1.0, 32, 16, 1);
    let sel = ElemSel::Verts(VertSelector::parse_simple("z>0.9").expect("verts"));
    let r = 0.6;
    let lift = 0.3;
    for ty in [Falloff::Smooth, Falloff::Linear, Falloff::Sphere, Falloff::Sharp, Falloff::Root, Falloff::Constant] {
        let opts = TransformOpts { translate: Vec3::new(0.0, 0.0, lift), prop: Prop::new(r, ty), ..Default::default() };
        let (out, stats) = transform(&s, &sel, &opts).expect("falloff");
        assert_clean_solid(&out);
        assert!(stats.influenced > 0, "{ty:?}: {stats:?}");
        let picked: Vec<Vec3> = s.verts.iter().copied().filter(|p| p.z > 0.9).collect();
        for (i, p) in s.verts.iter().enumerate() {
            let d = picked.iter().map(|q| (*q - *p).len()).fold(f64::INFINITY, f64::fmin);
            let w = if d < 1e-12 { 1.0 } else if d < r { ty.weight(1.0 - d / r) } else { 0.0 };
            let moved = out.verts[i] - *p;
            assert!((moved - Vec3::new(0.0, 0.0, lift * w)).len() < 1e-9, "{ty:?} v{i} d={d}: moved {moved:?}, want {}", lift * w);
        }
    }
    // Curve shapes at the midpoint.
    assert!(close(Falloff::Smooth.weight(0.5), 0.5));
    assert!(close(Falloff::Sharp.weight(0.5), 0.25));
    assert!(close(Falloff::Root.weight(0.25), 0.5));
    assert!(close(Falloff::Sphere.weight(1.0), 1.0));
}

#[test]
fn falloff_rotation_scales_the_angle() {
    let s = make_sphere(1.0, 32, 16, 1);
    let sel = ElemSel::Verts(VertSelector::parse_simple("z>0.9").expect("verts"));
    let opts = TransformOpts {
        rot_deg: Vec3::new(0.0, 0.0, 40.0),
        pivot: Pivot::Point(Vec3::ZERO),
        prop: Prop::new(0.5, Falloff::Linear),
        ..Default::default()
    };
    let (out, _) = transform(&s, &sel, &opts).expect("twist");
    assert_clean_solid(&out);
    // Rotation about Z keeps every vertex at its height and radius.
    for (p, q) in s.verts.iter().zip(&out.verts) {
        assert!(close(p.z, q.z) && close(p.x.fhypot(p.y), q.x.fhypot(q.y)));
    }
}

#[test]
fn bad_edits_are_rejected_with_a_reason() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let through = TransformOpts { translate: Vec3::new(0.0, 0.0, -2.0), ..Default::default() };
    let err = transform(&b, &faces("top"), &through).expect_err("through the bottom");
    assert!(err.contains("inside out"), "{err}");

    // A U-shape: push the right prong's inner wall into the left prong.
    let u = make_extrude_2d(&[(0.0, 0.0), (3.0, 0.0), (3.0, 2.0), (2.0, 2.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)], 0.0, 1.0, 1)
        .expect("u");
    let inner = faces("normal:-x and x>1.5 and x<2.5");
    let opts = TransformOpts { translate: Vec3::new(-1.6, 0.0, 0.0), ..Default::default() };
    let err = transform(&u, &inner, &opts).expect_err("collides");
    assert!(err.starts_with("transform:"), "{err}");

    let err = transform(&b, &faces("z>5"), &through).expect_err("empty");
    assert!(err.contains("matched nothing"), "{err}");

}

#[test]
fn squashing_a_face_flat_merges_the_vertices_that_meet() {
    // The right face scaled to zero height becomes an edge: the box turns into a wedge.
    let b = make_box(2.0, 2.0, 1.0, 1);
    let flat = TransformOpts { scale: Vec3::new(1.0, 1.0, 0.0), ..Default::default() };
    let (out, stats) = transform(&b, &faces("right"), &flat).expect("collapse to a wedge");
    assert_clean_solid(&out);
    assert_eq!(stats.merged, 2);
    assert_eq!(out.verts.len(), 6);
    assert_eq!(out.faces.len(), 5);
    assert!(close(out.signed_volume(), 2.0), "vol={}", out.signed_volume());
}

#[test]
fn whole_part_mirror_is_turned_right_side_out() {
    let b = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (0.0, 1.0)], 0.0, 1.0, 1).expect("wedge");
    let opts = TransformOpts { scale: Vec3::new(-1.0, 1.0, 1.0), pivot: Pivot::Point(Vec3::ZERO), ..Default::default() };
    let (out, _) = transform(&b, &faces("all"), &opts).expect("mirror");
    assert_clean_solid(&out);
    assert!(close(out.aabb().min.x, -2.0));
}

#[test]
fn connected_falloff_measures_along_the_surface() {
    // U-shape: the two prong tips are 1 apart across the gap but 3 apart along the surface.
    let u = make_extrude_2d(&[(0.0, 0.0), (3.0, 0.0), (3.0, 2.0), (2.0, 2.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)], 0.0, 1.0, 1)
        .expect("u");
    let tip = faces("normal:+y and x<1.5 and y>1.5");
    let right_tip = |m: &PolyMesh| -> f64 { m.verts.iter().filter(|p| p.x > 1.9 && p.y > 1.9).map(|p| p.y).fold(f64::MIN, f64::fmax) };
    let mut opts = TransformOpts { translate: Vec3::new(0.0, 0.3, 0.0), prop: Prop::new(1.5, Falloff::Linear), ..Default::default() };
    let (straight, _) = transform(&u, &tip, &opts).expect("straight");
    assert_clean_solid(&straight);
    assert!(right_tip(&straight) > 2.0 + 1e-6, "straight falloff reaches across the gap");
    opts.prop.connected = true;
    // Blender's Connected Only measures straight across a face, so through the U-shaped n-gon
    // caps the inner tip corners are 1 away (moved by 0.3 x (1 - 1/1.5) = 0.1, measured equal
    // to Blender 5.1).
    let (across, _) = transform(&u, &tip, &opts).expect("connected");
    assert_clean_solid(&across);
    assert!(close(right_tip(&across), 2.1), "{}", right_tip(&across));
    // With triangulated caps the distance follows the surface round the gap.
    let ut = u.triangulated();
    let (along, stats) = transform(&ut, &tip, &opts).expect("connected");
    assert_clean_solid(&along);
    assert!(close(right_tip(&along), 2.0), "connected falloff does not jump the gap");
    assert!(stats.influenced > 0, "{stats:?}");

    // Random falloff is deterministic and never exceeds the linear weight.
    let s = make_sphere(1.0, 24, 12, 1);
    let sel = ElemSel::Verts(VertSelector::parse_simple("z>0.9").expect("verts"));
    let rnd = TransformOpts { translate: Vec3::new(0.0, 0.0, 0.2), prop: Prop::new(0.8, Falloff::Random), ..Default::default() };
    let lin = TransformOpts { prop: Prop::new(0.8, Falloff::Linear), ..rnd };
    let (a, _) = transform(&s, &sel, &rnd).expect("random");
    let (b, _) = transform(&s, &sel, &rnd).expect("random again");
    let (c, _) = transform(&s, &sel, &lin).expect("linear");
    assert_eq!(a.verts, b.verts);
    for i in 0..s.verts.len() {
        assert!(a.verts[i].z - s.verts[i].z <= c.verts[i].z - s.verts[i].z + 1e-12);
    }
}
