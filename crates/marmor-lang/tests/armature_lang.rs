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
fn joints_keep_left_to_right_pass_order_and_child_average() {
    let (s, _) = run(
        r#"z = box(1,1,1) | pivot((0,0,0))
           b = box(1,1,1) | joint("z", "revolute", (1,0,0), pivot=(0,0,2))
           a = box(1,1,1) | joint("b", "revolute", (1,0,0), pivot=(0,0,3))
           c = box(1,1,1) | joint("b", "revolute", (1,0,0), pivot=(2,0,3))
           body = box(1,1,1) | armature(bones="joints")"#,
    );
    let bones = at::bones(part(&s, "body"));
    let order: Vec<_> = bones.iter().map(|b| (b.name.as_str(), b.parent)).collect();
    assert_eq!(order, [("z", None), ("b", Some(0)), ("c", Some(1)), ("a", Some(1))]);
    assert_eq!(bones[1].tail, Vec3::new(1.0, 0.0, 3.0));
}

fn rig(count: usize, deep: bool) -> String {
    let bones = (0..count).map(|i| {
        let parent = if i == 0 { String::new() } else { format!(",\"j{}\"", if deep { i-1 } else { 0 }) };
        format!("(\"j{i}\",(0,0,{i}),(0,0,{}){parent})", i+1)
    }).collect::<Vec<_>>().join(",");
    format!("body = box(1,1,1,calc_uvs=false) | armature(bones=[{bones}],weights=\"none\")")
}

#[test]
fn large_armatures_keep_hierarchy_without_allocating_empty_groups() {
    for n in [1, 128, 129, 255, 256, 257, 342, 875, 1024, 2048, 4096] {
        for deep in [false, true] {
            let (s, _) = run(&format!("{} | move(1,0,0) | vgroup(\"j{}\")", rig(n, deep), n-1));
            let m = part(&s, "body");
            assert_eq!(at::bones(m).len(), n);
            let last = &at::bones(m)[n-1];
            assert_eq!(last.head.x, 1.0);
            if n > 1 {
                assert_eq!(last.parent, Some(if deep { n-2 } else { 0 }));
            }
            assert_eq!(at::vertex_groups(m).len(), if n <= 128 { n } else { 1 });
        }
    }
    assert!(err(&rig(4097, true)).contains("4096 bones"));
}

#[test]
fn glb_warns_about_loss_on_the_final_weights() {
    let mut src = rig(12, false);
    assert!(run(&src).1.contains("joint 0"));
    for i in 0..4 {
        src.push_str(&format!(" | vgroup(\"j{i}\",weight=0.5)"));
    }
    assert!(!run(&src).1.contains("WARN"));
    let (s, text) = run(&format!("{src} | vgroup(\"j4\",weight=0.5)"));
    assert!(text.contains("four strongest"), "{text}");
    let m = part(&s, "body");
    assert_eq!(at::point_weights(m, "j4").unwrap()[0], 0.5);
    let (j, w) = marmor_core::armature::joints_weights(m).unwrap();
    assert_eq!(j[0], [0, 1, 2, 3]);
    assert_eq!(w[0], [0.25; 4]);
}
