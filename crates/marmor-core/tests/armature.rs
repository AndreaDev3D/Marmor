//! Armature skinning (parity backlog D11): automatic weights, linear-blend skinning, bones that
//! follow whole-part moves, and the `.glb` skin read back from the written bytes.

use marmor_core::armature as arm;
use marmor_core::attributes::{self as at, Bone};
use marmor_core::export::write_glb_bytes;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;

fn leg() -> (PolyMesh, Vec<Bone>) {
    let b = make_box(0.4, 0.4, 4.0, 1);
    let m = marmor_core::mesh_tools::subdivide(&b, 2, 1_000_000, 1).expect("test fixture is valid");
    let bones = vec![
        Bone { name: "lower".into(), head: Vec3::new(0.0, 0.0, -2.0), tail: Vec3::ZERO, parent: None, ext: Default::default() },
        Bone { name: "upper".into(), head: Vec3::ZERO, tail: Vec3::new(0.0, 0.0, 2.0), parent: Some(0), ext: Default::default() },
    ];
    (m, bones)
}

fn glb_parts(bytes: &[u8]) -> (serde_json::Value, Vec<u8>) {
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().expect("test fixture is valid")) as usize;
    let jlen = u32_at(12);
    let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + jlen]).expect("test fixture is valid");
    let blen = u32_at(20 + jlen);
    (json, bytes[28 + jlen..28 + jlen + blen].to_vec())
}

fn view<'a>(json: &serde_json::Value, bin: &'a [u8], acc: usize) -> (&'a [u8], usize) {
    let a = &json["accessors"][acc];
    let bv = &json["bufferViews"][a["bufferView"].as_u64().expect("test fixture has the expected element") as usize];
    let off = bv["byteOffset"].as_u64().expect("test fixture has the expected element") as usize;
    let len = bv["byteLength"].as_u64().expect("test fixture has the expected element") as usize;
    (&bin[off..off + len], a["count"].as_u64().expect("test fixture has the expected element") as usize)
}

#[test]
fn automatic_weights_and_linear_blend_pose() {
    let (mut m, bones) = leg();
    arm::check_bones(&bones).unwrap();
    arm::auto_weights(&mut m, &bones, 2.0).unwrap();
    at::set_bones(&mut m, bones.clone());
    let lo = at::point_weights(&m, "lower").unwrap();
    let up = at::point_weights(&m, "upper").unwrap();
    for (i, p) in m.verts.iter().enumerate() {
        assert!((lo[i] + up[i] - 1.0).abs() < 1e-6, "weights sum to 1");
        if p.z < -1.5 {
            assert!(lo[i] > 0.95, "bottom follows the lower bone: {}", lo[i]);
        }
        if p.z > 1.5 {
            assert!(up[i] > 0.95, "top follows the upper bone: {}", up[i]);
        }
    }
    // Upper bone 90 degrees about X at its head: R(x, y, z) = (x, -z, y).
    let posed = arm::pose(&m, &[("upper".into(), Vec3::new(90.0, 0.0, 0.0))]).unwrap();
    for (i, (p, q)) in m.verts.iter().zip(&posed.verts).enumerate() {
        let r = Vec3::new(p.x, -p.z, p.y);
        let want = *p * lo[i] + r * up[i];
        assert!((*q - want).len() < 1e-5, "vertex {i}: {q:?} vs {want:?}");
    }
    let pb = at::bones(&posed);
    assert!((pb[1].tail - Vec3::new(0.0, -2.0, 0.0)).len() < 1e-9, "posed tail {:?}", pb[1].tail);
    assert!((pb[0].tail - Vec3::ZERO).len() < 1e-12, "lower bone does not move");
    // A child follows its parent: bend the lower bone and the upper tail swings with it.
    let posed2 = arm::pose(&m, &[("lower".into(), Vec3::new(0.0, 90.0, 0.0))]).unwrap();
    // Ry(90) about (0,0,-2): (x, y, z+2) -> (z+2, y, -x) - (0,0,2)... tail (0,0,2) -> (4, 0, -2).
    assert!((at::bones(&posed2)[1].tail - Vec3::new(4.0, 0.0, -2.0)).len() < 1e-9, "{:?}", at::bones(&posed2)[1].tail);
    assert!(arm::pose(&m, &[("nope".into(), Vec3::ZERO)]).unwrap_err().contains("no bone 'nope'"));
    let bad = vec![Bone { name: "a".into(), head: Vec3::ZERO, tail: Vec3::ZERO, parent: None, ext: Default::default() }];
    assert!(arm::check_bones(&bad).is_err());
}

