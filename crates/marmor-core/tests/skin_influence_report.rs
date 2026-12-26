use marmor_core::armature::{joints_weights, skin_influence_report};
use marmor_core::attributes::{self, Bone};
use marmor_core::math::Vec3;
use marmor_core::primitives::make_box;
use marmor_core::vgroups::Group;

fn bone(i: usize) -> Bone {
    Bone {
        name: format!("joint{i}"),
        head: Vec3::ZERO,
        tail: Vec3::new(0.0, 0.0, 1.0),
        parent: None,
        ext: Default::default(),
    }
}

#[test]
fn distinguishes_losses_hidden_by_normalization() {
    let mut mesh = make_box(1.0, 1.0, 1.0, 1);
    let counts = [6, 4, 5, 1, 0, 2, 3, 0];
    attributes::set_bones(&mut mesh, (0..6).map(bone).collect());
    for i in 0..7 {
        let mut group = Group::open(&mut mesh, &format!("joint{i}")).expect("group");
        for (point, &count) in counts.iter().enumerate() {
            // The final group is unrelated to the armature.
            group.set(point, if i < count || i == 6 { 1.0 } else { 0.0 });
        }
        group.write(&mut mesh);
    }
    let packed = joints_weights(&mesh).expect("skin");
    assert_eq!(packed.0[0], packed.0[1]);
    assert_eq!(packed.1[0], packed.1[1]);
    assert_eq!(packed.0[3], packed.0[4]);
    assert_eq!(packed.1[3], packed.1[4]);
    let report = skin_influence_report(&mesh).expect("report").expect("rig");
    assert_eq!(report.positive_per_point, counts);
    assert_eq!(report.truncated_points, 2);
    assert_eq!(report.omitted_influences, 3);
    assert_eq!(report.fallback_points, 2);
    assert_eq!(joints_weights(&mesh).expect("skin"), packed);
}

#[test]
fn distinguishes_missing_armature_from_missing_groups() {
    let mut mesh = make_box(1.0, 1.0, 1.0, 1);
    assert!(skin_influence_report(&mesh).expect("geometry").is_none());
    attributes::set_bones(&mut mesh, vec![bone(0)]);
    let report = skin_influence_report(&mesh).expect("report").expect("rig");
    assert_eq!(report.fallback_points, mesh.verts.len());
    assert_eq!(report.omitted_influences, 0);
}

#[test]
fn rejects_ambiguous_weight_layers() {
    let mut mesh = make_box(1.0, 1.0, 1.0, 1);
    attributes::set_bones(&mut mesh, vec![bone(0), bone(1)]);
    let mut group = Group::open(&mut mesh, "joint1").expect("group");
    group.set(0, 1.0);
    group.write(&mut mesh);
    let mut duplicate = attributes::layer(&mesh, "joint1").expect("layer").clone();
    duplicate.data.fill(0.0);
    mesh.attrs.layers.push(duplicate);
    assert!(skin_influence_report(&mesh)
        .expect_err("ambiguous weights")
        .contains("duplicate"));
}

#[test]
fn rejects_stale_and_invalid_weights() {
    let mut mesh = make_box(1.0, 1.0, 1.0, 1);
    attributes::set_bones(&mut mesh, vec![bone(0)]);
    let mut group = Group::open(&mut mesh, "joint0").expect("group");
    group.set(0, 1.0);
    group.write(&mut mesh);
    let layer = mesh
        .attrs
        .layers
        .iter_mut()
        .find(|l| l.name == "joint0")
        .expect("layer");
    layer.data[0] = f32::NAN;
    assert!(skin_influence_report(&mesh)
        .expect_err("weight")
        .contains("point 0"));
    mesh.faces.pop();
    assert!(skin_influence_report(&mesh)
        .expect_err("topology")
        .contains("topology"));
}
