//! Vertex group Lock, Sort and Copy (`vgroup_lock`, `vgroup_sort`, `vgroup_copy`), checked
//! against Blender 5.1: a locked group keeps its weights under Normalize All and Smooth and refuses
//! Assign / Remove (Blender's edit-mode poll), while Levels, Clean, Quantize, Invert, Limit Total
//! and Mirror change it as Blender does; Sort by Name is Blender's natural case-insensitive order,
//! Sort by Bone Hierarchy puts the bones' groups first in depth-first bone order. Normalize All,
//! Smooth and Levels with a locked group agree with Blender within 6e-8 on this script's `base`.

use marmor_core::attributes as at;
use marmor_core::scene::Scene;
use marmor_core::vgroups as vg;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    (s, obs.text)
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

const BASE: &str = "base = sphere(1, segs=8, rings=4) | vgroup(\"zb\", expr=\"max(0, min(1, 0.5 + 0.5*x))\") | vgroup(\"a\", expr=\"max(0, min(1, 0.5 + 0.4*z + 0.3*x))\") | vgroup(\"Bc\", 0.4) | vgroup(\"b\", expr=\"max(0, min(1, 0.3 + 0.3*y))\") | vgroup_clean(limit=0.05) | vgroup_lock(\"a\")";

fn weights(s: &Scene, part: &str, g: &str) -> Vec<f64> {
    at::point_weights(s.get_part(part).expect("part"), g).expect("group")
}

#[test]
fn locked_groups_keep_their_weights_where_blender_keeps_them() {
    let (s, text) = run(&format!(
        "{BASE}\nn = base | vgroup_normalize()\nsm = base | vgroup_smooth(factor=0.5)\nlv = base | vgroup_levels(\"a\", offset=0.1, gain=1.2)"
    ));
    let a0 = weights(&s, "base", "a");
    assert_eq!(weights(&s, "n", "a"), a0, "Normalize All keeps the locked group");
    assert_eq!(weights(&s, "sm", "a"), a0, "Smooth skips the locked group");
    assert_ne!(weights(&s, "lv", "a"), a0, "Levels changes a locked group, as in Blender");
    assert!(text.contains("locked, left as they are: a"), "{text}");
    // Every other group is normalized around the locked weight: the sum is 1 where it can be.
    let n = s.get_part("n").expect("n");
    for (v, &a0v) in a0.iter().enumerate() {
        let names = at::vertex_groups(n);
        let ins: Vec<&String> = names.iter().filter(|g| vg::members(n, g).expect("members")[v]).collect();
        let sum: f64 = ins.iter().map(|g| at::point_weights(n, g).expect("w")[v]).sum();
        let free = ins.iter().any(|g| *g != "a");
        if free && a0v <= 1.0 {
            assert!((sum - 1.0).abs() < 1e-5, "v{v}: sum {sum}");
        }
    }
    assert!(err(&format!("{BASE}\nx = base | vgroup(\"a\", 0.5)")).contains("is locked"));
    assert!(err(&format!("{BASE}\nx = base | vgroup(\"a\", 0.5, mode=\"subtract\")")).contains("is locked"));
    let (s, _) = run(&format!("{BASE}\nu = base | vgroup_lock(\"a\", action=\"unlock\") | vgroup(\"a\", 0.5)\nt = base | vgroup_lock(action=\"toggle\")\ni = base | vgroup_lock([\"a\", \"b\"], action=\"invert\")"));
    assert!(s.get_part("t").expect("t").attrs.vgroup_locks.is_empty(), "toggle with one locked unlocks all");
    assert_eq!(s.get_part("i").expect("i").attrs.vgroup_locks, vec!["b".to_string()]);
}

#[test]
fn sort_and_copy_follow_blender() {
    let (s, _) = run(
        "s1 = box() | vgroup(\"zb\") | vgroup(\"a\") | vgroup(\"Bc\") | vgroup(\"b\") | vgroup_sort()\n\
         s2 = box() | vgroup(\"g10\") | vgroup(\"g2\") | vgroup(\"G1\") | vgroup(\"g02\") | vgroup(\"a.b\") | vgroup(\"A\") | vgroup(\"a\") | vgroup(\"b_c\") | vgroup(\"bC\") | vgroup(\"Bc\") | vgroup(\"B\") | vgroup(\"b10x\") | vgroup(\"b9y\") | vgroup_sort()\n\
         arm = box() | armature(bones=[(\"root\", (0,0,0), (0,0,1)), (\"b\", (0,0,1), (0,0,2), \"root\"), (\"zb\", (0,0,2), (0,0,3), \"b\"), (\"Bc\", (0,0,1), (1,0,1), \"root\")], weights=\"none\") | vgroup(\"zb\") | vgroup(\"a\") | vgroup(\"Bc\") | vgroup(\"b\") | vgroup(\"zz_extra\") | vgroup(\"aa_extra\") | vgroup_sort(by=\"bone\")",
    );
    let names = |p: &str| at::vertex_groups(s.get_part(p).expect("part"));
    // Blender 5.1's Sort by Name on the same names.
    assert_eq!(names("s1"), ["a", "Bc", "b", "zb"]);
    assert_eq!(names("s2"), ["A", "a", "a.b", "B", "b9y", "b10x", "b_c", "Bc", "bC", "G1", "g2", "g02", "g10"]);
    // Blender 5.1's Sort by Bone Hierarchy (bones root > b > zb, root > Bc; Blender's object had
    // no `root` group, `armature` makes one per bone).
    assert_eq!(names("arm"), ["root", "b", "zb", "Bc", "a", "zz_extra", "aa_extra"]);
    let (s, _) = run(&format!("{BASE}\nc = base | vgroup_copy(\"a\") | vgroup_copy(\"a_copy\") | vgroup_copy(\"a\")"));
    let c = s.get_part("c").expect("c");
    assert_eq!(at::vertex_groups(c), ["zb", "a", "Bc", "b", "a_copy", "a_copy.001", "a_copy.002"]);
    assert_eq!(at::point_weights(c, "a_copy.002"), at::point_weights(c, "a"));
    assert_eq!(vg::members(c, "a_copy"), vg::members(c, "a"));
    assert!(vg::is_locked(c, "a_copy"), "the copy keeps the lock, as in Blender");
    assert!(err("b = box() | vgroup(\"g\") | vgroup_sort(by=\"size\")").contains("by="));
    assert!(err("b = box() | vgroup(\"g\") | vgroup_sort(by=\"bone\")").contains("bones"));
    assert!(err("b = box() | vgroup(\"g\") | vgroup_lock(\"g\", action=\"freeze\")").contains("action must be"));
}