#[test]
fn skin_is_exported_with_joints_weights_and_inverse_bind_matrices() {
    let (mut m, bones) = leg();
    arm::auto_weights(&mut m, &bones, 2.0).unwrap();
    at::set_bones(&mut m, bones);
    let (json, bin) = glb_parts(&write_glb_bytes(&m, false).unwrap());
    let skin = &json["skins"][0];
    assert_eq!(skin["joints"], serde_json::json!([1, 2]));
    assert_eq!(json["nodes"][0]["skin"], 0);
    assert_eq!(json["nodes"][1]["name"], "lower");
    assert_eq!(json["nodes"][1]["children"], serde_json::json!([2]));
    assert_eq!(json["nodes"][2]["translation"], serde_json::json!([0.0, 0.0, 2.0]));
    // Inverse bind matrices: translations by minus each head.
    let (ibm, n) = view(&json, &bin, skin["inverseBindMatrices"].as_u64().unwrap() as usize);
    assert_eq!(n, 2);
    let f: Vec<f32> = ibm.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(&f[12..15], &[0.0, 0.0, 2.0]);
    assert_eq!(&f[16 + 12..16 + 15], &[0.0, 0.0, 0.0]);
    let prim = &json["meshes"][0]["primitives"][0];
    let ja = prim["attributes"]["JOINTS_0"].as_u64().expect("JOINTS_0") as usize;
    let wa = prim["attributes"]["WEIGHTS_0"].as_u64().expect("WEIGHTS_0") as usize;
    assert_eq!(json["accessors"][ja]["componentType"], 5123);
    let (pos, np) = view(&json, &bin, prim["attributes"]["POSITION"].as_u64().unwrap() as usize);
    let (jb, nj) = view(&json, &bin, ja);
    let (wb, nw) = view(&json, &bin, wa);
    assert_eq!((nj, nw), (np, np));
    let pz: Vec<f32> = pos.chunks(12).map(|c| f32::from_le_bytes(c[8..12].try_into().unwrap())).collect();
    for i in 0..np {
        let w: Vec<f32> = wb[i * 16..i * 16 + 16].chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let j: Vec<u16> = jb[i * 8..i * 8 + 8].chunks(2).map(|c| u16::from_le_bytes(c.try_into().unwrap())).collect();
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        // The strongest joint: lower below the knee, upper above.
        let strongest = j[0];
        if pz[i] < -0.5 {
            assert_eq!(strongest, 0);
        } else if pz[i] > 0.5 {
            assert_eq!(strongest, 1);
        }
    }
}

