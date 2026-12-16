//! Which way sheets built from paths face (one rule, checked by signed volume about the origin):
//! a sheet swept from a path faces (path direction) x (sweep direction); a bridge between closed
//! loops faces away from the loops' axis; `flip=true` reverses a sheet. Blender volumes from QA
//! round 3 (Blender 5.1), where Blender has a rule.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn vols(src: &str) -> Vec<(String, f64)> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{}", obs.text);
    src.lines()
        .filter_map(|l| l.split_once('=').map(|(n, _)| n.trim().to_string()))
        .map(|n| {
            let v = s.get_part(&n).expect("named part exists").signed_volume();
            (n, v)
        })
        .collect()
}

fn check(src: &str, want: &[(&str, f64)]) {
    let got = vols(src);
    for (n, w) in want {
        let g = got.iter().find(|(k, _)| k == n).expect("part was built").1;
        assert!((g - w).abs() < 1e-4, "{n}: signed volume {g}, want {w}");
    }
}

#[test]
fn spun_paths_face_path_cross_sweep_like_blender_spin() {
    // Blender: Spin -360 degrees (= Marmor +360, the right-hand turn): -2.590259 and -1.885618.
    check(
        "lathe = [(0.5,0,0),(1,0,0.2),(1,0,0.8),(0.6,0,1.2)] | spin(360, 24)\n\
         wall = [(1,0,0),(1,0,1)] | spin(360, 8)\n\
         down = [(1,0,1),(1,0,0)] | spin(360, 8)\n\
         back = [(1,0,0),(1,0,1)] | spin(-360, 8)\n\
         flipped = [(0.5,0,0),(1,0,0.2),(1,0,0.8),(0.6,0,1.2)] | spin(360, 24, flip=true)",
        &[("lathe", -2.590259), ("wall", -1.885618), ("down", 1.885618), ("back", 1.885618), ("flipped", 2.590259)],
    );
}

#[test]
fn extruded_paths_face_path_cross_offset() {
    // A counter-clockwise circle pushed up: the tube faces out (Blender's circle: 1.885618).
    check(
        "tube = circle(1, 8, fill=\"none\") | extrude_edges((0,0,1))\n\
         down = circle(1, 8, fill=\"none\") | extrude_edges((0,0,-1))\n\
         flipped = circle(1, 8, fill=\"none\") | extrude_edges((0,0,1), flip=true)",
        &[("tube", 1.885618), ("down", -1.885618), ("flipped", -1.885618)],
    );
}

#[test]
fn bridges_of_closed_loops_face_out_in_every_mode() {
    // Blender's bridge facing follows its loop order: pairs +3.771236, frustum +1.414214, but the
    // closed chain faces in. Marmor: always out.
    let up = "circle(1, 8, fill=\"none\")";
    check(
        &format!(
            "two = {up} | bridge({up} | move(0,0,1))\n\
             down = {up} | move(0,0,1) | bridge({up})\n\
             frustum = {up} | bridge(circle(0.5, 8, fill=\"none\") | move(0,0,1))\n\
             pairs = {up} | bridge([{up} | move(0,0,1), {up} | move(0,0,3), {up} | move(0,0,4)], mode=\"pairs\")\n\
             chain = {up} | bridge([{up} | move(0,0,1), {up} | move(0,0,3)])\n\
             flipped = {up} | bridge({up} | move(0,0,1), flip=true)"
        ),
        &[
            ("two", 1.885618),
            ("down", 1.885618),
            ("frustum", std::f64::consts::SQRT_2),
            ("pairs", 3.771236),
            ("chain", 5.656854),
            ("flipped", -1.885618),
        ],
    );
    // Closed chains make solids, which face outward.
    let v = vols(&format!("ring = {up} | bridge([{up} | move(0,0,1), circle(1.5, 8, fill=\"none\") | move(0,0,2)], mode=\"closed\")"));
    assert!(v[0].1 > 0.0, "{v:?}");
}

#[test]
fn flip_is_refused_on_solids_and_paths() {
    let mut s = Scene::new();
    let e = eval_script(&mut s, Dialect::Pipe, "p = [(0,0,0),(1,0,0)] | extrude_verts((0,1,0), at=\"end\", flip=true)").unwrap_err();
    assert!(e.contains("flip"), "{e}");
}
