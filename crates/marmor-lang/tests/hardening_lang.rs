//! Consistency fixes from the hardening pass: selectors everywhere, readable errors for unquoted
//! selectors, and dialect/API agreement.
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).map(|_| s)
}

/// Material name of every face of part `p`.
fn face_mats(s: &Scene, p: &str) -> Vec<String> {
    let m = s.get_part(p).expect("test fixture is valid");
    m.faces.iter().map(|f| m.materials.get(f.mat_id as usize).map(|x| x.name.clone()).unwrap_or_default()).collect()
}

#[test]
fn mat_and_color_take_any_face_selector() {
    // A combined selector expression (not a tag) picks the faces.
    let s = run("p = box(2, 2, 2) | subdivide(1) | mat(\"red\", color=(1,0,0), faces=\"top and x>0\")").unwrap();
    let mats = face_mats(&s, "p");
    let m = s.get_part("p").unwrap();
    let red: Vec<usize> = (0..mats.len()).filter(|&i| mats[i] == "red").collect();
    assert_eq!(red.len(), 2, "top faces with x > 0 of a once-subdivided box: {mats:?}");
    for fi in red {
        assert!(m.face_normal(fi).z > 0.9 && m.face_centroid(fi).x > 0.0);
    }
    // color(faces=) the same, with a normal selector.
    let s = run("p = box(1, 1, 1) | color(0, 0, 1, faces=\"normal:+x\")").unwrap();
    assert_eq!(face_mats(&s, "p").iter().filter(|n| n.starts_with("rgb_")).count(), 1);
    // tag:name and a bare tag name still work; tag= is always a tag.
    let a = run("p = box(1,1,1) | cut(cyl(0.2, 2)) | mat(\"m\", faces=\"tag:bool:cut\")").unwrap();
    let b = run("p = box(1,1,1) | cut(cyl(0.2, 2)) | mat(\"m\", faces=\"bool:cut\")").unwrap();
    let c = run("p = box(1,1,1) | cut(cyl(0.2, 2)) | mat(\"m\", tag=\"bool:cut\")").unwrap();
    let n = face_mats(&a, "p").iter().filter(|x| *x == "m").count();
    assert!(n > 0);
    assert_eq!(face_mats(&a, "p"), face_mats(&b, "p"));
    assert_eq!(face_mats(&a, "p"), face_mats(&c, "p"));
    // A bad expression is an error, not a silent no-op.
    let e = run("p = box(1,1,1) | mat(\"m\", faces=\"top and\")").unwrap_err();
    assert!(e.contains("faces:"), "{e}");
}

#[test]
fn mat_faces_keeps_the_tag_meaning_for_existing_tags() {
    // The box's own `top` tag and the `top` direction selector differ after a boolean: the cutter's
    // upward faces are not tagged `top`. A bare existing tag keeps the old tag meaning.
    let s = run("p = box(2,2,2) | cut(box(1,1,1, at=(0,0,1))) | mat(\"m\", faces=\"top\")").unwrap();
    let m = s.get_part("p").unwrap();
    let mats = face_mats(&s, "p");
    for (fi, f) in m.faces.iter().enumerate() {
        assert_eq!(mats[fi] == "m", f.has_tag("top"), "face {fi} tags {:?}", f.tags);
    }
}

#[test]
fn unquoted_comparison_selectors_show_the_quoted_form() {
    let e = run("p = box(1,1,1) | delete(z > 5)").unwrap_err();
    assert!(e.contains("delete(\"z > 5\")"), "{e}");
    let e = run("p = box(1,1,1) | extrude(z>0.4, 0.2)").unwrap_err();
    assert!(e.contains("extrude(\"z>0.4\", ...)"), "{e}");
    let e = run("p = box(1,1,1) | mat(\"m\", faces=x<0)").unwrap_err();
    assert!(e.contains("faces=\"x<0\""), "{e}");
    let e = run("p = box(1,1,1) | delete(top and z > 5)").unwrap_err();
    assert!(e.contains("quoted") || e.contains("strings"), "{e}");
}

#[test]
fn bare_combinators_between_arguments_say_to_use_one_string() {
    for src in [
        "p = box(1,1,1) | delete(\"top\" or \"bottom\")",
        "p = box(1,1,1) | delete(top or bottom)",
        "p = box(1,1,1) | extrude(\"top\" and \"x>0\", 0.1)",
    ] {
        let e = run(src).unwrap_err();
        assert!(e.contains("inside one quoted string"), "{src}: {e}");
    }
    let e = run("p = box(1,1,1) | delete(not top)").unwrap_err();
    assert!(e.contains("quoted string"), "{e}");
}

fn run_compact(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Compact, src).map(|_| s)
}

