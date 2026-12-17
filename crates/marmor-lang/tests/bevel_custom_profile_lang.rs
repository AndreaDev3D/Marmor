//! `bevel(..., profile=[points] | "preset")`: Blender 5.1's custom profile (Bevel modifier, profile
//! type Custom), every vertex of the result against Blender's own output on the same .obj files
//! (fixtures/custom_profile: the presets, a hand-made profile with vector, free and aligned handles,
//! the three sampling modes, a vertex bevel; and the arc miters, which follow the profile value).

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/custom_profile")
}

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src)?;
    if obs.ok {
        Ok(s)
    } else {
        Err(format!("{src}: not ok"))
    }
}

#[test]
fn custom_profiles_match_blender() {
    let text = std::fs::read_to_string(dir().join("blender.txt")).expect("fixture");
    let mut cases: Vec<(String, String, String, usize, Vec<Vec3>)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            let p: Vec<&str> = rest.split('|').collect();
            cases.push((p[0].into(), p[1].into(), p[2].into(), p[3].parse().expect("faces"), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("v ") {
            let c: Vec<f64> = rest.split_whitespace().map(|x| x.parse().expect("coord")).collect();
            cases.last_mut().expect("case").4.push(Vec3::new(c[0], c[1], c[2]));
        }
    }
    assert_eq!(cases.len(), 14);
    let one = |x: &[Vec3], y: &[Vec3]| x.iter().map(|p| y.iter().map(|q| (*p - *q).len()).fold(f64::INFINITY, f64::fmin)).fold(0.0, f64::fmax);
    for (name, file, call, faces, bl) in &cases {
        let path = dir().join(file).to_string_lossy().replace('\\', "/");
        let src = format!("b = load(\"{path}\", yup=false)\nr = b | {call}\n");
        let s = run(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = s.get_part("r").expect("part r");
        let d = one(&m.verts, bl).fmax(one(bl, &m.verts));
        assert!(
            m.verts.len() == bl.len() && m.faces.len() == *faces && d < 2e-6,
            "{name}: V {} / {} F {} / {faces}, {d:.2e} off Blender",
            m.verts.len(),
            bl.len(),
            m.faces.len()
        );
    }
}

#[test]
fn custom_profile_keywords() {
    let cube = "r = box(2, 2, 2) | ";
    // Every preset and its Blender name, a point list, and custom_profile= beside profile= (the
    // value then shapes the miter arcs only).
    for prof in ["\"line\"", "\"support_loops\"", "\"Support Loops\"", "\"cornice\"", "\"Cornice Molding\"", "\"crown\"", "\"crown_molding\"", "\"steps\""] {
        for segs in [1, 2, 3, 4, 7] {
            let src = format!("{cube}bevel(\"all\", 0.2, segs={segs}, profile={prof})");
            run(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
        }
    }
    run(&format!("{cube}bevel(\"all\", 0.2, segs=3, profile=0.7, custom_profile=[(1, 0), (0.5, 0.2, \"vector\"), (0, 1)])")).expect("custom_profile=");
    run(&format!("{cube}bevel(\"all\", 0.2, segs=3, profile=[(1, 0), (0.6, 0.6, \"free\", (0.7, 0.5), (0.5, 0.7)), (0, 1)], profile_sampling=\"even\")")).expect("free handles");
    // Refusals, each with the reason.
    let refused = |kw: &str, why: &str| {
        let src = format!("{cube}bevel(\"all\", 0.2, segs=3, {kw})");
        match run(&src) {
            Ok(_) => panic!("{src}: accepted"),
            Err(e) => assert!(e.contains(why), "{src}: {e}"),
        }
    };
    refused("profile=[(0.9, 0), (0, 1)]", "(1, 0)");
    refused("profile=[(1, 0), (0, 0.9)]", "(0, 1)");
    refused("profile=[(1, 0)]", "two");
    refused("profile=\"ogee\"", "ogee");
    refused("profile=\"steps\", custom_profile=\"line\"", "custom_profile");
    refused("profile_sampling=\"even\"", "profile_sampling");
    refused("profile=\"steps\", profile_sampling=\"curvy\"", "curvy");
    refused("profile=[(1, 0), (0.5, 0.5, \"bent\"), (0, 1)]", "bent");
    refused("profile=\"cornice\", mode=\"radius\"", "radius");
}

#[test]
fn custom_profile_doubles_are_welded() {
    // Support Loops repeats a sample and Steps folds onto the corner: Blender keeps zero-area faces
    // there; Marmor welds them, so the result is a clean solid with no two vertices at one point.
    for prof in ["\"support_loops\"", "\"steps\""] {
        for segs in [2, 4, 5, 8] {
            let src = format!("r = box(2, 2, 2) | bevel(\"all\", 0.3, segs={segs}, profile={prof})");
            let a = run(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
            let b = run(&src).expect("again");
            let (ma, mb) = (a.get_part("r").expect("r"), b.get_part("r").expect("r"));
            assert_eq!(ma.verts, mb.verts, "{src}: not deterministic");
            for (i, p) in ma.verts.iter().enumerate() {
                for q in &ma.verts[i + 1..] {
                    assert!((*p - *q).len() > 1e-7, "{src}: two vertices at {p:?}");
                }
            }
        }
    }
}

#[test]
fn weight_attribute_names() {
    // Blender's Edge Weight / Vertex Weight: limit="weight" reads any float attribute by name.
    let verts = |src: &str| run(src).unwrap_or_else(|e| panic!("{src}: {e}")).get_part("r").expect("r").verts.clone();
    let a = verts("r = box(2, 2, 2) | bevel_weight(\"top_rim\", 0.5) | bevel(0.2, segs=2, limit=\"weight\")");
    let b = verts("r = box(2, 2, 2) | attr(\"wear\", 0.5, domain=\"edge\", sel=\"top_rim\") | bevel(0.2, segs=2, limit=\"weight\", edge_weight=\"wear\")");
    assert_eq!(a, b);
    let a = verts("r = box(2, 2, 2) | bevel_weight(verts=\"z>0.9\", 0.5) | bevel(0.2, limit=\"weight\", affect=\"vertices\")");
    let b = verts("r = box(2, 2, 2) | attr(\"wear\", 0.5, domain=\"point\", sel=\"z>0.9\") | bevel(0.2, limit=\"weight\", affect=\"vertices\", vertex_weight=\"wear\")");
    assert_eq!(a, b);
    for (src, why) in [
        ("r = box(2, 2, 2) | bevel(0.2, limit=\"weight\", edge_weight=\"nope\")", "\"nope\""),
        ("r = box(2, 2, 2) | bevel(0.2, edge_weight=\"wear\")", "go with limit"),
    ] {
        match run(src) {
            Ok(_) => panic!("{src}: accepted"),
            Err(e) => assert!(e.contains(why), "{src}: {e}"),
        }
    }
}
