//! `armature` / `pose` in Marmor-Pipe (parity backlog D11).

use marmor_core::fmath::Fmath;
use marmor_core::attributes as at;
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

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

#[test]
fn armature_pose_and_bones_follow_moves() {
    let (s, text) = run(
        "leg = box(0.4, 0.4, 4) | subdivide(2) | armature(bones=[(\"lower\", (0,0,-2), (0,0,0)), (\"upper\", (0,0,0), (0,0,2), \"lower\")])\n\
         bent = leg | pose(\"upper\", (90, 0, 0))\n\
         moved = leg | move(1, 0, 0) | subdivide(1)\n\
         half = leg | pose([(\"upper\", (45, 0, 0))])\n\
         top = leg | mask(bones=[\"upper\"], threshold=0.5)",
    );
    assert!(text.contains("armature: 2 bones (lower, upper)"), "{text}");
    assert!(text.contains("upper(vgroup)"), "{text}");
    let (leg, bent) = (part(&s, "leg"), part(&s, "bent"));
    let lo = at::point_weights(leg, "lower").unwrap();
    let up = at::point_weights(leg, "upper").unwrap();
    for (i, (p, q)) in leg.verts.iter().zip(&bent.verts).enumerate() {
        let want = *p * lo[i] + Vec3::new(p.x, -p.z, p.y) * up[i];
        assert!((*q - want).len() < 1e-5, "vertex {i}");
    }
    // pose triangulates the bent quads but keeps the vertex numbering: weights carry by index.
    assert_eq!(at::point_weights(bent, "upper"), Some(up));
    assert!(!text.contains("nearest neighbours"), "{text}");
    assert!(bent.aabb().min.y < -1.8, "the upper half swings to -y: {:?}", bent.aabb());
    let mb = at::bones(part(&s, "moved"));
    assert_eq!(mb.len(), 2);
    assert!((mb[0].head - Vec3::new(1.0, 0.0, -2.0)).len() < 1e-9, "bones follow the move: {:?}", mb[0].head);
    assert!(at::point_weights(part(&s, "moved"), "upper").is_some(), "groups survive subdivision");
    let hb = at::bones(part(&s, "half"));
    let c = 45f64.to_radians().fcos();
    assert!((hb[1].tail - Vec3::new(0.0, -2.0 * c, 2.0 * c)).len() < 1e-9, "{:?}", hb[1].tail);

    // Armature mask: only the upper half (vertices weighing more on the upper bone) stays.
    let top = part(&s, "top");
    assert!(top.surface && top.aabb().min.z > 0.0 && (top.aabb().max.z - 2.0).abs() < 1e-9, "{:?}", top.aabb());
    let e = err("b = box(1,1,1) | pose(\"arm\", (0, 0, 10))");
    assert!(e.contains("no armature"), "{e}");
    let e = err("b = box(1,1,1) | armature(bones=[(\"a\", (0,0,0), (0,0,1)), (\"b\", (0,0,1), (0,0,2), \"c\")])");
    assert!(e.contains("parent 'c'"), "{e}");
    let e = err("b = box(1,1,1) | armature(bones=[(\"a\", (0,0,0), (0,0,1))]) | pose(\"nope\", (0,0,1))");
    assert!(e.contains("no bone 'nope'"), "{e}");
}

#[test]
fn bones_from_the_joint_hierarchy() {
    let (s, text) = run(
        "base = box(1, 1, 1) | pivot((0, 0, 0))\n\
         arm = box(0.3, 0.3, 2, at=(0, 0, 1.5)) | joint(\"base\", \"revolute\", (1, 0, 0), pivot=(0, 0, 0.5))\n\
         body = box(0.3, 0.3, 3, at=(0, 0, 1)) | subdivide(2) | armature(bones=\"joints\")",
    );
    assert!(text.contains("armature: 2 bones (base, arm)"), "{text}");
    let b = at::bones(part(&s, "body"));
    assert_eq!(b[0].name, "base");
    assert_eq!(b[1].parent, Some(0));
    assert!((b[0].tail - Vec3::new(0.0, 0.0, 0.5)).len() < 1e-9, "base tail at its child's pivot: {:?}", b[0].tail);
}

#[test]
fn preserve_volume_envelope_heat_and_scene_skin() {
    let (s, text) = run(
        "bar = box(0.4, 0.4, 4) | subdivide(2) | armature(bones=[(\"lower\", (0,0,-2), (0,0,0)), (\"upper\", (0,0,0), (0,0,2), \"lower\")], weights=\"heat\") | move(3, 0, 0)\n\
         lbs = bar | pose(\"upper\", (90, 0, 0))\n\
         dqs = bar | pose(\"upper\", (90, 0, 0), preserve_volume=true)\n\
         env = box(0.4, 0.4, 4) | subdivide(2) | armature(bones=[(\"lower\", (0,0,-2), (0,0,0)), (\"upper\", (0,0,0), (0,0,2), \"lower\")], weights=\"envelope\", envelope=(0.1, 0.05, 0.25))\n\
         other = box(1, 1, 1)",
    );
    assert!(text.contains("weights heat"), "{text}");
    // Dual quaternions keep the joint ring's distance from the bend axis; linear blending shrinks it.
    let (bar, lbs, dqs) = (part(&s, "bar"), part(&s, "lbs"), part(&s, "dqs"));
    let axis = |p: Vec3| ((p.y).powi(2) + (p.z).powi(2)).sqrt();
    let ring: Vec<usize> = (0..bar.verts.len()).filter(|&i| bar.verts[i].z.abs() < 1e-9).collect();
    assert!(!ring.is_empty());
    for &i in &ring {
        let r0 = axis(bar.verts[i]);
        if r0 < 1e-9 {
            continue; // on the bend axis: fixed either way
        }
        assert!(axis(dqs.verts[i]) > axis(lbs.verts[i]) + 0.01, "v{i}");
        assert!((axis(dqs.verts[i]) - r0).abs() < 1e-6, "v{i}: {} vs {r0}", axis(dqs.verts[i]));
    }
    let up = at::point_weights(part(&s, "env"), "upper").unwrap();
    assert!(up.iter().all(|&w| (0.0..=1.0).contains(&w)) && up.contains(&1.0));
}

#[test]
fn a_pose_may_touch_itself_when_asked() {
    let limb = "leg = cyl(0.3, 4, segs=16) | loop_cut((0.3,0,0), cuts=9) | armature(bones=[(\"low\", (0,0,-2), (0,0,0)), (\"up\", (0,0,0), (0,0,2), \"low\")])\n";
    let e = err(&format!("{limb}bent = leg | pose(\"up\", (170, 0, 0))"));
    assert!(e.contains("passes through itself") && e.contains("contact=true"), "{e}");
    let (s, text) = run(&format!("{limb}bent = leg | pose(\"up\", (170, 0, 0), contact=true)\nsoft = leg | pose(\"up\", (30, 0, 0), contact=true)"));
    assert_eq!(text.matches("the skin meets itself").count(), 1, "{text}");
    assert!(part(&s, "bent").aabb().max.z < 0.6, "folded down");
    assert!(part(&s, "soft").faces.len() == part(&s, "leg").faces.len());
}