#[test]
fn inset_is_a_region_inset_in_both_dialects_and_the_scene_api() {
    // Marmor-Pipe inset, the compact `ins` and Scene::inset agree: one border around the whole
    // selection; `individual` insets each face alone (more faces).
    let pipe = run("p = box(2, 2, 2) | inset(\"sides\", 0.2)").unwrap();
    let pipe_ind = run("p = box(2, 2, 2) | inset(\"sides\", 0.2, individual=true)").unwrap();
    let compact = run_compact("new p box 2 2 2\nins p sides 0.2").unwrap();
    let compact_ind = run_compact("new p box 2 2 2\nins p sides 0.2 0 individual").unwrap();
    let nf = |s: &Scene| s.get_part("p").unwrap().faces.len();
    assert_eq!(nf(&compact), nf(&pipe), "compact ins = pipe inset (region)");
    assert_eq!(nf(&compact_ind), nf(&pipe_ind), "compact ins individual = pipe individual=true");
    assert!(nf(&pipe) < nf(&pipe_ind), "region {} vs individual {}", nf(&pipe), nf(&pipe_ind));

    let mut s = Scene::new();
    s.strict_manifold = true;
    s.set_part("p", marmor_core::primitives::make_box(2.0, 2.0, 2.0, 0)).unwrap();
    let sel = marmor_core::selector::FaceSelector::parse_simple("sides").unwrap();
    s.inset("p", &sel, 0.2, 0.0).unwrap();
    assert_eq!(nf(&s), nf(&pipe), "Scene::inset = pipe inset (region)");

    let err = run_compact("new p box 2 2 2\nins p sides 0.2 0 sideways").err().unwrap();
    assert!(err.contains("individual"), "{err}");
}

#[test]
fn every_spec_topic_is_listed_everywhere_topics_are_listed() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for t in marmor_lang::SPEC_TOPICS {
        assert!(marmor_lang::spec_topic(t).is_ok(), "{t}");
    }
    let err = marmor_lang::spec_topic("nope").unwrap_err();
    for t in marmor_lang::SPEC_TOPICS {
        assert!(err.contains(t), "{err}");
    }
    let files = [
        "crates/marmor-cli/src/main.rs",
        "crates/marmor-mcp/src/main.rs",
        "crates/marmor-server/src/main.rs",
        "crates/marmor-wasm/src/lib.rs",
        "bin/marmor-mcp.mjs",
        "bin/marmor.mjs",
        "lib/edge.mjs",
        "lib/index.d.ts",
        "docs/reference/cli.md",
        "docs/reference/apis.md",
        "docs/reference/language-and-formats.md",
        "AGENTS.md",
        "SKILL.md",
        "llms.txt",
    ];
    let mut missing = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(root.join(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
        // A topic list is a line naming deform, curves and remesh (every list starts with those).
        let lists: Vec<&str> = text.lines().filter(|l| l.contains("deform") && l.contains("curves") && l.contains("remesh")).collect();
        let table = f.ends_with("language-and-formats.md");
        if table {
            // The topic table: one row per topic.
            for t in marmor_lang::SPEC_TOPICS {
                if !text.lines().any(|l| l.starts_with(&format!("| `{t}` |"))) {
                    missing.push(format!("{f}: no table row for `{t}`"));
                }
            }
            continue;
        }
        if lists.is_empty() {
            missing.push(format!("{f}: no topic list found"));
        }
        for l in lists {
            for t in marmor_lang::SPEC_TOPICS {
                if !l.contains(t) {
                    missing.push(format!("{f}: '{t}' missing from: {}", l.trim().chars().take(120).collect::<String>()));
                }
            }
        }
    }
    assert!(missing.is_empty(), "topic lists out of date:\n{}", missing.join("\n"));
}

#[test]
fn the_material_page_shows_every_material() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join("docs/reference/materials.md")).expect("materials.md");
    let library = marmor_core::materials::LIBRARY;
    for m in library {
        assert!(page.contains(&format!("| `{}` |", m.name)), "{} is missing: run scripts/material_catalogue.py", m.name);
        let sheet = format!("{}.jpg", m.family.replace(' ', "-"));
        assert!(page.contains(&sheet) && root.join("assets/materials").join(&sheet).exists(), "{sheet}");
    }
    assert_eq!(page.lines().filter(|l| l.starts_with("| `")).count(), library.len(), "the page lists materials that are gone");
}

#[test]
fn every_spec_topic_prints_with_clean_line_breaks() {
    for t in marmor_lang::SPEC_TOPICS {
        let text = marmor_lang::spec_topic(t).unwrap();
        for (i, line) in text.lines().enumerate().skip(1) {
            assert!(line.starts_with("- "), "topic {t} line {}: does not start a bullet (missing `\\n\\` continuation?): {line:.80}", i + 1);
            assert!(!line.ends_with(' '), "topic {t} line {}: trailing space", i + 1);
        }
    }
}