#[test]
fn preserve_volume_blends_dual_quaternions() {
    // A vertex at the joint, half on each bone, with the upper bone bent 90 degrees about X:
    // linear blending pulls it to the chord midpoint (radius 0.2 -> 0.141), dual quaternions
    // rotate it by half the angle and keep the radius (Blender's Preserve Volume).
    let (mut m, bones) = leg();
    at::set_bones(&mut m, bones);
    let v = (0..m.verts.len()).find(|&i| m.verts[i].z.abs() < 1e-9 && (m.verts[i] - Vec3::new(0.2, 0.2, 0.0)).len() < 1e-9).unwrap();
    for (g, w) in [("lower", 0.5), ("upper", 0.5)] {
        let pairs: Vec<(usize, f64)> = (0..m.verts.len()).map(|i| (i, if m.verts[i].z > 0.1 { (g == "upper") as u8 as f64 } else if m.verts[i].z < -0.1 { (g == "lower") as u8 as f64 } else { w })).collect();
        marmor_core::vgroups::assign(&mut m, g, &pairs, marmor_core::vgroups::AssignMode::Replace).unwrap();
    }
    let rot = [("upper".to_string(), Vec3::new(90.0, 0.0, 0.0))];
    let lbs = arm::pose_with(&m, &rot, false).unwrap();
    let dqs = arm::pose_with(&m, &rot, true).unwrap();
    let r = |p: Vec3| (p.y * p.y + p.z * p.z).sqrt();
    assert!((lbs.verts[v] - Vec3::new(0.2, 0.1, 0.1)).len() < 1e-12, "{:?}", lbs.verts[v]);
    let s = 0.2 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((dqs.verts[v] - Vec3::new(0.2, s, s)).len() < 1e-12, "{:?}", dqs.verts[v]);
    assert!((r(dqs.verts[v]) - 0.2).abs() < 1e-12 && r(lbs.verts[v]) < 0.15);
    // Rigid parts move identically under both.
    for i in 0..m.verts.len() {
        if m.verts[i].z.abs() > 0.1 {
            assert!((lbs.verts[i] - dqs.verts[i]).len() < 1e-12);
        }
    }
}

#[test]
fn envelope_and_heat_weights() {
    // Blender's envelope falloff: radius 0.1 -> 0.05 along the bone, 0.25 falloff.
    let f = arm::envelope_factor(Vec3::new(0.2, 0.0, 1.0), Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0), 0.1, 0.05, 0.25);
    assert!((f - 0.75).abs() < 1e-12, "{f}");
    assert_eq!(arm::envelope_factor(Vec3::new(0.5, 0.0, 1.0), Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0), 0.1, 0.05, 0.25), 0.0);
    assert_eq!(arm::envelope_factor(Vec3::new(0.0, 0.0, 2.04), Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0), 0.1, 0.05, 0.25), 1.0);
    let (mut m, bones) = leg();
    arm::envelope_weights(&mut m, &bones, 0.1, 0.05, 0.25).unwrap();
    let up = at::point_weights(&m, "upper").unwrap();
    for (i, p) in m.verts.iter().enumerate() {
        let want = arm::envelope_factor(*p, bones[1].head, bones[1].tail, 0.1, 0.05, 0.25);
        assert!((up[i] - want).abs() < 1e-6, "v{i}: {} vs {want}", up[i]);
    }
    // Bone heat on the symmetric bar: ends follow one bone, the middle ring is shared 50/50.
    let (mut h, bones) = leg();
    assert!(arm::heat_weights(&mut h, &bones).unwrap().is_none());
    let (lo, up) = (at::point_weights(&h, "lower").unwrap(), at::point_weights(&h, "upper").unwrap());
    for (i, p) in h.verts.iter().enumerate() {
        assert!((0.0..=1.0 + 1e-9).contains(&lo[i]) && (0.0..=1.0 + 1e-9).contains(&up[i]));
        if p.z > 1.9 {
            assert!(up[i] > 0.99 && lo[i] == 0.0, "top v{i}: {} {}", up[i], lo[i]);
        }
        if p.z.abs() < 1e-9 {
            assert!((up[i] - 0.5).abs() < 1e-6 && (lo[i] - 0.5).abs() < 1e-6, "joint v{i}: {} {}", up[i], lo[i]);
        }
    }
}

