//! The note about new faces that got (0, 0) UVs names the part and the ops, once per part
//! (it printed once per op with neither, e.g. four times for output/tent/tent.marmor's frame).
//! The tool is a loft without its UV map (`calc_uvs=false`): a loft has one by default.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const LOFT: &str = "loft([(0, [(-0.3,-0.2), (0.3,-0.2), (0.3,0.2), (-0.3,0.2)]), (0.2, [(-0.2,-0.1), (0.2,-0.1), (0.2,0.1), (-0.2,0.1)])], exact=true, calc_uvs=false)";

fn notes(src: &str) -> Vec<String> {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{e}"));
    obs.text.lines().filter_map(|l| l.trim_start().strip_prefix("query: ")).map(str::to_string).collect()
}

#[test]
fn unset_uv_note_names_part_and_ops_once_per_part() {
    let src = format!(
        "a = box(2, 2, 1)\n  | add({LOFT} | move(0.5, 0.5, 0.4))\n  | add({LOFT} | move(-0.5, -0.5, 0.4))\na = a | add({LOFT} | move(0.5, -0.5, 0.4))\nb = box(1, 1, 1) | add({LOFT} | move(0, 0, 0.4))"
    );
    let n: Vec<String> = notes(&src).into_iter().filter(|n| n.contains("no old face")).collect();
    assert_eq!(n.len(), 2, "{n:#?}");
    assert!(n[0].starts_with("marks: part 'a': ") && n[0].contains("line 2: | add()") && n[0].contains("line 3: | add()") && n[0].contains("line 4: | add()"), "{}", n[0]);
    assert!(n[1].starts_with("marks: part 'b': ") && n[1].contains("line 5: | add()"), "{}", n[1]);
}