#[test]
fn merge_by_distance_alias_and_unambiguous_weld_merge_errors() {
    let src = "p = box(1,1,1) | array(3, (1,0,0), union=false)";
    let m1 = run(&format!("{src} | merge(0.001)")).unwrap();
    let m2 = run(&format!("{src} | merge_by_distance(0.001)")).unwrap();
    let (p1, p2) = (m1.get_part("p").unwrap(), m2.get_part("p").unwrap());
    assert_eq!(p1.verts.len(), p2.verts.len());
    assert_eq!(p1.faces.len(), p2.faces.len());
    // Blender users write weld(distance): say where Blender's Weld lives.
    let err = run("p = box(1,1,1) | weld(0.001)").err().unwrap();
    assert!(err.contains("merge_by_distance"), "{err}");
    let err = run("p = box(1,1,1) | merge_by_distance(\"top\")").err().unwrap();
    assert!(err.contains("merge(\"sel\""), "{err}");
    assert!(marmor_lang::op_usage_hint("merge").unwrap().contains("merge_by_distance"));
    assert!(marmor_lang::op_usage_hint("weld").unwrap().contains("merge_by_distance"));
}

#[test]
fn closing_a_surface_makes_its_materials_single_sided_again() {
    let s = run("open = grid(2, 2, nx=2)\nslab = grid(2, 2, nx=2) | thicken(0.1)\nlid = box(1, 1, 1) | delete(top) | fill()").unwrap();
    let sided = |p: &str| s.get_part(p).unwrap().materials.iter().map(|m| m.double_sided).collect::<Vec<_>>();
    assert!(sided("open").iter().all(|d| *d), "an open surface shows both sides: {:?}", sided("open"));
    assert!(sided("slab").iter().all(|d| !*d), "thickened into a solid: {:?}", sided("slab"));
    assert!(sided("lid").iter().all(|d| !*d), "filled into a solid: {:?}", sided("lid"));
    // An explicit double_sided=true after closing stays.
    let s = run("lid = box(1, 1, 1) | delete(top) | fill() | mat(\"glass\", double_sided=true)").unwrap();
    assert!(s.get_part("lid").unwrap().materials.iter().any(|m| m.double_sided));
}

#[test]
fn clean_up_ops_work_on_open_surfaces_and_refusals_say_why() {
    let s = run("flat = grid(2, 2, nx=6) | limited_dissolve(0)\nbowl = sphere(1, segs=16) | delete(\"z>0.5\") | limited_dissolve(10)\nlow = grid(2, 2, nx=6) | decimate(mode=\"planar\", angle=5)\ncut = grid(2, 2, nx=6) | dissolve(edges=\"x>0.2 and x<0.6\")").unwrap();
    let flat = s.get_part("flat").unwrap();
    assert!(flat.surface && flat.faces.len() == 1, "a flat grid dissolves into one face: {}", flat.faces.len());
    assert!(s.get_part("bowl").unwrap().surface);
    assert_eq!(s.get_part("low").unwrap().faces.len(), 1);
    assert!(s.get_part("cut").unwrap().faces.len() < 36);
    // Blender's collapse holds an open border in place (its boundary quadrics): decimate works on
    // surfaces in every mode.
    let s = run("p = grid(2, 2, nx=6) | decimate(0.5)").unwrap();
    let p = s.get_part("p").unwrap();
    assert!(p.surface && p.faces.len() < 36 && !p.faces.is_empty(), "{} faces", p.faces.len());
    for (src, why) in [
        ("p = grid(2, 2) | remesh()", "volume it encloses"),
        ("p = grid(2, 2) | bisect()", "caps the cut"),
        ("p = grid(2, 2) | knife(normal=(1,0,0), offset=0.1)", "enclosed volume"),
    ] {
        let e = run(src).err().unwrap();
        assert!(e.contains(why) && e.contains("open surface"), "{src}: {e}");
    }
}