#[test]
fn scene_glb_writes_a_skin_per_skinned_part() {
    let (mut m, bones) = leg();
    arm::auto_weights(&mut m, &bones, 2.0).unwrap();
    at::set_bones(&mut m, bones);
    for p in &mut m.verts {
        p.x += 3.0;
    }
    let mut b = m.attrs.bones.clone();
    for x in &mut b {
        x.head.x += 3.0;
        x.tail.x += 3.0;
    }
    at::set_bones(&mut m, b);
    let mut s = marmor_core::scene::Scene::new();
    s.set_part("bar", m).unwrap();
    s.set_part("other", make_box(1.0, 1.0, 1.0, 1)).unwrap();
    let bytes = s.export_scene_glb_bytes(true).unwrap();
    let (json, bin) = glb_parts(&bytes);
    let skins = json["skins"].as_array().expect("skins written");
    assert_eq!(skins.len(), 1);
    let nodes = json["nodes"].as_array().unwrap();
    let bar = nodes.iter().find(|n| n["name"] == "bar").unwrap();
    assert_eq!(bar["skin"], 0);
    assert!(nodes.iter().find(|n| n["name"] == "other").unwrap().get("skin").is_none());
    let joints: Vec<&str> = skins[0]["joints"].as_array().unwrap().iter().map(|j| nodes[j.as_u64().unwrap() as usize]["name"].as_str().unwrap()).collect();
    assert_eq!(joints, vec!["lower", "upper"]);
    // Root joint at the lower bone's head in glTF Y-up (x, z, -y); child relative to it.
    let lower = &nodes[skins[0]["joints"][0].as_u64().unwrap() as usize];
    let t: Vec<f64> = lower["translation"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert!((t[0] - 3.0).abs() < 1e-6 && (t[1] + 2.0).abs() < 1e-6 && t[2].abs() < 1e-6, "{t:?}");
    let (ibm, n) = view(&json, &bin, skins[0]["inverseBindMatrices"].as_u64().unwrap() as usize);
    assert_eq!(n, 2);
    let f = |k: usize| f32::from_le_bytes(ibm[k * 4..k * 4 + 4].try_into().unwrap());
    assert!((f(12) + 3.0).abs() < 1e-6 && (f(13) - 2.0).abs() < 1e-6, "inverse bind = translation to the head");
    let mesh = &json["meshes"][bar["mesh"].as_u64().unwrap() as usize];
    let attrs = &mesh["primitives"][0]["attributes"];
    let (w, cnt) = view(&json, &bin, attrs["WEIGHTS_0"].as_u64().unwrap() as usize);
    assert!(cnt > 0 && attrs.get("JOINTS_0").is_some());
    for v in 0..cnt {
        let s: f32 = (0..4).map(|c| f32::from_le_bytes(w[(v * 4 + c) * 4..(v * 4 + c) * 4 + 4].try_into().unwrap())).sum();
        assert!((s - 1.0).abs() < 1e-5);
    }
}

#[test]
fn invalid_armatures_are_rejected_before_pose_or_export() {
    let (mut mesh, mut bones) = leg();
    let mut invalid = |bones: &[Bone]| {
        at::set_bones(&mut mesh, bones.to_vec());
        assert!(arm::pose(&mesh, &[]).is_err());
        assert!(write_glb_bytes(&mesh, true).is_err());
    };
    for parent in [Some(1), Some(usize::MAX)] {
        bones[1].parent = parent;
        invalid(&bones);
    }
    bones[1].parent = Some(0);
    bones[0].parent = Some(1);
    invalid(&bones);
    bones[0].parent = None;
    bones[1].name = bones[0].name.clone();
    invalid(&bones);
    bones[1].name = "tip".into();
    bones[1].ext.pose.scale[0] = f64::NAN;
    invalid(&bones);
    bones[1].ext.pose.scale[0] = 1.0;
    bones[1].tail = bones[1].head;
    invalid(&bones);
    bones[1].head.x = -f64::MAX;
    bones[1].tail.x = f64::MAX;
    invalid(&bones);
    bones[1].tail.z = f64::INFINITY;
    invalid(&bones);
}

#[test]
fn glb_checks_global_and_parent_relative_joint_range() {
    let (mut mesh, mut bones) = leg();
    for x in [1e40, 2e38] {
        for (i, b) in bones.iter_mut().enumerate() {
            b.head.x = if i == 0 { x } else { -x };
            b.tail.x = b.head.x;
        }
        at::set_bones(&mut mesh, bones.clone());
        assert!(write_glb_bytes(&mesh, true).unwrap_err().contains("f32"));
    }
}