#[test]
fn sharp_marks_leave_the_shading_of_unmarked_vertices_unchanged() {
    // An icosahedron at smooth(45): neighbouring faces are within 45 degrees, the far side of a
    // vertex's ring is not, so a per-fan average and the per-face cone differ. One sharp edge
    // must change only the vertices on that edge.
    let s = run("plain = icosphere(1, subdivs=0) | smooth(45)\nmarked = icosphere(1, subdivs=0) | smooth(45) | mark_sharp(\"nearest((0,0,-1))\")").unwrap();
    let (a, b) = (s.get_part("plain").unwrap(), s.get_part("marked").unwrap());
    let sharp = marmor_core::marks::edge_marks(b, marmor_core::marks::EdgeMark::Sharp);
    assert_eq!(sharp.len(), 1, "one marked edge");
    let on: Vec<usize> = sharp.iter().flat_map(|&(u, v)| [u, v]).collect();
    let (na, nb) = (a.compute_corner_normals(), b.compute_corner_normals());
    let mut changed_at_mark = false;
    for (fi, f) in b.faces.iter().enumerate() {
        for (ci, v) in f.verts.iter().enumerate() {
            let d = (na[fi][ci] - nb[fi][ci]).len();
            if on.contains(v) {
                changed_at_mark |= d > 1e-6;
            } else {
                assert!(d < 1e-9, "face {fi} corner {ci} (vertex {v}) shades differently: {d}");
            }
        }
    }
    // One sharp edge alone does not split a closed vertex ring (as in Blender), so the marked
    // vertices may keep their shading. (Plain smooth shading follows Blender's per-fan rule,
    // crate::shading; the shape must at least be smoothed, or the comparison above says nothing.)
    let _ = changed_at_mark;
    let smoothed = (0..a.faces.len()).any(|fi| (0..a.faces[fi].verts.len()).any(|ci| (a.face_normal(fi).normalized() - na[fi][ci]).len() > 1e-3));
    assert!(smoothed, "the test shape must be smooth shaded");
}

#[test]
fn obj_vn_imports_as_custom_normals_and_vt_exports_after_a_uv_op() {
    // A quad with tilted per-corner normals.
    let obj = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvn 0 0 1\nvn 0.6 0 0.8\nf 1//1 2//2 3//2 4//1\n";
    let m = marmor_core::import::read_obj_bytes(obj.as_bytes()).unwrap();
    let cn = marmor_core::marks::custom_normals_world(&m).expect("vn became custom normals");
    let at = |p: (f64, f64)| {
        let f = &m.faces[0];
        let ci = f.verts.iter().position(|&v| (m.verts[v].x - p.0).abs() < 1e-9 && (m.verts[v].y - p.1).abs() < 1e-9).unwrap();
        cn[0][ci]
    };
    assert!((at((1.0, 0.0)).x - 0.6).abs() < 1e-5, "{:?}", at((1.0, 0.0)));
    assert!((at((0.0, 0.0)).z - 1.0).abs() < 1e-5);
    // Without vn: no custom normals.
    let m = marmor_core::import::read_obj_bytes(b"v 0 0 0\nv 1 0 0\nv 1 1 0\nf 1 2 3\n").unwrap();
    assert!(marmor_core::marks::custom_normals_world(&m).is_none());

    // vt only where the part has a UV map: primitives carry Blender's Generate UVs map by default
    // since 2026-12-12, so a part without UVs is built with calc_uvs=false and keeps `v` + `f`.
    let s = run("plain = box(1, 1, 1, calc_uvs=false)\nmapped = box(1, 1, 1, calc_uvs=false) | uv_project(\"cube\", scale=1)\nprim = box(1, 1, 1)").unwrap();
    let plain = String::from_utf8(marmor_core::export::write_obj_bytes(s.get_part("plain").unwrap()).unwrap()).unwrap();
    assert!(!plain.contains("\nvt ") && !plain.contains("\nvn ") && plain.contains("\nf 1 "), "{plain}");
    let prim = String::from_utf8(marmor_core::export::write_obj_bytes(s.get_part("prim").unwrap()).unwrap()).unwrap();
    assert!(prim.contains("\nvt ") && !prim.contains("\nvn "), "{prim}");
    let mapped = String::from_utf8(marmor_core::export::write_obj_bytes(s.get_part("mapped").unwrap()).unwrap()).unwrap();
    assert_eq!(mapped.matches("\nvt ").count(), 24, "one vt per face corner");
    assert!(!mapped.contains("\nvn "));
    let f = mapped.lines().find(|l| l.starts_with("f ")).unwrap();
    assert!(f.split_whitespace().skip(1).all(|c| c.split('/').count() == 2), "f v/vt: {f}");
}

#[test]
fn shell_overlap_refusals_count_as_invariant_violations() {
    // The CLI exits 3 (not 1) for these in --strict mode.
    let Err(e) = run("a = box(1, 1, 1) | array(2, step=(0.5, 0, 0), union=false)") else { panic!("overlapping copies are refused") };
    assert!(marmor_lang::is_invariant_violation_err(&e), "{e}");
    let Err(syntax) = run("a = box(1,") else { panic!("syntax error") };
    assert!(!marmor_lang::is_invariant_violation_err(&syntax), "{syntax}");
}
